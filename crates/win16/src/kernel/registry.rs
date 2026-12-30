//! The registry of Windows 3.1: names with one text each, in a tree, kept in the `REG.DAT` of the Windows folder. Without
//! the file it is empty.

use crate::api::{Call, Impl};
use crate::gui::text;
use crate::host::files;
use crate::kernel::put_text;
use crate::user::{rd32, wr32};
use std::ffi::CStr;
use std::sync::{LazyLock, Mutex};

const BAD_KEY: u32 = 2;
const INVALID_PARAMETER: u32 = 7;

/// HKEY_CLASSES_ROOT, where Windows 3.1 has everything.
const CLASSES_ROOT: u32 = 1;

#[derive(Default, Debug, PartialEq)]
struct Key {
    name: Vec<u8>,
    value: Vec<u8>,
    /// Numbers of the keys inside, in the order of the file.
    inside: Vec<usize>,
}

/// All the keys; the first one is the root. The number given to programs is the place in the list plus `CLASSES_ROOT`.
type Keys = Vec<Key>;

/// Reads the file: a heading, a table of entries of four words and the texts. An entry of the tree has the next one beside
/// it, the first one inside it, its name and its value; one of a text has its size and place in the last two words.
fn read(file: &[u8]) -> Option<Keys> {
    let word = |at: usize| Some(u16::from_le_bytes(file.get(at..at + 2)?.try_into().ok()?) as usize);
    let long = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?) as usize);
    if !file.starts_with(b"SHCC3.10") {
        return None;
    }
    let (table, count, texts) = (long(12)?, long(16)?, long(20)?);
    if count > file.len() / 8 {
        return None; // each one has 8 bytes
    }
    let entry = |i: usize| {
        let at = table.checked_add(i * 8).filter(|_| i < count)?;
        Some([word(at)?, word(at + 2)?, word(at + 4)?, word(at + 6)?])
    };
    let text = |i: usize| {
        let [_, _, size, place] = entry(i).filter(|_| i != 0)?;
        file.get(texts.checked_add(place)?..)?.get(..size)
    };
    let mut keys = vec![Key::default()];
    let mut seen = vec![false; count];
    // entries still to be read, each with the key where it is
    let mut left = vec![(entry(0)?[1], 0)];
    while let Some((i, parent)) = left.pop() {
        if i == 0 || i >= count || std::mem::replace(&mut seen[i], true) {
            continue;
        }
        let [beside, inside, name, value] = entry(i)?;
        let new = keys.len();
        let owned = |i| text(i).unwrap_or_default().to_vec();
        keys.push(Key { name: owned(name), value: owned(value), inside: vec![] });
        keys[parent].inside.push(new);
        left.push((beside, parent));
        left.push((inside, new));
    }
    // everything is inside the key ".classes"
    let classes = keys[0].inside.iter().copied().find(|&k| keys[k].name.eq_ignore_ascii_case(b".classes"))?;
    keys[0].inside = std::mem::take(&mut keys[classes].inside);
    Some(keys)
}

/// The contents of a file, in the form that `read` takes. None when it has more than fits in it.
fn write(keys: &Keys) -> Option<Vec<u8>> {
    let classes = Key { name: b".classes".to_vec(), value: vec![], inside: keys[0].inside.clone() };
    let (mut entries, mut texts) = (vec![[0u16, 1, 0, 0]], Vec::<u8>::new());
    // keys still to be written, each with the entry and the word that point to it
    let mut left = vec![(&classes, &[][..], 0, 1)];
    while let Some((key, beside, from, word)) = left.pop() {
        let at = u16::try_from(entries.len()).ok()?;
        entries[from][word] = at;
        entries.push([0; 4]);
        for (word, text) in [(2, &key.name), (3, &key.value)] {
            if !text.is_empty() {
                entries[at as usize][word] = u16::try_from(entries.len()).ok()?;
                entries.push([0, 1, text.len().try_into().ok()?, texts.len().try_into().ok()?]);
                texts.extend(text);
            }
        }
        for (list, word) in [(beside, 0), (&key.inside[..], 1)] {
            if let Some((&first, others)) = list.split_first() {
                left.push((&keys[first], others, at as usize, word));
            }
        }
    }
    const TABLE: u32 = 32;
    let (count, size) = (entries.len() as u32, texts.len() as u32);
    let mut file = b"SHCC3.10".to_vec();
    [TABLE, TABLE, count, TABLE + count * 8, size, 0].iter().for_each(|v| file.extend(v.to_le_bytes()));
    entries.iter().flatten().for_each(|v| file.extend(v.to_le_bytes()));
    file.extend(texts);
    Some(file)
}

