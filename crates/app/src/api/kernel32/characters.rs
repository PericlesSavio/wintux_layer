//! Texts and kinds of characters, in the only code page that exists here: 1252.
//!
//! The "W" functions fail with the same error as in Windows 98, which has the names and not the functions. Libraries
//! of the time then use the "A" ones.

use wintux_core::text;

use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("CompareStringW", 24, wide_with_6 as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("GetACP", 0, get_acp as extern "stdcall" fn() -> _),
        export("GetCPInfo", 8, get_cp_info as extern "stdcall" fn(_, _) -> _),
        export("GetEnvironmentStringsW", 0, wide_with_0 as extern "stdcall" fn() -> _),
        export("GetOEMCP", 0, get_oem_cp as extern "stdcall" fn() -> _),
        export("GetStringTypeA", 20, get_string_type as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("GetStringTypeW", 16, wide_with_4 as extern "stdcall" fn(_, _, _, _) -> _),
        export("LCMapStringA", 24, lc_map_string as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("LCMapStringW", 24, wide_with_6 as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("MultiByteToWideChar", 24, multi_byte_to_wide_char as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("WideCharToMultiByte", 32, wide_char_to_multi_byte as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
        export("lstrcatA", 8, lstrcat as extern "stdcall" fn(_, _) -> _),
        export("lstrcpyA", 8, lstrcpy as extern "stdcall" fn(_, _) -> _),
        export("lstrlenA", 4, lstrlen as extern "stdcall" fn(_) -> _),
    ]
}

extern "stdcall" fn wide_with_0() -> u32 {
    value_or(0, Err(Error::CALL_NOT_IMPLEMENTED))
}

extern "stdcall" fn wide_with_4(_: u32, _: u32, _: u32, _: u32) -> u32 {
    wide_with_0()
}

extern "stdcall" fn wide_with_6(_: u32, _: u32, _: u32, _: u32, _: u32, _: u32) -> u32 {
    wide_with_0()
}

/// Western European, the one of `text`.
const ANSI: u32 = 1252;
/// The one of MS-DOS in the United States.
const OEM: u32 = 437;

extern "stdcall" fn get_acp() -> u32 {
    ANSI
}

extern "stdcall" fn get_oem_cp() -> u32 {
    OEM
}

/// Every code page that may be asked for has one byte for each character.
extern "stdcall" fn get_cp_info(page: u32, to: Address) -> i32 {
    const DEFAULTS: [u32; 2] = [0, 1];
    if !DEFAULTS.contains(&page) && page != ANSI && page != OEM {
        return success(Err(Error::INVALID_PARAMETER));
    }
    // `CPINFO`: size of a character, the character for the unknown ones and the first bytes of the double ones.
    let mut info = [0; 20];
    info[0] = 1;
    info[4] = b'?';
    success(to.write(&info).map_err(Error::from))
}

/// More characters than any program passes to these functions.
const LIMIT: u32 = 0x10_0000;

/// Reads a text that has `size` bytes or, when that is negative, that ends with a zero, which is then included.
fn read_sized(from: Address, size: i32) -> Result<Vec<u8>, Error> {
    let Ok(size) = u32::try_from(size) else {
        let mut text = from.read_text(LIMIT)?.ok_or(Error::INVALID_PARAMETER)?;
        text.push(0);
        return Ok(text);
    };
    if size > LIMIT {
        return Err(Error::INVALID_PARAMETER);
    }
    let mut text = vec![0; size as usize];
    from.read(&mut text)?;
    Ok(text)
}

/// Only our code page can be converted.
fn check_page(page: u32) -> Result<(), Error> {
    if page == 0 || page == ANSI {
        return Ok(());
    }
    state::get().report.add_not_found(format!("code page {page}"));
    Err(Error::INVALID_PARAMETER)
}

/// Writes a converted text and returns how many characters it has. Without space, only counts them.
fn write_converted(to: Address, space: u32, bytes: &[u8], character_size: usize) -> Result<u32, Error> {
    let count = u32::try_from(bytes.len() / character_size).map_err(|_| Error::INVALID_PARAMETER)?;
    if space == 0 {
        return Ok(count);
    }
    if space < count {
        return Err(Error::INSUFFICIENT_BUFFER);
    }
    to.write(bytes)?;
    Ok(count)
}

extern "stdcall" fn multi_byte_to_wide_char(
    page: u32,
    _flags: u32,
    from: Address,
    size: i32,
    to: Address,
    space: u32,
) -> u32 {
    value_or(
        0,
        check_page(page).and_then(|()| read_sized(from, size)).and_then(|text| {
            let wide: Vec<u8> = text::decode(&text).encode_utf16().flat_map(u16::to_le_bytes).collect();
            write_converted(to, space, &wide, 2)
        }),
    )
}

/// As `read_sized`, for a text whose characters have two bytes.
fn read_wide(from: Address, size: i32) -> Result<String, Error> {
    let limit = u32::try_from(size).unwrap_or(LIMIT);
    if limit > LIMIT {
        return Err(Error::INVALID_PARAMETER);
    }
    let mut units = Vec::new();
    for index in 0..limit {
        let mut unit = [0; 2];
        from.after(index * 2)?.read(&mut unit)?;
        units.push(u16::from_le_bytes(unit));
        if size < 0 && unit == [0; 2] {
            break;
        }
    }
    Ok(String::from_utf16_lossy(&units))
}

extern "stdcall" fn wide_char_to_multi_byte(
    page: u32,
    _flags: u32,
    from: Address,
    size: i32,
    to: Address,
    space: u32,
    _unknown: Address,
    has_unknown: Address,
) -> u32 {
    value_or(
        0,
        check_page(page).and_then(|()| read_wide(from, size)).and_then(|wide| {
            let (bytes, found_unknown) = text::encode_known(&wide);
            if has_unknown != Address(0) {
                has_unknown.write_u32(found_unknown.into())?;
            }
            write_converted(to, space, &bytes, 1)
        }),
    )
}

extern "stdcall" fn get_string_type(_locale: u32, kind: u32, from: Address, size: i32, to: Address) -> i32 {
    const CT_CTYPE1: u32 = 1;
    success(read_sized(from, size).and_then(|text| {
        if kind != CT_CTYPE1 {
            return Err(Error::INVALID_FLAGS);
        }
        let kinds: Vec<u8> = text::decode(&text).chars().flat_map(|character| kinds(character).to_le_bytes()).collect();
        Ok(to.write(&kinds)?)
    }))
}

/// The flags `C1_*` of a character.
fn kinds(character: char) -> u16 {
    let flags = [
        (character.is_uppercase(), 0x01),
        (character.is_lowercase(), 0x02),
        (character.is_ascii_digit(), 0x04),
        (matches!(character, '\t'..='\r' | ' ' | '\u{A0}'), 0x08),
        (!character.is_alphanumeric() && !character.is_control() && !matches!(character, ' ' | '\u{A0}'), 0x10),
        (character.is_control(), 0x20),
        (matches!(character, '\t' | ' ' | '\u{A0}'), 0x40),
        (character.is_ascii_hexdigit(), 0x80),
        (character.is_alphabetic(), 0x100),
    ];
    flags.iter().filter(|(applies, _)| *applies).fold(0, |all, (_, flag)| all | flag)
}

/// Changes a text to uppercase or lowercase. Returns the size of the result, or the size needed.
extern "stdcall" fn lc_map_string(
    _locale: u32,
    flags: u32,
    from: Address,
    size: i32,
    to: Address,
    to_size: u32,
) -> u32 {
    const LOWERCASE: u32 = 0x100;
    const UPPERCASE: u32 = 0x200;
    value_or(
        0,
        read_sized(from, size).and_then(|text| {
            let change = match flags & (LOWERCASE | UPPERCASE) {
                LOWERCASE => lowercase,
                UPPERCASE => uppercase,
                _ => return Err(Error::INVALID_FLAGS),
            };
            let changed: Vec<u8> = text.into_iter().map(change).collect();
            let needed = u32::try_from(changed.len()).map_err(|_| Error::INVALID_PARAMETER)?;
            if to_size == 0 {
                return Ok(needed);
            }
            if to_size < needed {
                return Err(Error::INSUFFICIENT_BUFFER);
            }
            to.write(&changed)?;
            Ok(needed)
        }),
    )
}

/// A character without the other case in the code page stays as it is.
fn change_case(byte: u8, change: impl FnOnce(&str) -> String) -> u8 {
    match text::encode(&change(&text::decode(&[byte]))).as_deref() {
        Some(&[changed]) => changed,
        _ => byte,
    }
}

fn uppercase(byte: u8) -> u8 {
    change_case(byte, str::to_uppercase)
}

fn lowercase(byte: u8) -> u8 {
    change_case(byte, str::to_lowercase)
}

/// Longest text of the functions below, which have no way to say that it is too long.
const MAX_TEXT: u32 = 0x10_0000;

extern "stdcall" fn lstrlen(text: Address) -> u32 {
    text.read_text(MAX_TEXT).ok().flatten().and_then(|text| u32::try_from(text.len()).ok()).unwrap_or(0)
}

extern "stdcall" fn lstrcpy(to: Address, from: Address) -> Address {
    copy_text(to, 0, from)
}

extern "stdcall" fn lstrcat(to: Address, from: Address) -> Address {
    copy_text(to, lstrlen(to), from)
}

/// Copies a text to some bytes after `to`. Returns `to`, or null if it is not possible.
fn copy_text(to: Address, distance: u32, from: Address) -> Address {
    let copied = from.read_text(MAX_TEXT).ok().flatten().and_then(|mut text| {
        text.push(0);
        to.after(distance).and_then(|end| end.write(&text)).ok()
    });
    if copied.is_some() {
        return to;
    }
    state::set_last_error(Error::INVALID_PARAMETER.0);
    Address(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_changes_only_when_the_other_one_exists() {
        assert_eq!([b'a', b'1', 0xE7, 0xFF, 0xDF].map(uppercase), [b'A', b'1', 0xC7, 0x9F, 0xDF]);
        assert_eq!([b'A', 0xC7, 0x8A].map(lowercase), [b'a', 0xE7, 0x9A]);
    }

    #[test]
    fn kinds_are_the_ones_of_windows() {
        let expected = [('A', 0x181), ('g', 0x102), ('7', 0x84), (' ', 0x48), ('\t', 0x68), ('\n', 0x28), ('!', 0x10)];
        for (character, kind) in expected {
            assert_eq!(kinds(character), kind, "{character:?}");
        }
    }
}
