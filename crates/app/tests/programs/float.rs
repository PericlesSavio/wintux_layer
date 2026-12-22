//! The precision of the FPU: 53 bits at the start, and whatever the program chooses after that.

#![no_std]
#![no_main]

mod windows;
use core::arch::asm;
use core::ptr::null_mut;
use windows::*;

fn control() -> u16 {
    let mut word = 0u16;
    // SAFETY: writes two bytes in the variable.
    unsafe { asm!("fnstcw [{0:e}]", in(reg) &raw mut word) };
    word
}

fn set_control(word: u16) {
    // SAFETY: reads two bytes from the variable.
    unsafe { asm!("fldcw [{0:e}]", in(reg) &raw const word) };
}

/// Whether 1 + 2^-exponent is different from 1 in the current precision.
fn keeps_bits(exponent: i32) -> bool {
    let (exponent, status): (i32, u16) = (-exponent, 0);
    // SAFETY: leaves the stack of the FPU as it was.
    unsafe {
        asm!(
            "fild dword ptr [{exponent:e}]", "fld1", "fscale", "fstp st(1)", "fld1", "faddp st(1), st",
            "fld1", "fcompp", "fnstsw [{status:e}]",
            exponent = in(reg) &raw const exponent, status = in(reg) &raw const status,
        );
        (&raw const status).read_volatile() & 0x4000 == 0
    }
}

extern "stdcall" fn other_thread(_: u32) -> u32 {
    check("each thread starts with the precision of Windows", control() == 0x27F);
    set_control(0x37F);
    0
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    check("precision of Windows", control() == 0x27F);
    check("53 bits", keeps_bits(52) && !keeps_bits(53));
    // 24 bits, as Direct3D does.
    set_control(0x07F);
    check("24 bits", keeps_bits(23) && !keeps_bits(24));
    // SAFETY: the pointers are valid.
    unsafe {
        let thread = CreateThread(0, 0, other_thread, 0, 0, null_mut());
        check("wait", WaitForSingleObject(thread, u32::MAX) == 0);
        GetFileAttributesA(c"none".as_ptr());
        Sleep(1);
    }
    check("the choice stays", control() == 0x07F && keeps_bits(23) && !keeps_bits(24));
    print(b"ok");
    finish(0)
}
