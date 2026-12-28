//! Making texts.

use std::arch::naked_asm;

use wintux_core::format::{self, Values};

use crate::api::error::{Error, value_or};
use crate::api::kernel32::{lowercase, uppercase};
use crate::api::{Export, export, export_c, gdi32};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("CharLowerBuffA", 8, char_lower_buffer as extern "stdcall" fn(_, _) -> _),
        export("CharLowerA", 4, char_lower as extern "stdcall" fn(_) -> _),
        export("IsCharAlphaA", 4, is_char_alpha as extern "stdcall" fn(_) -> _),
        export("IsCharAlphaNumericA", 4, is_char_alphanumeric as extern "stdcall" fn(_) -> _),
        export("CharNextA", 4, char_next as extern "stdcall" fn(_) -> _),
        export("CharPrevA", 8, char_previous as extern "stdcall" fn(_, _) -> _),
        export("CharUpperA", 4, char_upper as extern "stdcall" fn(_) -> _),
        export("CharUpperBuffA", 8, char_upper_buffer as extern "stdcall" fn(_, _) -> _),
        export("DrawTextA", 20, draw_text as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("DrawTextExA", 24, draw_text_ex as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export_c("wsprintfA", wsprintf as extern "C" fn(_, _) -> _),
        export("wvsprintfA", 12, wvsprintf as extern "stdcall" fn(_, _, _) -> _),
    ]
}

/// Writes a text in a rectangle. Returns its height, or zero. With `DT_CALCRECT` only measures it, and writes the
/// rectangle that it takes.
pub extern "stdcall" fn draw_text(context: u32, text: Address, count: i32, rect: Address, flags: u32) -> i32 {
    value_or((0, 0), write_in_rect(context, text, count, rect, flags)).0
}

/// Returns the height of the text, and how much of it was written.
fn write_in_rect(context: u32, text: Address, count: i32, rect: Address, flags: u32) -> Result<(i32, usize), Error> {
    const CALCULATE: u32 = 0x400;
    let text = match u32::try_from(count) {
        Ok(count) => {
            let mut bytes = vec![0; count.min(MAX_TEXT) as usize];
            text.read(&mut bytes)?;
            bytes
        }
        Err(_) => text.read_text(MAX_TEXT)?.unwrap_or_default(),
    };
    let place: [u32; 4] = rect.read_numbers()?;
    let ([left, top, right, bottom], used) = gdi32::draw_text(context, &text, place.map(u32::cast_signed), flags)?;
    if flags & CALCULATE != 0 {
        rect.write_numbers(&[left, top, right, bottom].map(i32::cast_unsigned))?;
    }
    Ok((bottom - top, used))
}

/// The same, with a `DRAWTEXTPARAMS`: its size, the size of the tabs, the two margins, and the place for how much of
/// the text was written. With it, Revenant shows a long description in parts.
pub extern "stdcall" fn draw_text_ex(
    context: u32,
    text: Address,
    count: i32,
    rect: Address,
    flags: u32,
    more: Address,
) -> i32 {
    const SIZE: u32 = 20;
    let draw = || {
        if more == Address(0) {
            return write_in_rect(context, text, count, rect, flags);
        }
        let [size, tab, margins @ ..] = more.read_numbers::<4>()?;
        if size != SIZE {
            return Err(Error::INVALID_PARAMETER);
        }
        if tab != 0 || margins != [0; 2] {
            state::get().report.add_not_found("user32.dll: DrawTextExA with tabs or margins".to_owned());
        }
        let written = write_in_rect(context, text, count, rect, flags)?;
        more.after(SIZE - 4)?.write_u32(u32::try_from(written.1).unwrap_or(0))?;
        Ok(written)
    };
    value_or((0, 0), draw()).0
}

/// The next character, in a code page of one byte each: the same place at the end of the text.
extern "stdcall" fn char_next(text: Address) -> Address {
    let mut byte = [0];
    match text.read(&mut byte) {
        Ok(()) if byte[0] != 0 => Address(text.0.wrapping_add(1)),
        _ => text,
    }
}

