//! Texts and kinds of characters, in the only code page that exists here: 1252.
//!
//! Most "W" functions of this file fail with the same error as in Windows 98, which has the names and not the functions.
//! Libraries of the time then use the "A" ones.

use std::sync::OnceLock;

use wintux_core::text::{self, Page};

use super::{heaps, system};
use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::wide::widen;
use crate::api::{Export, export};
use crate::call::call_game;
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("CompareStringA", 24, compare_string as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("CompareStringW", 24, compare_wide_string as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("EnumSystemLocalesA", 8, enum_system_locales as extern "stdcall" fn(_, _) -> _),
        export("GetACP", 0, get_acp as extern "stdcall" fn() -> _),
        export("GetCPInfo", 8, get_cp_info as extern "stdcall" fn(_, _) -> _),
        export("GetLocaleInfoA", 16, get_locale_info as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetLocaleInfoW", 16, wide_with_4 as extern "stdcall" fn(_, _, _, _) -> _),
        export("IsDBCSLeadByte", 4, is_first_of_two as extern "stdcall" fn(_) -> _),
        export("IsDBCSLeadByteEx", 8, is_first_of_two_in as extern "stdcall" fn(_, _) -> _),
        export("IsValidCodePage", 4, is_valid_code_page as extern "stdcall" fn(_) -> _),
        export("IsValidLocale", 8, is_valid_locale as extern "stdcall" fn(_, _) -> _),
        export("GetCommandLineW", 0, get_wide_command_line as extern "stdcall" fn() -> _),
        export("GetEnvironmentStringsW", 0, wide_with_0 as extern "stdcall" fn() -> _),
        export("GetOEMCP", 0, get_oem_cp as extern "stdcall" fn() -> _),
        export("GetStringTypeA", 20, get_string_type as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("GetStringTypeExA", 20, get_string_type as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("GetStringTypeW", 16, wide_with_4 as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetSystemDefaultLangID", 0, get_system_default_lang_id as extern "stdcall" fn() -> _),
        export("GetUserDefaultUILanguage", 0, get_system_default_lang_id as extern "stdcall" fn() -> _),
        export("GetUserDefaultLangID", 0, get_system_default_lang_id as extern "stdcall" fn() -> _),
        export("GetThreadLocale", 0, get_user_default_lcid as extern "stdcall" fn() -> _),
        export("GetUserDefaultLCID", 0, get_user_default_lcid as extern "stdcall" fn() -> _),
        export("LCMapStringA", 24, lc_map_string as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("LCMapStringW", 24, wide_with_6 as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("MultiByteToWideChar", 24, multi_byte_to_wide_char as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("WideCharToMultiByte", 32, wide_char_to_multi_byte as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
        export("lstrcat", 8, lstrcat as extern "stdcall" fn(_, _) -> _),
        export("lstrcatA", 8, lstrcat as extern "stdcall" fn(_, _) -> _),
        export("lstrcmp", 8, lstrcmp as extern "stdcall" fn(_, _) -> _),
        export("lstrcmpA", 8, lstrcmp as extern "stdcall" fn(_, _) -> _),
        export("lstrcmpiA", 8, lstrcmpi as extern "stdcall" fn(_, _) -> _),
        export("lstrcpy", 8, lstrcpy as extern "stdcall" fn(_, _) -> _),
        export("lstrcpyA", 8, lstrcpy as extern "stdcall" fn(_, _) -> _),
        export("lstrcpynA", 12, lstrcpyn as extern "stdcall" fn(_, _, _) -> _),
        export("lstrlen", 4, lstrlen as extern "stdcall" fn(_) -> _),
        export("lstrlenA", 4, lstrlen as extern "stdcall" fn(_) -> _),
        export("lstrlenW", 4, lstrlen_wide as extern "stdcall" fn(_) -> _),
    ]
}

/// The same line as the one of `GetCommandLineA`, always at the same address.
extern "stdcall" fn get_wide_command_line() -> u32 {
    static LINE: OnceLock<u32> = OnceLock::new();
    const LONGEST: u32 = 0x8000;
    *LINE.get_or_init(|| {
        let place = state::get().program.command_line.get().copied().unwrap_or(Address(0));
        let line = widen(&[place.read_text(LONGEST).ok().flatten().unwrap_or_default(), vec![0]].concat());
        let block = u32::try_from(line.len()).map_or(Err(Error::NOT_ENOUGH_MEMORY), |size| {
            let block = heaps::allocate(heaps::process_heap()?, 0, size)?;
            Address(block).write(&line)?;
            Ok(block)
        });
        value_or(0, block)
    })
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

pub extern "stdcall" fn get_oem_cp() -> u32 {
    OEM
}

extern "stdcall" fn is_valid_code_page(page: u32) -> i32 {
    (page == OEM || page != 0 && Page::from_number(page).is_some()).into()
}

extern "stdcall" fn is_valid_locale(language: u32, _is_installed: u32) -> i32 {
    text::languages().any(|known| known == language).into()
}

/// Gives the program the number of each language, as text, until it asks to stop.
extern "stdcall" fn enum_system_locales(callback: u32, _flags: u32) -> i32 {
    const SIZE: u32 = 9;
    let Ok(place) = state::get().heaps().take(SIZE) else { return success(Err(Error::NOT_ENOUGH_MEMORY)) };
    for language in text::languages() {
        let is_written = Address(place).write(format!("{language:08X}\0").as_bytes()).is_ok();
        if !is_written || call_game(callback, [place]) == 0 {
            break;
        }
    }
    state::get().heaps().give_back(place);
    TRUE
}

/// The language of the user, as Linux says it.
pub extern "stdcall" fn get_user_default_lcid() -> u32 {
    text::windows_language(&crate::window::language())
}

/// The language of the system, which here is the one of the user. A language number ("LANGID") is the lower half of
/// the number of the language with its way of sorting.
/// No character of the code page 1252 takes two bytes.
extern "stdcall" fn is_first_of_two(_byte: u32) -> i32 {
    FALSE
}

/// Nor of the one of MS-DOS.
extern "stdcall" fn is_first_of_two_in(_page: u32, _byte: u32) -> i32 {
    FALSE
}

pub extern "stdcall" fn get_system_default_lang_id() -> u32 {
    get_user_default_lcid() & 0xFFFF
}

/// Tells one thing about a language: for now, its short name, such as `PTB`, which installers put in the names of
/// their files, and its code page, which here is the same for all. Returns how many characters it wrote, with the zero; without space, how many it needs.
extern "stdcall" fn get_locale_info(language: u32, kind: u32, to: Address, space: u32) -> u32 {
    const USER_DEFAULT: u32 = 0x0400;
    const SYSTEM_DEFAULT: u32 = 0x0800;
    const NO_USER_OVERRIDE: u32 = 0x8000_0000;
    const SHORT_NAME: u32 = 3;
    const CODE_PAGE: u32 = 0x1004;
    let language = match language {
        USER_DEFAULT | SYSTEM_DEFAULT => get_user_default_lcid(),
        language => language,
    };
    let answer = match kind & !NO_USER_OVERRIDE {
        SHORT_NAME => text::short_language_name(language).map(str::to_owned).ok_or(Error::INVALID_PARAMETER),
        CODE_PAGE => Ok(ANSI.to_string()),
        kind => {
            state::get().report.add_not_found(format!("kernel32.dll: GetLocaleInfoA, what 0x{kind:x}"));
            Err(Error::INVALID_FLAGS)
        }
    };
    value_or(0, answer.and_then(|short| write_converted(to, space, format!("{short}\0").as_bytes(), 1)))
}

/// Every code page that may be asked for has one byte for each character, except UTF-8.
extern "stdcall" fn get_cp_info(page: u32, to: Address) -> i32 {
    const DEFAULTS: [u32; 2] = [0, 1];
    if !DEFAULTS.contains(&page) && page != OEM && Page::from_number(page).is_none() {
        return success(Err(Error::INVALID_PARAMETER));
    }
    // `CPINFO`: size of a character, the character for the unknown ones and the first bytes of the double ones.
    let mut info = [0; 20];
    info[0] = if Page::from_number(page) == Some(Page::Utf8) { 4 } else { 1 };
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

/// The code page of a text that is turned into another.
fn page(number: u32) -> Result<Page, Error> {
    Page::from_number(number).ok_or_else(|| {
        state::get().report.add_not_found(format!("code page {number}"));
        Error::INVALID_PARAMETER
    })
}

/// Writes a converted text and returns how many characters it has. Without space, only counts them.
pub(super) fn write_converted(to: Address, space: u32, bytes: &[u8], character_size: usize) -> Result<u32, Error> {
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
    number: u32,
    _flags: u32,
    from: Address,
    size: i32,
    to: Address,
    space: u32,
) -> u32 {
    value_or(
        0,
        page(number).and_then(|page| Ok(page.decode(&read_sized(from, size)?))).and_then(|text| {
            let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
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
    number: u32,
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
        page(number).and_then(|page| Ok(page.encode_known(&read_wide(from, size)?))).and_then(
            |(bytes, found_unknown)| {
                if has_unknown != Address(0) {
                    has_unknown.write_u32(found_unknown.into())?;
                }
                write_converted(to, space, &bytes, 1)
            },
        ),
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

pub fn uppercase(byte: u8) -> u8 {
    change_case(byte, str::to_uppercase)
}

pub fn lowercase(byte: u8) -> u8 {
    change_case(byte, str::to_lowercase)
}

/// As `CompareStringA`, for the programs that see Windows XP. The characters that the code page does not have are all the same.
extern "stdcall" fn compare_wide_string(
    _locale: u32,
    flags: u32,
    first: Address,
    first_size: i32,
    second: Address,
    second_size: i32,
) -> u32 {
    const NORM_IGNORECASE: u32 = 1;
    if !system::is_for_windows_xp() {
        return wide_with_0();
    }
    let read = |text, size: i32| {
        read_wide(text, size)
            .map(|text| text::encode_known(if size < 0 { text.trim_end_matches('\0') } else { &text }).0)
    };
    let compared = read(first, first_size)
        .and_then(|first| Ok(compare(&first, &read(second, second_size)?, flags & NORM_IGNORECASE != 0)));
    value_or(0, compared.map(|order| (order as i32 + 2).cast_unsigned()))
}

/// Compares two texts. Returns 1, 2 or 3 when the first comes before the second, is the same or comes after it.
extern "stdcall" fn compare_string(
    _locale: u32,
    flags: u32,
    first: Address,
    first_size: i32,
    second: Address,
    second_size: i32,
) -> u32 {
    const NORM_IGNORECASE: u32 = 1;
    if flags & !NORM_IGNORECASE != 0 {
        state::get().report.add_not_found(format!("kernel32.dll: CompareStringA with the flags {flags:#x}"));
    }
    // The zero that ends a text is not part of it.
    let read = |text, size: i32| {
        read_sized(text, size).map(|mut text| {
            if size < 0 {
                text.pop();
            }
            text
        })
    };
    let compared = read(first, first_size)
        .and_then(|first| Ok(compare(&first, &read(second, second_size)?, flags & NORM_IGNORECASE != 0)));
    value_or(0, compared.map(|order| (order as i32 + 2).cast_unsigned()))
}

/// The order of Windows: letters are first compared without their case and then, if the texts are still the same,
/// lowercase comes first.
fn compare(first: &[u8], second: &[u8], is_case_ignored: bool) -> std::cmp::Ordering {
    let without_case = |text: &[u8]| text.iter().map(|&byte| lowercase(byte)).collect::<Vec<u8>>();
    let order = without_case(first).cmp(&without_case(second));
    let swapped = |text: &[u8]| {
        text.iter()
            .map(|&byte| if lowercase(byte) == byte { uppercase(byte) } else { lowercase(byte) })
            .collect::<Vec<u8>>()
    };
    if is_case_ignored { order } else { order.then_with(|| swapped(first).cmp(&swapped(second))) }
}

/// Longest text of the functions below, which have no way to say that it is too long.
const MAX_TEXT: u32 = 0x10_0000;

extern "stdcall" fn lstrlen(text: Address) -> u32 {
    text.read_text(MAX_TEXT).ok().flatten().and_then(|text| u32::try_from(text.len()).ok()).unwrap_or(0)
}

extern "stdcall" fn lstrlen_wide(text: Address) -> u32 {
    let text = text.read_wide_text().unwrap_or_default();
    u32::try_from(text.encode_utf16().count()).unwrap_or(0)
}

extern "stdcall" fn lstrcpy(to: Address, from: Address) -> Address {
    copy_text(to, 0, from)
}

extern "stdcall" fn lstrcat(to: Address, from: Address) -> Address {
    copy_text(to, lstrlen(to), from)
}

/// Copies at most `size` bytes with the zero, which is always written. Returns `to`, or null if it is not possible.
extern "stdcall" fn lstrcpyn(to: Address, from: Address, size: i32) -> Address {
    let Some(count) = u32::try_from(size).ok().and_then(|size| size.checked_sub(1)) else { return to };
    let copied = (|| {
        let mut text = match from.read_text(count)? {
            Some(text) => text,
            None => {
                let mut text = vec![0; count as usize];
                from.read(&mut text)?;
                text
            }
        };
        text.push(0);
        to.write(&text)
    })();
    if copied.is_ok() {
        return to;
    }
    state::set_last_error(Error::INVALID_PARAMETER.0);
    Address(0)
}

/// Compares two texts as `CompareStringA` does. Returns -1, 0 or 1.
fn compare_texts(first: Address, second: Address, is_case_ignored: bool) -> i32 {
    let read = |text: Address| text.read_text(MAX_TEXT).ok().flatten().unwrap_or_default();
    compare(&read(first), &read(second), is_case_ignored) as i32
}

pub extern "stdcall" fn lstrcmp(first: Address, second: Address) -> i32 {
    compare_texts(first, second, false)
}

pub extern "stdcall" fn lstrcmpi(first: Address, second: Address) -> i32 {
    compare_texts(first, second, true)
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
    fn texts_are_compared_first_without_their_case() {
        use std::cmp::Ordering::{Equal, Greater, Less};
        assert_eq!(compare(b"apple", b"Banana", false), Less);
        assert_eq!(compare(b"a", b"A", false), Less);
        assert_eq!(compare(b"Peri", b"peri", true), Equal);
        assert_eq!(compare(b"peri", b"per", false), Greater);
    }

    #[test]
    fn kinds_are_the_ones_of_windows() {
        let expected = [('A', 0x181), ('g', 0x102), ('7', 0x84), (' ', 0x48), ('\t', 0x68), ('\n', 0x28), ('!', 0x10)];
        for (character, kind) in expected {
            assert_eq!(kinds(character), kind, "{character:?}");
        }
    }
}
