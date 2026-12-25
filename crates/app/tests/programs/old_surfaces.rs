//! Surfaces of the first DirectDraw that become newer ones, the places of the sounds, and a scene of Direct3D 7.

#![no_std]
#![no_main]

mod windows;
use core::mem::transmute;
use core::ptr::null_mut;
use windows::*;

#[link(name = "ddraw", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DirectDrawCreate(driver: u32, to: *mut Object, outer: u32) -> u32;
    fn DirectDrawCreateEx(driver: u32, to: *mut Object, interface: *const [u8; 16], outer: u32) -> u32;
    fn DirectDrawEnumerateExA(
        function: extern "stdcall" fn(*const u8, *const i8, *const i8, *mut u32, u32) -> i32,
        to: *mut u32,
        flags: u32,
    ) -> u32;
}

#[link(name = "dsound", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DirectSoundCreate(card: u32, to: *mut Object, outer: u32) -> u32;
}

/// The linker asks for it in programs with numbers with a fraction.
#[unsafe(no_mangle)]
static _fltused: i32 = 0;

type Object = *const *const [u32; 49];
type Id = *const [u8; 16];

macro_rules! call {
    ($object:expr, $position:expr $(, $argument:expr => $kind:ty)*) => {{
        let object: Object = $object;
        let function = transmute::<u32, extern "stdcall" fn(Object $(, $kind)*) -> u32>((**object)[$position]);
        function(object $(, $argument)*)
    }};
}

const SURFACE_2: [u8; 16] = *b"\x85\x58\x80\x57\xec\x6e\xcf\x11\x94\x41\xa8\x23\x03\xc1\x0e\x27";
const SURFACE_3: [u8; 16] = *b"\x00\x4e\x04\xda\xb2\x69\xd0\x11\xa1\xd5\x00\xaa\x00\xb8\xdf\xbb";
const SURFACE_4: [u8; 16] = *b"\x30\x86\x2b\x0b\x35\xad\xd0\x11\x8e\xa6\x00\x60\x97\x97\xea\x5b";
const DRAW_7: [u8; 16] = *b"\xc0\x5e\xe6\x15\x9c\x3b\xd2\x11\xb9\x2f\x00\x60\x97\x97\xea\x5b";
/// `IID_IDirect3D7` and `IID_IDirect3DRGBDevice`.
const DIRECT3D_7: [u8; 16] = *b"\x77\x9e\x04\xf5\x61\x48\xd2\x11\xa4\x07\x00\xa0\xc9\x06\x29\xa8";
const BY_SOFTWARE: [u8; 16] = *b"\x60\x5c\x66\xa4\x73\x26\xcf\x11\xa3\x1a\x00\xaa\x00\xb9\x33\x56";
const LISTENER: [u8; 16] = *b"\x84\xfa\x9a\x27\x81\x49\xce\x11\xa5\x21\x00\x20\xaf\x0b\xe5\x60";
const PLACE: [u8; 16] = *b"\x86\xfa\x9a\x27\x81\x49\xce\x11\xa5\x21\x00\x20\xaf\x0b\xe5\x60";

const QUERY_INTERFACE: usize = 0;
const RELEASE: usize = 2;
// Of DirectDraw.
const CREATE_SURFACE: usize = 6;
const GET_VERTICAL_BLANK: usize = 17;
const SET_COOPERATIVE_LEVEL: usize = 20;
// Of a surface.
const GET_CAPS: usize = 14;
const GET_COLOR_KEY: usize = 16;
const GET_PALETTE: usize = 20;
const LOCK: usize = 25;
const SET_COLOR_KEY: usize = 29;
const UNLOCK: usize = 32;
const SET_PRIVATE_DATA: usize = 40;
const GET_PRIVATE_DATA: usize = 41;
const FREE_PRIVATE_DATA: usize = 42;

const NO_COLOR_KEY: u32 = 0x8876_00D7;
const NO_PALETTE: u32 = 0x8876_023C;
const NOT_FOUND: u32 = 0x8876_00FF;
const MORE_DATA: u32 = 0x8876_02B2;

extern "stdcall" fn screen(id: *const u8, _: *const i8, _: *const i8, count: *mut u32, monitor: u32) -> i32 {
    check("the only screen", id.is_null() && monitor == 0);
    // SAFETY: it is the counter given below.
    unsafe { *count += 1 };
    1
}

/// The primary surface.
const PRIMARY: [u32; 31] = {
    let mut description = [0; 31];
    (description[0], description[1], description[26]) = (108, 1, 0x200);
    description
};

