//! The structure that Windows keeps for each thread, which the game reaches through the `fs` register.
//! Offsets from `NT_TIB` in `winnt.h` and from the fields that old compilers and libraries read directly.

use std::arch::asm;
use std::io;
use std::sync::OnceLock;

use crate::guest::{Address, BadAddress};
use crate::linux;

pub const SIZE: u32 = 0x1000;

/// Start of the list of exception handlers.
pub const HANDLERS: u32 = 0x00;
/// The highest address of the stack.
pub const STACK_BASE: u32 = 0x04;
/// The lowest usable address of the stack.
pub const STACK_LIMIT: u32 = 0x08;
/// The address of this very structure.
const ITSELF: u32 = 0x18;
pub const PROCESS_ID: u32 = 0x20;
pub const THREAD_ID: u32 = 0x24;
/// The list of the variables that the files of the program have for each thread.
pub const THREAD_DATA: u32 = 0x2C;
pub const LAST_ERROR: u32 = 0x34;
/// Values of `TlsSetValue`.
const SLOTS: u32 = 0xE10;
pub const SLOT_COUNT: u32 = 64;
/// Ours, where Windows has nothing that a program uses: where we keep what we know of the thread.
pub const THREAD: u32 = 0xFF8;
/// Ours too: the stack to go back to when the thread ends.
pub const HOST_STACK: u32 = 0xFFC;

/// Marks the end of the list of exception handlers.
pub const NO_HANDLER: u32 = u32::MAX;

/// The entry for `fs` in the table of segments. Linux copies the table to a new thread and has only three
/// entries, so every thread uses the same number, each one with its own address.
static ENTRY: OnceLock<u32> = OnceLock::new();

pub fn slot(index: u32) -> u32 {
    SLOTS + index * 4
}

/// Fills the structure of the current thread, in clean memory, and points `fs` to it.
pub fn install(at: Address, stack: std::ops::Range<u32>, thread_id: u32) -> io::Result<()> {
    let fields = [
        (HANDLERS, NO_HANDLER),
        (STACK_BASE, stack.end),
        (STACK_LIMIT, stack.start),
        (ITSELF, at.0),
        (PROCESS_ID, std::process::id()),
        (THREAD_ID, thread_id),
    ];
    for (offset, value) in fields {
        at.after(offset).and_then(|field| field.write_u32(value)).map_err(|BadAddress| io::ErrorKind::OutOfMemory)?;
    }
    let entry = linux::set_segment(ENTRY.get().copied(), at.0, SIZE)?;
    let selector = selector(*ENTRY.get_or_init(|| entry));
    // SAFETY: Linux has just accepted the segment, and no code of Rust or musl uses `fs`.
    unsafe { asm!("mov fs, {0:e}", in(reg) selector, options(nostack, preserves_flags)) };
    Ok(())
}

/// The value of `fs` in the threads of the game. Zero before the first one.
pub fn game_selector() -> u32 {
    ENTRY.get().copied().map_or(0, selector)
}

fn selector(entry: u32) -> u32 {
    const USER_PRIVILEGE: u32 = 3;
    (entry << 3) | USER_PRIVILEGE
}

/// Reads a field of the current thread, which must belong to the game.
pub fn get(offset: u32) -> u32 {
    assert!(offset <= SIZE - 4);
    let value;
    // SAFETY: functions of Windows only run in threads of the game, where `fs` points to SIZE valid bytes.
    unsafe {
        asm!("mov {0:e}, fs:[{1:e}]", out(reg) value, in(reg) offset, options(nostack, preserves_flags, readonly))
    };
    value
}

/// Changes a field of the current thread, which must belong to the game.
pub fn set(offset: u32, value: u32) {
    assert!(offset <= SIZE - 4);
    // SAFETY: as in `get`.
    unsafe { asm!("mov fs:[{1:e}], {0:e}", in(reg) value, in(reg) offset, options(nostack, preserves_flags)) };
}
