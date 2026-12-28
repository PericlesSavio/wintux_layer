//! Asks DirectDraw for Direct3D and makes what Revenant makes with it: a device, a viewport with a background, a
//! texture whose pixels are partly transparent, and a triangle in its world, with a light.

#![no_std]
#![no_main]

mod windows;
use core::mem::transmute;
use core::ptr::{null, read_volatile, write_volatile};
use windows::*;

#[link(name = "ddraw", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DirectDrawCreate(driver: u32, to: *mut Object, outer: u32) -> u32;
}

type Object = *const *const [u32; 48];
type Description = [u32; 27];
type PixelFormat = [u32; 8];

macro_rules! call {
    ($object:expr, $position:expr $(, $argument:expr => $kind:ty)*) => {{
        let object: Object = $object;
        let function = transmute::<u32, extern "stdcall" fn(Object $(, $kind)*) -> u32>((**object)[$position]);
        function(object $(, $argument)*)
    }};
}

/// `IID_IDirect3D3`.
const DIRECT3D3: [u8; 16] = *b"\x40\x32\x22\xbb\x2b\xe7\xd0\x11\xa9\xb4\x00\xaa\x00\xc0\x99\x3e";
/// `IID_IDirect3DTexture2`.
const TEXTURE2: [u8; 16] = *b"\x02\x15\x28\x93\xf8\x8c\xd0\x11\x89\xab\x00\xa0\xc9\x05\x41\x29";
const INVALID_PARAMETERS: u32 = 0x8007_0057;
const INVALID_PIXEL_FORMAT: u32 = 0x8876_0091;
/// 16 bits: 4 for how opaque it is, and 4 for each color.
const ARGB_4444: PixelFormat = [32, 0x41, 0, 16, 0x0F00, 0x00F0, 0x000F, 0xF000];

static mut DEVICES: u32 = 0;
static mut FORMATS: u32 = 0;
static mut FORMAT: PixelFormat = [0; 8];

// Numbers by their bits: there is no library for floating numbers here.
const ONE: u32 = 0x3F80_0000;
const TWO: u32 = 0x4000_0000;
const THREE: u32 = 0x4040_0000;
const EIGHT: u32 = 0x4100_0000;
const HALF: u32 = 0x3F00_0000;
const MINUS: u32 = 0x8000_0000;

