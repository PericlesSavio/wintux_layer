//! Asks for memory in the ways that Windows allows.

#![no_std]
#![no_main]

mod windows;
use windows::*;

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn IsBadCodePtr(address: u32) -> i32;
    fn IsBadReadPtr(address: u32, size: u32) -> i32;
    fn IsBadWritePtr(address: u32, size: u32) -> i32;
    fn VirtualProtect(address: u32, size: u32, protection: u32, old: *mut u32) -> i32;
}

const COMMIT: u32 = 0x1000;
const RESERVE: u32 = 0x2000;
const DECOMMIT: u32 = 0x4000;
const RELEASE: u32 = 0x8000;
const READ_WRITE: u32 = 4;
const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const MEM_FREE: u32 = 0x1_0000;
const MEM_PRIVATE: u32 = 0x2_0000;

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
        let mut old = 0;
        check("protect", VirtualProtect(region + 0x5000, 0x1000, 2, &mut old) != 0 && old == READ_WRITE);
        check("only read", IsBadWritePtr(region + 0x5000, 1) == 1 && IsBadReadPtr(region + 0x5FFF, 1) == 0);
        check("the next page is not", IsBadWritePtr(region + 0x6000, 1) == 0);
        // Windows says 2; here pages that can be read can also run, as in the Windows of the time.
        check("unprotect", VirtualProtect(region + 0x5000, 0x1000, READ_WRITE, &mut old) != 0 && old & 0x22 != 0);
        check("written again", IsBadWritePtr(region + 0x5000, 1) == 0);
        check_error("protect nothing", VirtualProtect(0x1_0000, 0x1000, READ_WRITE, &mut old) == 0, 487);
        let reserved = VirtualProtect(region + 0x5000, 0x4000, READ_WRITE, &mut old) == 0;
        check_error("protect what is only reserved", reserved, 487);
        check("it stays reserved", IsBadReadPtr(region + 0x8000, 1) == 1);
        const NO_ACCESS: u32 = 1;
        check("close", VirtualProtect(region + 0x5000, 0x1000, NO_ACCESS, &mut old) != 0);
        check("closed", IsBadReadPtr(region + 0x5000, 1) == 1);
        let opened = VirtualProtect(region + 0x5000, 0x2000, READ_WRITE, &mut old) != 0;
        check("open again", opened && old == NO_ACCESS && *((region + 0x5000) as *const u8) == 0x77);
        let mut information = [0; 7];
        VirtualQuery(region + 0x6123, &mut information, 28);
        check("query committed", information == [region + 0x6000, region, 4, 0x1000, MEM_COMMIT, 4, MEM_PRIVATE]);
        VirtualQuery(region + 0x8000, &mut information, 28);
        check("query reserved", information[..5] == [region + 0x8000, region, 0, 0xF_8000, MEM_RESERVE]);
        check_error("query too small", VirtualQuery(region, &mut information, 27) == 0, 24);
        check("commit again", VirtualAlloc(region + 0x5000, 0x2000, COMMIT, READ_WRITE) != 0);
        check("what was there stays", (region as *const u8).add(0x6FFF).read_volatile() == 0x77);
        check("decommit", VirtualFree(region + 0x5000, 0x1000, DECOMMIT) != 0);
        VirtualAlloc(region + 0x5000, 0x1000, COMMIT, READ_WRITE);
        check("decommitted memory comes back clean", usable(region + 0x5000, 0x1000, 1));
        check("its neighbour stays", (region as *const u8).add(0x6000).read_volatile() == 0x77);
        check_error("past the end", VirtualAlloc(region + 0xF_F000, 0x2000, COMMIT, READ_WRITE) == 0, 487);
        check_error("release with a size", VirtualFree(region, 0x1000, RELEASE) == 0, 87);
        check_error("release the middle", VirtualFree(region + 0x1_0000, 0, RELEASE) == 0, 487);
        check("release all", VirtualFree(region, 0, RELEASE) != 0);
        VirtualQuery(region + 0x6000, &mut information, 28);
        check("query free", information[0] == region + 0x6000 && information[4] == MEM_FREE);

        let chosen = VirtualAlloc(0x3000_1234, 0x1000, COMMIT | RESERVE, READ_WRITE);
        check("chosen address", chosen == 0x3000_0000 && usable(chosen, 0x3000, 1));
        check_error("already used", VirtualAlloc(0x3000_0000, 1, RESERVE, READ_WRITE) == 0, 487);
        check_error("over the program", VirtualAlloc(0x40_0000, 1, RESERVE, READ_WRITE) == 0, 487);
        check_error("no size", VirtualAlloc(0, 0, COMMIT, READ_WRITE) == 0, 87);
        check_error("too much", VirtualAlloc(0, 0xF000_0000, RESERVE, READ_WRITE) == 0, 8);
        check_error("unknown protection", VirtualAlloc(0, 1, COMMIT, 3) == 0, 87);

        let place = VirtualAlloc(0, 0x2000, COMMIT | RESERVE, READ_WRITE);
        check("can be read", IsBadReadPtr(place, 0x2000) == 0 && IsBadWritePtr(place + 0x1FFF, 1) == 0);
        check("not beyond", IsBadReadPtr(place, 0x2001) != 0);
        check("nothing", IsBadReadPtr(0, 4) != 0 && IsBadReadPtr(0, 0) == 0 && IsBadCodePtr(0) != 0);
        let code = start as *const () as u32;
        check("code runs and cannot be written", IsBadCodePtr(code) == 0 && IsBadWritePtr(code, 1) != 0);

        SetLastError(1234);
        check_error("last error", true, 1234);
    }
    print(b"ok");
    finish(0)
}
