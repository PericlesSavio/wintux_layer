//! Shows a dialog box that it carries, as games do when their disc is missing.

#![no_std]
#![no_main]

mod windows;
use core::ptr::null;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows::*;

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DialogBoxParamA(module: u32, name: *const i8, owner: u32, procedure: u32, parameter: u32) -> i32;
    fn CheckRadioButton(dialog: u32, first: i32, last: i32, marked: i32) -> i32;
    fn EnableWindow(window: u32, is_enabled: i32) -> i32;
    fn EndDialog(dialog: u32, result: i32) -> i32;
    fn GetClientRect(window: u32, to: *mut [i32; 4]) -> i32;
    fn GetDlgItem(dialog: u32, item: i32) -> u32;
    fn GetWindowRect(window: u32, to: *mut [i32; 4]) -> i32;
    fn SendDlgItemMessageA(dialog: u32, item: i32, number: u32, first: u32, second: *const i8) -> u32;
    fn SetDlgItemTextA(dialog: u32, item: i32, text: *const i8) -> i32;
    fn SetWindowTextA(window: u32, text: *const i8) -> i32;
    fn SetWindowPos(window: u32, after: u32, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
}

/// How many times the box started.
static STARTED: AtomicU32 = AtomicU32::new(0);

/// A list of the box, which starts empty each time that the box opens.
unsafe fn list(dialog: u32) {
    const NONE: u32 = u32::MAX;
    // SAFETY: the texts are valid during each call.
    unsafe {
        let ask = |number, first, text| SendDlgItemMessageA(dialog, 1002, number, first, text);
        check("empty", ask(0x18B, 0, null()) == 0 && ask(0x188, 0, null()) == NONE);
        check("first", ask(0x180, 0, c"800x600".as_ptr()) == 0);
        check("sorted", ask(0x180, 0, c"640x480".as_ptr()) == 0 && ask(0x18B, 0, null()) == 2);
        check("none starts so", ask(0x18C, NONE, c"320".as_ptr()) == NONE && ask(0x188, 0, null()) == NONE);
        check("chosen by its text", ask(0x18C, NONE, c"800".as_ptr()) == 1 && ask(0x188, 0, null()) == 1);
        check("in the focus", ask(0x19F, 0, null()) == 1);
        check("chosen", ask(0x186, 0, null()) == 0 && ask(0x188, 0, null()) == 0);
    }
}

extern "stdcall" fn procedure(dialog: u32, number: u32, first: u32, second: u32) -> i32 {
    // SAFETY: the pointers are valid during each call.
    unsafe {
        match number {
            0x110 => {
                check("parameter", second == 77);
                STARTED.fetch_add(1, Relaxed);
                check("item", SetDlgItemTextA(dialog, 1000, c"DISC.DAT".as_ptr()) == 1);
                check("no item", SetDlgItemTextA(dialog, 1001, c"x".as_ptr()) == 0);
                let mut place = [0; 4];
                check("place", GetWindowRect(dialog, &mut place) == 1 && place[2] > 0 && place[3] > 0);
                let mut inside = [0; 4];
                check("inside", GetClientRect(dialog, &mut inside) == 1 && inside == place);
                let text = GetDlgItem(dialog, 1000);
                check("text of an item", text != 0 && SetWindowTextA(text, c"DISC.DAT".as_ptr()) == 1);
                check("enabled", EnableWindow(text, 0) == 0);
                check_error("no item to take", GetDlgItem(dialog, 1001) == 0, 1421);
                check("marks", CheckRadioButton(dialog, 1, 2, 1) == 1 && CheckRadioButton(0x1234, 1, 2, 1) == 0);
                list(dialog);
                check("middle", SetWindowPos(dialog, 0, 10, 10, 0, 0, 5) == 1);
                1
            }
            // The button, with 100 more, so that the answer is told apart from it.
            0x111 => EndDialog(dialog, (first & 0xFFFF) as i32 + 100),
            _ => 0,
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        let name = core::ptr::without_provenance(5);
        let show = || DialogBoxParamA(0, name, 0, procedure as *const () as u32, 77);
        // Without a screen, the default button the first time, and the one that cancels after that.
        check("default", show() == 101);
        check("cancel", show() == 102 && STARTED.load(Relaxed) == 2);
        let missing = core::ptr::without_provenance(6);
        check("missing", DialogBoxParamA(0, missing, 0, procedure as *const () as u32, 77) == -1);
    }
    print(b"ok");
    finish(0)
}
