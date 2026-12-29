//! Numbers for texts, which all the programs share in Windows (`GlobalAddAtom`).

use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::text::{decode, encode_known, same_name};

use crate::api::error::{Error, value_or};
use crate::api::{Export, export};
use crate::guest::Address;

pub fn exports() -> Vec<Export> {
    vec![
        export("GlobalAddAtomA", 4, global_add_atom as extern "stdcall" fn(_) -> _),
        export("GlobalFindAtomA", 4, global_find_atom as extern "stdcall" fn(_) -> _),
        export("GlobalGetAtomNameA", 12, global_get_atom_name as extern "stdcall" fn(_, _, _) -> _),
        export("GlobalDeleteAtom", 4, global_delete_atom as extern "stdcall" fn(_) -> _),
    ]
}

/// The texts, each with its number and how many times it was added. No other program runs here to share them with.
static ATOMS: Mutex<Vec<(u16, String, u32)>> = Mutex::new(Vec::new());

fn atoms() -> MutexGuard<'static, Vec<(u16, String, u32)>> {
    ATOMS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn read_text(from: Address) -> Result<String, Error> {
    const LONGEST: u32 = 255;
    Ok(decode(&from.read_text(LONGEST)?.ok_or(Error::INVALID_PARAMETER)?))
}

/// The number of a text that was added before, or zero.
pub extern "stdcall" fn global_find_atom(text: Address) -> u16 {
    if let Ok(number) = u16::try_from(text.0) {
        return number;
    }
    let find = |text: String| {
        let found = atoms().iter().find(|(_, other, _)| same_name(other, &text)).map(|(number, _, _)| *number);
        found.ok_or(Error::FILE_NOT_FOUND)
    };
    value_or(0, read_text(text).and_then(find))
}

/// Small numbers are not texts, and are their own atoms.
pub extern "stdcall" fn global_add_atom(text: Address) -> u16 {
    const FIRST: u16 = 0xC000;
    if let Ok(number) = u16::try_from(text.0) {
        return number;
    }
    value_or(
        0,
        read_text(text).and_then(|text| {
            let mut atoms = atoms();
            if let Some((number, _, users)) = atoms.iter_mut().find(|(_, other, _)| same_name(other, &text)) {
                *users += 1;
                return Ok(*number);
            }
            let last = atoms.iter().map(|(number, _, _)| *number).max();
            let number = last.map_or(Some(FIRST), |last| last.checked_add(1)).ok_or(Error::NOT_ENOUGH_MEMORY)?;
            atoms.push((number, text, 1));
            Ok(number)
        }),
    )
}

/// Returns zero when it worked.
/// The text of an atom, cut when it does not fit. The ones that are small numbers are written as `#1234`.
extern "stdcall" fn global_get_atom_name(number: u32, to: Address, size: i32) -> u32 {
    let read = || {
        let number = number & 0xFFFF;
        let known = atoms().iter().find(|(other, _, _)| u32::from(*other) == number).map(|(_, text, _)| text.clone());
        let text = match known {
            Some(text) => text,
            None if (1..0xC000).contains(&number) => format!("#{number}"),
            None => return Err(Error::INVALID_HANDLE),
        };
        let room = usize::try_from(size).ok().and_then(|size| size.checked_sub(1)).ok_or(Error::MORE_DATA)?;
        let mut bytes = encode_known(&text).0;
        bytes.truncate(room);
        let length = u32::try_from(bytes.len()).unwrap_or(0);
        bytes.push(0);
        to.write(&bytes)?;
        Ok(length)
    };
    value_or(0, read())
}

extern "stdcall" fn global_delete_atom(number: u32) -> u32 {
    let mut atoms = atoms();
    if let Some((_, _, users)) = atoms.iter_mut().find(|(other, _, _)| u32::from(*other) == number & 0xFFFF) {
        *users -= 1;
    }
    atoms.retain(|(_, _, users)| *users > 0);
    0
}
