//! Numbers for texts, which all the programs share in Windows (`GlobalAddAtom`).

use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::text::{decode, same_name};

use crate::api::error::{Error, value_or};
use crate::api::{Export, export};
use crate::guest::Address;

pub fn exports() -> Vec<Export> {
    vec![
        export("GlobalAddAtomA", 4, global_add_atom as extern "stdcall" fn(_) -> _),
        export("GlobalDeleteAtom", 4, global_delete_atom as extern "stdcall" fn(_) -> _),
    ]
}

/// The texts, each with its number and how many times it was added. No other program runs here to share them with.
static ATOMS: Mutex<Vec<(u16, String, u32)>> = Mutex::new(Vec::new());

fn atoms() -> MutexGuard<'static, Vec<(u16, String, u32)>> {
    ATOMS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Small numbers are not texts, and are their own atoms.
pub extern "stdcall" fn global_add_atom(text: Address) -> u16 {
    const FIRST: u16 = 0xC000;
    const LONGEST: u32 = 255;
    if let Ok(number) = u16::try_from(text.0) {
        return number;
    }
    let read = text.read_text(LONGEST).map_err(Error::from).and_then(|text| text.ok_or(Error::INVALID_PARAMETER));
    value_or(
        0,
        read.and_then(|text| {
            let text = decode(&text);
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
extern "stdcall" fn global_delete_atom(number: u32) -> u32 {
    let mut atoms = atoms();
    if let Some((_, _, users)) = atoms.iter_mut().find(|(other, _, _)| u32::from(*other) == number & 0xFFFF) {
        *users -= 1;
    }
    atoms.retain(|(_, _, users)| *users > 0);
    0
}
