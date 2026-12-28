//! Plays the music of its disc, as BHunter does, and waits for the end of it. Opens the drive as Age of Empires does too.

#![no_std]
#![no_main]

mod windows;
use core::ptr::null;
use windows::*;

#[link(name = "winmm", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn mciSendCommandA(device: u32, message: u32, flags: u32, parameters: *mut u32) -> u32;
    fn mciGetErrorStringA(error: u32, text: *mut u8, size: u32) -> i32;
}

const OPEN: u32 = 0x0803;
const CLOSE: u32 = 0x0804;
const PLAY: u32 = 0x0806;
const STOP: u32 = 0x0808;
const SET: u32 = 0x080D;
const NOTIFY: u32 = 0x1;
const FROM: u32 = 0x4;
const TO: u32 = 0x8;
const OPEN_TYPE: u32 = 0x2000;
/// With `OPEN_TYPE`, the kind of device is a number: the low half says which.
const OPEN_TYPE_ID: u32 = 0x1000;
const SEQUENCER: u32 = 0x20B;
const CD_AUDIO: u32 = 0x204;
const TIME_FORMAT: u32 = 0x400;
const TRACK_TIMES: u32 = 10;
const MM_MCINOTIFY: u32 = 0x3B9;

/// Track, minutes, seconds and sectors, one in each byte.
const fn time(track: u32, seconds: u32, sectors: u32) -> u32 {
    track | seconds << 16 | sectors << 24
}

