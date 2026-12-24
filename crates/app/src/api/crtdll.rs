//! `crtdll.dll`: the C library that came with the first versions of 32-bit Windows. It uses the "C" locale, where only
//! the letters of English have two cases.

use wintux_core::path::WindowsPath;
use wintux_core::{order, text};

use crate::api::{Export, export_c};
use crate::call::call_game;
use crate::guest::{Address, BadAddress};
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export_c("_fullpath", full_path as extern "C" fn(_, _, _) -> _),
        export_c("_strupr", strupr as extern "C" fn(_) -> _),
        export_c("qsort", qsort as extern "C" fn(_, _, _, _)),
        export_c("strstr", strstr as extern "C" fn(_, _) -> _),
        export_c("toupper", toupper as extern "C" fn(_) -> _),
    ]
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
