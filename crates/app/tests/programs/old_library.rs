//! Functions of the old library of C, `crtdll.dll`, memory with a name, and small functions, as Restricted Area uses
//! them.

#![no_std]
#![no_main]

mod windows;
use core::mem::transmute;
use core::ptr::null;
use windows::*;

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn OpenFileMappingA(access: u32, is_inherited: i32, name: *const i8) -> u32;
    fn SetEnvironmentVariableA(name: *const i8, value: *const i8) -> i32;
    fn DeviceIoControl(
        device: u32,
        code: u32,
        from: u32,
        from_size: u32,
        to: u32,
        to_size: u32,
        count: u32,
        overlapped: u32,
    ) -> i32;
}

#[link(name = "advapi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn RegCreateKeyA(parent: u32, name: *const i8, to: *mut u32) -> u32;
    fn RegEnumKeyA(key: u32, index: u32, to: *mut u8, size: u32) -> u32;
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CharLowerBuffA(text: *mut u8, size: u32) -> u32;
    fn CharUpperBuffA(text: *mut u8, size: u32) -> u32;
    fn CreateAcceleratorTableA(list: *const [u16; 3], count: i32) -> u32;
    fn DestroyAcceleratorTable(table: u32) -> i32;
    fn EnumWindows(function: extern "stdcall" fn(u32, u32) -> i32, user: u32) -> i32;
}

#[link(name = "gdi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CreateBrushIndirect(brush: *const [u32; 3]) -> u32;
}

#[link(name = "shell32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn ShellExecuteExA(info: *mut [u32; 15]) -> i32;
}

#[link(name = "msacm32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn acmFormatSuggest(driver: u32, from: *const [u16; 16], to: *mut [u16; 9], size: u32, chosen: u32) -> u32;
}

#[link(name = "wsock32", kind = "raw-dylib")]
unsafe extern "stdcall" {
    #[link_ordinal(151)]
    fn is_in_set(socket: u32, set: *const [u32; 3]) -> i32;
}

extern "stdcall" fn window(_window: u32, _user: u32) -> i32 {
    check("no windows", false);
    1
}

/// Finds a function, as the linker takes the first `_` away from the names.
unsafe fn find(library: u32, name: &core::ffi::CStr) -> u32 {
    // SAFETY: the name ends with a zero.
    let found = unsafe { GetProcAddress(library, name.as_ptr()) };
    if found == 0 {
        print(name.to_bytes());
        finish(1);
    }
    found
}

/// SAFETY: the types are the ones of the headers of C.
unsafe fn files_and_time(library: u32) {
    const CREATE: u32 = 0x8000 | 0x100 | 0x200 | 2;
    unsafe {
        let open: extern "C" fn(*const i8, u32, u32) -> i32 = transmute(find(library, c"_open"));
        let read: extern "C" fn(i32, *mut u8, u32) -> i32 = transmute(find(library, c"_read"));
        let write: extern "C" fn(i32, *const u8, u32) -> i32 = transmute(find(library, c"_write"));
        let seek: extern "C" fn(i32, i32, u32) -> i32 = transmute(find(library, c"_lseek"));
        let status: extern "C" fn(i32, *mut [u32; 9]) -> i32 = transmute(find(library, c"_fstat"));
        let close: extern "C" fn(i32) -> i32 = transmute(find(library, c"_close"));
        check("none", open(c"none.dat".as_ptr(), 0x8000, 0) == -1);
        let file = open(c"some.dat".as_ptr(), CREATE, 0o600);
        check("written", file != -1 && write(file, b"hello".as_ptr(), 5) == 5);
        let mut data = [0; 5];
        check("read", seek(file, 1, 0) == 1 && read(file, data.as_mut_ptr(), 5) == 4 && data == *b"ello\0");
        let mut about = [0; 9];
        check("status", seek(file, 2, 0) == 2 && status(file, &mut about) == 0 && about[5] == 5);
        check("same place", seek(file, 0, 1) == 2 && close(file) == 0 && close(file) == -1);

        let environment: extern "C" fn(*const i8) -> *const u8 = transmute(find(library, c"getenv"));
        let name = c"SOME".as_ptr();
        check("no variable", environment(name).is_null() && SetEnvironmentVariableA(name, c"x1".as_ptr()) != 0);
        let value = environment(name);
        check("variable", !value.is_null() && value.cast::<[u8; 3]>().read() == *b"x1\0" && environment(name) == value);

        // The clock of the tests is three hours behind.
        let local: extern "C" fn(*const u32) -> *const [u32; 9] = transmute(find(library, c"localtime"));
        let make: extern "C" fn(*mut [u32; 9]) -> u32 = transmute(find(library, c"mktime"));
        check("the start", local(&0).read() == [0, 0, 21, 31, 11, 69, 3, 364, 0]);
        let mut date = local(&951_782_400).read();
        check("a date", date == [0, 0, 21, 28, 1, 100, 1, 58, 0]);
        date[6..8].copy_from_slice(&[9, 9]);
        check("and back", make(&mut date) == 951_782_400 && date[6..8] == [1, 58]);

        let is_nan: extern "C" fn(u32, u32) -> i32 = transmute(find(library, c"_isnan"));
        check("not a number", is_nan(1, 0x7FF0_0000) == 1 && is_nan(0, 0x7FF0_0000) == 0);
        let is_of_kind: extern "C" fn(i32, u32) -> u32 = transmute(find(library, c"_isctype"));
        check("kinds", [is_of_kind(65, 0x81), is_of_kind(32, 8), is_of_kind(-1, 0xFF)] == [0x81, 8, 0]);
        let print_some: extern "C" fn(*mut u8, u32, *const i8, *const u32) -> i32 =
            transmute(find(library, c"_vsnprintf"));
        let (mut line, number) = ([7; 4], 1234);
        let model = c"%d".as_ptr();
        check("cut", print_some(line.as_mut_ptr(), 3, model, &number) == -1 && line == [b'1', b'2', b'3', 7]);
        check("no zero", print_some(line.as_mut_ptr(), 4, model, &number) == 4 && line == *b"1234");
    }
}

