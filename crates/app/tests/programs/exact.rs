//! Small functions with only one right answer. This program also runs in Wine, to compare them.

#![no_std]
#![no_main]

mod windows;
use core::ffi::CStr;
use core::ptr::null_mut;
use windows::*;

#[link(name = "crtdll", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "C" {
    fn strpbrk(text: *const i8, wanted: *const i8) -> *const i8;
    fn strtol(text: *const i8, end: *mut *const i8, base: i32) -> i32;
    fn strtoul(text: *const i8, end: *mut *const i8, base: i32) -> u32;
    fn vsprintf(to: *mut u8, model: *const i8, values: *const u32) -> i32;
}

#[link(name = "advapi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn RegCloseKey(key: u32) -> u32;
    fn RegCreateKeyA(parent: u32, name: *const i8, to: *mut u32) -> u32;
    fn RegDeleteValueA(key: u32, name: *const i8) -> u32;
    fn RegQueryValueExA(key: u32, name: *const i8, _: u32, kind: *mut u32, data: *mut u8, size: *mut u32) -> u32;
    fn RegSetValueExA(key: u32, name: *const i8, _: u32, kind: u32, data: *const u8, size: u32) -> u32;
}

#[link(name = "gdi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CreateBitmap(width: i32, height: i32, planes: u32, bits: u32, data: u32) -> u32;
    fn CreateCompatibleDC(context: u32) -> u32;
    fn CreatePen(style: i32, width: i32, color: u32) -> u32;
    fn CreateRectRgn(left: i32, top: i32, right: i32, bottom: i32) -> u32;
    fn CreateSolidBrush(color: u32) -> u32;
    fn GetCurrentObject(context: u32, kind: u32) -> u32;
    fn GetStockObject(number: i32) -> u32;
    fn RectInRegion(region: u32, rect: *const [i32; 4]) -> i32;
    fn SelectObject(context: u32, object: u32) -> u32;
}

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn FormatMessageA(
        flags: u32,
        source: *const i8,
        code: u32,
        language: u32,
        to: *mut u8,
        size: u32,
        values: *const u32,
    ) -> u32;
    fn LocalFree(block: u32) -> u32;
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GetWindowTextLengthA(window: u32) -> i32;
    fn SetWindowTextA(window: u32, text: *const i8) -> i32;
}

const ERANGE: i32 = 34;

/// The place of the last error of C. The linker would take the `_` away from its name.
fn errno() -> *mut i32 {
    // SAFETY: the function takes nothing.
    unsafe {
        let find = GetProcAddress(LoadLibraryA(c"crtdll.dll".as_ptr()), c"_errno".as_ptr());
        core::mem::transmute::<u32, extern "C" fn() -> *mut i32>(find)()
    }
}

/// Reads a number and checks it, how many characters it took, and the error.
fn signed(text: &CStr, base: i32, value: i32, size: usize, error: i32) {
    let mut end = text.as_ptr();
    // SAFETY: the text ends with a zero, and both places are valid.
    let passed = unsafe {
        *errno() = 0;
        let found = strtol(text.as_ptr(), &mut end, base);
        found == value && end == text.as_ptr().add(size) && *errno() == error
    };
    print(if passed { b"" } else { text.to_bytes() });
    check(" strtol", passed);
}

fn unsigned(text: &CStr, base: i32, value: u32, size: usize, error: i32) {
    let mut end = text.as_ptr();
    // SAFETY: as above.
    let passed = unsafe {
        *errno() = 0;
        let found = strtoul(text.as_ptr(), &mut end, base);
        found == value && end == text.as_ptr().add(size) && *errno() == error
    };
    print(if passed { b"" } else { text.to_bytes() });
    check(" strtoul", passed);
}

/// Makes a message from a model, with three values, in a place of 40 bytes. An empty answer is a failure.
fn message(model: &CStr, flags: u32, expected: &[u8], error: u32) {
    const FROM_STRING_WITH_ARRAY: u32 = 0x2400;
    let values = [c"one".as_ptr() as u32, c"two".as_ptr() as u32, 42];
    let mut made = [b'#'; 60];
    // SAFETY: every pointer is valid during its call.
    let passed = unsafe {
        SetLastError(7);
        let flags = flags | FROM_STRING_WITH_ARRAY;
        let size = FormatMessageA(flags, model.as_ptr(), 0, 0, made.as_mut_ptr(), 40, values.as_ptr()) as usize;
        let is_same = made.iter().zip(expected).all(|(made, expected)| made == expected);
        let end = made.get(size).copied();
        size == expected.len() && is_same && end == Some(if size > 0 { 0 } else { b'#' }) && GetLastError() == error
    };
    print(if passed { b"" } else { model.to_bytes() });
    check(" FormatMessage", passed);
}

