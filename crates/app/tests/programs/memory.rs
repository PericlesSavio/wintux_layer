//! Asks for memory in the ways that Windows allows.

#![no_std]
#![no_main]

mod windows;
use windows::*;

const COMMIT: u32 = 0x1000;
const RESERVE: u32 = 0x2000;
const DECOMMIT: u32 = 0x4000;
const RELEASE: u32 = 0x8000;
const READ_WRITE: u32 = 4;

/// Whether `size` bytes are zeros and then keep `value`.
unsafe fn usable(address: u32, size: u32, value: u8) -> bool {
    let bytes = address as *mut u8;
    (0..size as usize).all(|index| unsafe {
        let zero = bytes.add(index).read_volatile() == 0;
        bytes.add(index).write_volatile(value);
        zero && bytes.add(index).read_volatile() == value
    })
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: only memory that was given by Windows is used.
    unsafe {
        let first = VirtualAlloc(0, 100, COMMIT, READ_WRITE);
        check("a whole page of zeros", first != 0 && usable(first, 0x1000, 0xA5));
        check("aligned and low", first % 0x1_0000 == 0 && first < 0x1000_0000);
        let second = VirtualAlloc(0, 0x2_0000, COMMIT | RESERVE, READ_WRITE);
        check("another place", second != first && usable(second, 0x2_0000, 0x5A));
        check("the first was not touched", (first as *const u8).add(0xFFF).read_volatile() == 0xA5);

        check("release", VirtualFree(first, 0, RELEASE) != 0);
        check_error("released twice", VirtualFree(first, 0, RELEASE) == 0, 487);
        check("the lowest place is used again", VirtualAlloc(0, 1, COMMIT, READ_WRITE) == first);
        check("and is clean", usable(first, 0x1000, 1));

        let region = VirtualAlloc(0, 0x10_0000, RESERVE, READ_WRITE);
        let mut count = 0;
        let written = WriteFile(GetStdHandle(-11), region as *const u8, 1, &mut count, 0);
        check_error("reserved is not usable", region != 0 && written == 0, 998);
        check("part of it", VirtualAlloc(region + 0x5123, 0x1000, COMMIT, READ_WRITE) == region + 0x5000);
        check("two pages", usable(region + 0x5000, 0x2000, 0x77));
        check("commit again", VirtualAlloc(region + 0x5000, 0x2000, COMMIT, READ_WRITE) != 0);
        check("what was there stays", (region as *const u8).add(0x6FFF).read_volatile() == 0x77);
        check("decommit", VirtualFree(region + 0x5000, 0x1000, DECOMMIT) != 0);
        VirtualAlloc(region + 0x5000, 0x1000, COMMIT, READ_WRITE);
        check("decommitted memory comes back clean", usable(region + 0x5000, 0x1000, 1));
        check("its neighbour stays", (region as *const u8).add(0x6000).read_volatile() == 0x77);
        check_error("past the end", VirtualAlloc(region + 0xF_F000, 0x2000, COMMIT, READ_WRITE) == 0, 487);
        check_error("release with a size", VirtualFree(region, 0x1000, RELEASE) == 0, 87);
        check_error("release the middle", VirtualFree(region + 0x1_0000, 0, RELEASE) == 0, 487);

        let chosen = VirtualAlloc(0x3000_1234, 0x1000, COMMIT | RESERVE, READ_WRITE);
        check("chosen address", chosen == 0x3000_0000 && usable(chosen, 0x3000, 1));
        check_error("already used", VirtualAlloc(0x3000_0000, 1, RESERVE, READ_WRITE) == 0, 487);
        check_error("over the program", VirtualAlloc(0x40_0000, 1, RESERVE, READ_WRITE) == 0, 487);
        check_error("no size", VirtualAlloc(0, 0, COMMIT, READ_WRITE) == 0, 87);
        check_error("too much", VirtualAlloc(0, 0xF000_0000, RESERVE, READ_WRITE) == 0, 8);
        check_error("unknown protection", VirtualAlloc(0, 1, COMMIT, 3) == 0, 87);

        SetLastError(1234);
        check_error("last error", true, 1234);
    }
    print(b"ok");
    finish(0)
}
