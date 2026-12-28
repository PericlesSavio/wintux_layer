//! The registry; the rest of the library is in `crypt`. Each game has its own, kept beside it in `wintux.reg`, which starts empty. These functions return
//! the error instead of leaving it for `GetLastError`.

mod rights;
mod wide;

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use wintux_core::known::{self, GameKey};
use wintux_core::menu::Texts;
use wintux_core::registry::{self, Registry, Value};
use wintux_core::text;

use crate::api::crypt;
use crate::api::error::success;
use crate::api::kernel32::drives::SERIAL;
use crate::api::kernel32::give_name;
use crate::api::version;
use crate::api::{Error, Export, export};
use crate::guest::Address;
use crate::state::{self, Object};
use crate::window;

pub fn exports() -> Vec<Export> {
    let mut exports = vec![
        export("RegCreateKeyA", 12, create_old_key as extern "stdcall" fn(_, _, _) -> _),
        export("RegEnumKeyA", 16, enumerate_key as extern "stdcall" fn(_, _, _, _) -> _),
        export("RegDeleteValueA", 8, delete_value as extern "stdcall" fn(_, _) -> _),
        export("RegFlushKey", 4, flush_key as extern "stdcall" fn(_) -> _),
        export("GetUserNameA", 8, get_user_name as extern "stdcall" fn(_, _) -> _),
        export("RegCloseKey", 4, close_key as extern "stdcall" fn(_) -> _),
        export("RegCreateKeyExA", 36, create_key as extern "stdcall" fn(_, _, _, _, _, _, _, _, _) -> _),
        export("RegOpenKeyA", 12, open_old_key as extern "stdcall" fn(_, _, _) -> _),
        export("RegQueryValueA", 16, query_old_value as extern "stdcall" fn(_, _, _, _) -> _),
        export("RegOpenKeyExA", 20, open_key as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("RegQueryValueExA", 24, query_value as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("RegSetValueExA", 24, set_value as extern "stdcall" fn(_, _, _, _, _, _) -> _),
    ];
    exports.extend(crypt::exports());
    exports.extend(rights::exports());
    exports.extend(wide::exports());
    exports
}

/// The limits of Windows: 255 characters for a name and, for the data, more than any game stores.
const MAX_NAME: u32 = 255;
const MAX_DATA: u32 = 0x10_0000;
/// `REG_SZ`, a text.
const STRING: u32 = 1;

/// The user of Linux, when the game can write that name. Games use it as the name of the player.
pub extern "stdcall" fn get_user_name(to: Address, size: Address) -> i32 {
    const OTHER: &str = "Player";
    let user = std::env::var("USER").ok().filter(|user| !user.is_empty() && user.len() < 64);
    let name = user.as_deref().and_then(text::encode).or_else(|| text::encode(OTHER)).unwrap_or_default();
    success(give_name(&name, to, size, true, Error::INSUFFICIENT_BUFFER))
}

/// Where the registry of the game is kept, beside it. Unset when the file there cannot be read: then it is left as
/// it is, and the registry lasts only while the game runs.
static FILE: OnceLock<PathBuf> = OnceLock::new();

/// Reads the registry that the game kept, if there is one.
pub fn load(folder: &Path) {
    let file = folder.join("wintux.reg");
    match std::fs::read(&file) {
        Ok(bytes) => match Registry::from_text(&String::from_utf8_lossy(&bytes)) {
            Ok(read) => *state::get().registry() = read,
            Err(line) => {
                eprintln!("wintux: {}, line {line}: not a registry; it is left as it is", file.display());
                return;
            }
        },
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            eprintln!("wintux: {}: {error}; the registry is not kept", file.display());
            return;
        }
    }
    let _ = FILE.set(file);
}

/// Writes the registry beside the game: first in another file, so that it is never left half written.
fn keep() {
    static WRITING: Mutex<()> = Mutex::new(());
    static HAS_FAILED: AtomicBool = AtomicBool::new(false);
    let Some(file) = FILE.get() else { return };
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let text = state::get().registry().to_text();
    let new = file.with_extension("reg.new");
    let written = std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, file));
    if let Err(error) = written
        && !HAS_FAILED.swap(true, Ordering::Relaxed)
    {
        eprintln!("wintux: {}: {error}; the registry is not kept", file.display());
    }
}