static KEYS: LazyLock<Mutex<Keys>> = LazyLock::new(|| Mutex::new(from_file().unwrap_or_else(|| vec![Key::default()])));

fn file_path() -> std::path::PathBuf {
    files::host_path(&format!("{}\\REG.DAT", files::windows_folder()))
}

fn from_file() -> Option<Keys> {
    read(&std::fs::read(file_path()).ok()?)
}

/// Changes the registry and its file, which another program of the same Windows may have changed too.
fn change<R>(what: impl FnOnce(&mut Keys) -> R) -> R {
    let mut keys = KEYS.lock().unwrap();
    if let Some(now) = from_file() {
        join(&mut keys, 0, &now, 0);
    }
    let answer = what(&mut keys);
    let path = file_path();
    let saved = path.parent().map(std::fs::create_dir_all).and_then(|_| std::fs::write(&path, write(&keys)?).ok());
    if saved.is_none() {
        crate::cpu::journal::warn("the registry could not be saved");
    }
    answer
}

/// Puts in a key what another registry has inside one of its own.
fn join(keys: &mut Keys, to: usize, others: &Keys, from: usize) {
    for &k in &others[from].inside {
        let at = make(keys, to, &others[k].name);
        keys[at].value.clone_from(&others[k].value);
        join(keys, at, others, k);
    }
}

/// The key at `path`, made if there is none.
fn make(keys: &mut Keys, from: usize, path: &[u8]) -> usize {
    path.split(|&b| b == b'\\').filter(|part| !part.is_empty()).fold(from, |at, part| {
        walk(keys, at, part).unwrap_or_else(|| {
            keys.push(Key { name: part.to_vec(), ..Key::default() });
            let new = keys.len() - 1;
            keys[at].inside.push(new);
            new
        })
    })
}

/// Takes a key out of the one where it is. Its number is not used again.
fn remove(keys: &mut Keys, from: usize, path: &[u8]) -> bool {
    let Some(k) = walk(keys, from, path).filter(|&k| k != 0) else { return false };
    keys.iter_mut().for_each(|key| key.inside.retain(|&i| i != k));
    true
}

/// The keys and values of a file of the registry editor: lines as `HKEY_CLASSES_ROOT\path = value`.
fn lines(file: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    file.split(|&b| b == b'\n').filter_map(|line| {
        let line = line.trim_ascii().strip_prefix(b"HKEY_CLASSES_ROOT\\")?;
        let equal = line.windows(2).position(|two| two == b" =").unwrap_or(line.len());
        let value = line.get(equal + 2..).unwrap_or_default();
        Some((line[..equal].trim_ascii(), value.strip_prefix(b" ").unwrap_or(value)))
    })
}

/// What `REGEDIT /S FILE` does.
pub fn import(file: &[u8]) {
    change(|keys| {
        for (path, value) in lines(file) {
            let k = make(keys, 0, path);
            keys[k].value = value.to_vec();
        }
    });
}

/// The key at `path`, with its parts separated by `\`, inside another one. An empty path is that one itself.
fn walk(keys: &Keys, from: usize, path: &[u8]) -> Option<usize> {
    let mut parts = path.split(|&b| b == b'\\').filter(|part| !part.is_empty());
    parts.try_fold(from, |at, part| keys[at].inside.iter().copied().find(|&k| keys[k].name.eq_ignore_ascii_case(part)))
}