unsafe fn surfaces() {
    // SAFETY: every pointer is valid during the call that receives it, and the objects while they are used.
    unsafe {
        let mut count = 0;
        check("screens", DirectDrawEnumerateExA(screen, &mut count, 0) == 0 && count == 1);
        let (mut draw, mut surface, mut newer): (Object, Object, Object) = (null_mut(), null_mut(), null_mut());
        check("draw", DirectDrawCreate(0, &mut draw, 0) == 0);
        check("level", call!(draw, SET_COOPERATIVE_LEVEL, 0 => u32, 8 => u32) == 0);
        let mut is_between = 7;
        check("the picture", call!(draw, GET_VERTICAL_BLANK, &mut is_between => *mut u32) == 0 && is_between < 2);
        let create = |draw, to: &mut Object| call!(draw, CREATE_SURFACE, &PRIMARY => *const [u32; 31], to => *mut Object, 0 => u32);
        check("screen", create(draw, &mut surface) == 0);
        for id in [&SURFACE_2, &SURFACE_3, &SURFACE_4] {
            check("newer", call!(surface, QUERY_INTERFACE, id => Id, &mut newer => *mut Object) == 0);
            check("the same", newer == surface);
        }

        let mut caps = [7u32; 4];
        check("caps", call!(surface, GET_CAPS, &mut caps => *mut [u32; 4]) == 0);
        check("of the screen", caps[0] & 0x200 != 0 && caps[1..] == [0; 3]);
        let mut key = [0u32; 2];
        check("no key", call!(surface, GET_COLOR_KEY, 8 => u32, &mut key => *mut [u32; 2]) == NO_COLOR_KEY);
        check("key", call!(surface, SET_COLOR_KEY, 8 => u32, &[5, 5] => *const [u32; 2]) == 0);
        check("its key", call!(surface, GET_COLOR_KEY, 8 => u32, &mut key => *mut [u32; 2]) == 0 && key == [5, 5]);
        let mut palette: Object = null_mut();
        check("no palette", call!(surface, GET_PALETTE, &mut palette => *mut Object) == NO_PALETTE);

        let mut note = [0u8; 4];
        let mut size = 2u32;
        let set = call!(surface, SET_PRIVATE_DATA, &DRAW_7 => Id, b"note" => *const [u8; 4], 4 => u32, 0 => u32);
        check("a note", set == 0);
        let small = call!(surface, GET_PRIVATE_DATA, &DRAW_7 => Id, &mut note => *mut [u8; 4], &mut size => *mut u32);
        check("does not fit", small == MORE_DATA && size == 4);
        let read = call!(surface, GET_PRIVATE_DATA, &DRAW_7 => Id, &mut note => *mut [u8; 4], &mut size => *mut u32);
        check("is read", read == 0 && note == *b"note");
        check("is taken", call!(surface, FREE_PRIVATE_DATA, &DRAW_7 => Id) == 0);
        check("is not there", call!(surface, FREE_PRIVATE_DATA, &DRAW_7 => Id) == NOT_FOUND);

        // Only one screen, until its DirectDraw goes, even with users left.
        let mut other: Object = null_mut();
        check("only one", create(draw, &mut other) != 0);
        check("draw released", call!(draw, RELEASE) == 0);
        check("another draw", DirectDrawCreate(0, &mut draw, 0) == 0 && create(draw, &mut other) == 0);
        check("screen released", call!(other, RELEASE) == 0 && call!(draw, RELEASE) == 0);
    }
}

unsafe fn sounds() {
    // SAFETY: as in `surfaces`.
    unsafe {
        const CREATE_BUFFER: usize = 3;
        const COMPACT: usize = 7;
        const GET_POSITION: usize = 10;
        const SET_POSITION: usize = 19;
        const COMMIT: usize = 17;
        let mut sound: Object = null_mut();
        check("sound", DirectSoundCreate(0, &mut sound, 0) == 0 && call!(sound, COMPACT) == 0);
        let format = [1u16, 1, 8000, 0, 8000, 0, 1, 8, 0];
        let buffer_of = |flags, size, format| {
            let mut buffer: Object = null_mut();
            let description = [20u32, flags, size, 0, format];
            let made =
                call!(sound, CREATE_BUFFER, &description => *const [u32; 5], &mut buffer => *mut Object, 0 => u32);
            check("buffer", made == 0);
            buffer
        };
        let primary = buffer_of(0x11, 0, 0);
        let mut listener: Object = null_mut();
        check("ears", call!(primary, QUERY_INTERFACE, &LISTENER => Id, &mut listener => *mut Object) == 0);
        check("ready", call!(listener, COMMIT) == 0 && call!(listener, RELEASE) == 0);
        let buffer = buffer_of(0x10, 800, format.as_ptr().addr() as u32);
        let mut place: Object = null_mut();
        check("place", call!(buffer, QUERY_INTERFACE, &PLACE => Id, &mut place => *mut Object) == 0);
        let moved = call!(place, SET_POSITION, 1.0 => f32, 2.0 => f32, 3.0 => f32, 0 => u32);
        let mut position = [0f32; 3];
        check("moved", moved == 0 && call!(place, GET_POSITION, &mut position => *mut [f32; 3]) == 0);
        check("is there", position == [1.0, 2.0, 3.0]);
        check("place released", call!(place, RELEASE) == 0 && call!(buffer, RELEASE) == 0);
    }
}

