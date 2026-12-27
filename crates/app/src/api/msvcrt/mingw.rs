//! What only the programs and the DLLs made with MinGW ask of `msvcrt.dll`.

use std::sync::OnceLock;

use super::{NULL, calculate, print_to_file, write_text};
use crate::api::crtdll::read_text;
use crate::api::msvcr120::{lock, malloc, read_byte, unlock, write_bytes};
use crate::api::{Export, export_c};
use crate::guest::Address;
use crate::report;

pub fn exports() -> Vec<Export> {
    vec![
        export_c("__setusermatherr", set_math_error as extern "C" fn(_)),
        export_c("_amsg_exit", end_with_message as extern "C" fn(_)),
        export_c("_controlfp", control_fpu as extern "C" fn(_, _) -> _),
        export_c("_lock", lock as extern "C" fn(_)),
        export_c("_ultoa", ultoa as extern "C" fn(_, _, _) -> _),
        export_c("_unlock", unlock as extern "C" fn(_)),
        export_c("atexit", at_exit as extern "C" fn(_) -> _),
        export_c("fgets", fgets as extern "C" fn(_, _, _) -> _),
        export_c("fputs", fputs as extern "C" fn(_, _) -> _),
        export_c("islower", is_lower as extern "C" fn(_) -> _),
        export_c("isupper", is_upper as extern "C" fn(_) -> _),
        export_c("modf", modf as extern "C" fn(_, _) -> _),
        export_c("setlocale", set_locale as extern "C" fn(_, _) -> _),
        export_c("vfprintf", print_to_file as extern "C" fn(_, _, _) -> _),
    ]
}

/// Our mathematics never calls the function that a program gives for its errors.
extern "C" fn set_math_error(_function: u32) {}

/// The library could not start.
extern "C" fn end_with_message(number: u32) {
    const FAILED: u32 = 255;
    report::fail(&format!("the C library of the program could not start (error {number})"));
    report::end(FAILED)
}

/// As with `_onexit`, the functions are not called.
extern "C" fn at_exit(_function: u32) -> i32 {
    0
}

/// The bits of the FPU, and the ones by which the library calls them.
const CONTROL_BITS: [(u16, u32); 9] = [
    // The errors that do not stop the program: a number that is not valid or not normal, a division by zero, one too
    // large, one too small, and a result that is not exact.
    (0x01, 0x10),
    (0x02, 0x8_0000),
    (0x04, 0x08),
    (0x08, 0x04),
    (0x10, 0x02),
    (0x20, 0x01),
    // Rounds down, or up, or, with the two, to zero.
    (0x400, 0x100),
    (0x800, 0x200),
    // Infinity has a sign.
    (0x1000, 0x4_0000),
];
/// The same for the precision, of 64, 53 and 24 bits.
const PRECISIONS: [(u16, u32); 3] = [(0x300, 0), (0x200, 0x1_0000), (0, 0x2_0000)];

fn to_library(control: u16) -> u32 {
    let precision = PRECISIONS.iter().find(|(own, _)| control & 0x300 == *own).map_or(0, |(_, bits)| *bits);
    CONTROL_BITS.iter().filter(|(own, _)| control & own != 0).map(|(_, bit)| bit).sum::<u32>() | precision
}

fn from_library(bits: u32) -> u16 {
    let precision = PRECISIONS.iter().find(|(_, other)| bits & 0x3_0000 == *other).map_or(0x300, |(own, _)| *own);
    CONTROL_BITS.iter().filter(|(_, bit)| bits & bit != 0).map(|(own, _)| own).sum::<u16>() | precision
}

/// Changes the bits of the mask in the way that the FPU calculates, and returns them all. The numbers that are not
/// normal are not of this function.
extern "C" fn control_fpu(new: u32, mask: u32) -> u32 {
    const NOT_NORMAL: u32 = 0x8_0000;
    const OF_LIBRARY: u16 = 0x1F3F;
    let mask = mask & !NOT_NORMAL;
    let mut control = 0u16;
    // SAFETY: writes the two bytes of `control`.
    unsafe { core::arch::asm!("fnstcw [{}]", in(reg) &raw mut control, options(nostack)) };
    let bits = to_library(control) & !mask | new & mask;
    if mask != 0 {
        control = control & !OF_LIBRARY | from_library(bits);
        // SAFETY: reads the two bytes of `control`. The program asked for this change in how it calculates, and ours
        // is made with `with_whole_precision`.
        unsafe { core::arch::asm!("fldcw [{}]", in(reg) &raw const control, options(nostack)) };
    }
    bits
}

extern "C" fn ultoa(value: u32, to: Address, base: u32) -> Address {
    super::write_digits(value, false, to, base)
}

extern "C" fn is_lower(character: i32) -> i32 {
    u8::try_from(character).is_ok_and(|byte| byte.is_ascii_lowercase()).into()
}

extern "C" fn is_upper(character: i32) -> i32 {
    u8::try_from(character).is_ok_and(|byte| byte.is_ascii_uppercase()).into()
}

/// Returns the part after the point, and writes the whole one.
extern "C" fn modf(value: u64, whole: Address) -> f64 {
    let number = f64::from_bits(value);
    let _ = whole.write(&number.trunc().to_le_bytes());
    calculate(|| if number.is_infinite() { 0.0 } else { number.fract() })
}

/// Reads a line, with its end, or what fits of it.
extern "C" fn fgets(to: Address, size: i32, file: Address) -> Address {
    let Some(room) = usize::try_from(size).ok().and_then(|size| size.checked_sub(1)) else { return NULL };
    let mut line = Vec::new();
    while line.len() < room && line.last() != Some(&b'\n') {
        let Some(byte) = read_byte(file) else { break };
        line.push(byte);
    }
    if line.is_empty() && room > 0 { NULL } else { write_text(to, line) }
}

extern "C" fn fputs(text: Address, file: Address) -> i32 {
    const FAILED: i32 = -1;
    if read_text(text).is_some_and(|text| write_bytes(file, &text)) { 0 } else { FAILED }
}

/// There is only the "C" locale, which is also the one that is asked for with an empty name.
extern "C" fn set_locale(_part: u32, name: Address) -> Address {
    static NAME: OnceLock<u32> = OnceLock::new();
    if name != NULL && !read_text(name).is_some_and(|name| name.is_empty() || name == b"C") {
        return NULL;
    }
    Address(*NAME.get_or_init(|| write_text(malloc(2), b"C".to_vec()).0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_of_the_fpu_goes_and_comes() {
        // As the FPU starts, and as Windows leaves it: 53 bits of precision.
        assert_eq!([0x33F, 0x23F, 0x3F].map(to_library), [0x8_001F, 0x9_001F, 0xA_001F]);
        for control in [0x33F, 0x23F, 0x03F, 0x1F3F, 0x400, 0x800, 0xC00] {
            assert_eq!(from_library(to_library(control)), control, "{control:#x}");
        }
    }
}
