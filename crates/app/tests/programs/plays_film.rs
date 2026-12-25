//! Plays a film with DirectShow, and draws in 32 bits with a screen for Direct3D, as Restricted Area does.

#![no_std]
#![no_main]

mod windows;
use core::mem::transmute;
use core::ptr::{null, null_mut};
use windows::*;

#[link(name = "ole32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CoCreateInstance(class: Id, outer: u32, context: u32, id: Id, to: *mut Object) -> u32;
}

#[link(name = "ddraw", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DirectDrawCreateEx(driver: u32, to: *mut Object, interface: Id, outer: u32) -> u32;
}

type Object = *const *const [u32; 49];
type Id = *const [u8; 16];

/// Calls a function of an object by its position in the table.
macro_rules! call {
    ($object:expr, $position:expr $(, $argument:expr => $kind:ty)*) => {{
        let object: Object = $object;
        let function = transmute::<u32, extern "stdcall" fn(Object $(, $kind)*) -> u32>((**object)[$position]);
        function(object $(, $argument)*)
    }};
}

/// SAFETY: the positions and the types are the ones of `ddraw.h`.
unsafe fn screen() {
    const DRAW_7: [u8; 16] = *b"\xc0\x5e\xe6\x15\x9c\x3b\xd2\x11\xb9\x2f\x00\x60\x97\x97\xea\x5b";
    unsafe {
        let mut draw: Object = null();
        check("draw 7", DirectDrawCreateEx(0, &mut draw, &DRAW_7, 0) == 0);
        let mode = call!(draw, 21, 1024 => u32, 768 => u32, 32 => u32, 0 => u32, 0 => u32);
        let mut rate = 0;
        check("mode", mode == 0 && call!(draw, 15, &mut rate => *mut u32) == 0 && rate == 60);
        // One buffer behind the screen, all of them for Direct3D.
        let mut description = [0u32; 31];
        description[..2].copy_from_slice(&[124, 0x21]);
        (description[5], description[26]) = (1, 0x2218);
        let (mut front, mut back): (Object, Object) = (null(), null());
        let made = call!(draw, 6, &description => *const [u32; 31], &mut front => *mut Object, 0 => u32);
        check("screen", made == 0);
        let wanted = [0x2004u32, 0, 0, 0];
        check("behind it", call!(front, 12, &wanted => *const [u32; 4], &mut back => *mut Object) == 0);
        let mut locked = [0u32; 31];
        locked[0] = 124;
        let result = call!(back, 25, null_mut() => *mut u32, &mut locked => *mut [u32; 31], 1 => u32, 0 => u32);
        check("four bytes", result == 0 && locked[4] >= 4096 && locked[21] == 32);
        check("ends", call!(back, 32, null_mut() => *mut u32) == 0 && call!(back, 2) == 1 && call!(front, 2) == 0);
    }
}

/// SAFETY: the positions and the types are the ones of `strmif.h` and `control.h`.
unsafe fn film() {
    const GRAPH: [u8; 16] = *b"\xb3\xeb\x36\xe4\x4f\x52\xce\x11\x9f\x53\x00\x20\xaf\x0b\xa7\x70";
    let interface = |first: u8| {
        let mut id = *b"\0\x68\xa8\x56\xd4\x0a\xce\x11\xb0\x3a\x00\x20\xaf\x0b\xa7\x70";
        id[0] = first;
        id
    };
    unsafe {
        let mut graph = null();
        check("graph", CoCreateInstance(&GRAPH, 0, 3, &interface(0xA9), &mut graph) == 0);
        let ask = |first: u8| {
            let mut object = null();
            check("interface", call!(graph, 0, &interface(first) => Id, &mut object => *mut Object) == 0);
            object
        };
        let (control, window, picture, events) = (ask(0xB1), ask(0xB4), ask(0xB5), ask(0xC0));
        let mut width = 0;
        check("nothing yet", call!(picture, 10, &mut width => *mut u32) == 0x8000_4002);
        // `film.avi`
        let name = [0x66u16, 0x69, 0x6C, 0x6D, 0x2E, 0x61, 0x76, 0x69, 0];
        check("render", call!(graph, 13, name.as_ptr() => *const u16, null() => *const u16) == 0);
        let mut height = 0;
        let asked = call!(picture, 10, &mut width => *mut u32) | call!(picture, 11, &mut height => *mut u32);
        check("size", asked == 0 && (width, height) == (8, 4));
        let mut owner = 9;
        check(
            "owner",
            call!(window, 29, 5 => u32) == 0 && call!(window, 30, &mut owner => *mut u32) == 0 && owner == 5,
        );
        check(
            "put",
            call!(window, 9, 0x4400_0000 => u32) == 0 && call!(window, 39, 1 => u32, 2 => u32, 3 => u32, 4 => u32) == 0,
        );
        let mut place = [0u32; 4];
        let [a, b, c, d] = &mut place;
        let got = call!(window, 40, a => *mut u32, b => *mut u32, c => *mut u32, d => *mut u32);
        check("place", got == 0 && place == [1, 2, 3, 4]);
        let (mut event, mut first, mut second) = (0, 0, 0);
        let end = call!(control, 7) == 0
            && call!(events, 8, &mut event => *mut u32, &mut first => *mut u32, &mut second => *mut u32, 10_000 => u32)
                == 0;
        check("end", end && event == 1);
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: each one says why.
    unsafe {
        screen();
        film();
    }
    print(b"ok");
    finish(0)
}
