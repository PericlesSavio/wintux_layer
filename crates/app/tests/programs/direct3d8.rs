//! Draws with Direct3D 8: corners already on the screen, from memory and from buffers, with a texture, in colors of
//! 16 and of 32 bits.

#![no_std]
#![no_main]

mod windows;
use core::mem::transmute;
use core::ptr::null;
use windows::*;

#[link(name = "d3d8", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn Direct3DCreate8(version: u32) -> Object;
}

/// An object of COM: the address of the list with its functions.
type Object = *const *const u32;

/// Calls the function with this number, where every parameter has 4 bytes.
macro_rules! call {
    ($object:expr, $number:expr $(, $parameter:expr)*) => {{
        let object: Object = $object;
        let function = object.read().add($number).read();
        transmute::<u32, extern "stdcall" fn(Object $(, call!(@number $parameter))*) -> u32>(function)(
            object $(, $parameter as u32)*
        )
    }};
    (@number $parameter:expr) => { u32 };
}

const TEXTURE: usize = 61;
const DRAW: usize = 70;
const TRIANGLES: u32 = 4;
const FAN: u32 = 6;
const RGB565: u32 = 23;
const RGB8888: u32 = 22;
const ARGB8888: u32 = 21;
const DEPTH: u32 = 80;
const INVALID_CALL: u32 = 0x8876_086C;

/// A corner: its place, its depth, its distance, its color and its place in the texture.
type Corner = [u32; 7];

fn corner(x: f32, y: f32, z: f32, color: u32, u: f32, v: f32) -> Corner {
    [x.to_bits(), y.to_bits(), z.to_bits(), 1.0_f32.to_bits(), color, u.to_bits(), v.to_bits()]
}

/// A square, in the order of a fan.
fn square(from: f32, to: f32, z: f32, color: u32) -> [Corner; 4] {
    [
        corner(from, from, z, color, 0.0, 0.0),
        corner(to, from, z, color, 1.0, 0.0),
        corner(to, to, z, color, 1.0, 1.0),
        corner(from, to, z, color, 0.0, 1.0),
    ]
}

/// What is at a place of the surface where the device draws.
unsafe fn point(device: Object, x: usize, y: usize) -> u32 {
    let (mut back, mut description, mut place): (Object, _, _) = (null(), [0u32; 8], [0u32; 2]);
    // SAFETY: the functions are the ones of `d3d8.h`, and the place is inside the surface.
    unsafe {
        check("waiting surface", call!(device, 16, 0, 0, &raw mut back) == 0);
        check("its description", call!(back, 8, &raw mut description) == 0 && description[6..] == [640, 480]);
        check("to read", call!(back, 9, &raw mut place, 0, 0x10) == 0);
        let row = place[1] as usize + y * place[0] as usize;
        let color = if description[0] == RGB565 {
            u32::from(((row + x * 2) as *const u16).read())
        } else {
            ((row + x * 4) as *const u32).read()
        };
        check("done", call!(back, 10) == 0);
        call!(back, 2);
        color
    }
}

unsafe fn first_questions(direct3d: Object) {
    let (mut mode, mut caps) = ([0u32; 4], [7u32; 54]);
    // SAFETY: the functions are the ones of `d3d8.h`, and every pointer is valid during its call.
    unsafe {
        check("one card", call!(direct3d, 4) == 1);
        let count = call!(direct3d, 6, 0);
        let has = |wanted: [u32; 4]| {
            (0..count).any(|number| {
                let mut mode = [0u32; 4];
                call!(direct3d, 7, 0, number, &raw mut mode) == 0 && mode == wanted
            })
        };
        check("modes", has([1024, 768, 60, RGB565]) && has([1024, 768, 60, RGB8888]));
        check("no more", call!(direct3d, 7, 0, count, &raw mut mode) == INVALID_CALL);
        check("now", call!(direct3d, 8, 0, &raw mut mode) == 0 && mode == [800, 600, 60, RGB565]);
        check("same colors", call!(direct3d, 9, 0, 1, RGB565, RGB565, 0) == 0);
        check("other colors", call!(direct3d, 9, 0, 1, RGB565, RGB8888, 0) != 0);
        let is_ready = |usage: u32, kind: u32, format: u32| call!(direct3d, 10, 0, 1, RGB565, usage, kind, format) == 0;
        check("formats", is_ready(0, 3, ARGB8888) && is_ready(2, 1, DEPTH) && !is_ready(2, 1, 75));
        check("abilities", call!(direct3d, 13, 0, 1, &raw mut caps) == 0 && caps[52] == 0 && caps[53] == 7);
        check("only the card", call!(direct3d, 13, 0, 2, &raw mut caps) != 0);
    }
}

