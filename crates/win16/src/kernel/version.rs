//! VER.DLL and LZEXPAND.DLL: the version written in a file, and copies of files, which may be compressed.

use crate::api::{Call, Impl, one, zero};
use crate::host::files;
use crate::kernel::kernel_ext::{
    dos_close, dos_seek, file_of, key_eq, key_of_far, llseek, lread, open_file_h, path_arg,
};
use crate::kernel::kernel_ext::{read_into, write_from};
use crate::kernel::{put_text, text_at};
use crate::program::ne::{self, ResKey};
use crate::user::{rdu16, wr16, wr32};

// ---- versions -------------------------------------------------------------------------------

/// The version block of a 16-bit file: it starts with its size and that of its value, and then this name.
fn version_block(data: &[u8]) -> Option<&[u8]> {
    const NAME: &[u8] = b"VS_VERSION_INFO\0";
    let at = data.windows(NAME.len()).position(|w| w == NAME)?.checked_sub(4)?;
    let size = u16::from_le_bytes([data[at], data[at + 1]]) as usize;
    data.get(at..at + size).filter(|b| b.len() > 20)
}

fn block_of(c: &Call) -> Option<Vec<u8>> {
    let name = path_arg(c, 0);
    let path = files::find(&name).unwrap_or(name);
    version_block(&std::fs::read(files::host_path(&path)).ok()?).map(<[u8]>::to_vec)
}

/// GetFileVersionInfoSize(file, handle)
fn info_size(c: &mut Call) -> u32 {
    if c.ptr(1) != 0 {
        unsafe { wr32(c.ptr(1), 0) };
    }
    block_of(c).map_or(0, |b| b.len() as u32)
}

/// GetFileVersionInfo(file, handle, size, buffer)
fn info(c: &mut Call) -> u32 {
    let (Some(block), to) = (block_of(c), c.ptr(3)) else { return 0 };
    if to == 0 {
        return 0;
    }
    let n = block.len().min(c.l(2) as usize);
    unsafe { std::ptr::copy_nonoverlapping(block.as_ptr(), to as usize as *mut u8, n) };
    1
}

/// Where a resource is in a 16-bit file, and its size.
fn resource_in(data: &[u8], kind: &ResKey, name: &ResKey) -> Option<(u32, u32)> {
    let types = ne::resources(data)?;
    let entries = &types.iter().find(|t| key_eq(&t.key, kind))?.entries;
    entries.iter().find(|e| key_eq(&e.key, name)).map(|e| (e.off, e.len))
}

fn file_resource(c: &Call) -> Option<(Vec<u8>, u32, u32)> {
    let name = path_arg(c, 0);
    let path = files::find(&name).unwrap_or(name);
    let data = std::fs::read(files::host_path(&path)).ok()?;
    let (at, size) = resource_in(&data, &key_of_far(c.l(1)), &key_of_far(c.l(2)))?;
    Some((data, at, size))
}

/// GetFileResourceSize(file, kind, name, where the resource is in the file)
fn file_resource_size(c: &mut Call) -> u32 {
    let Some((_, at, size)) = file_resource(c) else { return 0 };
    if c.ptr(3) != 0 {
        // SAFETY: the program gives a number of 4 bytes.
        unsafe { wr32(c.ptr(3), at) };
    }
    size
}

/// GetFileResource(file, kind, name, where it is or 0, size of the buffer, buffer)
fn get_file_resource(c: &mut Call) -> u32 {
    let (Some((data, at, size)), to) = (file_resource(c), c.ptr(5)) else { return 0 };
    let at = if c.l(3) == 0 { at } else { c.l(3) } as usize;
    let Some(rest) = data.get(at..).filter(|_| to != 0) else { return 0 };
    let n = rest.len().min(size.min(c.l(4)) as usize);
    // SAFETY: the program says how much its buffer holds.
    unsafe { std::ptr::copy_nonoverlapping(rest.as_ptr(), to as usize as *mut u8, n) };
    1
}