/// A triangle in the world of the game, turned to the eye, covers the surface. It is red by a light that goes forward,
/// and blue without it by the light that comes from everywhere.
unsafe fn draw_with_light(draw: Object, direct3d: Object) {
    // SAFETY: every pointer is valid during the call that receives it, and every object while it is used.
    unsafe {
        let mut wanted = [0; 27];
        (wanted[0], wanted[1], wanted[2], wanted[3]) = (108, 0x1007, 8, 8);
        wanted[18..26].copy_from_slice(&[32, 0x40, 0, 16, 0xF800, 0x07E0, 0x001F, 0]);
        wanted[26] = 0x2000 | 0x40;
        let mut surface: Object = null();
        check("target", call!(draw, 6, &wanted => *const Description, &mut surface => *mut Object, 0 => u32) == 0);
        let mut device: Object = null();
        let made = call!(direct3d, 8, null::<[u8; 16]>() => *const [u8; 16], surface => Object,
            &mut device => *mut Object, 0 => u32);
        check("device on it", made == 0);
        // `D3DDEVICEDESC` of the card, which draws, and mixes with colors two and four times brighter.
        let (mut card, mut software) = ([0u32; 63], [0u32; 63]);
        (card[0], software[0]) = (252, 252);
        let known = call!(device, 3, &mut card => *mut [u32; 63], &mut software => *mut [u32; 63]);
        check("card", known == 0 && card[2] != 0 && card[61] & 0x30 == 0x30);

        let mut viewport: Object = null();
        check("its viewport", call!(direct3d, 6, &mut viewport => *mut Object, 0 => u32) == 0);
        check("added to it", call!(device, 5, viewport => Object) == 0);
        check("its current one", call!(device, 12, viewport => Object) == 0);
        // `D3DVIEWPORT2`: from -1 to 1 to both sides, and from 0 to 1 in depth.
        let part = [44, 0, 0, 8, 8, ONE | MINUS, ONE, TWO, TWO, 0, ONE];
        check("part", call!(viewport, 17, &part => *const [u32; 11]) == 0);

        // `D3DMATERIAL`: white, with no light of its own and no bright spot.
        let mut colors = [0u32; 20];
        colors[0] = 80;
        colors[1..9].fill(ONE);
        let mut material: Object = null();
        check("its material", call!(direct3d, 5, &mut material => *mut Object, 0 => u32) == 0);
        check("colors", call!(material, 3, &colors => *const [u32; 20]) == 0);
        let mut handle = 0;
        check("its number", call!(material, 5, device => Object, &mut handle => *mut u32) == 0);
        check("in use", call!(device, 24, 1 => u32, handle => u32) == 0);
        check("ambient", call!(device, 24, 2 => u32, 0x0000_00FF => u32) == 0);

        // `D3DLIGHT2`: red, from one side, forward, and on.
        let mut red = [0u32; 20];
        (red[0], red[1], red[2], red[11], red[19]) = (80, 3, ONE, ONE, 1);
        let mut light: Object = null();
        check("light", call!(direct3d, 4, &mut light => *mut Object, 0 => u32) == 0);
        check("red", call!(light, 4, &red => *const [u32; 20]) == 0);
        check("light added", call!(viewport, 13, light => Object) == 0);
        check("only once", call!(viewport, 13, light => Object) == INVALID_PARAMETERS);

        // The place and the side of each corner.
        let forward = [0, 0, ONE | MINUS];
        let corner = |x: u32, y: u32| [x, y, HALF, forward[0], forward[1], forward[2]];
        let corners = [corner(ONE | MINUS, ONE), corner(THREE, ONE), corner(ONE | MINUS, THREE | MINUS)];
        let triangle =
            || call!(device, 28, 4 => u32, 0x12 => u32, &corners => *const [[u32; 6]; 3], 3 => u32, 0 => u32);
        let point = || {
            let mut locked = [0; 27];
            locked[0] = 108;
            let result = call!(surface, 25, null::<[i32; 4]>() => *const [i32; 4],
                &mut locked => *mut Description, 1 => u32, 0 => u32);
            check("lock the target", result == 0);
            let point = ((locked[9] + 3 * locked[4] + 6) as *const u16).read_volatile();
            check("unlock the target", call!(surface, 32, 0 => u32) == 0);
            point
        };
        check("scene begins", call!(device, 9) == 0);
        check("lit triangle", triangle() == 0);
        check("scene ends", call!(device, 10) == 0);
        check("red and blue", point() == 0xF81F);
        // `D3DCLIPSTATUS`: all of the surface was drawn on.
        let mut drawn = [9u32; 8];
        check(
            "drawn on",
            call!(device, 31, &mut drawn => *mut [u32; 8]) == 0 && drawn == [2, 0, 0, EIGHT, 0, EIGHT, 0, 0],
        );
        let chosen = [2, 0, ONE, TWO, ONE, TWO, 0, 0];
        check("starts again", call!(device, 30, &chosen => *const [u32; 8]) == 0);
        check("again", call!(device, 31, &mut drawn => *mut [u32; 8]) == 0 && drawn == chosen);

        check("light taken", call!(viewport, 14, light => Object) == 0);
        check("not there", call!(viewport, 14, light => Object) == INVALID_PARAMETERS);
        check("triangle", triangle() == 0);
        check("only blue", point() == 0x001F);
        check("light let go", call!(light, 2) == 0);
    }
}

/// Every device that Direct3D has, with its name.
extern "stdcall" fn device(
    _id: u32,
    _description: u32,
    name: *const u8,
    _card: u32,
    _software: u32,
    context: u32,
) -> u32 {
    // SAFETY: the name ends with a zero, and the count is only used here.
    unsafe {
        let is_named = (0..13).all(|at| *name.add(at) == b"RGB Emulation"[at]) && *name.add(13) == 0;
        check("device", is_named && context == 7);
        write_volatile(&raw mut DEVICES, read_volatile(&raw const DEVICES) + 1);
    }
    1
}

/// Every format that a texture may have.
extern "stdcall" fn texture_format(format: *const PixelFormat, _context: u32) -> u32 {
    // SAFETY: the format is valid during the call, and these are only used here.
    unsafe {
        write_volatile(&raw mut FORMAT, *format);
        write_volatile(&raw mut FORMATS, read_volatile(&raw const FORMATS) + 1);
    }
    1
}

