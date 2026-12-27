//! WIN87EM.DLL: the arithmetic coprocessor, which always exists here. Its only important function takes in BX the number
//! of what to do.

use super::api::{Call, Impl};
use super::trans;
use super::user::pack;

/// Precision of 64 bits, round to the nearest and no exceptions.
const CONTROL: u16 = 0x133F;

/// Runs `work` with the coprocessor of the program, as it was when it called.
fn with_fpu<R>(work: impl FnOnce() -> R) -> R {
    let state = trans::saved_fpu();
    unsafe { core::arch::asm!("frstor [{0}]", in(reg) state) };
    let result = work();
    unsafe { core::arch::asm!("fnsave [{0}]", in(reg) state) };
    result
}

fn control() -> u16 {
    unsafe { (*trans::saved_fpu())[0] as u16 }
}

fn set_control(word: u16) {
    unsafe { (*trans::saved_fpu())[0] = 0xFFFF_0000 | word as u32 | 0x3F };
}

fn fp_math(c: &mut Call) -> u32 {
    let (ax, bx) = (c.reg(trans::FRAME_EAX), c.reg(trans::FRAME_EBX));
    let same = pack(ax, c.reg(trans::FRAME_EDX));
    match bx {
        // start, and start again
        0 | 1 => {
            with_fpu(|| unsafe { core::arch::asm!("fninit") });
            set_control(CONTROL);
            same
        }
        4 => {
            set_control(ax);
            same
        }
        5 => pack(control(), c.reg(trans::FRAME_EDX)),
        // the number on the top, without its fraction; and out of the stack, as an integer
        6 => {
            let (old, chop) = (control(), control() | 0xC00);
            with_fpu(|| unsafe {
                core::arch::asm!("fldcw [{0}]", "frndint", "fldcw [{1}]", in(reg) &chop, in(reg) &old)
            });
            same
        }
        7 => {
            let mut number = 0i32;
            with_fpu(|| unsafe { core::arch::asm!("fistp dword ptr [{0}]", in(reg) &mut number) });
            number as u32
        }
        // the exceptions since the last time
        8 => {
            let status = unsafe { &mut (*trans::saved_fpu())[1] };
            let seen = *status as u16 & 0x3F;
            *status &= !0x80FF;
            pack(seen, c.reg(trans::FRAME_EDX))
        }
        // how many numbers are in its stack: the program takes that many out before it calls other functions
        10 => {
            let tags = unsafe { (*trans::saved_fpu())[2] };
            (0..8).filter(|i| tags >> (2 * i) & 3 != 3).count() as u32
        }
        11 => 1, // a real coprocessor
        _ => same,
    }
}

pub static IMPLS: &[Impl] = &[Impl { module: "WIN87EM", name: "ORD1", sig: "", f: fp_math }];
