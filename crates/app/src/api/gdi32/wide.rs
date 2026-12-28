//! The functions of `gdi32.dll` for texts of 16 bits. The ones of descriptions of fonts have longer names inside.

use super::families::{add_font_resource, remove_font_resource};
use super::memory::get_object;
use super::text::{create_font_indirect, get_text_metrics};
use crate::api::error::{Error, FALSE, success};
use crate::api::wide::{address_of, narrow, narrow_part, widen};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("AddFontResourceW", 4, add_font as extern "stdcall" fn(_) -> _),
        export("CreateFontIndirectW", 4, create_font as extern "stdcall" fn(_) -> _),
        export("GetObjectW", 12, get_wide_object as extern "stdcall" fn(_, _, _) -> _),
        export("GetTextMetricsW", 8, get_metrics as extern "stdcall" fn(_, _) -> _),
        export("RemoveFontResourceW", 4, remove_font as extern "stdcall" fn(_) -> _),
    ]
}

/// `LOGFONTA` and `LOGFONTW`: the same fields, and then a name of 32 characters.
const FIELDS: usize = 28;
const NAME_LENGTH: usize = 32;
const FONT_SIZE: usize = FIELDS + NAME_LENGTH;
const WIDE_FONT_SIZE: u32 = 92;

extern "stdcall" fn create_font(from: Address) -> u32 {
    let mut font = vec![0; FIELDS];
    let name = from.after(28).and_then(|name| narrow_part(name, 32));
    let (Ok(name), Ok(())) = (name, from.read(&mut font)) else { return 0 };
    font.extend(name);
    font.resize(FONT_SIZE, 0);
    // It ends with a zero, whatever the program gave.
    font.push(0);
    create_font_indirect(address_of(&font))
}

extern "stdcall" fn get_wide_object(object: u32, size: u32, to: Address) -> u32 {
    let is_font = state::get().gdi().any_font(object).is_some();
    if !is_font {
        return get_object(object, size, to);
    }
    if to == Address(0) {
        return WIDE_FONT_SIZE;
    }
    let font = [0; FONT_SIZE];
    let place = address_of(&font);
    let mut read = [0; FONT_SIZE];
    if size < WIDE_FONT_SIZE || get_object(object, 60, place) == 0 || place.read(&mut read).is_err() {
        return 0;
    }
    let (fields, name) = read.split_at(FIELDS);
    if to.write(&[fields, &widen(name)].concat()).is_ok() { WIDE_FONT_SIZE } else { 0 }
}

/// `TEXTMETRICW` has four longer characters between its numbers and its last five bytes.
pub fn widen_metrics(metrics: &[u8]) -> Vec<u8> {
    const NUMBERS: usize = 44;
    let (numbers, rest) = metrics.split_at(NUMBERS);
    let (characters, flags) = rest.split_at(4);
    [numbers, &widen(characters), flags.get(..5).unwrap_or(flags)].concat()
}

extern "stdcall" fn get_metrics(context: u32, to: Address) -> i32 {
    let metrics = [0; 56];
    let place = address_of(&metrics);
    let mut read = [0; 56];
    if get_text_metrics(context, place) == FALSE || place.read(&mut read).is_err() {
        return FALSE;
    }
    success(to.write(&widen_metrics(&read)).map_err(Error::from))
}

extern "stdcall" fn add_font(path: Address) -> u32 {
    add_font_resource(narrow(path).at())
}

extern "stdcall" fn remove_font(path: Address) -> i32 {
    remove_font_resource(narrow(path).at())
}