/// Two by two: red, green, blue, and a white one that is not opaque at all.
unsafe fn new_texture(device: Object) -> Object {
    let (mut texture, mut place): (Object, _) = (null(), [0u32; 2]);
    // SAFETY: the texture has two rows of two points of 4 bytes.
    unsafe {
        check("texture", call!(device, 20, 2, 2, 0, 0, ARGB8888, 1, &raw mut texture) == 0);
        check("its levels", call!(texture, 13) == 2);
        check("locked", call!(texture, 16, 0, &raw mut place, 0, 0) == 0);
        (place[1] as *mut [u32; 2]).write([0xFFFF_0000, 0xFF00_FF00]);
        ((place[1] + place[0]) as *mut [u32; 2]).write([0xFF00_00FF, 0x00FF_FFFF]);
        check("unlocked", call!(texture, 17, 0) == 0);
        whole_of(device, texture);
    }
    texture
}

/// A surface says what it is a part of: a texture or, for the one where the device draws, the device.
unsafe fn whole_of(device: Object, texture: Object) {
    const TEXTURE_ID: [u32; 4] = [0xB421_1CFA, 0x4A9F_51B9, 0x99DB_78AB, 0x8E67_BBB2];
    const DEVICE_ID: [u32; 4] = [0x7385_E5DF, 0x46D5_8FE8, 0xD8F7_B686, 0xD9B2_E985];
    let (mut level, mut back, mut whole): (Object, Object, Object) = (null(), null(), null());
    // SAFETY: the functions are the ones of `d3d8.h`, and every pointer is valid during its call.
    unsafe {
        check("a level", call!(texture, 15, 0, &raw mut level) == 0);
        check("its texture", call!(level, 7, TEXTURE_ID.as_ptr(), &raw mut whole) == 0 && whole == texture);
        call!(whole, 2);
        call!(level, 2);
        check("the back buffer", call!(device, 16, 0, 0, &raw mut back) == 0);
        check("not of a texture", call!(back, 7, TEXTURE_ID.as_ptr(), &raw mut whole) != 0 && whole.is_null());
        check("its device", call!(back, 7, DEVICE_ID.as_ptr(), &raw mut whole) == 0 && whole == device);
        call!(whole, 2);
        call!(back, 2);
    }
}

/// Draws the squares, and looks at what they left. `color` gives a color as the surface has it.
unsafe fn drawings(device: Object, color: fn(u32) -> u32) {
    // SAFETY: the functions are the ones of `d3d8.h`, and every pointer is valid during its call.
    unsafe {
        check("clear", call!(device, 36, 0, 0, 3, 0x0000_00FF, 1.0_f32.to_bits(), 0) == 0);
        check("background", point(device, 600, 400) == color(0xFF));
        check("format of corners", call!(device, 76, 0x144) == 0);
        let near = square(10.0, 20.0, 0.25, 0xFF00_FF00);
        let far = square(15.0, 40.0, 0.5, 0xFFFF_0000);
        check("near", call!(device, DRAW + 2, FAN, 2, near.as_ptr(), 28) == 0);
        check("far", call!(device, DRAW + 2, FAN, 2, far.as_ptr(), 28) == 0);
        check("behind", point(device, 17, 17) == color(0xFF00) && point(device, 30, 30) == color(0xFF_0000));

        let texture = new_texture(device);
        check("with texture", call!(device, TEXTURE, 0, texture) == 0);
        // Mixed by how opaque each point is.
        for (kind, value) in [(27, 1), (19, 5), (20, 6)] {
            call!(device, 50, kind, value);
        }
        for kind in [4, 5, 6] {
            call!(device, 63, 0, kind, [2, 2, 0][kind as usize - 4]);
        }
        let whole = square(100.0, 120.0, 0.1, u32::MAX);
        check("drawn", call!(device, DRAW + 2, FAN, 2, whole.as_ptr(), 28) == 0);
        let found = [(105, 105), (115, 105), (105, 115), (115, 115)].map(|(x, y)| point(device, x, y));
        check("its points", found == [0xFF_0000, 0xFF00, 0xFF, 0xFF].map(color));
        call!(device, 50, 27, 0);
        check("without texture", call!(device, TEXTURE, 0, 0) == 0);
        check("texture goes", call!(texture, 2) == 0);
        buffers(device, color);
    }
}

