//! Plays with DirectSound, as games do, helped by a timer.

#![no_std]
#![no_main]

mod windows;
use core::mem::transmute;
use core::ptr::null;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use windows::*;

#[link(name = "dsound", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DirectSoundCreate(card: u32, to: *mut Object, outer: u32) -> u32;
    fn DirectSoundEnumerateA(callback: extern "stdcall" fn(u32, *const u8, *const u8, u32) -> i32, context: u32)
    -> u32;
}

#[link(name = "winmm", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn auxGetDevCapsA(device: u32, to: *mut [u32; 12], size: u32) -> u32;
    fn auxGetVolume(device: u32, to: *mut u32) -> u32;
    fn auxSetVolume(device: u32, volume: u32) -> u32;
    fn mixerGetNumDevs() -> u32;
    fn joyGetNumDevs() -> u32;
    fn timeGetTime() -> u32;
    fn timeKillEvent(timer: u32) -> u32;
    fn timeSetEvent(
        delay: u32,
        precision: u32,
        function: extern "stdcall" fn(u32, u32, u32, u32, u32),
        user: u32,
        flags: u32,
    ) -> u32;
}

type Object = *const *const [u32; 21];

const INVALID: u32 = 0x8007_0057;

macro_rules! call {
    ($object:expr, $position:expr $(, $argument:expr => $kind:ty)*) => {{
        let object: Object = $object;
        let function = transmute::<u32, extern "stdcall" fn(Object $(, $kind)*) -> u32>((**object)[$position]);
        function(object $(, $argument)*)
    }};
}

fn done(name: &str, code: u32) {
    check(name, code == 0);
}

/// `WAVEFORMATEX`, without compression.
fn format(channels: u32, rate: u32, bits: u32) -> [u32; 5] {
    let frame = channels * bits / 8;
    [1 | channels << 16, rate, rate * frame, frame | bits << 16, 0]
}

static CALLS: AtomicU32 = AtomicU32::new(0);

extern "stdcall" fn tick(timer: u32, _: u32, user: u32, _: u32, _: u32) {
    check("timer", timer != 0 && user == 1234);
    // SAFETY: the function has no requirements.
    check("thread of the timer", unsafe { GetCurrentThreadId() } != 0);
    CALLS.fetch_add(1, Relaxed);
}

unsafe fn timers() {
    // SAFETY: the functions take numbers and a function that lives forever.
    unsafe {
        let start = timeGetTime();
        let timer = timeSetEvent(20, 0, tick, 1234, 1);
        let once = timeSetEvent(10, 0, tick, 1234, 0);
        check("timers", timer != 0 && once != 0 && timer != once);
        while CALLS.load(Relaxed) < 6 {
            check("timers come", timeGetTime() - start < 5000);
            Sleep(5);
        }
        check("rhythm", timeGetTime() - start >= 95);
        check("kill", timeKillEvent(timer) == 0 && timeKillEvent(timer) != 0 && timeKillEvent(once) != 0);
        // One call may already be on its way.
        Sleep(5);
        let calls = CALLS.load(Relaxed);
        Sleep(60);
        check("silence", CALLS.load(Relaxed) == calls);
        // Its function returns before the timer is said to have ended.
        let slow = timeSetEvent(5, 0, slow_tick, 0, 1);
        while !IS_INSIDE.load(Relaxed) {
            Sleep(0);
        }
        check("kill the slow one", timeKillEvent(slow) == 0 && !IS_INSIDE.load(Relaxed));
        check("no such delay", timeSetEvent(0, 0, tick, 0, 0) == 0);
    }
}

static IS_INSIDE: AtomicBool = AtomicBool::new(false);

extern "stdcall" fn slow_tick(_: u32, _: u32, _: u32, _: u32, _: u32) {
    IS_INSIDE.store(true, Relaxed);
    // SAFETY: it only takes a number.
    unsafe { Sleep(30) };
    IS_INSIDE.store(false, Relaxed);
}