unsafe fn scene() {
    // SAFETY: as in `surfaces`.
    unsafe {
        const CREATE_DEVICE: usize = 4;
        const BEGIN: usize = 5;
        const END: usize = 6;
        const CLEAR: usize = 10;
        const DRAW: usize = 25;
        const SET_VIEWPORT: usize = 13;
        const SET_STATE: usize = 20;
        const LIGHTS: u32 = 137;
        const DEPTH: u32 = 7;
        const TRIANGLES: u32 = 4;
        /// Places on the screen, and a color.
        const ON_SCREEN: u32 = 0x044;
        let (mut draw, mut space): (Object, Object) = (null_mut(), null_mut());
        check("draw 7", DirectDrawCreateEx(0, &mut draw, &DRAW_7, 0) == 0);
        check("space", call!(draw, QUERY_INTERFACE, &DIRECT3D_7 => Id, &mut space => *mut Object) == 0);
        let mut again: Object = null_mut();
        check("and back", call!(space, QUERY_INTERFACE, &DRAW_7 => Id, &mut again => *mut Object) == 0);
        check("space released", !again.is_null() && call!(again, RELEASE) == 0);
        // Of 16 by 16 points, to draw a scene in it.
        let mut description = [0u32; 31];
        description[..4].copy_from_slice(&[124, 7, 16, 16]);
        description[26] = 0x2040;
        let (mut target, mut device): (Object, Object) = (null_mut(), null_mut());
        let made = call!(draw, CREATE_SURFACE, &description => *const [u32; 31], &mut target => *mut Object, 0 => u32);
        check("target", made == 0);
        let made = call!(space, CREATE_DEVICE, &BY_SOFTWARE => Id, target => Object, &mut device => *mut Object);
        check("device", made == 0);
        let viewport = [0, 0, 16, 16, 0f32.to_bits(), 1f32.to_bits()];
        check("viewport", call!(device, SET_VIEWPORT, &viewport => *const [u32; 6]) == 0);
        check("no lights", call!(device, SET_STATE, LIGHTS => u32, 0 => u32) == 0);
        check("no depth", call!(device, SET_STATE, DEPTH => u32, 0 => u32) == 0);
        let blue = call!(device, CLEAR, 0 => u32, 0 => u32, 1 => u32, 0xFF00_00FF => u32, 1.0 => f32, 0 => u32);
        check("clear", blue == 0);
        let corner = |x: f32, y: f32| [x.to_bits(), y.to_bits(), 0, 1f32.to_bits(), 0xFFFF_0000];
        // The upper left half.
        let corners = [corner(0.0, 0.0), corner(16.0, 0.0), corner(0.0, 16.0)];
        check("begin", call!(device, BEGIN) == 0);
        let drawn = call!(device, DRAW, TRIANGLES => u32, ON_SCREEN => u32, &corners => *const [[u32; 5]; 3],
            3 => u32, 0 => u32);
        check("triangle", drawn == 0 && call!(device, END) == 0);
        let mut locked = [0u32; 31];
        locked[0] = 124;
        let read = call!(target, LOCK, null_mut() => *mut u32, &mut locked => *mut [u32; 31], 1 => u32, 0 => u32);
        check("lock", read == 0);
        let pixel = |x: u32, y: u32| {
            core::ptr::with_exposed_provenance::<u16>((locked[9] + y * locked[4] + x * 2) as usize).read()
        };
        check("red", pixel(2, 2) == 0xF800);
        check("blue", pixel(14, 14) == 0x001F);
        check("unlock", call!(target, UNLOCK, null_mut() => *mut u32) == 0);
        check("ends", call!(device, RELEASE) == 0 && call!(target, RELEASE) == 0);
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: each one says why.
    unsafe {
        surfaces();
        sounds();
        scene();
    }
    print(b"ok");
    finish(0)
}
