//! What the programs that came with Windows ask of `msvcrt.dll`: how they start, and the `__try` of C, with its frame
//! and its list as the compiler writes them.

#![no_std]
#![no_main]

mod windows;
use core::arch::global_asm;
use core::ffi::CStr;
use core::sync::atomic::{AtomicU32, Ordering::SeqCst};
use windows::*;

#[link(name = "msvcrt", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "C" {
    #[link_name = "___getmainargs"]
    fn __getmainargs(
        count: *mut u32,
        list: *mut *const *const i8,
        others: *mut u32,
        expands: i32,
        start: *mut u32,
    ) -> i32;
    #[link_name = "___p__fmode"]
    fn __p__fmode() -> *mut u32;
    #[link_name = "__except_handler3"]
    fn _except_handler3(record: u32, frame: u32, context: u32, other: u32) -> u32;
    #[link_name = "__ltoa"]
    fn _ltoa(value: i32, to: *mut u8, base: u32) -> *const i8;
    fn isalnum(character: i32) -> u32;
    fn isdigit(character: i32) -> u32;
    fn isspace(character: i32) -> u32;
    fn wcscpy(to: *mut u16, from: *const u16) -> *mut u16;
}

/// `_except_handler3`.
#[unsafe(no_mangle)]
static HANDLER: AtomicU32 = AtomicU32::new(0);
#[unsafe(no_mangle)]
static CODE: AtomicU32 = AtomicU32::new(0);
#[unsafe(no_mangle)]
static LEFT: AtomicU32 = AtomicU32::new(0);

// Reads a number inside of a `__try` with a `__finally`, which is inside of another one with an `__except`.
global_asm!(
    ".globl _read_or_seven",
    "_read_or_seven:",
    "push ebp",
    "mov ebp, esp",
    "push -1",
    "lea eax, [_tries]",
    "push eax",
    "push dword ptr [{handler}]",
    "push dword ptr fs:[0]",
    "mov fs:[0], esp",
    "sub esp, 8",
    "push ebx",
    "push esi",
    "push edi",
    "mov [ebp - 0x18], esp",
    "mov dword ptr [ebp - 4], 1",
    "mov eax, [ebp + 8]",
    "mov eax, [eax]",
    "mov dword ptr [ebp - 4], -1",
    "jmp 6f",
    // The condition of the `__except`: any error, which it keeps.
    "_condition:",
    "mov eax, [ebp - 0x14]",
    "mov eax, [eax]",
    "mov eax, [eax]",
    "mov [{code}], eax",
    "mov eax, 1",
    "ret",
    // The `__except`.
    "_except:",
    "mov esp, [ebp - 0x18]",
    "mov dword ptr [ebp - 4], -1",
    "mov eax, 7",
    "jmp 6f",
    // The `__finally`.
    "_finally:",
    "inc dword ptr [{left}]",
    "ret",
    "6:",
    "mov ecx, [ebp - 0x10]",
    "mov fs:[0], ecx",
    "pop edi",
    "pop esi",
    "pop ebx",
    "mov esp, ebp",
    "pop ebp",
    "ret",
    ".balign 4",
    "_tries:",
    ".long -1, _condition, _except",
    ".long 0, 0, _finally",
    handler = sym HANDLER,
    code = sym CODE,
    left = sym LEFT,
);

unsafe extern "C" {
    fn read_or_seven(place: *const u32) -> u32;
}

/// Compares with a text of the library, with its end.
unsafe fn is(place: *const i8, text: &CStr) -> bool {
    let bytes = text.to_bytes_with_nul();
    // SAFETY: the caller gives a text that ends, and nothing after its end is read.
    (0..bytes.len()).all(|at| unsafe { place.add(at).read_volatile() }.cast_unsigned() == bytes[at])
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is of a variable with enough room, or of a list that the library gave.
    unsafe {
        let (mut count, mut list, mut others, mut info) = (0, core::ptr::null(), 0, 0);
        check("arguments", __getmainargs(&mut count, &mut list, &mut others, 0, &mut info) == 0 && count == 3);
        check("split", is(*list.add(1), c"a b") && is(*list.add(2), c"c"));
        check("their end", (*list.add(3)).is_null() && *(others as *const u32) == 0);
        check("files are of text", *__p__fmode() == 0);

        HANDLER.store(_except_handler3 as *const () as u32, SeqCst);
        let value = 5;
        check("no error", read_or_seven(&value) == 5 && LEFT.load(SeqCst) == 0);
        for times in 1..=2 {
            check("the error is caught", read_or_seven(core::ptr::without_provenance(16)) == 7);
            check("its code", CODE.swap(0, SeqCst) == 0xC000_0005);
            check("the inner part was left once", LEFT.load(SeqCst) == times);
        }

        let mut text = [0u8; 16];
        check("negative", is(_ltoa(-120, text.as_mut_ptr(), 10), c"-120"));
        check("letters", isalnum(b'z'.into()) != 0 && isalnum(b'_'.into()) == 0);
        check("digits", isdigit(b'7'.into()) != 0 && isdigit(b'a'.into()) == 0);
        check("spaces", isspace(b'\t'.into()) != 0 && isspace(b'a'.into()) == 0);
        let mut copy = [9u16; 4];
        let to = copy.as_mut_ptr();
        check("wide", wcscpy(to, [0x41, 0x142, 0, 5].as_ptr()) == to && copy == [0x41, 0x142, 0, 9]);
    }
    print(b"ok");
    finish(0)
}