static CARDS: AtomicU32 = AtomicU32::new(0);

/// The card that Windows lists first, which has no number.
extern "stdcall" fn card(number: u32, name: *const u8, module: *const u8, context: u32) -> i32 {
    // SAFETY: both texts end with a zero, and are valid during the call.
    let is_primary = unsafe {
        let named = (0..20).all(|at| *name.add(at) == b"Primary Sound Driver"[at]) && *name.add(20) == 0;
        named && *module == 0
    };
    check("the primary card", number == 0 && is_primary && context == 9);
    CARDS.fetch_add(1, Relaxed);
    1
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: the positions and the types are the ones of `dsound.h`, and every pointer is valid during its call.
    unsafe {
        timers();
        check("cards", DirectSoundEnumerateA(card, 9) == 0 && CARDS.load(Relaxed) == 1);
        let mut device = null();
        done("create", DirectSoundCreate(0, &mut device, 0));
        // The sounds are mixed here, so a game cannot write over all of them, and does it in another way.
        check("no writing in the primary", call!(device, 6, 0 => u32, 4 => u32) != 0);
        done("level", call!(device, 6, 0 => u32, 3 => u32));
        let mut caps = [0u32; 24];
        caps[0] = 96;
        done("caps", call!(device, 4, &mut caps => *mut [u32; 24]));
        check("mixes all", caps[1] == 0x0F1F && caps[2..4] == [100, 200_000] && caps[4..].iter().all(|&n| n == 0));
        caps[0] = 20;
        check("caps of another size", call!(device, 4, &mut caps => *mut [u32; 24]) == 0x8007_0057);
        check("no mixer", mixerGetNumDevs() == 0);
        check("no volume of the disc", auxSetVolume(0, 0xFFFF_FFFF) == 2 && auxGetVolume(0, &mut 0) == 2);
        check("no other devices", auxGetDevCapsA(0, &mut [0; 12], 48) == 2);
        check("no driver of joysticks", joyGetNumDevs() == 0);
        let create = |flags: u32, size: u32, format: *const [u32; 5], to: &mut Object| call!(device, 3, &[20, flags, size, 0, format as u32] => *const [u32; 5], to => *mut Object, 0 => u32);

        let (mut primary, mut same) = (null(), null());
        done("primary", create(1, 0, null(), &mut primary));
        done("primary format", call!(primary, 14, &format(2, 44_100, 16) => *const [u32; 5]));
        done("primary plays", call!(primary, 12, 0 => u32, 0 => u32, 1 => u32));
        done("primary again", create(1, 0, null(), &mut same));
        check("one primary", primary == same && call!(primary, 2) == 1);

        let mut low = null();
        check("no such format", create(0, 4000, &format(3, 44_100, 16), &mut low) == 0x8878_0064);
        done("buffer", create(0xE0, 4000, &format(1, 44_100, 16), &mut low));
        check("only primary changes", call!(low, 14, &format(1, 44_100, 16) => *const [u32; 5]) == 0x8878_0032);

        // From the middle, and then from the start.
        let mut parts = [0; 4];
        let [first, first_size, second, second_size] = &mut parts;
        let lock = |offset: u32, size: u32, places: [&mut u32; 4], flags: u32| {
            let [first, first_size, second, second_size] = places;
            call!(low, 11, offset => u32, size => u32, first => *mut u32, first_size => *mut u32,
                second => *mut u32, second_size => *mut u32, flags => u32)
        };
        done("lock", lock(3000, 4000, [first, first_size, second, second_size], 0));
        check("sizes", parts[1] == 1000 && parts[3] == 3000 && parts[0] == parts[2] + 3000);
        for index in 0..2000 {
            (parts[2] as *mut i16).add(index).write_volatile(1000);
        }
        done("unlock", call!(low, 19, parts[0] => u32, 1000 => u32, parts[2] => u32, 3000 => u32));
        let [first, first_size, second, second_size] = &mut parts;
        check("outside", lock(4000, 1, [first, first_size, second, second_size], 0) == INVALID);

        let mut high = null();
        done("duplicate", call!(device, 5, low => Object, &mut high => *mut Object));
        done("volume", call!(high, 15, -2000 => i32));
        let mut volume = 0;
        done("its volume", call!(high, 6, &mut volume => *mut i32));
        check("quieter", volume == -2000);
        done("pan", call!(high, 16, 2000 => i32));
        check("too loud", call!(high, 15, 1 => i32) == INVALID);

        let mut status = 9;
        done("status", call!(low, 9, &mut status => *mut u32));
        check("still", status == 0);
        done("play", call!(low, 12, 0 => u32, 0 => u32, 1 => u32));
        Sleep(200);
        done("both", call!(high, 12, 0 => u32, 0 => u32, 1 => u32));
        done("status", call!(high, 9, &mut status => *mut u32));
        check("looping", status == 5);
        Sleep(200);
        let (mut playing, mut writing) = (0, 0);
        done("position", call!(low, 4, &mut playing => *mut u32, &mut writing => *mut u32));
        // Ten milliseconds ahead.
        check("ahead", (writing + 4000 - playing) % 4000 == 882);
        done("stop", call!(high, 18));
        check("other sound stays", call!(high, 2) == 0);

        // Told when it passes the middle, and when it stops.
        /// `IID_IDirectSoundNotify`.
        const NOTIFIER: [u8; 16] = *b"\x83\x07\x21\xb0\xcd\x89\xd0\x11\xaf\x08\x00\xa0\xc9\x25\xcd\x16";
        const TIMED_OUT: u32 = 258;
        let mut notifier = null();
        done("notifier", call!(low, 0, &NOTIFIER => *const [u8; 16], &mut notifier => *mut Object));
        let (middle, stopped) = (CreateEventA(0, 0, 0, 0), CreateEventA(0, 0, 0, 0));
        let outside = call!(notifier, 3, 1 => u32, &[4000, middle] => *const [u32; 2]);
        check("place outside", outside == INVALID);
        done("places", call!(notifier, 3, 2 => u32, &[2000, middle, u32::MAX, stopped] => *const [u32; 4]));
        check("the middle", WaitForSingleObject(middle, 2000) == 0);
        check("in the next turn", WaitForSingleObject(middle, 2000) == 0);
        check("not stopped", WaitForSingleObject(stopped, 0) == TIMED_OUT);
        done("stop", call!(low, 18));
        check("stopped", WaitForSingleObject(stopped, 0) == 0);
        done("no places", call!(notifier, 3, 0 => u32, null() => *const u32));
        check("notifier released", call!(notifier, 2) == 0);
        let mut caps = [20, 0, 0, 9, 9];
        done("caps of the sound", call!(low, 3, &mut caps => *mut [u32; 5]));
        check("its size", caps == [20, 0xE8, 4000, 0, 0]);

        // Without repetition, it stops by itself.
        done("frequency", call!(low, 17, 22_050 => u32));
        done("restart", call!(low, 13, 0 => u32));
        done("once", call!(low, 12, 0 => u32, 0 => u32, 0 => u32));
        Sleep(200);
        done("status", call!(low, 9, &mut status => *mut u32));
        check("ended", status == 0);
        done("position", call!(low, 4, &mut playing => *mut u32, null() => *const u32));
        check("back to the start", playing == 0);
        // All the sounds 20 decibels lower: ten times less.
        done("all quieter", call!(primary, 15, -2000 => i32));
        check("all too loud", call!(primary, 15, 1 => i32) == INVALID);
        done("once more", call!(low, 12, 0 => u32, 0 => u32, 0 => u32));
        Sleep(400);
        check("release", call!(low, 2) == 0 && call!(primary, 2) == 0 && call!(device, 2) == 0);
    }
    print(b"ok");
    finish(0)
}
