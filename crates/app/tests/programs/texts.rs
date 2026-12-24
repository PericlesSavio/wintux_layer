//! Uses the C library, `wsprintf` and the conversions of texts.

#![no_std]
#![no_main]

mod windows;
use core::ptr::{null, null_mut};
use windows::*;

#[link(name = "crtdll", kind = "raw-dylib")]
unsafe extern "C" {
    fn qsort(start: *mut [u8; 3], count: u32, size: u32, compare: extern "C" fn(*const u8, *const u8) -> i32);
    fn strstr(text: *const u8, wanted: *const i8) -> *const u8;
    fn toupper(character: i32) -> i32;
}

#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "C" {
    fn wsprintfA(to: *mut u8, model: *const i8, ...) -> i32;
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn wvsprintfA(to: *mut u8, model: *const i8, values: *const u32) -> i32;
}

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn MultiByteToWideChar(page: u32, flags: u32, from: *const u8, size: i32, to: *mut u16, space: i32) -> i32;
    fn WideCharToMultiByte(
        page: u32,
        flags: u32,
        from: *const u16,
        size: i32,
        to: *mut u8,
        space: i32,
        unknown: *const u8,
        has_unknown: *mut i32,
    ) -> i32;
}

/// Compares only the first byte, backwards.
extern "C" fn compare(a: *const u8, b: *const u8) -> i32 {
    // SAFETY: `qsort` gives the addresses of two elements.
    unsafe { i32::from(b.read()) - i32::from(a.read()) }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        // The linker would take the first `_` away from these names.
        let library = LoadLibraryA(c"crtdll.dll".as_ptr());
        let find = |name: &core::ffi::CStr| GetProcAddress(library, name.as_ptr());
        let upper_case: extern "C" fn(*mut u8) -> *mut u8 = core::mem::transmute(find(c"_strupr"));
        let full_path: extern "C" fn(*mut u8, *const i8, u32) -> *mut u8 = core::mem::transmute(find(c"_fullpath"));

        let mut place = *b"a\xE7b1\0";
        check("upper case", upper_case(place.as_mut_ptr()) == place.as_mut_ptr() && place == *b"A\xE7B1\0");
        check("one", [i32::from(b'x'), i32::from(b'X'), -1].map(|one| toupper(one)) == [b'X'.into(), b'X'.into(), -1]);
        let start = place.as_ptr();
        check("find", strstr(start, c"B1".as_ptr()) == start.add(2) && strstr(start, c"".as_ptr()) == start);
        check("not there", strstr(start, c"b1".as_ptr()).is_null());

        let mut path = [0; 32];
        let to = path.as_mut_ptr();
        check("path", full_path(to, c"data\\..\\x.dat".as_ptr(), 32) == to && text(&path) == b"C:\\x.dat");
        check("no space for it", full_path(to, c"x.dat".as_ptr(), 8).is_null());

        let mut list = [*b"1ab", *b"3cd", *b"2ef", *b"3gh"];
        qsort(list.as_mut_ptr(), 4, 3, compare);
        check("sort", list == [*b"3cd", *b"3gh", *b"2ef", *b"1ab"]);

        let mut line = [0; 64];
        let size = wsprintfA(line.as_mut_ptr(), c"%s: %d of %04lX%c".as_ptr(), c"Save".as_ptr(), -5, 0xBEu32, 0x21);
        check("format", size == 17 && text(&line) == b"Save: -5 of 00BE!");
        let values = [c"Save".as_ptr() as u32, -5i32 as u32];
        let written = wvsprintfA(line.as_mut_ptr(), c"%s: %d".as_ptr(), values.as_ptr());
        check("values in a list", written == 8 && text(&line) == b"Save: -5");
        let size = wsprintfA(line.as_mut_ptr(), c"nothing".as_ptr());
        check("no values", size == 7 && text(&line) == b"nothing");

        let mut wide = [7; 8];
        let from = b"a\xE7\x80\0".as_ptr();
        check("count", MultiByteToWideChar(0, 0, from, -1, null_mut(), 0) == 4);
        check("wide", MultiByteToWideChar(1252, 0, from, -1, wide.as_mut_ptr(), 8) == 4);
        check("characters", wide[..5] == [0x61, 0xE7, 0x20AC, 0, 7]);
        check_error("small", MultiByteToWideChar(0, 0, from, -1, wide.as_mut_ptr(), 3) == 0, 122);
        let (mut back, mut has_unknown) = ([7; 8], 7);
        let from = [0x20AC, 0x3A9, 0x62, 0].as_ptr();
        let size = WideCharToMultiByte(0, 0, from, 3, back.as_mut_ptr(), 8, null(), &mut has_unknown);
        check("back", size == 3 && back[..4] == *b"\x80?b\x07" && has_unknown == 1);
        check("whole", WideCharToMultiByte(0, 0, from, -1, null_mut(), 0, null(), null_mut()) == 4);
        check_error("page", MultiByteToWideChar(932, 0, back.as_ptr(), 1, wide.as_mut_ptr(), 8) == 0, 87);
    }
    print(b"ok");
    finish(0)
}