/// Where the value of a path such as `\StringFileInfo\040904E4\FileVersion` is in a block, and its size.
fn value_in(block: &[u8], path: &str) -> Option<(usize, usize)> {
    let word = |at: usize| Some(u16::from_le_bytes([*block.get(at)?, *block.get(at + 1)?]) as usize);
    // size, size of the value, name, value and the blocks inside; everything at multiples of 4
    let parts = |at: usize| {
        let name = block.get(at + 4..)?;
        let n = name.iter().position(|b| *b == 0)?;
        Some((word(at)?, word(at + 2)?, &name[..n], at + (4 + n + 1).next_multiple_of(4)))
    };
    let mut at = 0;
    for wanted in path.split('\\').filter(|p| !p.is_empty()) {
        let (size, value, _, inside) = parts(at)?;
        let end = at + size;
        let mut child = inside + value.next_multiple_of(4);
        at = loop {
            let (size, _, name, _) = parts(child).filter(|p| p.0 > 0 && child < end)?;
            if name.eq_ignore_ascii_case(wanted.as_bytes()) {
                break child;
            }
            child += size.next_multiple_of(4);
        };
    }
    let (_, value, _, start) = parts(at)?;
    (start + value <= block.len()).then_some((start, value))
}

/// VerQueryValue(block, path, where the value is, its size)
fn query_value(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    if p == 0 {
        return 0;
    }
    let block = unsafe {
        let size = u16::from_le(*(p as usize as *const u16)) as usize;
        std::slice::from_raw_parts(p as usize as *const u8, size)
    };
    let Some((at, size)) = value_in(block, &text_at(c.ptr(1))) else { return 0 };
    unsafe {
        if c.ptr(2) != 0 {
            wr32(c.ptr(2), c.l(0) + at as u32);
        }
        if c.ptr(3) != 0 {
            wr16(c.ptr(3), size as u16);
        }
    }
    1
}

/// The number of the version in a block: four parts, compared from the first one.
fn number_of(block: &[u8]) -> Option<[u32; 2]> {
    let (at, size) = value_in(block, "\\")?;
    let part = |i: usize| Some(u32::from_le_bytes(block.get(at + i..at + i + 4)?.try_into().ok()?));
    if size < 16 { None } else { Some([part(8)?, part(12)?]) }
}

/// A folder and the name of a file in it.
fn join(folder: &str, name: &str) -> String {
    let separator = if folder.is_empty() || folder.ends_with(['\\', ':']) { "" } else { "\\" };
    format!("{folder}{separator}{name}")
}

fn exists(path: &str) -> bool {
    files::host_path(path).is_file()
}

/// Writes a folder where the program asked for it, with its length before and after; false if it does not fit.
fn give_folder(c: &Call, at: usize, folder: &str) -> bool {
    let (buffer, length) = (c.ptr(at), c.ptr(at + 1));
    if buffer == 0 || length == 0 {
        return true;
    }
    let text = crate::gui::text::to_ansi(folder);
    // SAFETY: the program says how many letters the buffer holds.
    unsafe {
        let room = rdu16(length) as usize;
        wr16(length, text.len() as u16 + 1);
        put_text(buffer, room, &text);
        text.len() < room
    }
}

/// VerFindFile(flags, name, folder of Windows, folder of the program, where it is now, where it should be). Shared files
/// go to the folder of the system.
fn find_file(c: &mut Call) -> u32 {
    const SHARED: u16 = 1;
    const ELSEWHERE: u32 = 1;
    const SMALL_BUFFER: u32 = 4;
    let (name, own) = (path_arg(c, 1), path_arg(c, 3));
    let should = if c.w(0) & SHARED != 0 { files::system_folder().to_string() } else { own.clone() };
    let places = [should.as_str(), files::system_folder(), files::windows_folder(), own.as_str()];
    let is = places.iter().find(|p| !p.is_empty() && exists(&join(p, &name))).copied().unwrap_or("");
    let mut answer = if is.is_empty() || is.eq_ignore_ascii_case(&should) { 0 } else { ELSEWHERE };
    if !give_folder(c, 4, is) | !give_folder(c, 6, &should) {
        answer |= SMALL_BUFFER;
    }
    answer
}

/// VerInstallFile(flags, name in the disk, name to give, folder of the disk, folder to put it, folder where it is now,
/// temporary name, its size): copies the file, expanded. A newer one is left as it is.
fn install_file(c: &mut Call) -> u32 {
    const FORCE: u16 = 1;
    const OLDER: u32 = 4;
    const CANNOT_CREATE: u32 = 0x800;
    const CANNOT_READ: u32 = 0x1_0000;
    if c.ptr(6) != 0 && c.ptr(7) != 0 {
        give_folder(c, 6, "");
    }
    let from = join(&path_arg(c, 3), &path_arg(c, 1));
    let to = join(&path_arg(c, 4), &path_arg(c, 2));
    let Ok(data) = std::fs::read(files::host_path(&from)) else { return CANNOT_READ };
    let data = expand(&data).unwrap_or(data);
    let to = files::host_path(&to);
    let version = |data: &[u8]| version_block(data).and_then(number_of);
    if let (0, Ok(old)) = (c.w(0) & FORCE, std::fs::read(&to))
        && let (Some(old), Some(new)) = (version(&old), version(&data))
        && new < old
    {
        return OLDER;
    }
    if std::fs::write(&to, data).is_ok() { 0 } else { CANNOT_CREATE }
}

