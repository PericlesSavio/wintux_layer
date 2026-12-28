//! The texts of the errors, and texts made from a model of the program.

use wintux_core::format;
use wintux_core::message::{self, Rules};

use super::heaps;
use crate::api::error::{Error, value_or};
use crate::api::msvcrt::Stack;
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![export("FormatMessageA", 28, format_message as extern "stdcall" fn(_, _, _, _, _, _, _) -> _)]
}

/// Where the message comes from, and what is done with it.
const ALLOCATES: u32 = 0x100;
const KEEPS_PLACES: u32 = 0x200;
const FROM_STRING: u32 = 0x400;
const FROM_MODULE: u32 = 0x800;
const FROM_SYSTEM: u32 = 0x1000;
const VALUES_IN_ARRAY: u32 = 0x2000;
/// The longest line, or this for lines that only the message itself ends.
const WIDTH: u32 = 0xFF;

const MAX_TEXT: u32 = 0x1_0000;

/// Returns the length of the text, without its final zero. The language does not matter: there is only English.
pub extern "stdcall" fn format_message(
    flags: u32,
    source: Address,
    code: u32,
    _language: u32,
    to: Address,
    size: u32,
    values: Address,
) -> u32 {
    value_or(0, make(flags, source, code, values).and_then(|text| give(&text, flags, to, size)))
}

fn make(flags: u32, source: Address, code: u32, values: Address) -> Result<Vec<u8>, Error> {
    let missed = |what: String| state::get().report.add_not_found(format!("kernel32.dll: FormatMessageA, {what}"));
    let model = if flags & FROM_STRING != 0 {
        source.read_text(MAX_TEXT)?.ok_or(Error::INVALID_PARAMETER)?
    } else if flags & FROM_SYSTEM != 0 {
        let text = message::of_error(code).ok_or_else(|| {
            missed(format!("the error {code:#x}"));
            Error::MESSAGE_NOT_FOUND
        })?;
        format!("{text}\r\n").into_bytes()
    } else if flags & FROM_MODULE != 0 {
        missed(format!("the message {code:#x} of a library"));
        return Err(Error::RESOURCE_DATA_NOT_FOUND);
    } else {
        return Err(Error::INVALID_PARAMETER);
    };
    let width = flags & WIDTH;
    if !matches!(width, 0 | WIDTH) {
        missed(format!("lines of {width} characters"));
    }
    let rules = Rules { keeps_places: flags & KEEPS_PLACES != 0, joins_lines: width == WIDTH };
    // Without the array, it is the address of a list that starts somewhere else.
    let first = if values == Address(0) || flags & VALUES_IN_ARRAY != 0 {
        values
    } else if rules.keeps_places {
        Address(0)
    } else {
        Address(values.read_u32()?)
    };
    let value = |number: usize, kind: &[u8]| {
        let place = first.after(u32::try_from(number - 1).ok()? * 4).ok().filter(|_| first != Address(0))?;
        format::fill(&[b"%", kind].concat(), &mut Stack { next: place }, MAX_TEXT as usize).ok()
    };
    message::fill(&model, rules, value).map_err(|part| {
        missed(format!("the part \"{part}\""));
        Error::INVALID_PARAMETER
    })
}

fn give(text: &[u8], flags: u32, to: Address, size: u32) -> Result<u32, Error> {
    let length = u32::try_from(text.len()).map_err(|_| Error::INVALID_PARAMETER)?;
    if length == 0 {
        return Err(Error::NO_WORK_DONE);
    }
    let place = if flags & ALLOCATES != 0 {
        // The program gives it back with `LocalFree`. Its size is the smallest that it accepts.
        let block = heaps::allocate(heaps::process_heap()?, 0, size.max(length + 1))?;
        to.write_u32(block)?;
        Address(block)
    } else if length < size {
        to
    } else {
        return Err(Error::INSUFFICIENT_BUFFER);
    };
    place.write(&[text, &[0]].concat())?;
    Ok(length)
}