fn texture(format: PixelFormat) -> Description {
    let mut description = [0; 27];
    // Height, width and format; a texture.
    (description[0], description[1], description[2], description[3]) = (108, 0x1007, 4, 2);
    description[18..26].copy_from_slice(&format);
    description[26] = 0x1000;
    description
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during the call that receives it, and every object while it is used.
    unsafe {
        let mut draw: Object = null();
        check("draw", DirectDrawCreate(0, &mut draw, 0) == 0);
        let mut direct3d: Object = null();
        check("direct3d", call!(draw, 0, &DIRECT3D3 => *const [u8; 16], &mut direct3d => *mut Object) == 0);
        check("devices", call!(direct3d, 3, device as *const () as u32 => u32, 7 => u32) == 0 && DEVICES == 1);

        let mut device: Object = null();
        check(
            "device",
            call!(direct3d, 8, null::<[u8; 16]>() => *const [u8; 16], 0 => u32,
            &mut device => *mut Object, 0 => u32)
                == 0,
        );
        check("formats", call!(device, 8, texture_format as *const () as u32 => u32, 0 => u32) == 0 && FORMATS == 3);
        check("16 bits", FORMAT[3] == 16);

        // The device keeps the viewport until it lets it go.
        let mut viewport: Object = null();
        check("viewport", call!(direct3d, 6, &mut viewport => *mut Object, 0 => u32) == 0);
        check("added", call!(device, 5, viewport => Object) == 0);
        check("current", call!(device, 12, viewport => Object) == 0);
        // The material of the light, which is a handle.
        check("light state", call!(device, 24, 1 => u32, 0x1234 => u32) == 0);
        let mut state = 0;
        check("light state kept", call!(device, 23, 1 => u32, &mut state => *mut u32) == 0 && state == 0x1234);
        check("colors in RGB", call!(device, 23, 3 => u32, &mut state => *mut u32) == 0 && state == 2);
        let mut background: Object = null();
        check("material", call!(direct3d, 5, &mut background => *mut Object, 0 => u32) == 0);
        let mut handle = 0;
        check("handle", call!(background, 5, device => Object, &mut handle => *mut u32) == 0 && handle != 0);
        check("background", call!(viewport, 8, handle => u32) == 0);
        check("no material", call!(viewport, 8, 0x1234 => u32) == INVALID_PARAMETERS);
        let (mut material, mut is_set) = (0, 0);
        check(
            "its background",
            call!(viewport, 9, &mut material => *mut u32, &mut is_set => *mut u32) == 0
                && (material, is_set) == (handle, 1),
        );

        // States, kept until they change.
        check("depth", call!(device, 22, 7 => u32, 1 => u32) == 0);
        check("depth kept", call!(device, 21, 7 => u32, &mut state => *mut u32) == 0 && state == 1);
        let stage = |stage: u32, kind: u32| {
            let mut state = 0;
            (call!(device, 39, stage => u32, kind => u32, &mut state => *mut u32) == 0).then_some(state)
        };
        check("first stage", stage(0, 1) == Some(4) && stage(0, 4) == Some(2));
        check("second stage", stage(1, 1) == Some(1) && stage(1, 11) == Some(1));
        check("stage state", call!(device, 40, 1 => u32, 1 => u32, 4 => u32) == 0 && stage(1, 1) == Some(4));

        // The matrix of the world: moved by 5, and then grown twice by the one that the game gives first.
        let mut moving = [0u32; 16];
        let mut growing = [0u32; 16];
        for at in [0, 5, 10, 15] {
            (moving[at], growing[at]) = (ONE, ONE);
        }
        (moving[12], growing[0]) = (0x40A0_0000, 0x4000_0000);
        check("world", call!(device, 25, 1 => u32, &moving => *const [u32; 16]) == 0);
        check("grown", call!(device, 27, 1 => u32, &growing => *const [u32; 16]) == 0);
        let mut world = [0u32; 16];
        check(
            "world is",
            call!(device, 26, 1 => u32, &mut world => *mut [u32; 16]) == 0
                && world[0] == 0x4000_0000
                && world[12] == 0x40A0_0000,
        );
        check("no such matrix", call!(device, 25, 4 => u32, &moving => *const [u32; 16]) == INVALID_PARAMETERS);
        check("scene", call!(device, 9) == 0 && call!(device, 10) == 0);
        check("kept", call!(viewport, 2) == 1);
        check("deleted", call!(device, 6, viewport => Object) == 0);
        // Its last user let it go.
        check("none left", call!(device, 6, viewport => Object) == INVALID_PARAMETERS);

        draw_with_light(draw, direct3d);

        // A texture with an opaque part, which is drawn by the game from its memory.
        let mut surface: Object = null();
        let wanted = texture(ARGB_4444);
        check("texture", call!(draw, 6, &wanted => *const Description, &mut surface => *mut Object, 0 => u32) == 0);
        let mut format = [0; 8];
        format[0] = 32;
        check("format", call!(surface, 21, &mut format => *mut PixelFormat) == 0 && format == ARGB_4444);
        let mut described = [0; 27];
        described[0] = 108;
        check("described", call!(surface, 22, &mut described => *mut Description) == 0);
        // A texture in the memory of the card, and not a plain surface.
        check("a texture", described[26] & (0x1000 | 0x4000 | 0x40) == 0x1000 | 0x4000);
        let mut locked = [0; 27];
        locked[0] = 108;
        check(
            "lock",
            call!(surface, 25, null::<[i32; 4]>() => *const [i32; 4], &mut locked => *mut Description,
            1 => u32, 0 => u32)
                == 0
                && locked[4] == 8,
        );
        // The last pixel, of the second column: opaque, and blue.
        ((locked[9] + 3 * 8 + 2) as *mut u16).write_volatile(0xF00F);
        check("unlock", call!(surface, 32, 0 => u32) == 0);
        // The surface as a texture, which keeps it until the texture is let go.
        let mut texture_of: Object = null();
        check("as a texture", call!(surface, 0, &TEXTURE2 => *const [u8; 16], &mut texture_of => *mut Object) == 0);
        let mut handle = 0;
        check("its handle", call!(texture_of, 3, device => Object, &mut handle => *mut u32) == 0 && handle != 0);
        check("surface kept", call!(surface, 2) == 1);
        // Its picture is loaded into another texture.
        let wanted = texture(ARGB_4444);
        let mut other: Object = null();
        check("other", call!(draw, 6, &wanted => *const Description, &mut other => *mut Object, 0 => u32) == 0);
        let mut other_texture: Object = null();
        check("other texture", call!(other, 0, &TEXTURE2 => *const [u8; 16], &mut other_texture => *mut Object) == 0);
        check("load", call!(other_texture, 5, texture_of => Object) == 0);
        check(
            "lock the copy",
            call!(other, 25, null::<[i32; 4]>() => *const [i32; 4],
            &mut locked => *mut Description, 1 => u32, 0 => u32)
                == 0,
        );
        check("copied", ((locked[9] + 3 * locked[4] + 2) as *const u16).read_volatile() == 0xF00F);
        check("unlock the copy", call!(other, 32, 0 => u32) == 0);
        check("no texture", call!(other_texture, 5, 0x1234 => u32) == INVALID_PARAMETERS);
        // The device keeps the texture of a stage.
        check("stage texture", call!(device, 38, 0 => u32, texture_of => Object) == 0);
        let mut given: Object = null();
        check("its texture", call!(device, 37, 0 => u32, &mut given => *mut Object) == 0 && given == texture_of);
        check("three users", call!(texture_of, 2) == 2);
        check("no texture in the stage", call!(device, 38, 0 => u32, null::<u8>() => *const u8) == 0);
        check("texture let go", call!(texture_of, 2) == 0);
        let mut other: Object = null();
        let wanted = texture([32, 0x41, 0, 16, 0x7C00, 0x03E0, 0x001F, 0x8000]);
        check("1555", call!(draw, 6, &wanted => *const Description, &mut other => *mut Object, 0 => u32) == 0);
        let wanted = texture([32, 0x41, 0, 16, 0x0F00, 0x00F0, 0x000F, 0x8000]);
        check(
            "one bit opaque",
            call!(draw, 6, &wanted => *const Description, &mut other => *mut Object, 0 => u32) == INVALID_PIXEL_FORMAT,
        );
    }
    print(b"ok");
    finish(0)
}
