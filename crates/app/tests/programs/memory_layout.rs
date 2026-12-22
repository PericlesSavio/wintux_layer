//! Checks what the loader must prepare: initial data, zeros, access to memory and the stack.
//! Writes the name of the first check that fails and exits with 1, or writes "ok" and exits with 0.

#![no_std]
#![no_main]

use core::hint::black_box;
use core::mem::MaybeUninit;
use core::ptr::{read_volatile, write_volatile};

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GetStdHandle(id: i32) -> u32;
    fn WriteFile(file: u32, data: *const u8, size: u32, written: *mut u32, overlapped: u32) -> i32;
    fn ExitProcess(code: u32) -> !;
}

const STD_OUTPUT_HANDLE: i32 = -11;
/// Three pages, to see that every page of a section is there.
const SIZE: usize = 0x3000;

static mut INITIALIZED: [u8; SIZE] = [0xA5; SIZE];
static mut ZEROED: [u8; SIZE] = [0; SIZE];
static CONSTANT: [u32; 3] = [1, 0x8000_0000, u32::MAX];

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

fn finish(text: &str, code: u32) -> ! {
    let mut written = 0;
    // SAFETY: the pointers are valid for the size given and only used during the call.
    unsafe {
        WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text.as_ptr(), text.len() as u32, &mut written, 0);
        ExitProcess(code)
    }
}

/// Whether the whole array has `value`, and still takes a new one.
unsafe fn holds(array: *mut u8, value: u8) -> bool {
    for index in 0..SIZE {
        // SAFETY: the caller gives an array of SIZE bytes that nothing else uses.
        unsafe {
            if read_volatile(array.add(index)) != value {
                return false;
            }
            write_volatile(array.add(index), 0x3C);
            if read_volatile(array.add(index)) != 0x3C {
                return false;
            }
        }
    }
    true
}

/// Uses `depth` KB of stack and counts the blocks that kept their value.
#[inline(never)]
fn use_stack(depth: u32) -> u32 {
    let mut block = MaybeUninit::<[u32; 256]>::uninit();
    let first = block.as_mut_ptr().cast::<u32>();
    // SAFETY: `first` points to the start of `block`, which lives until the end of the function.
    unsafe { write_volatile(first, depth) };
    let deeper = if depth == 0 { 0 } else { use_stack(depth - 1) + 1 };
    // SAFETY: as above, and the value was written before.
    if unsafe { read_volatile(first) } == depth { deeper } else { 0 }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: there is a single thread and both arrays have SIZE bytes.
    let (initialized, zeroed) =
        unsafe { (holds(&raw mut INITIALIZED as *mut u8, 0xA5), holds(&raw mut ZEROED as *mut u8, 0)) };
    let stack = &raw const initialized as usize;
    let mut written = 0;
    // SAFETY: null is not a valid buffer, which is the point; `written` is valid.
    let null_accepted = unsafe { WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), core::ptr::null(), 1, &mut written, 0) };
    if !initialized {
        finish("initial data", 1);
    } else if !zeroed {
        finish("zeros", 1);
    } else if !black_box(&CONSTANT).iter().eq(black_box(&[1, 0x8000_0000, u32::MAX])) {
        finish("constants", 1);
    } else if stack >= 0x8000_0000 {
        finish("stack above 2 GB", 1);
    } else if use_stack(500) != 500 {
        finish("deep stack", 1);
    } else if null_accepted != 0 {
        finish("null buffer", 1);
    }
    finish("ok", 0)
}
