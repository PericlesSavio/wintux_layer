//! Plays a MIDI song with the sequencer, as Age of Empires does, and waits for the end of it.

#![no_std]
#![no_main]

mod windows;
use core::ptr::null;
use windows::*;

#[link(name = "winmm", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn mciSendCommandA(device: u32, message: u32, flags: u32, parameters: *mut u32) -> u32;
}

const OPEN: u32 = 0x0803;
const CLOSE: u32 = 0x0804;
const PLAY: u32 = 0x0806;
const SEEK: u32 = 0x0807;
const STOP: u32 = 0x0808;
const SET: u32 = 0x080D;
const STATUS: u32 = 0x0814;
const NOTIFY: u32 = 0x1;
const WAIT: u32 = 0x2;
const FROM: u32 = 0x4;
const SEEK_TO_START: u32 = 0x100;
const STATUS_ITEM: u32 = 0x100;
const OPEN_ELEMENT: u32 = 0x200;
const TIME_FORMAT: u32 = 0x400;
const OPEN_TYPE: u32 = 0x2000;
const OPEN_TYPE_ID: u32 = 0x1000;
const SEQUENCER: u32 = 0x20B;
const LENGTH: u32 = 1;
const POSITION: u32 = 2;
const MODE: u32 = 4;
const MODE_STOP: u32 = 525;
const MODE_PLAY: u32 = 526;
const MM_MCINOTIFY: u32 = 0x3B9;

/// Waits for the message that tells the end of the song, and returns how it ended.
fn ended(window: u32) -> u32 {
    let mut message = [0; 7];
    // SAFETY: the message is written in the array.
    while unsafe { GetMessageA(&mut message, 0, 0, 0) } > 0 {
        if message[1] == MM_MCINOTIFY {
            check("of the window and the device", message[0] == window && message[3] == 2);
            return message[2];
        }
    }
    0
}

/// A state of the sequencer.
fn status(device: u32, item: u32) -> u32 {
    let mut status = [0, 0, item, 0];
    // SAFETY: the parameters are valid during the call.
    let error = unsafe { mciSendCommandA(device, STATUS, STATUS_ITEM | WAIT, status.as_mut_ptr()) };
    if error == 0 { status[1] } else { u32::MAX }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during the call that receives it.
    unsafe {
        let class = [0, DefWindowProcA as *const () as u32, 0, 0, 0, 0, 0, 0, 0, c"Game".as_ptr() as u32];
        let atom = RegisterClassA(&class);
        let window = CreateWindowExA(0, atom as usize as *const i8, null(), 0, 0, 0, 64, 48, 0, 0, 1, 0);
        let both = OPEN_TYPE | OPEN_TYPE_ID | OPEN_ELEMENT;
        let mut open = [0, 0, SEQUENCER, c"none.mid".as_ptr() as u32, 0];
        check("no such song", mciSendCommandA(0, OPEN, both, open.as_mut_ptr()) == 266);
        open[3] = c"SONG.MID".as_ptr() as u32;
        check("open", mciSendCommandA(0, OPEN, both, open.as_mut_ptr()) == 0 && open[1] == 2);
        let device = open[1];
        let mut set = [0, 0, 0];
        check("milliseconds", mciSendCommandA(device, SET, TIME_FORMAT | WAIT, set.as_mut_ptr()) == 0);
        check("length", status(device, LENGTH) == 300 && status(device, MODE) == MODE_STOP);

        // The whole song.
        let mut play = [window, 0, 0];
        check(
            "play",
            mciSendCommandA(device, PLAY, NOTIFY, play.as_mut_ptr()) == 0 && status(device, MODE) == MODE_PLAY,
        );
        check("to the end", ended(window) == 1 && status(device, POSITION) == 300);
        // Some silence, then from the start again, until it is stopped. A note that started before a place is not
        // heard from it.
        Sleep(300);
        play[1] = 0;
        check("again", mciSendCommandA(device, PLAY, NOTIFY | FROM, play.as_mut_ptr()) == 0);
        Sleep(50);
        check("stop", mciSendCommandA(device, STOP, 0, play.as_mut_ptr()) == 0 && ended(window) == 4);
        let mut seek = [0, 0];
        check("back to the start", mciSendCommandA(device, SEEK, SEEK_TO_START, seek.as_mut_ptr()) == 0);
        check("at the start", status(device, POSITION) == 0);
        check("close", mciSendCommandA(device, CLOSE, 0, play.as_mut_ptr()) == 0);
        check("closed", mciSendCommandA(device, STOP, 0, play.as_mut_ptr()) == 257);
        Sleep(200);
        print(b"ok");
    }
    finish(0)
}
