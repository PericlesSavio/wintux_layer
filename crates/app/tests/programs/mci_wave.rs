//! Plays sounds with the commands of MCI, as the menu of Outpost 2 does: a `.wav` file, with no kind, that starts again
//! each time its end is told.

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
const STATUS: u32 = 0x0814;
const NOTIFY: u32 = 0x1;
const WAIT: u32 = 0x2;
const FROM: u32 = 0x4;
const TO: u32 = 0x8;
const SEEK_TO_START: u32 = 0x100;
const STATUS_ITEM: u32 = 0x100;
const OPEN_ELEMENT: u32 = 0x200;
const OPEN_TYPE: u32 = 0x2000;
const LENGTH: u32 = 1;
const POSITION: u32 = 2;
const MODE: u32 = 4;
const MODE_STOP: u32 = 525;
const MODE_PLAY: u32 = 526;
const MM_MCINOTIFY: u32 = 0x3B9;

/// Waits for the message that tells the end of a sound, and returns how it ended.
fn ended(window: u32, device: u32) -> u32 {
    let mut message = [0; 7];
    // SAFETY: the message is written in the array.
    while unsafe { GetMessageA(&mut message, 0, 0, 0) } > 0 {
        if message[1] == MM_MCINOTIFY {
            check("of the window and the device", message[0] == window && message[3] == device);
            return message[2];
        }
    }
    0
}

fn status(device: u32, item: u32) -> u32 {
    let mut status = [0, 0, item, 0];
    // SAFETY: the parameters are valid during the call.
    let error = unsafe { mciSendCommandA(device, STATUS, STATUS_ITEM, status.as_mut_ptr()) };
    if error == 0 { status[1] } else { u32::MAX }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during the call that receives it.
    unsafe {
        let class = [0, DefWindowProcA as *const () as u32, 0, 0, 0, 0, 0, 0, 0, c"Game".as_ptr() as u32];
        let atom = RegisterClassA(&class);
        let window = CreateWindowExA(0, atom as usize as *const i8, null(), 0, 0, 0, 64, 48, 0, 0, 1, 0);
        let mut open = [0, 0, 0, c"none.wav".as_ptr() as u32, 0];
        check("no such sound", mciSendCommandA(0, OPEN, OPEN_ELEMENT, open.as_mut_ptr()) == 266);
        open[3] = c"SONG.WAV".as_ptr() as u32;
        check("open", mciSendCommandA(0, OPEN, OPEN_ELEMENT, open.as_mut_ptr()) == 0);
        let device = open[1];
        check("length", status(device, LENGTH) == 200 && status(device, MODE) == MODE_STOP);

        // The whole sound, and again when it ends, by another device: the same file is opened before the last one closes.
        let mut play = [window, 0, 0];
        check("play", mciSendCommandA(device, PLAY, NOTIFY, play.as_mut_ptr()) == 0);
        check("plays", status(device, MODE) == MODE_PLAY && ended(window, device) == 1);
        check("at the end", status(device, POSITION) == 200 && status(device, MODE) == MODE_STOP);
        let mut other = [0, 0, c"WaveAudio".as_ptr() as u32, c"song.wav".as_ptr() as u32, 0];
        check("other", mciSendCommandA(0, OPEN, OPEN_ELEMENT | OPEN_TYPE, other.as_mut_ptr()) == 0);
        check("two devices", other[1] != device && status(other[1], POSITION) == 0);
        check("close", mciSendCommandA(device, CLOSE, WAIT, play.as_mut_ptr()) == 0);
        check("closed", mciSendCommandA(device, PLAY, 0, play.as_mut_ptr()) == 257);

        // A part of it, until its end.
        let device = other[1];
        play = [window, 50, 100];
        check("wait", mciSendCommandA(device, PLAY, FROM | TO | WAIT, play.as_mut_ptr()) == 0);
        check("in the middle", status(device, POSITION) == 100 && status(device, MODE) == MODE_STOP);
        check("start", mciSendCommandA(device, SEEK, SEEK_TO_START, play.as_mut_ptr()) == 0);
        check("at the start", status(device, POSITION) == 0);
        check("after the end", mciSendCommandA(device, PLAY, FROM, [0, 201, 0].as_mut_ptr()) == 282);
        // The one that waited is told that another took its place, and then that the device was closed.
        check("first", mciSendCommandA(device, PLAY, NOTIFY, play.as_mut_ptr()) == 0);
        check("second", mciSendCommandA(device, PLAY, NOTIFY, play.as_mut_ptr()) == 0 && ended(window, device) == 2);
        check("close", mciSendCommandA(device, CLOSE, 0, play.as_mut_ptr()) == 0 && ended(window, device) == 4);
    }
    print(b"ok");
    finish(0)
}