/// Asks for the key of a game that needs one, if it is not in its registry yet, and keeps it as its installer would.
/// Returns `false` when the user gives up: the game does not start without it.
pub fn ask_game_key() -> bool {
    let product = version::product_name().unwrap_or_default();
    let Some(key) = known::game_key(&product) else { return true };
    if !window::is_shown() || state::get().registry().get(key.path, key.name).is_some() {
        return true;
    }
    ask_key(&product, key, None)
}

/// The box that asks for the key, which starts with what is wrong with the last one. Returns whether there is one now.
fn ask_key(product: &str, key: GameKey, wrong: Option<&str>) -> bool {
    let texts = Texts::of(&window::language());
    let with = |wrong: &str| format!("{wrong}\n\n{}", texts.game_key);
    let (mut text, mut written) = (wrong.map_or_else(|| texts.game_key.to_owned(), with), String::new());
    loop {
        let Some(answer) = window::ask_text(product, &text, &written) else {
            eprintln!("wintux: the game needs its key; the box that asks for it needs kdialog or zenity");
            return false;
        };
        if let Some(value) = key.hide(&answer, SERIAL) {
            let mut registry = state::get().registry();
            registry.create(key.path);
            registry.set(key.path, key.name, value);
            drop(registry);
            keep();
            return true;
        }
        text = with(texts.wrong_key);
        written = answer;
    }
}

/// Forgets the key of the game when it says that it is wrong. Returns whether it did.
pub fn forget_refused_key(message: &str) -> bool {
    let Some(key) = version::product_name().and_then(|product| known::game_key(&product)) else { return false };
    let is_forgotten = message.contains(key.refusal) && state::get().registry().remove(key.path, key.name);
    if is_forgotten {
        keep();
    }
    is_forgotten
}

/// Asks for another key, after the game refused one, and starts the game again with it. Returns if the user gives up:
/// then the game ends by itself.
pub fn ask_another_key() {
    let product = version::product_name().unwrap_or_default();
    let Some(key) = known::game_key(&product) else { return };
    if ask_key(&product, key, Some(Texts::of(&window::language()).refused_key)) {
        window::restart_game();
    }
}

fn code(result: Result<(), Error>) -> u32 {
    result.map_or_else(|Error(code)| code, |()| 0)
}

/// The path of an open key. The highest ones are always open and have fixed numbers.
fn path_of(key: u32) -> Result<String, Error> {
    const ROOTS: [&str; 7] = ["hkcr", "hkcu", "hklm", "hku", "hkpd", "hkcc", "hkdd"];
    if let Some(root) = key.checked_sub(0x8000_0000).and_then(|index| ROOTS.get(index as usize)) {
        return Ok((*root).to_owned());
    }
    let object = state::get().objects().get(key);
    match object {
        Some(Object::Key(path)) => Ok(path.to_string()),
        _ => Err(Error::INVALID_HANDLE),
    }
}

/// A name that may be null, which is the same as empty.
fn read_name(name: Address) -> Result<String, Error> {
    if name == Address(0) {
        return Ok(String::new());
    }
    Ok(text::decode(&name.read_text(MAX_NAME)?.ok_or(Error::INVALID_PARAMETER)?))
}

/// Whether the fix is on: the game gets the path of the disc when it looks in the registry for one that its installer
/// would have written there, such as `SourceDir`.
static DISC_IN_REGISTRY: AtomicBool = AtomicBool::new(false);

/// Whether the fix may turn on by itself: only while the user decided nothing about it for this game.
static MAY_TURN_ON: AtomicBool = AtomicBool::new(false);

/// What the user decided, or nothing.
pub fn decide_disc_in_registry(decided: Option<bool>) {
    DISC_IN_REGISTRY.store(decided == Some(true), Ordering::Relaxed);
    MAY_TURN_ON.store(decided.is_none(), Ordering::Relaxed);
}