/// The character before, or the start when there is none.
extern "stdcall" fn char_previous(start: Address, text: Address) -> Address {
    if text.0 > start.0 { Address(text.0 - 1) } else { start }
}

/// A text, changed in its place, or a single character when the upper half is zero.
extern "stdcall" fn char_upper(text: u32) -> u32 {
    if text >> 16 == 0 {
        return u32::from(uppercase(text.to_le_bytes()[0]));
    }
    if let Ok(Some(mut bytes)) = Address(text).read_text(MAX_TEXT) {
        bytes.iter_mut().for_each(|byte| *byte = uppercase(*byte));
        // It was read from there, so it can be written back.
        let _ = Address(text).write(&bytes);
    }
    text
}

/// Longest model or text accepted.
const MAX_TEXT: u32 = 0x1_0000;

/// The values come after the two first arguments, as many as the model says. Rust cannot declare such a function, so
/// this only finds where they are.
#[unsafe(naked)]
extern "C" fn wsprintf(to: Address, model: Address) -> i32 {
    naked_asm!(
        "lea eax, [esp + 12]",
        "push eax",
        "push [esp + 12]",
        "push [esp + 12]",
        "call {write}",
        "add esp, 12",
        "ret",
        write = sym write,
    )
}

/// As `wsprintfA`, for a program that already knows where the values are.
extern "stdcall" fn wvsprintf(to: Address, model: Address, values: Address) -> i32 {
    write(to, model, values)
}

/// The values, one after the other in the stack of the program.
struct Stack {
    next: Address,
}

impl Values for Stack {
    fn number(&mut self) -> Option<u32> {
        let number = self.next.read_u32().ok()?;
        self.next = self.next.after(4).ok()?;
        Some(number)
    }

    fn text(&mut self) -> Option<Vec<u8>> {
        Address(self.number()?).read_text(MAX_TEXT).ok()?
    }
}

/// Returns the length of the text.
extern "C" fn write(to: Address, model: Address, values: Address) -> i32 {
    let Ok(Some(model)) = model.read_text(MAX_TEXT) else { return 0 };
    let mut text = format::fill(&model, &mut Stack { next: values }, format::MAX_SIZE - 1).unwrap_or_else(|field| {
        state::get().report.add_not_found(format!("wsprintfA: the field \"{field}\""));
        Vec::new()
    });
    let length = i32::try_from(text.len()).unwrap_or(0);
    text.push(0);
    if to.write(&text).is_ok() { length } else { 0 }
}

/// As `CharUpperA`.
extern "stdcall" fn char_lower(text: u32) -> u32 {
    if text >> 16 == 0 {
        return u32::from(lowercase(text.to_le_bytes()[0]));
    }
    if let Ok(Some(mut bytes)) = Address(text).read_text(MAX_TEXT) {
        bytes.iter_mut().for_each(|byte| *byte = lowercase(*byte));
        let _ = Address(text).write(&bytes);
    }
    text
}

/// The same for this many characters. Returns how many.
extern "stdcall" fn char_lower_buffer(text: Address, size: u32) -> u32 {
    change_buffer(text, size, lowercase)
}

/// As `CharLowerBuffA`.
extern "stdcall" fn char_upper_buffer(text: Address, size: u32) -> u32 {
    change_buffer(text, size, uppercase)
}

fn change_buffer(text: Address, size: u32, change: fn(u8) -> u8) -> u32 {
    let mut bytes = vec![0; size.min(MAX_TEXT) as usize];
    if text.read(&mut bytes).is_err() {
        return 0;
    }
    bytes.iter_mut().for_each(|byte| *byte = change(*byte));
    // It was read from there.
    let _ = text.write(&bytes);
    size
}

/// Letters with accents count too.
extern "stdcall" fn is_char_alpha(character: u32) -> i32 {
    let byte = character.to_le_bytes()[0];
    (uppercase(byte) != byte || lowercase(byte) != byte).into()
}

extern "stdcall" fn is_char_alphanumeric(character: u32) -> i32 {
    (character.to_le_bytes()[0].is_ascii_digit() || is_char_alpha(character) != 0).into()
}
