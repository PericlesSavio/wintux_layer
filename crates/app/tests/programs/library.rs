//! A DLL that remembers how it was started. It refuses to start when there is a file `refuse.txt` and when it is
//! called `refuses.dll`.

#![no_std]

mod windows;
use core::ptr::{read_volatile, write_volatile};
use windows::*;

static mut HISTORY: [u8; 32] = [0; 32];
static mut LENGTH: usize = 0;
/// Addresses inside the DLL, which must be corrected when it moves.
static TABLE: [extern "C" fn(u32) -> u32; 2] = [twice, square];

fn remember(event: u8) {
    // SAFETY: Windows calls `start` in one thread at a time.
    unsafe {
        let length = read_volatile(&raw const LENGTH);
        (&raw mut HISTORY).cast::<u8>().add(length).write_volatile(event);
        write_volatile(&raw mut LENGTH, length + 1);
    }
}

fn refuses(module: u32) -> bool {
    let mut path = [0; 260];
    // SAFETY: the buffer is valid for its size.
    unsafe {
        GetModuleFileNameA(module, path.as_mut_ptr(), 260);
        text(&path) == b"C:\\refuses.dll" || GetFileAttributesA(c"C:\\refuse.txt".as_ptr()) != INVALID
    }
}

#[unsafe(no_mangle)]
extern "stdcall" fn start(module: u32, reason: u32, came_with_program: u32) -> i32 {
    match (reason, came_with_program) {
        (1, 0) => remember(b'L'),
        (1, _) => remember(b'S'),
        (2, _) => remember(b'+'),
        (3, _) => remember(b'-'),
        (0, 0) => print(b"[free]"),
        _ => print(b"[end]"),
    }
    i32::from(reason != 1 || !refuses(module))
}

/// The events so far: started by `LoadLibrary` or with the program, threads that started and that ended.
#[unsafe(no_mangle)]
extern "C" fn history() -> *const u8 {
    (&raw const HISTORY).cast()
}

#[unsafe(no_mangle)]
extern "C" fn twice(number: u32) -> u32 {
    number * 2
}

#[unsafe(no_mangle)]
extern "C" fn square(number: u32) -> u32 {
    number * number
}

#[unsafe(no_mangle)]
extern "C" fn by_table(index: usize, number: u32) -> u32 {
    // SAFETY: the callers use 0 and 1.
    let function = unsafe { read_volatile(TABLE.as_ptr().add(index)) };
    function(number)
}