pub fn disc_in_registry() -> bool {
    DISC_IN_REGISTRY.load(Ordering::Relaxed)
}

fn is_key_of_programs(path: &str) -> bool {
    ["hklm\\software\\", "hkcu\\software\\"].iter().any(|start| path.starts_with(start))
}

/// With the fix, the keys of programs exist, so that the value can be asked for.
fn is_fixed_key(path: &str) -> bool {
    disc_in_registry() && is_key_of_programs(path)
}

/// Whether the game looked for what its installer would have written, and did not find it.
static MISSED: AtomicBool = AtomicBool::new(false);

/// Turns the fix on when the game asks for its disc, with one in the drive, after it looked in the registry for what
/// its installer would have written: that is why it does not find the disc. Returns whether it did.
pub fn fix_missing_disc() -> bool {
    let may = MAY_TURN_ON.load(Ordering::Relaxed);
    if !may || disc_in_registry() || !MISSED.load(Ordering::Relaxed) || state::get().folder.disc().is_none() {
        return false;
    }
    decide_disc_in_registry(Some(true));
    let program = &state::get().program.file;
    if let Err(error) = crate::run::save_disc_in_registry(true, program) {
        eprintln!("wintux: the fix was not saved: {error}");
    }
    eprintln!("wintux: the game asks for its disc, whose path it looked for in the registry: the fix of that is on");
    state::get().report.add_debug("fix: the disc path in the registry was turned on by itself".to_owned());
    true
}

/// A value that says where the disc is, such as `SourceDir` or `CDPath`.
fn is_disc_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["source", "cd"].iter().any(|word| name.contains(word))
}

/// With the fix, the value that says where the disc is: `D:\`.
fn fixed_value(path: &str, name: &str) -> Option<Value> {
    let name = name.to_ascii_lowercase();
    (is_fixed_key(path) && is_disc_name(&name)).then(|| {
        state::get().report.add_debug(format!("fix: registry {path}, value \"{name}\" is the disc, D:\\"));
        Value { kind: STRING, data: b"D:\\\0".to_vec() }
    })
}

fn give_key(path: String, to: Address) -> Result<(), Error> {
    let key = state::get().objects().add(Object::Key(path.into())).ok_or(Error::NOT_ENOUGH_MEMORY)?;
    Ok(to.write_u32(key)?)
}

pub extern "stdcall" fn create_key(
    parent: u32,
    name: Address,
    _reserved: u32,
    _class: Address,
    _options: u32,
    _access: u32,
    _security: Address,
    to: Address,
    disposition: Address,
) -> u32 {
    const CREATED: u32 = 1;
    const OPENED: u32 = 2;
    code(path_of(parent).and_then(|parent| {
        let path = registry::join(&parent, &read_name(name)?);
        let is_new = state::get().registry().create(&path);
        if is_new {
            keep();
        }
        if disposition != Address(0) {
            disposition.write_u32(if is_new { CREATED } else { OPENED })?;
        }
        give_key(path, to)
    }))
}

pub extern "stdcall" fn open_key(parent: u32, name: Address, _options: u32, _access: u32, to: Address) -> u32 {
    code(path_of(parent).and_then(|parent| {
        let path = registry::join(&parent, &read_name(name)?);
        if is_fixed_key(&path) || known::settings().exists(&path) {
            state::get().registry().create(&path);
        }
        if !state::get().registry().exists(&path) {
            MISSED.fetch_or(is_key_of_programs(&path), Ordering::Relaxed);
            state::get().report.add_not_found(format!("registry: {path}"));
            return Err(Error::FILE_NOT_FOUND);
        }
        give_key(path, to)
    }))
}

/// As in Windows 3.1.
extern "stdcall" fn open_old_key(parent: u32, name: Address, to: Address) -> u32 {
    open_key(parent, name, 0, 0, to)
}

