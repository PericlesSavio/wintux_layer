//! Plays blocks with `waveOut`, as the `_inmm.dll` of GOG plays the music of the disc, told by an event.

#![no_std]
#![no_main]

mod windows;
use windows::*;

#[link(name = "winmm", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn waveOutClose(device: u32) -> u32;
    fn waveInOpen(to: *mut u32, device: u32, format: *const [u32; 5], callback: u32, user: u32, flags: u32) -> u32;
    fn waveInStart(device: u32) -> u32;
    fn waveOutGetDevCapsA(device: u32, to: *mut [u32; 13], size: u32) -> u32;
    fn waveOutGetID(device: u32, to: *mut u32) -> u32;
    fn waveOutGetVolume(device: u32, to: *mut u32) -> u32;
    fn waveOutSetVolume(device: u32, volume: u32) -> u32;
    fn mixerClose(mixer: u32) -> u32;
    fn mixerGetLineInfoA(mixer: u32, line: *mut u8, flags: u32) -> u32;
    fn mixerGetDevCapsA(mixer: u32, to: *mut [u32; 12], size: u32) -> u32;
    fn mixerOpen(to: *mut u32, device: u32, callback: u32, user: u32, flags: u32) -> u32;
    fn waveOutGetNumDevs() -> u32;
    fn waveOutPause(device: u32) -> u32;
    fn waveOutRestart(device: u32) -> u32;
    fn waveOutOpen(to: *mut u32, device: u32, format: *const [u32; 5], callback: u32, user: u32, flags: u32) -> u32;
    fn waveOutPrepareHeader(device: u32, header: *mut Header, size: u32) -> u32;
    fn waveOutReset(device: u32) -> u32;
    fn waveOutUnprepareHeader(device: u32, header: *mut Header, size: u32) -> u32;
    fn waveOutWrite(device: u32, header: *mut Header, size: u32) -> u32;
}

/// `WAVEHDR`: the data, its size, and the flags at 16.
type Header = [u32; 8];
const SIZE: u32 = 32;

const WAVE_MAPPER: u32 = u32::MAX;
const ONLY_ASKS: u32 = 0x01;
const CALLBACK_EVENT: u32 = 0x5_0000;
const CALLBACK_FUNCTION: u32 = 0x3_0000;
const DONE: u32 = 0x01;
const PREPARED: u32 = 0x02;
const IN_QUEUE: u32 = 0x10;

/// `WAVEFORMATEX`, without compression.
fn format(channels: u32, rate: u32, bits: u32) -> [u32; 5] {
    let frame = channels * bits / 8;
    [1 | channels << 16, rate, rate * frame, frame | bits << 16, 0]
}

fn header(data: &mut [i16]) -> Header {
    [data.as_mut_ptr() as u32, data.len() as u32 * 2, 0, 0, 0, 0, 0, 0]
}

fn flags(header: &Header) -> u32 {
    // SAFETY: the address is of a variable.
    unsafe { (&raw const header[4]).read_volatile() }
}

