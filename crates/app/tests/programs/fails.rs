//! Fails in the way that its argument tells, without handling it.

#![no_std]
#![no_main]

mod windows;
use windows::*;

#[inline(never)]
fn use_all_stack(depth: u32) -> u32 {
    let here = depth;
    if depth == u32::MAX {
        return 0;
    }
    // SAFETY: reads a variable.
    unsafe { (&raw const here).read_volatile() + use_all_stack(depth + 1) + (&raw const here).read_volatile() }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: the command line ends with a zero, and the failures are the purpose.
    unsafe {
        let mut end = GetCommandLineA();
        while end.add(1).read_volatile() != 0 {
            end = end.add(1);
        }
        match *end as u8 {
            b'r' => core::arch::asm!("mov eax, [0x44]", out("eax") _),
            b's' => finish(use_all_stack(0)),
            b'c' => RaiseException(0xE06D_7363, 1, 0, core::ptr::null()),
            b'e' => core::arch::asm!("xor esp, esp", "push eax"),
            b'l' => core::arch::asm!("mov dword ptr fs:[0], 0x123", "ud2"),
            b'k' => EnterCriticalSection(0x50 as *mut [u32; 6]),
            _ => {}
        }
    }
    finish(100)
}
