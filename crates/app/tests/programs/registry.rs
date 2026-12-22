//! Counts its sessions in the registry, as Age of Empires keeps the number of the file of its player there.

#![no_std]
#![no_main]

mod windows;
use windows::*;

#[link(name = "advapi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn RegCreateKeyExA(
        parent: u32,
        name: *const i8,
        reserved: u32,
        class: u32,
        options: u32,
        access: u32,
        security: u32,
        to: *mut u32,
        disposition: *mut u32,
    ) -> u32;
    fn RegQueryValueExA(
        key: u32,
        name: *const i8,
        reserved: u32,
        kind: *mut u32,
        data: *mut u32,
        size: *mut u32,
    ) -> u32;
    fn RegSetValueExA(key: u32, name: *const i8, reserved: u32, kind: u32, data: *const u32, size: u32) -> u32;
}

const NUMBER: u32 = 4;

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during the call that receives it.
    unsafe {
        let (mut key, mut disposition) = (0, 0);
        let name = c"Software\\Maker\\Game".as_ptr();
        check("key", RegCreateKeyExA(0x8000_0002, name, 0, 0, 0, 0, 0, &mut key, &mut disposition) == 0);
        let (mut kind, mut count, mut size) = (0, 0, 4);
        let found = RegQueryValueExA(key, c"Sessions".as_ptr(), 0, &mut kind, &mut count, &mut size) == 0;
        check("new key", found == (disposition == 2));
        check("a number", !found || kind == NUMBER && size == 4);
        count += 1;
        check("set", RegSetValueExA(key, c"Sessions".as_ptr(), 0, NUMBER, &count, 4) == 0);
        print(&[b'0' + count as u8]);
    }
    finish(0)
}
