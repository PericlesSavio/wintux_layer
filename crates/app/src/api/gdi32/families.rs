//! The fonts that there are, and the ones that the program adds from its files.

use wintux_core::font::{self, Font};
use wintux_core::text;

use super::text::metrics;
use super::wide::widen_metrics;
use crate::api::error::{Error, success, value_or};
use crate::api::kernel32::{locate_existing, read_path};
use crate::api::wide::{narrow, widen};
use crate::api::{Export, export};
use crate::call::call_game;
use crate::guest::Address;
use crate::{state, thread};

pub fn exports() -> Vec<Export> {
    vec![
        export("AddFontMemResourceEx", 16, add_font_memory as extern "stdcall" fn(_, _, _, _) -> _),
        export("AddFontResourceA", 4, add_font_resource as extern "stdcall" fn(_) -> _),
        export("EnumFontFamiliesA", 16, enum_font_families as extern "stdcall" fn(_, _, _, _) -> _),
        export("EnumFontFamiliesW", 16, enum_wide_fonts as extern "stdcall" fn(_, _, _, _) -> _),
        export("EnumFontsA", 16, enum_font_families as extern "stdcall" fn(_, _, _, _) -> _),
        export("EnumFontsW", 16, enum_wide_fonts as extern "stdcall" fn(_, _, _, _) -> _),
        export("RemoveFontMemResourceEx", 4, remove_font_memory as extern "stdcall" fn(_) -> _),
        export("RemoveFontResourceA", 4, remove_font_resource as extern "stdcall" fn(_) -> _),
    ]
}

/// Returns how many fonts the file has.
pub extern "stdcall" fn add_font_resource(path: Address) -> u32 {
    let add = || {
        let path = read_path(path)?;
        let data = locate_existing(&path)?.read()?;
        let Some(place) = font::add_file(data) else {
            state::get().report.add_not_found(format!("a font that cannot be read: {path}"));
            return Err(Error::INVALID_PARAMETER);
        };
        state::get().gdi().font_files.push((path, place));
        Ok(1)
    };
    value_or(0, add())
}

/// The handles of the fonts of the memory of the program, less their places in the list.
const FIRST_IN_MEMORY: usize = 1;

/// Adds a font that is in the memory of the program. Returns its handle, and writes how many fonts there were.
extern "stdcall" fn add_font_memory(data: Address, size: u32, _reserved: u32, count: Address) -> u32 {
    const LARGEST: u32 = 64 << 20;
    let add = || {
        if size == 0 || size > LARGEST {
            return Err(Error::INVALID_PARAMETER);
        }
        let mut font = vec![0; size as usize];
        data.read(&mut font)?;
        let Some(place) = font::add_file(font) else {
            state::get().report.add_not_found("a font in the memory of the program that cannot be read".to_owned());
            return Err(Error::INVALID_PARAMETER);
        };
        count.write_u32(1)?;
        Ok(u32::try_from(place + FIRST_IN_MEMORY).unwrap_or(0))
    };
    value_or(0, add())
}

extern "stdcall" fn remove_font_memory(font: u32) -> i32 {
    let place = (font as usize).checked_sub(FIRST_IN_MEMORY);
    success(place.map(font::remove_file).ok_or(Error::INVALID_HANDLE))
}

pub extern "stdcall" fn remove_font_resource(path: Address) -> i32 {
    let remove = || {
        let path = read_path(path)?.to_string();
        let mut gdi = state::get().gdi();
        let found = gdi.font_files.iter().position(|(added, _)| text::same_name(&added.to_string(), &path));
        let (_, place) = gdi.font_files.swap_remove(found.ok_or(Error::FILE_NOT_FOUND)?);
        font::remove_file(place);
        Ok(())
    };
    success(remove())
}

/// Tells the program about each font, or about the one with this name, until it returns zero. Returns the last value
/// that the program returned.
extern "stdcall" fn enum_font_families(_context: u32, name: Address, callback: u32, value: u32) -> u32 {
    enumerate(name, callback, value, false)
}

extern "stdcall" fn enum_wide_fonts(_context: u32, name: Address, callback: u32, value: u32) -> u32 {
    enumerate(narrow(name).at(), callback, value, true)
}

fn enumerate(name: Address, callback: u32, value: u32, is_wide: bool) -> u32 {
    const NAME_SIZE: u32 = 0x100;
    const RASTER: u32 = 1;
    const TRUETYPE: u32 = 4;
    // `ENUMLOGFONTA`: `LOGFONTA`, the whole name of the font, and its style. Then its measures. The texts of
    // `ENUMLOGFONTW` take twice the room.
    const FACE: usize = 28;
    const WHOLE_NAME: usize = 60;
    const STYLE: usize = 124;
    const END: usize = 156;
    let place_of = |at: usize| if is_wide { FACE + (at - FACE) * 2 } else { at };
    let measures_at = u32::try_from(place_of(END)).unwrap_or(0);
    let size = measures_at + 96;
    let name = if name == Address(0) { None } else { name.read_text(NAME_SIZE).ok().flatten() };
    let name = name.map(|name| text::decode(&name)).filter(|name| !name.is_empty());
    let mut answer = 1;
    for name in font::installed(name.as_deref()) {
        let (font, measures) = thread::with_whole_precision(|| {
            let font = Font::named(&name, 0, 0, 400);
            (font, metrics(&font))
        });
        let mut description = vec![0; size as usize];
        let mut put = |at: usize, bytes: &[u8]| description[at..at + bytes.len()].copy_from_slice(bytes);
        for (at, number) in [(0, font.height), (4, font.widths().0), (16, 400)] {
            put(at, &number.to_le_bytes());
        }
        // The kind of font: with letters of any width, as in the measures.
        put(27, &measures[51..52]);
        let turn = |text: &[u8]| if is_wide { widen(text) } else { text.to_vec() };
        let mut letters = text::encode(&name).unwrap_or_default();
        letters.truncate(31);
        put(FACE, &turn(&letters));
        put(place_of(WHOLE_NAME), &turn(&letters));
        put(place_of(STYLE), &turn(b"Regular"));
        put(measures_at as usize, &if is_wide { widen_metrics(&measures) } else { measures.to_vec() });
        let Ok(place) = state::get().heaps().take(size) else { return value_or(0, Err(Error::NOT_ENOUGH_MEMORY)) };
        let written = Address(place).write(&description);
        if written.is_ok() {
            let kind = if font.is_truetype() { TRUETYPE } else { RASTER };
            answer = call_game(callback, [place, place + measures_at, kind, value]);
        }
        state::get().heaps().give_back(place);
        if answer == 0 || written.is_err() {
            break;
        }
    }
    answer
}