/// The first two arguments: the number of a key and a path inside it.
fn place<'a>(c: &Call, keys: &Keys) -> Option<(usize, &'a [u8])> {
    let from = c.l(0).checked_sub(CLASSES_ROOT).map(|k| k as usize).filter(|&k| k < keys.len())?;
    // SAFETY: the program gives a text that ends in zero, or nothing.
    let path = if c.ptr(1) == 0 { b"" } else { unsafe { CStr::from_ptr(c.ptr(1) as usize as *const i8) }.to_bytes() };
    Some((from, path))
}

/// The key of the first two arguments.
fn asked(c: &Call, keys: &Keys) -> Option<usize> {
    let (from, path) = place(c, keys)?;
    let found = walk(keys, from, path);
    if found.is_none() {
        crate::cpu::journal::warn(&format!("the registry has no {}", text::from_ansi(path)));
    }
    found
}

/// Gives the program the number of a key, in its third argument.
fn answer(c: &Call, key: Option<usize>) -> u32 {
    let (Some(k), p) = (key, c.ptr(2)) else { return BAD_KEY };
    if p == 0 {
        return INVALID_PARAMETER;
    }
    unsafe { wr32(p, k as u32 + CLASSES_ROOT) };
    0
}

/// RegOpenKey(key, path, answer)
fn open_key(c: &mut Call) -> u32 {
    let key = asked(c, &KEYS.lock().unwrap());
    answer(c, key)
}

/// RegCreateKey(key, path, answer)
fn create_key(c: &mut Call) -> u32 {
    let exists = |keys: &Keys| place(c, keys).and_then(|(from, path)| walk(keys, from, path));
    let key = exists(&KEYS.lock().unwrap());
    let key = key.or_else(|| change(|keys| place(c, keys).map(|(from, path)| make(keys, from, path))));
    answer(c, key)
}

/// RegDeleteKey(key, path)
fn delete_key(c: &mut Call) -> u32 {
    let done = change(|keys| place(c, keys).is_some_and(|(from, path)| remove(keys, from, path)));
    if done { 0 } else { BAD_KEY }
}

/// RegSetValue(key, path, type, text, size): the text ends in zero, whatever the size.
fn set_value(c: &mut Call) -> u32 {
    if c.ptr(3) == 0 {
        return INVALID_PARAMETER;
    }
    // SAFETY: the program gives a text that ends in zero.
    let value = unsafe { CStr::from_ptr(c.ptr(3) as usize as *const i8) }.to_bytes().to_vec();
    let done = change(|keys| {
        let (from, path) = place(c, keys)?;
        let k = make(keys, from, path);
        keys[k].value = value;
        Some(())
    });
    if done.is_some() { 0 } else { BAD_KEY }
}

fn close_key(_c: &mut Call) -> u32 {
    0
}

/// RegQueryValue(key, path, buffer, size): the size counts the zero at the end.
fn query_value(c: &mut Call) -> u32 {
    let keys = KEYS.lock().unwrap();
    let Some(k) = asked(c, &keys) else { return BAD_KEY };
    let (buf, p) = (c.ptr(2), c.ptr(3));
    if p == 0 {
        return INVALID_PARAMETER;
    }
    let value = &keys[k].value;
    unsafe {
        // the size is a long, but there are programs that give only a word right
        put_text(buf, rd32(p) as u16 as usize, value);
        wr32(p, value.len() as u32 + 1);
    }
    0
}

/// RegEnumKey(key, which, buffer, size): the names of the keys inside, one at a time.
fn enum_key(c: &mut Call) -> u32 {
    let from = c.l(0).wrapping_sub(CLASSES_ROOT) as usize;
    let keys = KEYS.lock().unwrap();
    let Some(&k) = keys.get(from).and_then(|key| key.inside.get(c.l(1) as usize)) else { return BAD_KEY };
    put_text(c.ptr(2), c.l(3) as u16 as usize, &keys[k].name);
    0
}

