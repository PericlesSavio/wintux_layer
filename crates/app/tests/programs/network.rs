//! Finds the network down, as Nox does, and asks for other things that are not there: another copy of itself, and a
//! way to write the languages of Asia.

#![no_std]
#![no_main]

mod windows;
use core::ptr::null;
use windows::*;

// The programs of the time ask for these by their numbers.
#[link(name = "wsock32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    #[link_ordinal(2)]
    fn bind(socket: u32, name: u32, size: u32) -> u32;
    #[link_ordinal(8)]
    fn htonl(number: u32) -> u32;
    #[link_ordinal(9)]
    fn htons(number: u32) -> u32;
    #[link_ordinal(10)]
    fn inet_addr(text: *const i8) -> u32;
    #[link_ordinal(11)]
    fn inet_ntoa(address: u32) -> *const [u8; 10];
    #[link_ordinal(23)]
    fn socket(family: u32, kind: u32, protocol: u32) -> u32;
    #[link_ordinal(52)]
    fn gethostbyname(name: *const i8) -> u32;
    #[link_ordinal(57)]
    fn gethostname(to: *mut u8, size: u32) -> u32;
    #[link_ordinal(101)]
    fn WSAAsyncSelect(socket: u32, window: u32, message: u32, events: i32) -> u32;
    #[link_ordinal(111)]
    fn WSAGetLastError() -> u32;
    #[link_ordinal(115)]
    fn WSAStartup(version: u32, to: *mut [u8; 400]) -> u32;
}

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CompareFileTime(first: *const [u32; 2], second: *const [u32; 2]) -> i32;
    fn IsDBCSLeadByte(byte: u32) -> i32;
    fn OpenMutexA(access: u32, is_inherited: i32, name: *const i8) -> u32;
    fn OpenSemaphoreA(access: u32, is_inherited: i32, name: *const i8) -> u32;
    fn SetProcessWorkingSetSize(process: u32, least: u32, most: u32) -> i32;
    fn SetVolumeLabelA(root: *const i8, label: *const i8) -> i32;
    fn SystemTimeToFileTime(from: *const [u16; 8], to: *mut [u32; 2]) -> i32;
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GetKeyboardLayout(thread: u32) -> u32;
    fn GetKeyboardLayoutList(count: u32, to: *mut u32) -> u32;
}

#[link(name = "gdi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CreateICA(driver: *const i8, device: u32, port: u32, settings: u32) -> u32;
    fn DeleteDC(context: u32) -> i32;
    fn GetDeviceCaps(context: u32, index: i32) -> i32;
}

#[link(name = "imm32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn ImmCreateContext() -> u32;
    fn ImmGetCompositionStringA(context: u32, what: u32, to: u32, size: u32) -> u32;
}

const FAILED: u32 = u32::MAX;

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        check("prepare", WSAStartup(0x101, &mut [0; 400]) == 0);
        check("no socket", socket(2, 2, 17) == FAILED && WSAGetLastError() == 10050);
        check("nothing to bind", bind(FAILED, 0, 0) == FAILED && WSAGetLastError() == 10038);
        check("nothing to tell", WSAAsyncSelect(FAILED, 0, 1024, 1) == FAILED && WSAGetLastError() == 10038);
        check("memory in use", SetProcessWorkingSetSize(u32::MAX, u32::MAX, u32::MAX) != 0);
        check("no computer", gethostbyname(c"example.com".as_ptr()) == 0 && WSAGetLastError() == 11001);
        let mut name = [0; 16];
        check("this one", gethostname(name.as_mut_ptr(), 16) == 0 && name[..10] == *b"localhost\0");
        check("no room for the name", gethostname(name.as_mut_ptr(), 4) == FAILED);
        check("highest byte first", htonl(0x0102_0304) == 0x0403_0201 && htons(0x55_0102) == 0x0201);
        check("address", inet_addr(c"127.0.0.1".as_ptr()) == 0x0100_007F && inet_addr(c"nox".as_ptr()) == FAILED);
        check("its text", inet_ntoa(0x0100_007F).read() == *b"127.0.0.1\0");

        check_error("no other copy", OpenMutexA(0x1F_0001, 0, c"Nox".as_ptr()) == 0, 2);
        check_error("no semaphore", OpenSemaphoreA(0x1F_0003, 0, c"Nox".as_ptr()) == 0, 2);
        check_error("the disc keeps its name", SetVolumeLabelA(c"C:\\".as_ptr(), null()) == 0, 5);
        check("one byte for each character", IsDBCSLeadByte(0x81) == 0);
        let (mut first, mut second) = ([0; 2], [0; 2]);
        // The first moment of 1970, which has a known number.
        check("date", SystemTimeToFileTime(&[1970, 1, 0, 1, 0, 0, 0, 0], &mut first) != 0);
        check("its number", first == [0xD53E_8000, 0x019D_B1DE]);
        check("later", SystemTimeToFileTime(&[1970, 1, 0, 1, 0, 0, 0, 1], &mut second) != 0);
        check("one millisecond", second[0] - first[0] == 10_000);
        let compared = [(&first, &second), (&second, &first), (&first, &first)].map(|(a, b)| CompareFileTime(a, b));
        check("order", compared == [-1, 1, 0]);
        check_error("no such date", SystemTimeToFileTime(&[1999, 2, 0, 29, 0, 0, 0, 0], &mut second) == 0, 87);

        let layout = GetKeyboardLayout(0);
        let mut listed = 0;
        check("keyboard", layout != 0 && layout >> 16 == layout & 0xFFFF);
        check("only one", GetKeyboardLayoutList(0, &mut 0) == 1 && GetKeyboardLayoutList(1, &mut listed) == 1);
        check("the same", listed == layout);
        let context = CreateICA(c"DISPLAY".as_ptr(), 0, 0, 0);
        check("about the screen", context != 0 && GetDeviceCaps(context, 14) == 1 && DeleteDC(context) != 0);
        check("no writing of Asia", ImmCreateContext() == 0 && ImmGetCompositionStringA(0, 8, 0, 0) == 0);
    }
    print(b"ok");
    finish(0)
}