fn messages() {
    const KEEPS_PLACES: u32 = 0x200;
    const JOINS_LINES: u32 = 0xFF;
    message(c"%2 and %1", 0, b"two and one", 7);
    message(c"%2 and %1", KEEPS_PLACES, b"%2 and %1", 7);
    message(c"%3!d!|%3!05u!|%1!6s!|%1!-6s!", 0, b"42|00042|   one|one   ", 7);
    message(c"%3!d!|%%", KEEPS_PLACES, b"%3!d!|%%", 7);
    message(c"a%nb%0c", 0, b"a\r\nb", 7);
    message(c"a%nb%0c", KEEPS_PLACES, b"a\r\nb", 7);
    message(c"100%%% x%.%!%q", 0, b"100% x.!q", 7);
    message(c"a\nb\rc\r\nd", 0, b"a\r\nb\r\nc\r\nd", 7);
    message(c"a\nb\rc\r\nd%n", JOINS_LINES, b"a b c d\r\n", 7);
    message(c"a%", 0, b"", 87);
    message(c"%1!s", 0, b"", 87);
    message(c"1234567890123456789012345678901234567890", 0, b"", 122);
    message(c"123456789012345678901234567890123456789", 0, b"123456789012345678901234567890123456789", 7);
    let mut made = [0; 200];
    let place = made.as_mut_ptr();
    // SAFETY: every pointer is valid during its call, and the block is given back once.
    unsafe {
        let (null, none) = (core::ptr::null(), core::ptr::null());
        // The words are not the same as in Windows, but a text comes for the same errors.
        for code in [2, 5, 112, 0x8007_0002, 0x8000_4005] {
            let size = FormatMessageA(0x1000, null, code, 0x400, place, 200, none) as usize;
            check("text of an error", size > 4 && made.get(size - 2..=size) == Some(b"\r\n\0"));
        }
        check_error("unknown error", FormatMessageA(0x1000, null, 99_999, 0, place, 200, none) == 0, 317);
        check_error("message of no library", FormatMessageA(0xA00, null, 2, 0, place, 200, none) == 0, 1812);
        check_error("message of nowhere", FormatMessageA(0, null, 2, 0, place, 200, none) == 0, 87);
        let mut block = 0u32;
        let size = FormatMessageA(0x1100, null, 2, 0x400, (&raw mut block).cast(), 0, none);
        check("text in a new block", size > 4 && block != 0 && *((block + size) as *const u8) == 0);
        check("block given back", LocalFree(block) == 0);
        // The values may also come as a list that starts somewhere else.
        let values = [c"one".as_ptr() as u32];
        let list = values.as_ptr() as u32;
        let size = FormatMessageA(0x400, c"[%1]".as_ptr(), 0, 0, place, 200, &list);
        check("list of values", size == 5 && made.starts_with(b"[one]\0"));
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    signed(c"  -42abc", 10, -42, 5, 0);
    signed(c"+7", 10, 7, 2, 0);
    signed(c"0x1Fz", 0, 31, 4, 0);
    signed(c"0x1Fz", 16, 31, 4, 0);
    signed(c"0x1F", 10, 0, 1, 0);
    signed(c"0178", 0, 15, 3, 0);
    signed(c"zZ", 36, 35 * 36 + 35, 2, 0);
    signed(c"102", 2, 2, 2, 0);
    signed(c"", 10, 0, 0, 0);
    signed(c"  -", 10, 0, 0, 0);
    signed(c"abc", 10, 0, 0, 0);
    signed(c"2147483647", 10, i32::MAX, 10, 0);
    signed(c"2147483648", 10, i32::MAX, 10, ERANGE);
    signed(c"-2147483648", 10, i32::MIN, 11, 0);
    signed(c"-2147483649", 10, i32::MIN, 11, ERANGE);
    signed(c"99999999999999999999999;", 10, i32::MAX, 23, ERANGE);
    unsigned(c"4294967295", 10, u32::MAX, 10, 0);
    unsigned(c"4294967296", 10, u32::MAX, 10, ERANGE);
    unsigned(c"-1", 10, u32::MAX, 2, 0);
    unsigned(c"FFfffFFF,", 16, u32::MAX, 8, 0);
    unsigned(c"99999999999999999999999", 10, u32::MAX, 23, ERANGE);
    messages();
    // SAFETY: every pointer is valid during its call.
    unsafe {
        check("strtol without an end", strtol(c"12".as_ptr(), null_mut(), 10) == 12);

        let text = c"one, two";
        check("strpbrk", strpbrk(text.as_ptr(), c" ,".as_ptr()) == text.as_ptr().add(3));
        check("strpbrk, none", strpbrk(text.as_ptr(), c"xyz".as_ptr()).is_null());
        check("strpbrk, of nothing", strpbrk(text.as_ptr(), c"".as_ptr()).is_null());
        check("strpbrk, in nothing", strpbrk(c"".as_ptr(), c"a".as_ptr()).is_null());

        // The compiler knows `wcslen` by its name.
        let library = LoadLibraryA(c"crtdll.dll".as_ptr());
        let wcslen: extern "C" fn(*const u16) -> u32 =
            core::mem::transmute(GetProcAddress(library, c"wcslen".as_ptr()));
        check("wcslen", wcslen([0x41u16, 0x100, 0x3042, 0, 0x42, 0].as_ptr()) == 3 && wcslen([0u16].as_ptr()) == 0);

        let mut line = [b'#'; 40];
        let values = [-5i32 as u32, 0xAB, c"end".as_ptr() as u32, u32::from(b'!')];
        let size = vsprintf(line.as_mut_ptr(), c"%4d|%04X|%-5s|%c%%".as_ptr(), values.as_ptr());
        check("vsprintf", size == 18 && line[..20] == *b"  -5|00AB|end  |!%\0#");

        const CURRENT_USER: u32 = 0x8000_0001;
        let mut key = 0;
        check("key", RegCreateKeyA(CURRENT_USER, c"Software\\WinTuxTest".as_ptr(), &mut key) == 0);
        check("value", RegSetValueExA(key, c"Name".as_ptr(), 0, 1, b"x\0".as_ptr(), 2) == 0);
        check("other value", RegSetValueExA(key, c"Other".as_ptr(), 0, 1, b"y\0".as_ptr(), 2) == 0);
        check("delete, in any case", RegDeleteValueA(key, c"NAME".as_ptr()) == 0);
        check("delete again", RegDeleteValueA(key, c"Name".as_ptr()) == 2);
        let read = |name: &CStr| RegQueryValueExA(key, name.as_ptr(), 0, null_mut(), null_mut(), null_mut());
        check("only that one", read(c"Name") == 2 && read(c"Other") == 0);
        check("delete the last", RegDeleteValueA(key, c"Other".as_ptr()) == 0);
        RegCloseKey(key);
        check("delete in no key", RegDeleteValueA(0x1234_5678, c"Name".as_ptr()) == 6);

        let region = CreateRectRgn(10, 20, 30, 40);
        let inside = |rect: [i32; 4]| RectInRegion(region, &rect) != 0;
        check("rect inside", inside([15, 25, 16, 26]) && inside([0, 0, 11, 21]) && inside([29, 39, 90, 90]));
        check("rect beside", !inside([0, 0, 10, 40]) && !inside([30, 20, 50, 40]) && !inside([10, 40, 30, 60]));
        check("rect the other way", inside([16, 26, 15, 25]));
        check("rect in no region", RectInRegion(0, &[0, 0, 9, 9]) == 0);

        let context = CreateCompatibleDC(0);
        let is = |kind: u32, object: u32| GetCurrentObject(context, kind) == object;
        check("first objects", is(1, GetStockObject(7)) && is(2, GetStockObject(0)) && is(6, GetStockObject(13)));
        check("first palette", is(5, GetStockObject(15)));
        let (pen, brush, bitmap) = (CreatePen(0, 1, 0xFF), CreateSolidBrush(0xFF), CreateBitmap(8, 8, 1, 1, 0));
        let old_bitmap = SelectObject(context, bitmap);
        check("chosen bitmap", old_bitmap != 0 && is(7, bitmap));
        SelectObject(context, old_bitmap);
        check("old bitmap", is(7, old_bitmap));
        SelectObject(context, pen);
        SelectObject(context, brush);
        check("chosen objects", is(1, pen) && is(2, brush));
        check("object of no context", GetCurrentObject(0, 1) == 0);

        let class = c"Exact".as_ptr();
        let procedure = DefWindowProcA as unsafe extern "stdcall" fn(_, _, _, _) -> _ as u32;
        check("class", RegisterClassA(&[0, procedure, 0, 0, 0, 0, 0, 0, 0, class as u32]) != 0);
        let window = CreateWindowExA(0, class, c"Hello".as_ptr(), 0, 0, 0, 50, 50, 0, 0, 0, 0);
        check("text length", window != 0 && GetWindowTextLengthA(window) == 5);
        SetWindowTextA(window, c"".as_ptr());
        check("text length of nothing", GetWindowTextLengthA(window) == 0);
        check("text length of no window", GetWindowTextLengthA(7) == 0);
    }
    print(b"ok");
    finish(0)
}
