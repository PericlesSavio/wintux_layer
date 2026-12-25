//! Plays the music of its disc with commands written as text, as Railroad Tycoon II does.

#![no_std]
#![no_main]

mod windows;
use core::ptr::null;
use windows::*;

#[link(name = "winmm", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn mciSendStringA(command: *const i8, answer: *mut u8, size: u32, window: u32) -> u32;
}

const MM_MCINOTIFY: u32 = 0x3B9;

/// Sends the command, and whether it gave that error and that answer.
fn answers(command: &core::ffi::CStr, error: u32, wanted: &[u8]) -> bool {
    let mut answer = [0xEEu8; 32];
    // SAFETY: the answer is written in the array, which has room for 32 bytes.
    let code = unsafe { mciSendStringA(command.as_ptr(), answer.as_mut_ptr(), 32, 0) };
    let length = answer.iter().position(|&byte| byte == 0).unwrap_or(32);
    code == error && (error != 0 || answer[..length] == *wanted)
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during the call that receives it.
    unsafe {
        let class = [0, DefWindowProcA as *const () as u32, 0, 0, 0, 0, 0, 0, 0, c"Game".as_ptr() as u32];
        let atom = RegisterClassA(&class);
        let window = CreateWindowExA(0, atom as usize as *const i8, null(), 0, 0, 0, 64, 48, 0, 0, 1, 0);
        check("no such device", answers(c"open waveaudio alias W", 306, b""));
        check("not open", answers(c"status CD mode", 263, b""));
        check("opened to answer", answers(c"status CDAudio mode", 0, b"stopped"));
        check("and closed", answers(c"stop CDAudio", 263, b""));
        check("open", answers(c"open D: type cdaudio alias CD shareable", 0, b"1"));
        check("times in tracks", answers(c"set CD time format tmsf", 0, b""));
        check("other time format", answers(c"set CD time format frames", 273, b""));
        check("stopped", answers(c"status CD mode", 0, b"stopped"));
        check("ready", answers(c"Status CD Ready", 0, b"true"));
        check("tracks", answers(c"status CD number of tracks", 0, b"3"));
        check("length", answers(c"status CD length track 2", 0, b"00:01:00"));
        check("at the start", answers(c"status CD position", 0, b"02:00:00:00"));
        check("current", answers(c"status CD current track", 0, b"2"));
        check("the data", answers(c"status CD type track 1", 0, b"other"));
        check("music", answers(c"status CD type track 2", 0, b"audio"));
        check("no such track", answers(c"status CD type track 9", 282, b""));
        check("start of a track", answers(c"status CD position track 3", 0, b"03:00:00:00"));
        check("unknown", answers(c"info CD UPC wait", 274, b""));
        let mut small = [0u8; 4];
        let code = mciSendStringA(c"status CD mode".as_ptr(), small.as_mut_ptr(), 4, 0);
        check("no room", code == 299);
        check("not music", answers(c"play CD from 1", 282, b""));
        check("bad time", answers(c"play CD from 2:x", 282, b""));

        // From 45 sectors into the second track, through its end, to 30 sectors into the third.
        let code = mciSendStringA(
            c"play CD from 2:00:00:45 to 3:00:00:30 notify".as_ptr(),
            null::<u8>() as *mut u8,
            0,
            window,
        );
        check("play", code == 0);
        check("playing", answers(c"status CD mode", 0, b"playing"));
        let mut message = [0; 7];
        while GetMessageA(&mut message, 0, 0, 0) > 0 && message[1] != MM_MCINOTIFY {}
        check("to the end", message[0] == window && message[2] == 1);
        check("there", answers(c"status CD position", 0, b"03:00:00:30"));
        check("stop", answers(c"stop CD wait", 0, b""));
        check("close", answers(c"close CD", 0, b""));
        check("closed", answers(c"stop CD", 263, b""));
        print(b"ok");
    }
    finish(0)
}
