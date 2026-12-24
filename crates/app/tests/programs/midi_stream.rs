//! Plays a MIDI stream in parts, as Take No Prisoners does, and is told when each one was played.

#![no_std]
#![no_main]

mod windows;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows::*;

#[link(name = "winmm", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn midiStreamOpen(stream: *mut u32, device: *mut u32, count: u32, callback: u32, number: u32, flags: u32) -> u32;
    fn midiStreamClose(stream: u32) -> u32;
    fn midiStreamOut(stream: u32, header: *mut [u32; 16], size: u32) -> u32;
    fn midiStreamPause(stream: u32) -> u32;
    fn midiStreamPosition(stream: u32, time: *mut [u32; 3], size: u32) -> u32;
    fn midiStreamProperty(stream: u32, data: *mut [u32; 2], flags: u32) -> u32;
    fn midiStreamRestart(stream: u32) -> u32;
    fn midiStreamStop(stream: u32) -> u32;
    fn midiOutClose(device: u32) -> u32;
    fn midiOutLongMsg(device: u32, header: *mut [u32; 16], size: u32) -> u32;
    fn midiOutOpen(to: *mut u32, device: u32, callback: u32, number: u32, flags: u32) -> u32;
    fn midiOutPrepareHeader(stream: u32, header: *mut [u32; 16], size: u32) -> u32;
    fn midiOutUnprepareHeader(stream: u32, header: *mut [u32; 16], size: u32) -> u32;
    fn midiOutShortMsg(stream: u32, message: u32) -> u32;
}

const FUNCTION: u32 = 0x3_0000;
const SET: u32 = 0x8000_0000;
const GET: u32 = 0x4000_0000;
const DIVISION: u32 = 1;
const TEMPO: u32 = 2;
const DONE: u32 = 0x01;
const PREPARED: u32 = 0x02;
const IN_QUEUE: u32 = 0x10;
const TICKS: u32 = 0x20;

static OPENED: AtomicU32 = AtomicU32::new(0);
static PLAYED: AtomicU32 = AtomicU32::new(0);
static REACHED: AtomicU32 = AtomicU32::new(0);
static CLOSED: AtomicU32 = AtomicU32::new(0);
static LAST: AtomicU32 = AtomicU32::new(0);

extern "stdcall" fn told(_stream: u32, message: u32, number: u32, header: u32, _: u32) {
    let counter = match message {
        0x3C7 => &OPENED,
        0x3C8 => &CLOSED,
        0x3C9 => &PLAYED,
        0x3CA => &REACHED,
        _ => return,
    };
    if number == 7 {
        counter.fetch_add(1, Relaxed);
        LAST.store(header, Relaxed);
    }
}

/// Waits for a number of calls.
fn wait_for(counter: &AtomicU32, count: u32) -> bool {
    for _ in 0..200 {
        if counter.load(Relaxed) >= count {
            return true;
        }
        // SAFETY: no pointer.
        unsafe { Sleep(10) };
    }
    false
}

/// A note of 100 milliseconds, at ten for each beat and a tenth of a second for each beat. Its end is by running
/// status, and asks to be told.
static NOTE: [u32; 9] = [0, 0, 0x7F_4590, 10, 0, 0x4000_0045, 0, 0, 0x0200_0000];
/// A note that is taken back before it is played.
static LATE: [u32; 3] = [1000, 0, 0x7F_4590];

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during the call that receives it.
    unsafe {
        let (mut stream, mut device) = (0, u32::MAX);
        let callback = told as *const () as u32;
        check("open", midiStreamOpen(&mut stream, &mut device, 1, callback, 7, FUNCTION) == 0);
        check("only one", midiStreamOpen(&mut device, &mut device, 1, callback, 7, FUNCTION) == 4);
        check("told of the open", wait_for(&OPENED, 1));
        let mut property = [8, 10];
        check("division", midiStreamProperty(stream, &mut property, SET | DIVISION) == 0);
        property[1] = 100_000;
        check("tempo", midiStreamProperty(stream, &mut property, SET | TEMPO) == 0);
        property[1] = 0;
        check("read", midiStreamProperty(stream, &mut property, GET | DIVISION) == 0 && property[1] == 10);
        property[1] = 0xE728;
        check("no frames of film", midiStreamProperty(stream, &mut property, SET | DIVISION) == 11);

        let mut header = [0; 16];
        header[0] = NOTE.as_ptr() as u32;
        (header[1], header[2]) = (36, 36);
        check("unprepared", midiStreamOut(stream, &mut header, 64) == 64);
        check("prepare", midiOutPrepareHeader(stream, &mut header, 64) == 0 && header[4] == PREPARED);
        check("out", midiStreamOut(stream, &mut header, 64) == 0 && header[4] == PREPARED | IN_QUEUE);
        check("still playing", midiOutUnprepareHeader(stream, &mut header, 64) == 65);
        let mut time = [TICKS, 9, 0];
        check("paused at the start", midiStreamPosition(stream, &mut time, 12) == 0 && time == [TICKS, 0, 0]);

        check("restart", midiStreamRestart(stream) == 0);
        check("played", wait_for(&PLAYED, 1) && LAST.load(Relaxed) == &raw const header as u32);
        check("done", header[4] == PREPARED | DONE && REACHED.load(Relaxed) == 1 && header[7] == 12);
        check("ticks", midiStreamPosition(stream, &mut time, 12) == 0 && time[1] == 10);
        time[0] = 0x02;
        check("milliseconds", midiStreamPosition(stream, &mut time, 12) == 0 && time[0] == 1 && time[1] >= 100);

        // A note at once, until the pause lets it go.
        Sleep(100);
        check("short", midiOutShortMsg(stream, 0x7F_4590) == 0);
        Sleep(100);
        check("pause", midiStreamPause(stream) == 0);

        let mut late = [0; 16];
        late[0] = LATE.as_ptr() as u32;
        (late[1], late[2]) = (12, 12);
        check("prepare late", midiOutPrepareHeader(stream, &mut late, 64) == 0);
        check("out late", midiStreamOut(stream, &mut late, 64) == 0 && midiStreamRestart(stream) == 0);
        check("stop", midiStreamStop(stream) == 0 && late[4] == PREPARED | DONE);
        check("given back", wait_for(&PLAYED, 2) && LAST.load(Relaxed) == &raw const late as u32);
        check("unprepare", midiOutUnprepareHeader(stream, &mut late, 64) == 0 && late[4] == DONE);
        check("close", midiStreamClose(stream) == 0 && wait_for(&CLOSED, 1));
        check("closed", midiStreamClose(stream) == 5);

        // Without a stream, for one note after the other.
        let mut device = 0;
        check("open the device", midiOutOpen(&mut device, u32::MAX, callback, 7, FUNCTION) == 0);
        check("told of it", wait_for(&OPENED, 2));
        check("no note", midiOutShortMsg(device, 0x4580) == 0);
        check("unprepared message", midiOutLongMsg(device, &mut late, 64) == 64);
        check("prepare a message", midiOutPrepareHeader(device, &mut late, 64) == 0);
        check("a long message", midiOutLongMsg(device, &mut late, 64) == 0 && wait_for(&PLAYED, 3));
        check("close the device", midiOutClose(device) == 0 && wait_for(&CLOSED, 2) && midiOutClose(device) == 5);
    }
    print(b"ok");
    finish(0)
}
