//! A DLL that uses another one while it starts.

#![no_std]

mod windows;
use windows::*;

#[link(name = "library", kind = "raw-dylib")]
unsafe extern "C" {
    fn twice(number: u32) -> u32;
    fn history() -> *const u8;
}

#[unsafe(no_mangle)]
extern "stdcall" fn start(_module: u32, reason: u32, _came_with_program: u32) -> i32 {
    if reason == 1 {
        // SAFETY: the library is ready before this one starts.
        unsafe { check("the library starts first", twice(4) == 8 && *history() == b'S') };
    }
    1
}

#[unsafe(no_mangle)]
extern "C" fn four_times(number: u32) -> u32 {
    // SAFETY: the function takes a number.
    unsafe { twice(twice(number)) }
}
