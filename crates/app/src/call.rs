//! Calls functions of the game.

use std::arch::global_asm;

/// Calls a function of the game, whether or not it removes its arguments from the stack.
/// The thread must belong to the game, and no lock may be held: the function may call Windows, or never return.
pub fn call_game<const COUNT: usize>(function: u32, arguments: [u32; COUNT]) -> u32 {
    // SAFETY: the assembly protects our registers and our stack, and only reads the arguments before the call.
    // What the game does at its own address is up to it.
    unsafe { wintux_call_game(function, arguments.as_ptr(), COUNT) }
}

global_asm!(
    ".globl wintux_call_game",
    "wintux_call_game:",
    "push ebp",
    "mov ebp, esp",
    "push ebx",
    "push esi",
    "push edi",
    "mov edx, [ebp + 12]",
    "mov ecx, [ebp + 16]",
    // The last argument goes first.
    "2:",
    "dec ecx",
    "js 3f",
    "push [edx + ecx * 4]",
    "jmp 2b",
    "3:",
    "call [ebp + 8]",
    "cld",
    "lea esp, [ebp - 12]",
    "pop edi",
    "pop esi",
    "pop ebx",
    "pop ebp",
    "ret",
);

unsafe extern "C" {
    fn wintux_call_game(function: u32, arguments: *const u32, count: usize) -> u32;
}
