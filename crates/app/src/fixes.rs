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

/// In Revenant, a character keeps who it fights, and someone who dies keeps who killed them, even after that one is
/// gone. When the map is taken apart, for a saved game to be loaded, each character forgets the ones that go with a part
/// of the map, and so the game reads memory that it already gave back. It hides the error and stops halfway, with its
/// box "please wait" on the screen for ever.
///
/// Each one is where it reads, its code from there on, and where it continues: in the first, as if the other one stayed,
/// because the others come next; in the others, where it forgets.
const REVENANT_READS: [(u32, &[u8], u32); 4] = [
    (0x004C_3798, &[0x8B, 0x50, 0x44, 0x3B, 0xD1, 0x75, 0x4F, 0x6A, 0x03], 0x004C_37EE),
    (0x004D_BCB0, &[0x39, 0x59, 0x44, 0x75, 0x09, 0xF6, 0x41, 0x0A, 0x08, 0x75, 0x03, 0x89, 0x50, 0x44], 0x004D_BCBB),
    (0x004D_BCDF, &[0x39, 0x58, 0x44, 0x75, 0x09, 0xF6, 0x40, 0x0A, 0x08, 0x75, 0x03, 0x89, 0x51, 0x44], 0x004D_BCEA),
    (
        0x004D_BD12,
        &[0x39, 0x58, 0x44, 0x75, 0x0C, 0xF7, 0x40, 0x08, 0x00, 0x00, 0x08, 0x00, 0x75, 0x03, 0x89, 0x56, 0x44],
        0x004D_BD20,
    ),
];

/// For a fault of the game that we know, the instruction where it continues. `table` is its register `ebx`. It is
/// called inside a signal.
pub fn continue_at(instruction: u32, table: u32) -> Option<u32> {
    if (instruction, table) == (SYNDICATE_READS, 0) {
        return is_syndicate().then_some(SYNDICATE_ANSWERS_ZERO);
    }
    let (at, code, next) = REVENANT_READS.into_iter().find(|(at, ..)| *at == instruction)?;
    has_code(at, code).then_some(next)
}

/// Whether the program has this code there, of up to 32 bytes. It is called inside a signal, so it takes no memory.
fn has_code(at: u32, code: &[u8]) -> bool {
    let mut found = [0; 32];
    found.get_mut(..code.len()).is_some_and(|found| Address(at).read(found).is_ok() && found == code)
}

fn is_syndicate() -> bool {
    has_code(SYNDICATE_READS, &SYNDICATE_CODE)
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
    *IS_REAP.get_or_init(|| has_code(REAP_STEP, &REAP_CODE))
}

/// Whether a message of the game only tells of what is fixed here, so that there is no reason to show it: Syndicate
/// 2049 complains that the control of Windows Media Player is missing, by its number, and goes on.
pub fn is_known_message(message: &str) -> bool {
    const MISSING_PLAYER: &str = "registered at {22D6F312-B0F6-11D0-94AB-0080C74C7E95}";
    message.contains(MISSING_PLAYER) && is_syndicate()
}