// ---- compressed files -----------------------------------------------------------------------

/// The contents of a file made by COMPRESS.EXE: groups of 8, each one a byte or a piece of the last 4096.
fn expand(data: &[u8]) -> Option<Vec<u8>> {
    const HEADER: usize = 14;
    let body = data.strip_prefix(b"SZDD\x88\xF0\x27\x33").and_then(|_| data.get(HEADER..))?;
    let size = u32::from_le_bytes(data[10..14].try_into().ok()?) as usize;
    let (mut window, mut at) = ([b' '; 4096], 4096 - 16);
    let (mut out, mut bytes) = (Vec::new(), body.iter().copied());
    let mut put = |out: &mut Vec<u8>, window: &mut [u8; 4096], b: u8| {
        out.push(b);
        window[at] = b;
        at = (at + 1) % 4096;
    };
    'all: while out.len() < size {
        let Some(kinds) = bytes.next() else { break };
        for bit in 0..8 {
            let Some(a) = bytes.next() else { break 'all };
            if kinds >> bit & 1 != 0 {
                put(&mut out, &mut window, a);
                continue;
            }
            let Some(b) = bytes.next() else { break 'all };
            let from = a as usize | (b as usize & 0xF0) << 4;
            for i in 0..(b as usize & 0x0F) + 3 {
                let byte = window[(from + i) % 4096];
                put(&mut out, &mut window, byte);
            }
        }
    }
    out.truncate(size);
    Some(out)
}

/// LZCopy(from, to): both are open files.
fn lz_copy(c: &mut Call) -> u32 {
    const BAD_IN: u32 = -1i32 as u32;
    const BAD_WRITE: u32 = -4i32 as u32;
    let Some(size) = dos_seek(c.w(0), 0, 2) else { return BAD_IN };
    dos_seek(c.w(0), 0, 0);
    let mut data = vec![0u8; size as usize];
    let read = read_into(c.w(0), data.as_mut_ptr() as usize as u32, size);
    data.truncate(read.unwrap_or(0) as usize);
    let data = expand(&data).unwrap_or(data);
    let size = data.len() as u32;
    if size == 0 || write_from(c.w(1), data.as_ptr() as usize as u32, size).is_some() { size } else { BAD_WRITE }
}

/// An open file or, if it is compressed, another one with its contents: from there on it is read as any other.
fn expanded(h: u16) -> u32 {
    let mut start = [0u8; 8];
    let read = read_into(h, start.as_mut_ptr() as usize as u32, 8);
    let size = dos_seek(h, 0, 2).filter(|_| read == Some(8) && start.starts_with(b"SZDD"));
    dos_seek(h, 0, 0);
    let Some(size) = size else { return h as u32 };
    let mut data = vec![0u8; size as usize];
    let read = read_into(h, data.as_mut_ptr() as usize as u32, size);
    data.truncate(read.unwrap_or(0) as usize);
    dos_seek(h, 0, 0);
    let Some(data) = expand(&data) else { return h as u32 };
    dos_close(h);
    file_of(&data)
}

/// LZOpenFile(name, OFSTRUCT, action), as OpenFile.
fn lz_open_file(c: &mut Call) -> u32 {
    const CHANGES: u16 = 0x0001 | 0x0002 | 0x0100 | 0x0200 | 0x1000 | 0x4000; // writes, or does not leave it open
    let h = open_file_h(c);
    if h as u16 == u16::MAX || c.w(2) & CHANGES != 0 { h } else { expanded(h as u16) }
}

fn lz_init(c: &mut Call) -> u32 {
    expanded(c.w(0))
}

fn lz_close(c: &mut Call) -> u32 {
    dos_close(c.w(0));
    0
}

/// The name of a file before COMPRESS.EXE, which changes its last letter to `_` and keeps it in the file.
fn expanded_name(name: &str, letter: u8) -> String {
    match (name.strip_suffix('_'), letter) {
        (Some(start), 0) => start.trim_end_matches('.').to_string(),
        (Some(start), letter) => {
            let small = start.chars().any(|c| c.is_ascii_lowercase());
            let letter = if small { letter.to_ascii_lowercase() } else { letter.to_ascii_uppercase() };
            format!("{start}{}", letter as char)
        }
        (None, _) => name.to_string(),
    }
}

/// GetExpandedName(name, where to write the one that it had)
fn get_expanded_name(c: &mut Call) -> u32 {
    const BAD_VALUE: u32 = -7i32 as u32;
    const LETTER: usize = 9;
    let name = path_arg(c, 0);
    let Ok(data) = std::fs::read(files::host_path(&name)) else { return BAD_VALUE };
    let is = data.starts_with(b"SZDD") && data.len() > LETTER;
    let name = if is { expanded_name(&name, data[LETTER]) } else { name };
    put_text(c.ptr(1), 128, &crate::gui::text::to_ansi(&name));
    1
}

/// The names of the languages, as Windows 3.1 has them.
#[rustfmt::skip]
const LANGUAGES: &[(u16, &str)] = &[
    (0x000, "Language Neutral"), (0x401, "Arabic"), (0x402, "Bulgarian"), (0x403, "Catalan"),
    (0x404, "Traditional Chinese"), (0x405, "Czech"), (0x406, "Danish"), (0x407, "German"), (0x408, "Greek"),
    (0x409, "U.S. English"), (0x40A, "Castilian Spanish"), (0x40B, "Finnish"), (0x40C, "French"), (0x40D, "Hebrew"),
    (0x40E, "Hungarian"), (0x40F, "Icelandic"), (0x410, "Italian"), (0x411, "Japanese"), (0x412, "Korean"),
    (0x413, "Dutch"), (0x414, "Norwegian - Bokmål"), (0x415, "Polish"), (0x416, "Brazilian Portuguese"),
    (0x417, "Rhaeto-Romanic"), (0x418, "Romanian"), (0x419, "Russian"), (0x41A, "Croato-Serbian (Latin)"),
    (0x41B, "Slovak"), (0x41C, "Albanian"), (0x41D, "Swedish"), (0x41E, "Thai"), (0x41F, "Turkish"), (0x420, "Urdu"),
    (0x421, "Bahasa"), (0x804, "Simplified Chinese"), (0x807, "Swiss German"), (0x809, "U.K. English"),
    (0x80A, "Mexican Spanish"), (0x80C, "Belgian French"), (0x810, "Swiss Italian"), (0x813, "Belgian Dutch"),
    (0x814, "Norwegian - Nynorsk"), (0x816, "Portuguese"), (0x81A, "Serbo-Croatian (Cyrillic)"),
    (0xC0C, "Canadian French"), (0x100C, "Swiss French"),
];

fn language(id: u16) -> &'static str {
    LANGUAGES.iter().find(|(i, _)| *i == id).map_or("Unknown language", |(_, name)| name)
}

