//! Draws with Direct3D as Arcturus does: triangles that it already placed on the screen, with depth and a texture, and
//! reads them back. Then it asks for a film, which cannot be played yet: it ends before its first frame.

#![no_std]
#![no_main]

mod windows;
use core::mem::transmute;
use core::ptr::null;
use windows::*;

#[link(name = "ddraw", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DirectDrawCreate(driver: u32, to: *mut Object, outer: u32) -> u32;
}

#[link(name = "ole32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CoCreateInstance(class: *const [u8; 16], outer: u32, context: u32, id: *const [u8; 16], to: *mut Object) -> u32;
}

type Object = *const *const [u32; 48];
type Description = [u32; 27];

macro_rules! call {
    ($object:expr, $position:expr $(, $argument:expr => $kind:ty)*) => {{
        let object: Object = $object;
        let function = transmute::<u32, extern "stdcall" fn(Object $(, $kind)*) -> u32>((**object)[$position]);
        function(object $(, $argument)*)
    }};
}

const DRAW4: [u8; 16] = *b"\x9a\x50\x59\x9c\xbd\x39\xd1\x11\x8c\x4a\x00\xc0\x4f\xd9\x30\xc5";
const DIRECT3D3: [u8; 16] = *b"\x40\x32\x22\xbb\x2b\xe7\xd0\x11\xa9\xb4\x00\xaa\x00\xc0\x99\x3e";
const TEXTURE2: [u8; 16] = *b"\x02\x15\x28\x93\xf8\x8c\xd0\x11\x89\xab\x00\xa0\xc9\x05\x41\x29";
const SURFACE4: [u8; 16] = *b"\x30\x86\x2b\x0b\x35\xad\xd0\x11\x8e\xa6\x00\x60\x97\x97\xea\x5b";
/// `CLSID_AMMultiMediaStream`, `IID_IAMMultiMediaStream` and `IID_IDirectDrawMediaStream`.
const FILM_CLASS: [u8; 16] = *b"\xe5\x7c\xc4\x49\xa4\x9b\xd0\x11\x82\x12\x00\xc0\x4f\xc3\x2c\x45";
const FILM: [u8; 16] = *b"\x5c\x59\xbe\xbe\x6f\x9a\xd0\x11\x8f\xde\x00\xc0\x4f\xd9\x18\x9d";
const STREAM: [u8; 16] = *b"\xce\x4f\x10\xf4\x70\x9a\xd0\x11\x8f\xde\x00\xc0\x4f\xd9\x18\x9d";
const ENDED: u32 = 0x0004_0003;

/// Numbers by their bits: there is no library for floating numbers here.
const HALF: u32 = 0x3F00_0000;
const ONE: u32 = 0x3F80_0000;
const SIXTEEN: u32 = 0x4180_0000;

/// A corner on the screen: its place, its depth, how near it is, its color and its place in the texture.
type Corner = [u32; 7];
const FORMAT: u32 = 0x144;

fn surface(side: u32, capabilities: u32) -> Description {
    let mut description = [0; 27];
    (description[0], description[1], description[2], description[3]) = (108, 0x7, side, side);
    description[26] = capabilities;
    description
}

