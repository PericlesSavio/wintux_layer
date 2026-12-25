//! Sees a file in memory, as Age of Empires does with its data files.

#![no_std]
#![no_main]

mod windows;
use windows::*;

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const CREATE_ALWAYS: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const READ_ONLY: u32 = 2;
const READ_AND_WRITE: u32 = 4;
const WRITE_COPY: u32 = 8;
const MAP_COPY: u32 = 1;
const MAP_WRITE: u32 = 2;
const MAP_READ: u32 = 4;
const DECOMMIT: u32 = 0x4000;
const MEM_COMMIT: u32 = 0x1000;
const MEM_MAPPED: u32 = 0x4_0000;
const SIZE: u32 = 0x3100;

/// The byte at a place of the file.
fn byte(at: u32) -> u8 {
    (at % 251) as u8
}

/// Whether the memory holds the file from `offset`.
unsafe fn holds(view: u32, offset: u32, size: u32) -> bool {
    (0..size).all(|index| unsafe { (view as *const u8).add(index as usize).read_volatile() } == byte(offset + index))
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: only memory that was given by Windows is used.
    unsafe {
        // In pieces: a whole page in the stack would need a function of the C library.
        let file = CreateFileA(c"data.drs".as_ptr(), GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0, 0);
        let mut count = 0;
        let mut data = [0u8; 0x100];
        for start in (0..SIZE).step_by(0x100) {
            (0..0x100).for_each(|at| data[at as usize] = byte(start + at));
            check("write", WriteFile(file, data.as_ptr(), 0x100, &mut count, 0) != 0);
        }
        check("closed", CloseHandle(file) != 0);

        let file = CreateFileA(c"data.drs".as_ptr(), GENERIC_READ, 1, 0, OPEN_EXISTING, 0, 0);
        let mapping = CreateFileMappingA(file, 0, READ_ONLY, 0, 0, 0);
        check("mapping", mapping != 0);
        let view = MapViewOfFile(mapping, MAP_READ, 0, 0, 0);
        check("the whole file", view != 0 && view % 0x1_0000 == 0 && holds(view, 0, SIZE));
        check("closed, it stays", CloseHandle(mapping) != 0 && CloseHandle(file) != 0 && holds(view, 0, SIZE));

        let mut information = [0; 7];
        check("query", VirtualQuery(view + 0x1234, &mut information, 28) == 28);
        let [base, allocation, _, size, state, _, kind] = information;
        check(
            "pages of a file",
            [base, allocation, size, state, kind] == [view + 0x1000, view, 0x3000, MEM_COMMIT, MEM_MAPPED],
        );
        check_error("not given back as memory", VirtualFree(view + 0x2000, 0x100, DECOMMIT) == 0, 87);
        check("still there", holds(view, 0, SIZE));
        check("unmap", UnmapViewOfFile(view) != 0);
        check_error("unmap twice", UnmapViewOfFile(view) == 0, 487);

        let file = CreateFileA(c"data.drs".as_ptr(), GENERIC_READ, 1, 0, OPEN_EXISTING, 0, 0);
        let mapping = CreateFileMappingA(file, 0, WRITE_COPY, 0, 0, 0);
        let part = MapViewOfFile(mapping, MAP_COPY, 0, 0x1000, 0x10);
        check("a part", part != 0 && holds(part, 0x1000, 0x10));
        (part as *mut u8).write_volatile(0xEE);
        check("a copy", (part as *const u8).read_volatile() == 0xEE);
        check_error("past the end", MapViewOfFile(mapping, MAP_READ, 0, 0x4000, 0) == 0, 87);
        check_error("not a mapping", MapViewOfFile(file, MAP_READ, 0, 0, 0) == 0, 6);
        let mut first = [0u8; 1];
        let read = ReadFile(file, first.as_mut_ptr(), 1, &mut count, 0) != 0;
        SetFilePointer(file, 0x1000, core::ptr::null_mut(), 0);
        let read = read && ReadFile(file, first.as_mut_ptr(), 1, &mut count, 0) != 0;
        check("the file did not change", read && first[0] == byte(0x1000));

        // As King's Quest: Mask of Eternity does with its saved games: the memory is the file, both ways.
        check("closed again", CloseHandle(mapping) != 0 && CloseHandle(file) != 0);
        let file = CreateFileA(c"data.drs".as_ptr(), GENERIC_READ | GENERIC_WRITE, 1, 0, OPEN_EXISTING, 0, 0);
        let mapping = CreateFileMappingA(file, 0, READ_AND_WRITE, 0, SIZE + 0x10, 0);
        let view = MapViewOfFile(mapping, MAP_WRITE, 0, 0, 0);
        check("to write", mapping != 0 && view != 0 && holds(view, 0, SIZE));
        check("it grew", GetFileSize(file, core::ptr::null_mut()) == SIZE + 0x10);
        (view as *mut u8).add(0x20).write_volatile(0xAB);
        SetFilePointer(file, 0x20, core::ptr::null_mut(), 0);
        check("read it", ReadFile(file, first.as_mut_ptr(), 1, &mut count, 0) != 0 && first[0] == 0xAB);
        check("write it", WriteFile(file, [0xCDu8].as_ptr(), 1, &mut count, 0) != 0);
        check("in memory", (view as *const u8).add(0x21).read_volatile() == 0xCD);
        check("unmap the file", UnmapViewOfFile(view) != 0);
    }
    print(b"ok");
    finish(0)
}
