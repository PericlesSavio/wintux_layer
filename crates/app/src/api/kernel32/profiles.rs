//! The `.ini` files where games keep their choices. Without a folder, the file is in the folder of Windows.

use std::fs;
use std::path::PathBuf;

use wintux_core::ini::{self, Change};
use wintux_core::known;
use wintux_core::path::WindowsPath;

use crate::api::error::{TRUE, success};
use crate::api::kernel32::files;
use crate::api::wide::narrow;
use crate::api::{Error, Export, export, version};
use crate::file::Item;
use crate::folder::Place;
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("GetPrivateProfileSectionA", 16, get_private_profile_section as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetPrivateProfileIntW", 16, get_wide_profile_int as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetPrivateProfileIntA", 16, get_private_profile_int as extern "stdcall" fn(_, _, _, _) -> _),
        export(
            "GetPrivateProfileStringA",
            24,
            get_private_profile_string as extern "stdcall" fn(_, _, _, _, _, _) -> _,
        ),
        export("GetProfileStringA", 20, get_profile_string as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("WritePrivateProfileStringA", 16, write_private_profile_string as extern "stdcall" fn(_, _, _, _) -> _),
    ]
}

/// The longest name or value that is read from the game.
const LIMIT: u32 = 4096;

fn read(from: Address) -> Option<Vec<u8>> {
    if from == Address(0) { None } else { from.read_text(LIMIT).ok().flatten() }
}

/// Where the file is: a name alone is in `C:\WINDOWS`.
fn path_of(file: Address) -> Result<WindowsPath, Error> {
    let name = files::read_path_text(file)?;
    let is_alone = !name.contains(['\\', '/', ':']);
    let name = if is_alone { format!("C:\\{}\\{name}", files::WINDOWS) } else { name };
    Ok(WindowsPath::parse(&name, &state::get().current_folder())?)
}

