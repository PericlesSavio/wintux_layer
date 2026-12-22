//! Reads and changes its choices in `.ini` files, as Revenant does with `Revenant.ini`.

#![no_std]
#![no_main]

mod windows;
use windows::*;

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GetPrivateProfileIntA(section: *const i8, name: *const i8, usual: u32, file: *const i8) -> u32;
    fn GetPrivateProfileStringA(
        section: *const i8,
        name: *const i8,
        usual: *const i8,
        to: *mut u8,
        size: u32,
        file: *const i8,
    ) -> u32;
    fn GetProfileStringA(section: *const i8, name: *const i8, usual: *const i8, to: *mut u8, size: u32) -> u32;
    fn WritePrivateProfileStringA(section: *const i8, name: *const i8, value: *const i8, file: *const i8) -> i32;
}

const GAME: *const i8 = c".\\Game.ini".as_ptr();
const ALONE: *const i8 = c"Alone.ini".as_ptr();

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during the call that receives it.
    unsafe {
        let display = c"display".as_ptr();
        check("number", GetPrivateProfileIntA(display, c"WIDTH".as_ptr(), 1, GAME) == 640);
        check("no number", GetPrivateProfileIntA(display, c"Depth".as_ptr(), 16, GAME) == 16);
        let mut text = [0xFFu8; 32];
        let size =
            GetPrivateProfileStringA(c"Paths".as_ptr(), c"Movies".as_ptr(), c"".as_ptr(), text.as_mut_ptr(), 32, GAME);
        check("without quotes", size == 8 && &text[..9] == b".\\Movies\0");
        let size =
            GetPrivateProfileStringA(display, c"Mode".as_ptr(), c"Usual  ".as_ptr(), text.as_mut_ptr(), 32, GAME);
        check("usual", size == 5 && &text[..6] == b"Usual\0");
        let size =
            GetPrivateProfileStringA(c"Paths".as_ptr(), c"Movies".as_ptr(), c"".as_ptr(), text.as_mut_ptr(), 4, GAME);
        check("cut", size == 3 && &text[..4] == b".\\M\0");
        let size =
            GetPrivateProfileStringA(core::ptr::null(), core::ptr::null(), c"".as_ptr(), text.as_mut_ptr(), 32, GAME);
        check("sections", size == 14 && &text[..15] == b"Display\0Paths\0\0");
        let size = GetPrivateProfileStringA(display, core::ptr::null(), c"".as_ptr(), text.as_mut_ptr(), 32, GAME);
        check("names", size == 6 && &text[..7] == b"Width\0\0");
        let size = GetProfileStringA(c"Game".as_ptr(), c"Mode".as_ptr(), c"Usual".as_ptr(), text.as_mut_ptr(), 32);
        check("no WIN.INI", size == 5 && &text[..6] == b"Usual\0");
        check("change", WritePrivateProfileStringA(display, c"Height".as_ptr(), c"480".as_ptr(), GAME) == 1);
        check("remove", WritePrivateProfileStringA(c"Paths".as_ptr(), core::ptr::null(), core::ptr::null(), GAME) == 1);
        check("alone", WritePrivateProfileStringA(c"Sound".as_ptr(), c"Volume".as_ptr(), c"0x10".as_ptr(), ALONE) == 1);
        check("read again", GetPrivateProfileIntA(c"Sound".as_ptr(), c"Volume".as_ptr(), 0, ALONE) == 16);
    }
    print(b"ok");
    finish(0)
}