/// The value without a name of a key inside another one, or of the key itself.
extern "stdcall" fn query_old_value(parent: u32, name: Address, data: Address, size: Address) -> u32 {
    code(path_of(parent).and_then(|parent| {
        let path = if name == Address(0) { parent } else { registry::join(&parent, &read_name(name)?) };
        let value = state::get().registry().get(&path, "").cloned().ok_or(Error::FILE_NOT_FOUND)?;
        let needed = u32::try_from(value.data.len()).map_err(|_| Error::INVALID_PARAMETER)?;
        let room = size.read_u32()?;
        size.write_u32(needed)?;
        if data == Address(0) {
            return Ok(());
        }
        if room < needed {
            return Err(Error::MORE_DATA);
        }
        Ok(data.write(&value.data)?)
    }))
}

/// The name of one of the keys inside of this one, by its number.
extern "stdcall" fn enumerate_key(key: u32, index: u32, to: Address, size: u32) -> u32 {
    code(path_of(key).and_then(|path| {
        let name = state::get().registry().child(&path, index as usize).map(str::to_owned);
        let mut name = text::encode(&name.ok_or(Error::NO_MORE_ITEMS)?).ok_or(Error::NO_MORE_ITEMS)?;
        name.push(0);
        if name.len() > size as usize { Err(Error::MORE_DATA) } else { Ok(to.write(&name)?) }
    }))
}

extern "stdcall" fn close_key(key: u32) -> u32 {
    code(path_of(key).map(|_| {
        state::get().objects().remove(key);
    }))
}

pub extern "stdcall" fn set_value(key: u32, name: Address, _reserved: u32, kind: u32, data: Address, size: u32) -> u32 {
    code(path_of(key).and_then(|path| {
        if size > MAX_DATA {
            return Err(Error::INVALID_PARAMETER);
        }
        let name = read_name(name)?;
        let mut bytes = vec![0; size as usize];
        data.read(&mut bytes)?;
        let stored = state::get().registry().set(&path, &name, Value { kind, data: bytes });
        stored.then(keep).ok_or(Error::FILE_NOT_FOUND)
    }))
}

pub extern "stdcall" fn delete_value(key: u32, name: Address) -> u32 {
    code(path_of(key).and_then(|path| {
        let name = read_name(name)?;
        let was_there = state::get().registry().remove(&path, &name);
        was_there.then(keep).ok_or(Error::FILE_NOT_FOUND)
    }))
}

pub extern "stdcall" fn query_value(
    key: u32,
    name: Address,
    _reserved: u32,
    kind: Address,
    data: Address,
    size: Address,
) -> u32 {
    code(path_of(key).and_then(|path| {
        let name = read_name(name)?;
        let value = state::get().registry().get(&path, &name).cloned().or_else(|| fixed_value(&path, &name));
        let value = value.or_else(|| known::settings().get(&path, &name).cloned());
        MISSED.fetch_or(value.is_none() && is_disc_name(&name) && is_key_of_programs(&path), Ordering::Relaxed);
        let value = value.ok_or_else(|| {
            state::get().report.add_not_found(format!("registry: {path}, value \"{name}\""));
            Error::FILE_NOT_FOUND
        })?;
        if kind != Address(0) {
            kind.write_u32(value.kind)?;
        }
        if size == Address(0) {
            // The data can only be asked for together with its size.
            return if data == Address(0) { Ok(()) } else { Err(Error::INVALID_PARAMETER) };
        }
        let needed = u32::try_from(value.data.len()).map_err(|_| Error::INVALID_PARAMETER)?;
        let available = size.read_u32()?;
        size.write_u32(needed)?;
        if data == Address(0) {
            return Ok(());
        }
        if available < needed {
            return Err(Error::MORE_DATA);
        }
        Ok(data.write(&value.data)?)
    }))
}

/// As in Windows 3.1.
extern "stdcall" fn create_old_key(parent: u32, name: Address, to: Address) -> u32 {
    const NONE: Address = Address(0);
    create_key(parent, name, 0, NONE, 0, 0, NONE, to, NONE)
}

/// Every change is written at once.
extern "stdcall" fn flush_key(_key: u32) -> u32 {
    0
}