/// The text of the file, empty when there is none.
fn text_of(path: &WindowsPath) -> Vec<u8> {
    match files::locate(path) {
        Ok(Place::Exists(item)) => item.read().unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Copies a text with its end, cut to the room there is. Returns how many bytes were copied, without the end.
fn give(to: Address, size: u32, text: &[u8]) -> u32 {
    let Some(room) = size.checked_sub(1) else { return 0 };
    let length = u32::try_from(text.len()).unwrap_or(u32::MAX).min(room);
    let text = &text[..length as usize];
    if to.write(&[text, &[0]].concat()).is_ok() { length } else { 0 }
}

/// Copies names, each with its end, and one more end after them. What does not fit is cut, and then the room less two
/// is returned, as Windows does.
fn give_list(to: Address, size: u32, names: &[&[u8]]) -> u32 {
    if size < 2 {
        return 0;
    }
    let mut list: Vec<u8> = names.iter().flat_map(|name| [name, &[0][..]].concat()).collect();
    let length = u32::try_from(list.len()).unwrap_or(u32::MAX);
    let given = if length < size { length } else { size - 2 };
    list.truncate(given as usize);
    list.extend_from_slice(if length < size { &[0] } else { &[0, 0] });
    if to.write(&list).is_ok() { given } else { 0 }
}

/// Without a section, gives the names of the sections; without a name, the names in the section.
pub extern "stdcall" fn get_private_profile_string(
    section: Address,
    name: Address,
    usual: Address,
    to: Address,
    size: u32,
    file: Address,
) -> u32 {
    let text = path_of(file).map(|path| text_of(&path)).unwrap_or_default();
    let section = read(section);
    match (&section, read(name)) {
        (None, _) => give_list(to, size, &ini::sections(&text)),
        (Some(section), None) => give_list(to, size, &ini::names(&text, section)),
        (Some(section), Some(name)) => {
            let usual = read(usual).unwrap_or_default();
            let value = ini::value(&text, section, &name).unwrap_or_else(|| usual.trim_ascii_end());
            match moved_folder(section, &name, value) {
                Some(folder) => give(to, size, folder.as_bytes()),
                None => give(to, size, value),
            }
        }
    }
}

/// The folder where a known version of the game has what its file says is in another one: only when that one is
/// missing and this one is there, so a game that has its files where they were keeps them.
fn moved_folder(section: &[u8], name: &[u8], value: &[u8]) -> Option<&'static str> {
    let moved = known::moved_folder(section, name, value)?;
    let is_folder = |path: &str| {
        let path = WindowsPath::parse(path, &state::get().current_folder()).ok()?;
        Some(matches!(files::locate(&path), Ok(Place::Exists(item)) if item.is_folder()))
    };
    let from = String::from_utf8_lossy(value);
    if version::product_name().as_deref() != Some(moved.product) || is_folder(&from)? || !is_folder(moved.to)? {
        return None;
    }
    state::get().report.add_debug(format!("fix: {from} is {}, where this version of the game has it", moved.to));
    Some(moved.to)
}

extern "stdcall" fn get_wide_profile_int(section: Address, name: Address, usual: u32, file: Address) -> u32 {
    let (section, name, file) = (narrow(section), narrow(name), narrow(file));
    get_private_profile_int(section.at(), name.at(), usual, file.at())
}

extern "stdcall" fn get_private_profile_int(section: Address, name: Address, usual: u32, file: Address) -> u32 {
    let (Some(section), Some(name)) = (read(section), read(name)) else { return usual };
    let text = path_of(file).map(|path| text_of(&path)).unwrap_or_default();
    match ini::value(&text, &section, &name) {
        Some(value) if !value.is_empty() => ini::number(value),
        _ => usual,
    }
}

/// From `WIN.INI`, the choices of the user in old programs. There is no such file here.
pub extern "stdcall" fn get_profile_string(
    section: Address,
    name: Address,
    usual: Address,
    to: Address,
    size: u32,
) -> u32 {
    let shown = |from: Address| read(from).map(|text| wintux_core::text::decode(&text)).unwrap_or_default();
    state::get().report.add_not_found(format!("WIN.INI: [{}] {}", shown(section), shown(name)));
    give(to, size, read(usual).unwrap_or_default().trim_ascii_end())
}

/// Sets a value; without a value, removes the name; without a name, removes the section. Without a section, there is
/// nothing to do: Windows would write what it kept in memory.
pub extern "stdcall" fn write_private_profile_string(
    section: Address,
    name: Address,
    value: Address,
    file: Address,
) -> i32 {
    let Some(section) = read(section) else { return TRUE };
    let (name, value) = (read(name), read(value));
    let change = match (&name, &value) {
        (Some(name), Some(value)) => Change::Set { name, value },
        (Some(name), None) => Change::Remove { name },
        (None, _) => Change::RemoveSection,
    };
    let write = || -> Result<(), Error> {
        let path = path_of(file)?;
        files::make_windows_folder(&path)?;
        let place: PathBuf = match files::locate(&path)? {
            Place::Exists(Item::Linux(place)) | Place::Absent(Some(place)) => place,
            Place::Exists(Item::Disc(..)) | Place::Absent(None) => return Err(Error::WRITE_PROTECT),
            Place::NoFolder => return Err(Error::PATH_NOT_FOUND),
        };
        let text = fs::read(&place).unwrap_or_default();
        let changed = ini::change(&text, &section, change);
        if changed != text {
            fs::write(place, changed)?;
        }
        Ok(())
    };
    success(write())
}

/// The lines of a section, `name=value`, each with its end.
extern "stdcall" fn get_private_profile_section(section: Address, to: Address, size: u32, file: Address) -> u32 {
    let text = path_of(file).map(|path| text_of(&path)).unwrap_or_default();
    let Some(section) = read(section) else { return 0 };
    let line = |name: &&[u8]| [name, &b"="[..], ini::value(&text, &section, name).unwrap_or_default()].concat();
    let lines: Vec<Vec<u8>> = ini::names(&text, &section).iter().map(line).collect();
    give_list(to, size, &lines.iter().map(Vec::as_slice).collect::<Vec<_>>())
}