pub const IMPLS: &[Impl] = &[
    Impl { module: "SHELL", name: "ORD1", sig: "lpp", f: open_key },
    Impl { module: "SHELL", name: "ORD2", sig: "lpp", f: create_key },
    Impl { module: "SHELL", name: "ORD3", sig: "l", f: close_key },
    Impl { module: "SHELL", name: "ORD4", sig: "lp", f: delete_key },
    Impl { module: "SHELL", name: "ORD5", sig: "lplpl", f: set_value },
    Impl { module: "SHELL", name: "ORD6", sig: "lppp", f: query_value },
    Impl { module: "SHELL", name: "ORD7", sig: "llpl", f: enum_key },
];

#[cfg(test)]
mod tests {
    use super::*;

    /// `.classes` with `.txt` = `txtfile`, and `txtfile` with `shell` inside.
    fn file() -> Vec<u8> {
        let texts = b".classes.txttxtfileshell";
        let text = |size, place| [0, 1, size, place];
        let entries: [[u16; 4]; 9] = [
            [0, 5, 0, 0],
            text(8, 0),
            text(4, 8),
            text(7, 12),
            text(5, 19),
            [0, 6, 1, 0],
            [7, 0, 2, 3],
            [0, 8, 3, 0],
            [0, 0, 4, 0],
        ];
        let mut all = b"SHCC3.10".to_vec();
        let table = 32u32;
        [32, table, 9, table + 9 * 8, texts.len() as u32, 0].iter().for_each(|v: &u32| all.extend(v.to_le_bytes()));
        entries.iter().flatten().for_each(|v| all.extend(v.to_le_bytes()));
        all.extend(texts);
        all
    }

    #[test]
    fn the_file_becomes_a_tree() {
        let keys = read(&file()).unwrap();
        let names = |k: usize| keys[k].inside.iter().map(|&i| keys[i].name.clone()).collect::<Vec<_>>();
        assert_eq!(names(0), [b".txt".to_vec(), b"txtfile".to_vec()]);
        assert_eq!(keys[walk(&keys, 0, b".TXT").unwrap()].value, b"txtfile");
        assert_eq!(keys[walk(&keys, 0, b"txtfile\\shell").unwrap()].name, b"shell");
        assert_eq!((walk(&keys, 0, b""), walk(&keys, 0, b"none")), (Some(0), None));
    }

    #[test]
    fn what_is_written_is_read_again() {
        let mut keys = vec![Key::default()];
        let text = b"REGEDIT\r\n; a = b\r\nHKEY_CLASSES_ROOT\\.avi = mplayer\r\nHKEY_CLASSES_ROOT\\a\\b = c = d\r\nHKEY_CLASSES_ROOT\\e =";
        for (path, value) in lines(text) {
            let k = make(&mut keys, 0, path);
            keys[k].value = value.to_vec();
        }
        let again = read(&write(&keys).unwrap()).unwrap();
        let value = |path: &[u8]| walk(&again, 0, path).map(|k| again[k].value.clone());
        assert_eq!(value(b".AVI"), Some(b"mplayer".to_vec()));
        assert_eq!((value(b"a"), value(b"a\\b")), (Some(vec![]), Some(b"c = d".to_vec())));
        assert_eq!((value(b"e"), value(b"b")), (Some(vec![]), None));
        // another program wrote the same file
        let mut other = vec![Key::default()];
        make(&mut other, 0, b"A\\new");
        join(&mut other, 0, &again, 0);
        assert!(walk(&other, 0, b"a\\new").is_some() && walk(&other, 0, b"a\\b").is_some());
        assert!(remove(&mut other, 0, b"a") && walk(&other, 0, b"a\\b").is_none() && !remove(&mut other, 0, b""));
    }

    #[test]
    fn a_broken_file_is_no_registry() {
        assert_eq!(read(b"SHCC3.10"), None);
        assert_eq!(read(b"something else"), None);
        let mut circle = file();
        circle[32 + 8 * 8] = 5; // the last entry has the first one beside it
        assert!(read(&circle).is_some());
    }
}
