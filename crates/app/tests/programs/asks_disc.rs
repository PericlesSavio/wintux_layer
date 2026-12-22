//! Looks in the registry for where its installer said that the disc is, and asks for it when it is not there.

#![no_std]
#![no_main]

mod windows;
use windows::*;

#[link(name = "advapi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn RegOpenKeyExA(parent: u32, name: *const i8, options: u32, access: u32, to: *mut u32) -> u32;
    fn RegQueryValueExA(key: u32, name: *const i8, reserved: u32, kind: *mut u32, data: *mut u8, size: *mut u32)
    -> u32;
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn MessageBoxA(window: u32, text: *const i8, title: *const i8, kind: u32) -> i32;
}

const RETRY_CANCEL: u32 = 5;
const RETRY: i32 = 4;

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        loop {
            let mut key = 0;
            let name = c"Software\\Maker\\Game\\Paths".as_ptr();
            if RegOpenKeyExA(0x8000_0002, name, 0, 1, &mut key) == 0 {
                let (mut kind, mut data, mut size) = (0, [0; 8], 8);
                let found = RegQueryValueExA(key, c"SourceDir".as_ptr(), 0, &mut kind, data.as_mut_ptr(), &mut size);
                check("path", found == 0 && data[..4] == *b"D:\\\0");
                print(b"found");
                break;
            }
            if MessageBoxA(0, c"Insert the CD".as_ptr(), c"Game".as_ptr(), RETRY_CANCEL) != RETRY {
                print(b"gave up");
                break;
            }
        }
    }
    finish(0)
}