/// Waits for the message that tells the end of the music, and returns how it ended.
fn ended(window: u32) -> u32 {
    let mut message = [0; 7];
    // SAFETY: the message is written in the array.
    while unsafe { GetMessageA(&mut message, 0, 0, 0) } > 0 {
        if message[1] == MM_MCINOTIFY {
            check("of the window and the device", message[0] == window && message[3] == 1);
            return message[2];
        }
    }
    0
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during the call that receives it.
    unsafe {
        let class = [0, DefWindowProcA as *const () as u32, 0, 0, 0, 0, 0, 0, 0, c"Game".as_ptr() as u32];
        let atom = RegisterClassA(&class);
        let window = CreateWindowExA(0, atom as usize as *const i8, null(), 0, 0, 0, 64, 48, 0, 0, 1, 0);
        let mut open = [0, 0, c"waveaudio".as_ptr() as u32, 0, 0];
        check("no other device", mciSendCommandA(0, OPEN, OPEN_TYPE, open.as_mut_ptr()) == 306);
        open[2] = c"CDAudio".as_ptr() as u32;
        check("drive", mciSendCommandA(0, OPEN, OPEN_TYPE, open.as_mut_ptr()) == 0 && open[1] == 1);
        open[2] = SEQUENCER;
        let error = mciSendCommandA(0, OPEN, OPEN_TYPE | OPEN_TYPE_ID, open.as_mut_ptr());
        let mut text = [0u8; 128];
        let has_text = mciGetErrorStringA(error, text.as_mut_ptr(), 128) == 1 && text[0] != 0;
        let is_cut = mciGetErrorStringA(error, text.as_mut_ptr(), 4) == 1 && text[3] == 0;
        check("no sequencer", error == 306 && has_text && is_cut);
        open[2] = CD_AUDIO;
        check("drive by its number", mciSendCommandA(0, OPEN, OPEN_TYPE | OPEN_TYPE_ID, open.as_mut_ptr()) == 0);
        let device = open[1];
        let mut play = [window, time(2, 0, 0), time(2, 0, 30)];
        check("times in minutes", mciSendCommandA(device, PLAY, FROM | TO, play.as_mut_ptr()) == 293);
        let mut set = [0, TRACK_TIMES, 0];
        check("times in tracks", mciSendCommandA(device, SET, TIME_FORMAT | 2, set.as_mut_ptr()) == 0);
        let mut status = [0, 0, 6, 0];
        let answer = mciSendCommandA(device, 0x814, 0x100, status.as_mut_ptr());
        check("the format of times", answer == 0 && status[1] == TRACK_TIMES);
        status[2] = 7;
        check("ready", mciSendCommandA(device, 0x814, 0x102, status.as_mut_ptr()) == 0 && status[1] == 1);
        status[2] = 3;
        check("tracks", mciSendCommandA(device, 0x814, 0x102, status.as_mut_ptr()) == 0 && status[1] == 3);
        (status[2], status[3]) = (1, 2);
        check("a second", mciSendCommandA(device, 0x814, 0x112, status.as_mut_ptr()) == 0 && status[1] == 0x100);
        // Less than a second of data, which is still some sectors.
        status[3] = 1;
        let answer = mciSendCommandA(device, 0x814, 0x112, status.as_mut_ptr());
        check("the data", answer == 0 && status[1] & 0xFFFF == 0 && status[1] >> 16 > 16);
        (status[2], status[3]) = (2, 0);
        check(
            "at the start",
            mciSendCommandA(device, 0x814, 0x102, status.as_mut_ptr()) == 0 && status[1] == time(2, 0, 0),
        );
        (status[2], status[3]) = (1, 9);
        check("no such track", mciSendCommandA(device, 0x814, 0x112, status.as_mut_ptr()) == 282);
        status[2] = 4;
        check("stopped", mciSendCommandA(device, 0x814, 0x102, status.as_mut_ptr()) == 0 && status[1] == 525);
        status[2] = 5;
        check("a disc", mciSendCommandA(device, 0x814, 0x102, status.as_mut_ptr()) == 0 && status[1] == 1);
        status[2] = 0x55;
        check("other status", mciSendCommandA(device, 0x814, 0x102, status.as_mut_ptr()) == 274);
        check("no such device", mciSendCommandA(7, SET, TIME_FORMAT, set.as_mut_ptr()) == 257);

        // Through the end of the second track and into the third, which is in another file.
        play = [window, time(2, 0, 45), time(3, 0, 30)];
        check("play", mciSendCommandA(device, PLAY, NOTIFY | FROM | TO, play.as_mut_ptr()) == 0);
        let mut mode = [0, 0, 4, 0];
        check("playing", mciSendCommandA(device, 0x814, 0x102, mode.as_mut_ptr()) == 0 && mode[1] == 526);
        check("to the end", ended(window) == 1);
        let mut position = [0, 0, 2, 0];
        check(
            "there",
            mciSendCommandA(device, 0x814, 0x102, position.as_mut_ptr()) == 0 && position[1] == time(3, 0, 30),
        );
        let mut seek = [window, time(3, 0, 10)];
        check("seek", mciSendCommandA(device, 0x807, 0xA, seek.as_mut_ptr()) == 0);
        check(
            "moved",
            mciSendCommandA(device, 0x814, 0x102, position.as_mut_ptr()) == 0 && position[1] == time(3, 0, 10),
        );
        seek[1] = time(1, 0, 0);
        check("seek to no music", mciSendCommandA(device, 0x807, 0xA, seek.as_mut_ptr()) == 282);
        play = [window, time(9, 0, 0), 0];
        check("no such track", mciSendCommandA(device, PLAY, FROM, play.as_mut_ptr()) == 282);
        play = [window, time(1, 0, 0), 0];
        check("not music", mciSendCommandA(device, PLAY, FROM, play.as_mut_ptr()) == 282);

        // From the start, until it is stopped.
        play = [window, time(2, 0, 0), 0];
        check("again", mciSendCommandA(device, PLAY, NOTIFY | FROM, play.as_mut_ptr()) == 0);
        Sleep(100);
        check("stop", mciSendCommandA(device, STOP, 0, play.as_mut_ptr()) == 0);
        check("stopped", ended(window) == 4);
        // Some silence, before the end of the program ends what is heard.
        Sleep(200);
        check("close", mciSendCommandA(device, CLOSE, 0, play.as_mut_ptr()) == 0);
        check("closed", mciSendCommandA(device, STOP, 0, play.as_mut_ptr()) == 257);
        print(b"ok");
    }
    finish(0)
}