/// SAFETY: only memory that was given by Windows is used.
unsafe fn memory() {
    const NO_FILE: u32 = u32::MAX;
    const FOR_WRITING: u32 = 4;
    const WRITE: u32 = 2;
    unsafe {
        let name = c"Some memory".as_ptr();
        check_error("not yet", OpenFileMappingA(WRITE, 0, name) == 0, 2);
        let first = CreateFileMappingA(NO_FILE, 0, FOR_WRITING, 0, 100, name as u32);
        check("new", first != 0 && GetLastError() == 0);
        let second = CreateFileMappingA(NO_FILE, 0, FOR_WRITING, 0, 100, name as u32);
        check_error("the same", second != 0 && second != first, 183);
        let [a, b] = [first, second].map(|memory| MapViewOfFile(memory, WRITE, 0, 0, 100) as *mut u32);
        check("views", !a.is_null() && !b.is_null() && a.read_volatile() == 0);
        a.write_volatile(5);
        check("shared", b.read_volatile() == 5);
        check("one less", UnmapViewOfFile(a as u32) != 0 && CloseHandle(first) != 0 && CloseHandle(second) != 0);
        check("still there", b.read_volatile() == 5 && UnmapViewOfFile(b as u32) != 0);
        check("no more", UnmapViewOfFile(b as u32) == 0 && OpenFileMappingA(WRITE, 0, name) == 0);
    }
}

/// SAFETY: every pointer is valid during its call.
unsafe fn small_functions() {
    const CURRENT_USER: u32 = 0x8000_0001;
    unsafe {
        let (mut key, mut other) = (0, 0);
        check("key", RegCreateKeyA(CURRENT_USER, c"Some".as_ptr(), &mut key) == 0);
        check("inside", RegCreateKeyA(key, c"one\\two".as_ptr(), &mut other) == 0);
        let mut name = [7; 5];
        check("its name", RegEnumKeyA(key, 0, name.as_mut_ptr(), 5) == 0 && name == *b"one\0\x07");
        check(
            "no room, no more",
            [(0, 3), (1, 5)].map(|(at, size)| RegEnumKeyA(key, at, name.as_mut_ptr(), size)) == [234, 259],
        );
        let mut letters = *b"ABCD";
        check("lowercase", CharLowerBuffA(letters.as_mut_ptr(), 3) == 3 && letters == *b"abcD");
        check("uppercase", CharUpperBuffA(letters.as_mut_ptr(), 2) == 2 && letters == *b"ABcD");
        let table = CreateAcceleratorTableA(&[1, 0x70, 100], 1);
        check("shortcuts", table != 0 && DestroyAcceleratorTable(table) != 0);
        check("empty", CreateAcceleratorTableA(null(), 0) == 0);
        check("windows", EnumWindows(window, 0) != 0);
        check("brush", CreateBrushIndirect(&[0, 0xFF, 0]) != 0);
        let mut info = [0; 15];
        info[..5].copy_from_slice(&[60, 0, 0, 0, c"page.html".as_ptr() as u32]);
        check_error("no browser", ShellExecuteExA(&mut info) == 0 && info[8] <= 32, 1155);
        check_error("no disc", DeviceIoControl(0, 0x24000, 0, 0, 0, 0, 0, 0) == 0, 50);
        // An ADPCM of Microsoft with one side, at 22050.
        let from = [2, 1, 22_050, 0, 11_155, 0, 512, 4, 32, 1012, 7, 256, 0, 512, 0xFF00, 0];
        let mut plain = [0; 9];
        check("plain sound", acmFormatSuggest(0, &from, &mut plain, 18, 0) == 0);
        check("its format", plain[..8] == [1, 1, 22_050, 0, 44_100, 0, 2, 16]);
        check("sets", [7, 9].map(|socket| is_in_set(socket, &[2, 5, 7])) == [1, 0]);
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: each one says why.
    unsafe {
        files_and_time(LoadLibraryA(c"crtdll.dll".as_ptr()));
        memory();
        small_functions();
    }
    print(b"ok");
    finish(0)
}
