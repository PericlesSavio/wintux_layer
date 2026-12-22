//! Memory in small blocks.

#![no_std]
#![no_main]

mod windows;
use windows::*;

const ZERO: u32 = 8;
const IN_PLACE: u32 = 16;
const COUNT: usize = 200;

/// Whether every byte has the value.
unsafe fn holds(block: u32, size: u32, value: u8) -> bool {
    // SAFETY: the caller gives a block of this size.
    (0..size).all(|index| unsafe { ((block + index) as *const u8).read_volatile() } == value)
}

unsafe fn fill(block: u32, size: u32, value: u8) {
    for index in 0..size {
        // SAFETY: as above.
        unsafe { ((block + index) as *mut u8).write_volatile(value) };
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: only blocks that the heap gave are used.
    unsafe {
        let heap = GetProcessHeap();
        check("the same heap", heap != 0 && GetProcessHeap() == heap);
        let mut blocks = [0; COUNT];
        for (index, block) in blocks.iter_mut().enumerate() {
            let size = index as u32 * 37;
            *block = HeapAlloc(heap, 0, size);
            check("low and aligned", *block != 0 && *block % 8 == 0 && *block < 0x1000_0000);
            check("size", HeapSize(heap, 0, *block) == size);
            fill(*block, size, index as u8);
        }
        for index in (0..COUNT).step_by(2) {
            check("free", HeapFree(heap, 0, blocks[index]) != 0);
        }
        for index in (1..COUNT).step_by(2) {
            let size = index as u32 * 37;
            let grown = HeapReAlloc(heap, ZERO, blocks[index], size + 5000);
            check("contents move", grown != 0 && holds(grown, size, index as u8) && holds(grown + size, 5000, 0));
            blocks[index] = grown;
        }
        for index in (1..COUNT).step_by(2) {
            check("nobody touched it", holds(blocks[index], index as u32 * 37, index as u8));
            check("free the rest", HeapFree(heap, 0, blocks[index]) != 0);
        }
        check_error("free twice", HeapFree(heap, 0, blocks[1]) == 0, 87);
        check_error("size of nothing", HeapSize(heap, 0, blocks[1]) == u32::MAX, 87);
        check("zeros in used memory", holds(HeapAlloc(heap, ZERO, 0x8000), 0x8000, 0));
        check("larger than the heap", {
            let big = HeapAlloc(heap, 0, 0x50_0000);
            fill(big, 0x50_0000, 1);
            HeapFree(heap, 0, big) != 0
        });
        check_error("impossible", HeapAlloc(heap, 0, 0xF000_0000) == 0, 8);

        // Destroying a heap gives everything back: this is more than there is below 2 GB.
        for _ in 0..40 {
            let heap = HeapCreate(0, 0, 0);
            check("big block", heap != 0 && HeapAlloc(heap, 0, 0x600_0000) != 0);
            check("destroy", HeapDestroy(heap) != 0);
            check_error("no heap", HeapAlloc(heap, 0, 1) == 0, 6);
        }
        let heap = HeapCreate(0, 0, 0);
        let first = HeapAlloc(heap, 0, 100);
        check("room after it", HeapReAlloc(heap, IN_PLACE, first, 200) == first);
        HeapAlloc(heap, 0, 100);
        check_error("no more room", HeapReAlloc(heap, IN_PLACE, first, 5000) == 0, 8);
        check("smaller", HeapReAlloc(heap, 0, first, 10) == first && HeapSize(heap, 0, first) == 10);
        check_error("the process heap stays", HeapDestroy(GetProcessHeap()) == 0, 6);
    }
    print(b"ok");
    finish(0)
}
