//! Mistakes of a game that Windows hid, because it had something that we do not have, or because computers were slow.

#![deny(unsafe_code)]

use std::sync::OnceLock;

use crate::guest::Address;

/// Syndicate 2049 opens with a film in a control of Windows Media Player, and asks the control how it goes without
/// seeing whether it exists. This is the place where it reads the table of the control, which is then at zero.
const SYNDICATE_READS: u32 = 0x0043_B216;
/// Its code from there on: take a function from the table and, when there is none, answer zero.
const SYNDICATE_CODE: [u8; 14] = [0x8B, 0x9C, 0x83, 0x40, 0xFF, 0xFF, 0xFF, 0x23, 0xDB, 0x75, 0x03, 0x2B, 0xC0, 0xC3];
/// Where it answers zero, which says that the film is over.
const SYNDICATE_ANSWERS_ZERO: u32 = SYNDICATE_READS + 11;

/// For a fault of the game that we know, the instruction where it continues. `table` is its register `ebx`. It is
/// called inside a signal.
pub fn continue_at(instruction: u32, table: u32) -> Option<u32> {
    if (instruction, table) != (SYNDICATE_READS, 0) {
        return None;
    }
    is_syndicate().then_some(SYNDICATE_ANSWERS_ZERO)
}

fn is_syndicate() -> bool {
    let mut code = [0; SYNDICATE_CODE.len()];
    Address(SYNDICATE_READS).read(&mut code).is_ok() && code == SYNDICATE_CODE
}

/// The Reap moves everything a step for each hundredth of a second that has passed, but never less than one step for
/// each picture. This is the end of that loop: count the hundredth, then go back if there is another one.
const REAP_STEP: u32 = 0x0042_2D5A;
const REAP_CODE: [u8; 21] = [
    0x83, 0x05, 0xA4, 0x66, 0x56, 0x00, 0x0A, 0xE8, 0xEA, 0xAD, 0x00, 0x00, 0x4E, 0x85, 0xF6, 0x0F, 0x8F, 0x5C, 0xFF,
    0xFF, 0xFF,
];

/// Whether the game draws as many pictures as it can and then runs too fast, so that each one has to wait for the
/// screen. The computers of its time were slow enough.
pub fn draws_too_fast() -> bool {
    static IS_REAP: OnceLock<bool> = OnceLock::new();
    *IS_REAP.get_or_init(|| {
        let mut code = [0; REAP_CODE.len()];
        Address(REAP_STEP).read(&mut code).is_ok() && code == REAP_CODE
    })
}

/// Whether a message of the game only tells of what is fixed here, so that there is no reason to show it: Syndicate
/// 2049 complains that the control of Windows Media Player is missing, by its number, and goes on.
pub fn is_known_message(message: &str) -> bool {
    const MISSING_PLAYER: &str = "registered at {22D6F312-B0F6-11D0-94AB-0080C74C7E95}";
    message.contains(MISSING_PLAYER) && is_syndicate()
}
