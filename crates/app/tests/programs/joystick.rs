//! Reads the joystick as games do, while the script of the test uses the controller.

#![no_std]
#![no_main]

mod windows;
use core::ptr::null_mut;
use windows::*;

#[link(name = "winmm", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn joyGetNumDevs() -> u32;
    fn joyGetDevCapsA(joystick: u32, to: *mut [u32; 101], size: u32) -> u32;
    fn joyGetPos(joystick: u32, to: *mut [u32; 4]) -> u32;
    fn joyGetPosEx(joystick: u32, to: *mut [u32; 13]) -> u32;
    fn joySetCapture(window: u32, joystick: u32, period: u32, only_changes: i32) -> u32;
    fn joyReleaseCapture(joystick: u32) -> u32;
}

const REST: u32 = 0x7FFF;
const RETURN_ALL: u32 = 0xFF;

unsafe fn read(asked: u32) -> [u32; 13] {
    unsafe {
        let mut state = [0; 13];
        state[0] = 52;
        state[1] = asked;
        check("joystick is read", joyGetPosEx(0, &mut state) == 0);
        state
    }
}

/// Waits for something to be true of the joystick, for 3 seconds at most.
unsafe fn wait(name: &str, asked: u32, is_so: fn(&[u32; 13]) -> bool) {
    unsafe {
        let is_seen = (0..300).any(|_| {
            Sleep(10);
            is_so(&read(asked))
        });
        check(name, is_seen);
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn start() -> ! {
    unsafe {
        let mut details = [0; 101];
        let mut place = [0; 4];
        if joyGetNumDevs() == 0 {
            check(
                "nothing is connected",
                joyGetPos(0, &mut place) == 167 && joyGetDevCapsA(0, &mut details, 404) == 167,
            );
            check("nothing to capture", joySetCapture(0, 0, 50, 0) == 167 && joyReleaseCapture(0) == 0);
            ExitProcess(7);
        }
        check("driver of joysticks", joyGetNumDevs() == 16);
        check("details", joyGetDevCapsA(0, &mut details, 404) == 0);
        check(
            "two sticks and twelve buttons",
            details[9..15] == [0, 0xFFFF, 0, 0xFFFF, 0, 0xFFFF] && details[15] == 12,
        );
        check("has a cross", details[24] == 0x33 && details[25..28] == [6, 4, 32]);
        check("details too small", joyGetDevCapsA(0, &mut details, 40) == 165);
        check("only one", joyGetPos(1, &mut place) == 167 && joyGetPos(16, &mut place) == 2);
        check("at rest", joyGetPos(0, &mut place) == 0 && place == [REST, REST, REST, 0]);
        check("cross at rest", read(RETURN_ALL)[10] == 0xFFFF);
        check("too small", joyGetPosEx(0, &mut [0; 13]) == 165 && joyGetPosEx(0, null_mut()) == 165);
        check("window to tell", joySetCapture(0, 0, 50, 0) == 165);

        wait("second button", RETURN_ALL, |state| state[8] == 2 && state[9] == 1);
        wait("cross alone", RETURN_ALL, |state| state[10] == 27_000 && state[2] == REST);
        wait("cross as the stick", 0x83, |state| state[2] == 0 && state[3] == REST);
        print(b"ok");
        ExitProcess(0)
    }
}