/// The same from buffers, with the corners in the order of a list, and states that change together.
unsafe fn buffers(device: Object, color: fn(u32) -> u32) {
    let (mut corners, mut order, mut place): (Object, Object, _) = (null(), null(), 0u32);
    // SAFETY: the functions are the ones of `d3d8.h`, and nothing is written after the end of the buffers.
    unsafe {
        check("corners", call!(device, 23, 8 * 28, 8, 0x144, 0, &raw mut corners) == 0);
        check("their memory", call!(corners, 11, 0, 0, &raw mut place, 0) == 0);
        let squares = [square(200.0, 210.0, 0.1, 0xFF12_3456), square(220.0, 230.0, 0.1, 0xFFFF_FFFF)];
        (place as *mut [[Corner; 4]; 2]).write(squares);
        call!(corners, 12);
        check("order", call!(device, 24, 12, 8, 101, 0, &raw mut order) == 0);
        check("its memory", call!(order, 11, 0, 0, &raw mut place, 0) == 0);
        (place as *mut [u16; 6]).write([0, 1, 2, 0, 2, 3]);
        call!(order, 12);
        check("chosen", call!(device, 83, 0, corners, 28) == 0 && call!(device, 85, order, 4) == 0);
        // The device has them, so they stay.
        check("still there", call!(corners, 2) == 1 && call!(order, 2) == 1);
        check("in order", call!(device, DRAW + 1, TRIANGLES, 0, 4, 0, 2) == 0);
        check(
            "second square",
            [(225, 225), (205, 205)].map(|(x, y)| point(device, x, y)) == [0xFF_FFFF, 0xFF].map(color),
        );
        check(
            "one after the other",
            call!(device, DRAW, FAN, 0, 2) == 0 && point(device, 205, 205) == color(0x12_3456),
        );
        check("too many", call!(device, DRAW, FAN, 4, 3) == INVALID_CALL);

        let (mut block, mut value) = (0u32, 0u32);
        check("begin", call!(device, 52) == 0 && call!(device, 50, 60, 0x1234) == 0);
        check("only written down", call!(device, 51, 60, &raw mut value) == 0 && value == 0);
        check("end", call!(device, 53, &raw mut block) == 0 && call!(device, 54, block) == 0);
        check("together", call!(device, 51, 60, &raw mut value) == 0 && value == 0x1234);
        check("forgotten", call!(device, 56, block) == 0 && call!(device, 54, block) == INVALID_CALL);
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    let mut device: Object = null();
    // SAFETY: the functions are the ones of `d3d8.h`, and every pointer is valid during its call.
    unsafe {
        let direct3d = Direct3DCreate8(220);
        first_questions(direct3d);
        // A screen of 640x480 with depth, drawn at once and shown without waiting.
        let mut screen = [640, 480, RGB565, 1, 0, 1, 0, 0, 1, DEPTH, 0, 0, 0x8000_0000];
        check("device", call!(direct3d, 15, 0, 1, 0, 0x20, screen.as_ptr(), &raw mut device) == 0);
        drawings(device, |color| (color >> 8 & 0xF800) | (color >> 5 & 0x07E0) | (color >> 3 & 0x1F));
        check("shown", call!(device, 15, 0, 0, 0, 0) == 0);
        screen[2] = RGB8888;
        check("another screen", call!(device, 14, screen.as_ptr()) == 0);
        drawings(device, |color| color);
        check("shown too", call!(device, 15, 0, 0, 0, 0) == 0);
        let (mut picture, mut place): (Object, _) = (null(), [0u32; 2]);
        check("picture", call!(device, 27, 640, 480, ARGB8888, &raw mut picture) == 0);
        check("of the screen", call!(device, 30, picture) == 0 && call!(picture, 9, &raw mut place, 0, 0) == 0);
        check("its color", ((place[1] + 17 * place[0] + 17 * 4) as *const u32).read() == 0xFF00_FF00);
        check("all gone", call!(picture, 2) == 0 && call!(device, 2) == 0 && call!(direct3d, 2) == 0);
    }
    print(b"ok");
    finish(0)
}
