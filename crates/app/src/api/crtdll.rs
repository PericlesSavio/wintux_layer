//! `crtdll.dll`: the C library that came with the first versions of 32-bit Windows. It uses the "C" locale, where only
//! the letters of English have two cases. What the later `msvcrt.dll` has too is there.

use wintux_core::path::WindowsPath;
use wintux_core::{order, text};

use crate::api::kernel32::files;
use crate::api::{Error, Export, export_c, msvcrt};
use crate::call::call_game;
use crate::guest::{Address, BadAddress};
use crate::state;

pub fn exports() -> Vec<Export> {
    let own = vec![
        export_c("_close", close as extern "C" fn(_) -> _),
        export_c("_fstat", file_status as extern "C" fn(_, _) -> _),
        export_c("_fullpath", full_path as extern "C" fn(_, _, _) -> _),
        export_c("_lseek", seek as extern "C" fn(_, _, _) -> _),
        export_c("_open", open as extern "C" fn(_, _, _) -> _),
        export_c("_read", read as extern "C" fn(_, _, _) -> _),
        export_c("_setjmp", msvcrt::setjmp as extern "C" fn(_, _)),
        export_c("_write", write as extern "C" fn(_, _, _) -> _),
        export_c("_strupr", strupr as extern "C" fn(_) -> _),
        export_c("qsort", qsort as extern "C" fn(_, _, _, _)),
        export_c("strstr", strstr as extern "C" fn(_, _) -> _),
        export_c("toupper", toupper as extern "C" fn(_) -> _),
    ];
    let mut shared = msvcrt::exports();
    shared.retain(|shared| own.iter().all(|own| own.name != shared.name));
    shared.extend(own);
    shared
}

// Files by a number, which here is their handle. Nothing changes in the ends of lines.

const FAILED: i32 = -1;

/// What each bit of `flags` asks is `_O_WRONLY`, `_O_RDWR`, `_O_APPEND`, `_O_CREAT`, `_O_TRUNC` and `_O_EXCL`.
extern "C" fn open(path: Address, flags: u32, _permission: u32) -> i32 {
    const READ: u32 = 0x8000_0000;
    const WRITE: u32 = 0x4000_0000;
    const FROM_END: u32 = 2;
    let has = |flag: u32| flags & flag != 0;
    let access = match flags & 3 {
        0 => READ,
        1 => WRITE,
        _ => READ | WRITE,
    };
    let disposition = match (has(0x100), has(0x200), has(0x400)) {
        (true, _, true) => 1,
        (true, true, false) => 2,
        (false, false, _) => 3,
        (true, false, false) => 4,
        (false, true, _) => 5,
    };
    if !has(0x8000) {
        state::get().report.add_not_found("crtdll.dll: _open, the ends of lines of a text".to_owned());
    }
    let handle = files::open(path, access, disposition).and_then(|handle| {
        if has(8) {
            files::move_position(handle, 0, NULL, FROM_END)?;
        }
        Ok(handle)
    });
    handle.ok().and_then(|handle| i32::try_from(handle).ok()).unwrap_or(FAILED)
}

extern "C" fn close(file: u32) -> i32 {
    if files::close(file).is_ok() { 0 } else { FAILED }
}

fn count_or_failure((count, result): (u32, Result<(), Error>)) -> i32 {
    result.ok().and_then(|()| i32::try_from(count).ok()).unwrap_or(FAILED)
}

extern "C" fn read(file: u32, to: Address, size: u32) -> i32 {
    count_or_failure(files::read_into(file, to, size))
}

extern "C" fn write(file: u32, from: Address, size: u32) -> i32 {
    count_or_failure(files::write_from(file, from, size))
}

extern "C" fn seek(file: u32, distance: i32, origin: u32) -> i32 {
    files::move_position(file, distance, NULL, origin)
        .ok()
        .and_then(|place| i32::try_from(place).ok())
        .unwrap_or(FAILED)
}

/// `struct _stat`, only with the kind of file and its size.
extern "C" fn file_status(file: u32, to: Address) -> i32 {
    /// A file that everybody reads and writes, in the higher half of the second number.
    const FILE: u32 = 0o100_666 << 16;
    let place = seek(file, 0, 1);
    let size = seek(file, 0, 2);
    let Ok(size) = u32::try_from(size) else { return FAILED };
    seek(file, place, 0);
    if to.write_numbers(&[0, FILE, 1, 0, 0, size, 0, 0, 0]).is_ok() { 0 } else { FAILED }
}

/// Longest text accepted, far above any that a program has.
const MAX_TEXT: u32 = 0x10_0000;
const NULL: Address = Address(0);

pub(super) fn read_text(from: Address) -> Option<Vec<u8>> {
    from.read_text(MAX_TEXT).ok().flatten()
}

pub(super) extern "C" fn toupper(character: i32) -> i32 {
    match u8::try_from(character) {
        Ok(byte) => byte.to_ascii_uppercase().into(),
        Err(_) => character,
    }
}

pub(super) extern "C" fn tolower(character: i32) -> i32 {
    match u8::try_from(character) {
        Ok(byte) => byte.to_ascii_lowercase().into(),
        Err(_) => character,
    }
}

extern "C" fn strupr(to: Address) -> Address {
    if let Some(mut text) = read_text(to) {
        text.make_ascii_uppercase();
        // It was read from there.
        let _ = to.write(&text);
    }
    to
}

/// Where a text is inside another one, or null.
pub(super) extern "C" fn strstr(place: Address, wanted: Address) -> Address {
    let (Some(text), Some(wanted)) = (read_text(place), read_text(wanted)) else { return NULL };
    if wanted.is_empty() {
        return place;
    }
    let position = text.windows(wanted.len()).position(|part| part == wanted);
    position.and_then(|position| place.after(u32::try_from(position).ok()?).ok()).unwrap_or(NULL)
}

/// The absolute path of a file, whether or not it exists. Null when it does not fit.
extern "C" fn full_path(to: Address, path: Address, size: u32) -> Address {
    if to == NULL {
        state::get().report.add_not_found("crtdll.dll: _fullpath without a place for the answer".to_owned());
        return NULL;
    }
    let absolute = read_text(path).and_then(|path| {
        let path = WindowsPath::parse(&text::decode(&path), &state::get().current_folder()).ok()?;
        let mut bytes = text::encode(&path.to_string())?;
        bytes.push(0);
        (bytes.len() <= size as usize && to.write(&bytes).is_ok()).then_some(to)
    });
    absolute.unwrap_or(NULL)
}

/// Sorts with a function of the program, which receives the addresses of two elements.
pub(super) extern "C" fn qsort(start: Address, count: u32, size: u32, compare: u32) {
    // A damaged list stays as it is: the function has no way to fail.
    let _ = sort(start, count, size, compare);
}

fn sort(start: Address, count: u32, size: u32, compare: u32) -> Result<(), BadAddress> {
    let total = count.checked_mul(size).ok_or(BadAddress)?;
    // Proves that all of it exists.
    start.after(total.saturating_sub(1))?.read(&mut [0])?;
    if count < 2 || size == 0 {
        return Ok(());
    }
    // Nothing moves until the end, so each position is always the same element.
    let address = |position: usize| start.0 + u32::try_from(position).unwrap_or(0) * size;
    let order = order::sorted(count as usize, |first, second| {
        call_game(compare, [address(first), address(second)]).cast_signed() > 0
    });
    let mut data = vec![0; total as usize];
    start.read(&mut data)?;
    let size = size as usize;
    let sorted: Vec<u8> = order.iter().flat_map(|&position| &data[position * size..][..size]).copied().collect();
    start.write(&sorted)
}