/// VerLanguageName(language, buffer, its size)
fn language_name(c: &mut Call) -> u32 {
    put_text(c.ptr(1), c.w(2) as usize, &crate::gui::text::to_ansi(language(c.w(0))))
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "VER", name: "ORD2", sig: "plll", f: file_resource_size },
    Impl { module: "VER", name: "ORD3", sig: "plllll", f: get_file_resource },
    Impl { module: "VER", name: "ORD6", sig: "pp", f: info_size },
    Impl { module: "VER", name: "ORD7", sig: "pllp", f: info },
    Impl { module: "VER", name: "ORD8", sig: "wppppppp", f: find_file },
    Impl { module: "VER", name: "ORD9", sig: "wppppppp", f: install_file },
    Impl { module: "VER", name: "ORD10", sig: "wpw", f: language_name },
    Impl { module: "VER", name: "ORD11", sig: "pppp", f: query_value },
    Impl { module: "LZEXPAND", name: "ORD1", sig: "ww", f: lz_copy },
    Impl { module: "LZEXPAND", name: "ORD2", sig: "ppw", f: lz_open_file },
    Impl { module: "LZEXPAND", name: "ORD3", sig: "w", f: lz_init },
    Impl { module: "LZEXPAND", name: "ORD4", sig: "wlw", f: llseek },
    Impl { module: "LZEXPAND", name: "ORD5", sig: "wpw", f: lread },
    Impl { module: "LZEXPAND", name: "ORD6", sig: "w", f: lz_close },
    Impl { module: "LZEXPAND", name: "ORD7", sig: "", f: one }, // LZStart
    Impl { module: "LZEXPAND", name: "ORD8", sig: "ww", f: lz_copy }, // CopyLZFile: many copies, one after another
    Impl { module: "LZEXPAND", name: "ORD9", sig: "", f: zero },
    Impl { module: "LZEXPAND", name: "ORD10", sig: "pp", f: get_expanded_name },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_have_names() {
        assert_eq!((language(0x409), language(0x416)), ("U.S. English", "Brazilian Portuguese"));
        assert_eq!(language(0x7777), "Unknown language");
        assert_eq!(crate::gui::text::to_ansi(language(0x414)).len(), 18);
    }

    fn block(name: &str, value: &[u8], inside: &[u8]) -> Vec<u8> {
        let mut b = vec![0, 0, value.len() as u8, 0];
        b.extend(name.bytes().chain([0]));
        b.resize(b.len().next_multiple_of(4), 0);
        b.extend(value);
        b.resize(b.len().next_multiple_of(4), 0);
        b.extend(inside);
        b[0] = b.len() as u8;
        b
    }

    #[test]
    fn versions_are_found_by_their_paths() {
        let strings =
            block("040904E4", b"", &[block("Name", b"x\0", b""), block("FileVersion", b"1.20\0", b"")].concat());
        let all = block("VS_VERSION_INFO", &[7; 52], &block("StringFileInfo", b"", &strings));
        let file = [&[1, 2, 3][..], &all, &[9; 5]].concat();
        let found = version_block(&file).unwrap();
        assert_eq!(found, all);
        assert_eq!(value_in(found, "\\"), Some((20, 52)));
        let (at, n) = value_in(found, "\\StringFileInfo\\040904e4\\FileVersion").unwrap();
        assert_eq!(&found[at..at + n], b"1.20\0");
        assert_eq!(value_in(found, "\\StringFileInfo\\040904E4\\Other"), None);
    }

    #[test]
    fn resources_are_found_in_files() {
        let mut file = vec![0u8; 0x100];
        file[0x3C] = 0x40;
        file[0x40..0x42].copy_from_slice(b"NE");
        (file[0x64], file[0x66]) = (0x40, 0x60); // the table of resources is at 0x80 and ends at 0xA0
        // sizes in units of 16; type 10, one resource; it is at 0xC0, has 32 bytes and a name
        let table = [4u16, 0x800A, 1, 0, 0, 0xC, 2, 0, 0x18, 0, 0, 0];
        file[0x80..0x98].copy_from_slice(&table.map(u16::to_le_bytes).concat());
        file[0x98..0x9C].copy_from_slice(b"\x03ONE");
        let named = |n: &str| resource_in(&file, &ResKey::Id(10), &ResKey::Name(n.into()));
        assert_eq!((named("one"), named("two")), (Some((0xC0, 0x20)), None));
        assert_eq!(resource_in(&file, &ResKey::Id(2), &ResKey::Name("ONE".into())), None);
        assert_eq!(resource_in(b"MZ", &ResKey::Id(10), &ResKey::Id(1)), None);
    }

    #[test]
    fn versions_are_compared_by_their_numbers() {
        let mut value = [0u8; 52];
        value[8..16].copy_from_slice(&[2, 0, 1, 0, 9, 0, 0, 0]); // 1.2.0.9: the high half of each number comes last
        let all = block("VS_VERSION_INFO", &value, b"");
        assert_eq!(number_of(&all), Some([0x1_0002, 9]));
        assert_eq!(number_of(&block("VS_VERSION_INFO", b"", b"")), None);
    }

    #[test]
    fn names_get_their_last_letter_back() {
        assert_eq!(expanded_name("D:\\WING.DL_", b'l'), "D:\\WING.DLL");
        assert_eq!(expanded_name("setup.ex_", b'E'), "setup.exe");
        assert_eq!(expanded_name("README._", 0), "README");
        assert_eq!(expanded_name("README.TXT", b'T'), "README.TXT");
    }

    #[test]
    fn compressed_files_expand() {
        let mut data = b"SZDD\x88\xF0\x27\x33A\0".to_vec();
        data.extend(9u32.to_le_bytes());
        data.extend([0b0111, b'a', b'b', b'c', 0xF0, 0xF3]); // abc and 6 bytes from where it is, 4080
        assert_eq!(expand(&data).unwrap(), b"abcabcabc");
        let h = expanded(file_of(&data) as u16) as u16;
        let mut read = [0u8; 4];
        assert_eq!(dos_seek(h, 5, 0), Some(5));
        assert_eq!((read_into(h, read.as_mut_ptr() as usize as u32, 4), &read), (Some(4), b"cabc"));
        dos_close(h);
        assert_eq!(expand(b"plain text, not compressed"), None);
    }
}