/// The point at a place of a surface.
fn point(surface: Object, x: u32, y: u32) -> u16 {
    let mut locked: Description = [0; 27];
    locked[0] = 108;
    // SAFETY: the place is inside the surface, which is locked.
    unsafe {
        let nothing = null::<[i32; 4]>();
        let to = &raw mut locked;
        check("lock", call!(surface, 25, nothing => *const [i32; 4], to => *mut Description, 1 => u32, 0 => u32) == 0);
        let color = ((locked[9] + y * locked[4] + x * 2) as *const u16).read_volatile();
        check("unlock", call!(surface, 32, 0 => u32) == 0);
        color
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during the call that receives it, and every object while it is used.
    unsafe {
        let (mut first, mut draw, mut direct3d): (Object, Object, Object) = (null(), null(), null());
        check("draw", DirectDrawCreate(0, &mut first, 0) == 0);
        check("draw 4", call!(first, 0, &DRAW4 => *const [u8; 16], &mut draw => *mut Object) == 0);
        check("direct3d", call!(draw, 0, &DIRECT3D3 => *const [u8; 16], &mut direct3d => *mut Object) == 0);
        let make = |description: Description| {
            let mut surface: Object = null();
            let made = call!(draw, 6, &description => *const Description, &mut surface => *mut Object, 0 => u32);
            check("surface", made == 0);
            surface
        };
        let target = make(surface(32, 0x2000 | 0x40));
        let mut depth = surface(32, 0x2_0000);
        // Its format: only depth, with 16 bits.
        depth[1] |= 0x1000;
        (depth[18], depth[19], depth[21]) = (32, 0x400, 16);
        check("depth attached", call!(target, 3, make(depth) => Object) == 0);

        let mut device: Object = null();
        let made = call!(direct3d, 8, null::<[u8; 16]>() => *const [u8; 16], target => Object,
            &mut device => *mut Object, 0 => u32);
        check("device", made == 0);
        let mut viewport: Object = null();
        check("viewport", call!(direct3d, 6, &mut viewport => *mut Object, 0 => u32) == 0);
        check("added", call!(device, 5, viewport => Object) == 0);
        check("current", call!(device, 12, viewport => Object) == 0);
        let mut area = [0u32; 11];
        (area[0], area[3], area[4]) = (44, 32, 32);
        check("area", call!(viewport, 17, &area => *const [u32; 11]) == 0);
        let clear = |color: u32| {
            let all = [0u32, 0, 32, 32];
            call!(viewport, 20, 1 => u32, &all => *const [u32; 4], 3 => u32, color => u32, ONE => u32, 0 => u32)
        };
        check("clear", clear(0x0000_00FF) == 0);

        // A white texture, with one point that is not opaque.
        let mut description = surface(2, 0x1000);
        description[1] |= 0x1000;
        description[18..26].copy_from_slice(&[32, 0x41, 0, 16, 0x7C00, 0x03E0, 0x001F, 0x8000]);
        let picture = make(description);
        let mut locked: Description = [0; 27];
        locked[0] = 108;
        let to = &raw mut locked;
        let nothing = null::<[i32; 4]>();
        check("lock", call!(picture, 25, nothing => *const [i32; 4], to => *mut Description, 1 => u32, 0 => u32) == 0);
        for (at, color) in [(0, 0xFFFF_u16), (2, 0x7FFF), (locked[4], 0xFFFF), (locked[4] + 2, 0xFFFF)] {
            ((locked[9] + at) as *mut u16).write_volatile(color);
        }
        check("unlock", call!(picture, 32, 0 => u32) == 0);
        let mut texture: Object = null();
        check("texture", call!(picture, 0, &TEXTURE2 => *const [u8; 16], &mut texture => *mut Object) == 0);
        check("its stage", call!(device, 38, 0 => u32, texture => Object) == 0);
        // Depth, points that are not opaque, and both sides of the triangles.
        for (state, value) in [(7, 1), (14, 1), (23, 4), (15, 1), (25, 5), (24, 0), (22, 1)] {
            check("state", call!(device, 22, state => u32, value => u32) == 0);
        }

        // The left and upper quarter in red, near.
        let square = |depth: u32, color: u32, side: u32| -> [Corner; 4] {
            [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, y)| [x * side, y * side, depth, ONE, color, x * ONE, y * ONE])
        };
        let red = square(HALF, 0xFFFF_0000, SIXTEEN);
        let strip = |corners: &[Corner; 4]| call!(device, 28, 5 => u32, FORMAT => u32, corners => *const [Corner; 4], 4 => u32, 0 => u32);
        check("scene", call!(device, 9) == 0);
        check("draw it", strip(&red) == 0);
        // All of it in green, but farther.
        let green = square(0x3F40_0000, 0xFF00_FF00, 0x4200_0000);
        let order = [0u16, 1, 2, 2, 1, 3];
        let drawn = call!(device, 29, 4 => u32, FORMAT => u32, &green => *const [Corner; 4], 4 => u32,
            &order => *const [u16; 6], 6 => u32, 0 => u32);
        check("draw by order", drawn == 0);
        check("end of the scene", call!(device, 10) == 0);
        check("red is nearer", point(target, 2, 2) == 0xF800 && point(target, 2, 12) == 0xF800);
        // Where the point of the red square is not opaque, the green one is behind, which is opaque there.
        check("green behind", point(target, 12, 2) == 0x07E0);
        check("not opaque", point(target, 20, 2) == 0x001F);
        check("green", point(target, 2, 20) == 0x07E0 && point(target, 31, 31) == 0x07E0);
        // Corners with weights, for more than one world.
        let refused = call!(device, 28, 4 => u32, 0x106 => u32, &red => *const [Corner; 4], 3 => u32, 0 => u32);
        check("no weights", refused != 0);
        check("clear again", clear(0) == 0 && point(target, 2, 2) == 0);

        // The film, up to the surface with its frames.
        let mut film: Object = null();
        check("film", CoCreateInstance(&FILM_CLASS, 0, 1, &FILM, &mut film) == 0);
        check("start", call!(film, 12, 0 => u32, 0 => u32, 0 => u32) == 0);
        check("pictures", call!(film, 15, draw => Object, &STREAM => *const [u8; 16], 0 => u32, 0 => u32) == 0);
        let name = [0x61u16, 0x2E, 0x61, 0x76, 0x69, 0];
        check("not played", call!(film, 16, &name => *const [u16; 6], 4 => u32) == 0x8004_0218);
        let (mut some, mut stream): (Object, Object) = (null(), null());
        check("stream", call!(film, 4, &STREAM => *const [u8; 16], &mut some => *mut Object) == 0);
        check("of pictures", call!(some, 0, &STREAM => *const [u8; 16], &mut stream => *mut Object) == 0);
        let mut sample: Object = null();
        let made = call!(stream, 13, 0 => u32, 0 => u32, 0 => u32, &mut sample => *mut Object);
        check("sample", made == 0);
        let (mut frames, mut newest): (Object, Object) = (null(), null());
        let mut size = [0u32; 4];
        check("frames", call!(sample, 8, &mut frames => *mut Object, &mut size => *mut [u32; 4]) == 0);
        check("size", size[..2] == [0, 0] && size[2] > 0 && size[3] > 0);
        check("newest", call!(frames, 0, &SURFACE4 => *const [u8; 16], &mut newest => *mut Object) == 0);
        check("ended", call!(sample, 6, 0 => u32, 0 => u32, 0 => u32, 0 => u32) == ENDED);
        check("frames let go", call!(newest, 2) == 2 && call!(frames, 2) == 1);
        check("sample let go", call!(sample, 2) == 0);
        check("stream let go", call!(stream, 2) == 1 && call!(some, 2) == 0 && call!(film, 2) == 0);
    }
    print(b"ok");
    finish(0)
}
