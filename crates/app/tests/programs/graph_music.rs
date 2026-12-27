//! Plays an MP3 with DirectShow, as Valhalla Chronicles and the games of RPG Maker 2003 do.

#![no_std]
#![no_main]

mod windows;
use core::mem::transmute;
use core::ptr::{null, null_mut};
use windows::*;

/// The linker asks for it in programs with numbers with a fraction.
#[unsafe(no_mangle)]
static _fltused: i32 = 0;

#[link(name = "ole32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CoCreateInstance(class: *const [u8; 16], outer: u32, context: u32, id: *const [u8; 16], to: *mut Object) -> u32;
}

type Object = *const *const [u32; 36];

/// Calls a function of an object by its position in the table.
macro_rules! call {
    ($object:expr, $position:expr $(, $argument:expr => $kind:ty)*) => {{
        let object: Object = $object;
        let function = transmute::<u32, extern "stdcall" fn(Object $(, $kind)*) -> u32>((**object)[$position]);
        function(object $(, $argument)*)
    }};
}

const COMPLETE: u32 = 1;
/// The message that the program chose.
const TOLD: u32 = 0x8001;
const NO_EVENT: u32 = 0x8000_4004;

unsafe fn event(events: Object, wait: u32) -> (u32, u32) {
    let (mut event, mut values) = (0, [9u32; 2]);
    let [first, second] = &mut values;
    // SAFETY: as in `start`.
    let result =
        unsafe { call!(events, 8, &mut event => *mut u32, first => *mut u32, second => *mut u32, wait => u32) };
    (result, event)
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    const GRAPH: [u8; 16] = *b"\xb3\xeb\x36\xe4\x4f\x52\xce\x11\x9f\x53\x00\x20\xaf\x0b\xa7\x70";
    const SEEKING: [u8; 16] = *b"\x80\x38\xb7\x36\xc8\xc2\xcf\x11\x8b\x46\x00\x80\x5f\x6c\xef\x60";
    let interface = |first: u8| {
        let mut id = *b"\0\x68\xa8\x56\xd4\x0a\xce\x11\xb0\x3a\x00\x20\xaf\x0b\xa7\x70";
        id[0] = first;
        id
    };
    // SAFETY: the positions and the types are the ones of `strmif.h` and `control.h`.
    unsafe {
        let mut graph = null();
        check("graph", CoCreateInstance(&GRAPH, 0, 3, &interface(0xA9), &mut graph) == 0);
        let ask = |id: [u8; 16]| {
            let mut object = null();
            check("interface", call!(graph, 0, &id => *const [u8; 16], &mut object => *mut Object) == 0);
            object
        };
        let (control, seeking) = (ask(interface(0xB1)), ask(SEEKING));
        let (audio, events) = (ask(interface(0xB3)), ask(interface(0xC0)));
        let volume = |volume: i32| call!(audio, 7, volume => i32);
        check("no sound yet", volume(0) == 0x8000_4001);

        // `Music\\a.mp3`
        let name = [0x4Du16, 0x75, 0x73, 0x69, 0x63, 0x5C, 0x61, 0x2E, 0x6D, 0x70, 0x33, 0];
        check("render", call!(graph, 13, name.as_ptr() => *const u16, null() => *const u16) == 0);
        check("run", call!(control, 7) == 0 && event(events, 0) == (NO_EVENT, 0));
        check("end", event(events, 10_000) == (0, COMPLETE) && event(events, 0) == (NO_EVENT, 0));

        // Again from the start: ten times lower, and only at the left side.
        let place = 0i64;
        let again = |kind: u32| call!(seeking, 14, &place => *const i64, kind => u32, null_mut() => *mut i64, 0 => u32);
        check("again", call!(control, 9) == 0 && again(1) == 0 && again(0) == 0);
        check("volume", volume(-2000) == 0 && volume(1) == 0x8007_0057);
        let mut now = 0;
        check("same volume", call!(audio, 8, &mut now => *mut i32) == 0 && now == -2000);
        check("balance", call!(audio, 9, -10_000 => i32) == 0);
        check("second time", call!(control, 7) == 0 && event(events, u32::MAX) == (0, COMPLETE));

        // Paused before the end, it never comes.
        check("paused", again(1) == 0 && call!(control, 7) == 0 && call!(control, 8) == 0);
        check("no end", event(events, 1000) == (NO_EVENT, 0));

        // Twice as fast, with a window that hears of the end by a message.
        let class = [0, DefWindowProcA as *const () as u32, 0, 0, 0, 0, 0, 0, 0, c"Game".as_ptr() as u32];
        RegisterClassA(&class);
        let window = CreateWindowExA(0, c"Game".as_ptr(), null(), 0, 0, 0, 9, 9, 0, 0, 0, 0);
        let notify = |window: u32| call!(events, 13, window => u32, TOLD => u32, 7 => u32);
        check("notice", notify(window) == 0);
        let position = ask(interface(0xB2));
        let (start, middle) = (0.0, 1.5);
        check("to the start", call!(position, 8, start => f64) == 0 && call!(position, 8, middle => f64) != 0);
        let mut rate = 0.0;
        check("usual speed", call!(position, 15, &mut rate => *mut f64) == 0 && rate == 1.0);
        let set_rate = |rate: f64| call!(position, 14, rate => f64);
        check("fast", set_rate(2.0) == 0 && set_rate(0.0) == 0x8007_0057);
        check("is fast", call!(position, 15, &mut rate => *mut f64) == 0 && rate == 2.0);
        check("third time", call!(control, 7) == 0);
        let mut message = [0; 7];
        check("told", GetMessageA(&mut message, window, TOLD, TOLD) == 1 && message[2..4] == [0, 7]);
        check("and the end", event(events, 0) == (0, COMPLETE) && notify(0) == 0 && call!(position, 2) == 0);
        check("released", [graph, control, seeking, audio].iter().all(|&object| call!(object, 2) == 0));
        check("still there", event(events, 0) == (NO_EVENT, 0) && call!(events, 2) == 0);
    }
    print(b"ok");
    finish(0)
}
