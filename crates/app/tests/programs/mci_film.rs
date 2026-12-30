//! Plays a film with the commands of MCI, as Atria II does: by the name of the player, with any name of file.

#![no_std]
#![no_main]

mod windows;
use windows::*;

#[link(name = "winmm", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn mciSendCommandA(device: u32, message: u32, flags: u32, parameters: *mut u32) -> u32;
}

const OPEN: u32 = 0x0803;
const CLOSE: u32 = 0x0804;
const PLAY: u32 = 0x0806;
const STATUS: u32 = 0x0814;
const WINDOW: u32 = 0x0841;
const PUT: u32 = 0x0842;
const WHERE: u32 = 0x0843;
const NOTIFY: u32 = 1;
const STATUS_ITEM: u32 = 0x100;
const NAMED: u32 = 0x1_2200;
const PLACE: u32 = 0x5_0000;
const HANDLE: u32 = 0x1_0000;
const SOURCE: u32 = 0x2_0000;
const DESTINATION: u32 = 0x4_0000;

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: the parameters have the sizes that `mmsystem.h` and `digitalv.h` say.
    unsafe {
        let mut open = [0, 0, c"AVIVideo".as_ptr() as u32, c"film.jad".as_ptr() as u32, 0, 0, 0];
        check("open", mciSendCommandA(0, OPEN, NAMED, open.as_mut_ptr()) == 0);
        let device = open[1];
        // The place of the film, before and after the game chooses it, and the window that it gives.
        let place = |which: u32| {
            let mut asked = [0; 5];
            check("where", mciSendCommandA(device, WHERE, which, asked.as_mut_ptr()) == 0);
            asked
        };
        check("whole", place(SOURCE) == [0, 0, 0, 16, 16] && place(DESTINATION) == [0, 0, 0, 16, 16]);
        check("window", mciSendCommandA(device, WINDOW, HANDLE | NOTIFY, [0, 0x4321, 0, 0].as_mut_ptr()) == 0);
        check("place", mciSendCommandA(device, PUT, PLACE, [0, 0, 0, 640, 480].as_mut_ptr()) == 0);
        let status = |item: u32| {
            let mut asked = [0, 0, item, 0];
            check("status", mciSendCommandA(device, STATUS, STATUS_ITEM, asked.as_mut_ptr()) == 0);
            asked[1]
        };
        check("places", place(SOURCE) == [0, 0, 0, 16, 16] && place(DESTINATION) == [0, 0, 0, 640, 480]);
        check("same window", status(0x4001) == 0x4321);
        let (length, position) = (1, 2);
        check("length", status(length) == 3 && status(position) == 0);
        // The window to tell does not exist.
        check("play", mciSendCommandA(device, PLAY, NOTIFY, [0x1234].as_mut_ptr()) == 0);
        let mut turns = 0;
        while status(position) < 3 && turns < 1000 {
            Sleep(10);
            turns += 1;
        }
        check("end", turns < 1000);
        check("close", mciSendCommandA(device, CLOSE, 0, core::ptr::null_mut()) == 0);
    }
    print(b"ok");
    finish(0)
}