/// Blocks of one value, which do not end where a piece of the mix ends.
static mut FIRST: [i16; 2000] = [500; 2000];
static mut SECOND: [i16; 2000] = [-700; 2000];
/// A whole second, which is stopped before its end.
static mut LONG: [i16; 22_050] = [300; 22_050];

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid until the device gives the block back, and the device ends before the program.
    unsafe {
        let event = CreateEventA(0, 0, 0, 0);
        let mut device = 0;
        let mono = format(1, 22_050, 16);
        let (mut mixer, mut line) = (0, [0u8; 168]);
        check("only one mixer", mixerOpen(&mut mixer, 1, 0, 0, 0) == 2 && mixerClose(mixer) == 5);
        check("a mixer", mixerOpen(&mut mixer, 0, 0, 0, 0) == 0);
        let mut details = [7; 12];
        let answer = mixerGetDevCapsA(mixer, &mut details, 48);
        check("its details", answer == 0 && details[2] != 0 && details[11] == 2);
        details[11] = 7;
        check("only what fits", mixerGetDevCapsA(0, &mut details, 44) == 0 && details[11] == 7);
        check("no other mixer", mixerGetDevCapsA(1, &mut details, 48) == 2);
        check("its line of the speakers", mixerGetLineInfoA(mixer, line.as_mut_ptr(), 0) == 0 && line[24] == 4);
        line[4] = 2;
        check("no more lines", mixerGetLineInfoA(mixer, line.as_mut_ptr(), 0) == 1024);
        check("the mixer closes", mixerClose(mixer) == 0);
        check(
            "no such format",
            waveOutOpen(&mut device, WAVE_MAPPER, &format(3, 22_050, 16), event, 0, CALLBACK_EVENT) == 32,
        );
        check("one device", waveOutGetNumDevs() == 1);
        check("a format that plays", waveOutOpen(core::ptr::null_mut(), WAVE_MAPPER, &mono, 0, 0, ONLY_ASKS) == 0);
        check("no functions", waveOutOpen(&mut device, WAVE_MAPPER, &mono, 1, 0, CALLBACK_FUNCTION) == 10);
        check("open", waveOutOpen(&mut device, WAVE_MAPPER, &mono, event, 0, CALLBACK_EVENT) == 0 && device != 0);
        check("told it opened", WaitForSingleObject(event, 0) == 0);
        let mut caps = [0; 13];
        check("abilities", waveOutGetDevCapsA(0, &mut caps, 52) == 0 && caps[10..] == [0xFFF, 2, 0x0C]);
        check("no second device", waveOutGetDevCapsA(1, &mut caps, 52) == 2);
        let mut id = 9;
        check("the first device", waveOutGetID(device, &mut id) == 0 && id == 0 && waveOutGetID(1, &mut id) == 5);
        check("no microphone", waveInOpen(&mut id, 0, &mono, 0, 0, 0) == 2 && waveInStart(0) == 5);
        let mut volume = 0;
        check("full volume", waveOutGetVolume(device, &mut volume) == 0 && volume == u32::MAX);
        check("half on the left", waveOutSetVolume(device, 0xFFFF_8000) == 0);
        check("remembered", waveOutGetVolume(device, &mut volume) == 0 && volume == 0xFFFF_8000);
        check("of all the waves", waveOutGetVolume(0, &mut volume) == 0 && volume == u32::MAX);
        check("half of all on the right", waveOutSetVolume(0, 0x8000_FFFF) == 0);
        check("apart from the other", waveOutGetVolume(WAVE_MAPPER, &mut volume) == 0 && volume == 0x8000_FFFF);
        check("volume of nothing", waveOutGetVolume(0x1234, &mut volume) == 5 && waveOutSetVolume(0x1234, 0) == 5);

        let mut first = header(&mut *&raw mut FIRST);
        let mut second = header(&mut *&raw mut SECOND);
        check("unprepared", waveOutWrite(device, &mut first, SIZE) == 34);
        check("prepare", waveOutPrepareHeader(device, &mut first, SIZE) == 0 && flags(&first) == PREPARED);
        check("prepare", waveOutPrepareHeader(device, &mut second, SIZE) == 0);
        check("pause", waveOutPause(device) == 0 && waveOutPause(0x1234) == 5);
        check("write", waveOutWrite(device, &mut first, SIZE) == 0 && waveOutWrite(device, &mut second, SIZE) == 0);
        // Far more than the first one takes.
        Sleep(300);
        check("in the queue", flags(&first) == PREPARED | IN_QUEUE);
        check("still playing", waveOutUnprepareHeader(device, &mut first, SIZE) == 33 && waveOutClose(device) == 33);

        check("go on", waveOutRestart(device) == 0);
        // Each block that ends sets the event.
        let mut waits = 0;
        while flags(&second) & DONE == 0 {
            check("told it ended", WaitForSingleObject(event, 5000) == 0);
            waits += 1;
        }
        check("one after the other", waits <= 2 && flags(&first) == PREPARED | DONE);
        check("unprepare", waveOutUnprepareHeader(device, &mut first, SIZE) == 0 && flags(&first) == DONE);
        check("unprepare", waveOutUnprepareHeader(device, &mut second, SIZE) == 0);

        check("whole again", waveOutSetVolume(0, u32::MAX) == 0 && waveOutSetVolume(device, u32::MAX) == 0);
        let mut long = header(&mut *&raw mut LONG);
        waveOutPrepareHeader(device, &mut long, SIZE);
        check("long", waveOutWrite(device, &mut long, SIZE) == 0);
        Sleep(50);
        check("reset", waveOutReset(device) == 0 && flags(&long) == PREPARED | DONE);
        waveOutUnprepareHeader(device, &mut long, SIZE);
        WaitForSingleObject(event, 0);
        check("close", waveOutClose(device) == 0 && WaitForSingleObject(event, 0) == 0);
        check("closed", waveOutClose(device) == 5 && waveOutWrite(device, &mut first, SIZE) == 5);
    }
    print(b"ok");
    finish(0)
}
