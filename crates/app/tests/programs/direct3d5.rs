//! Asks DirectDraw for the Direct3D of DirectX 5, finds its devices, and draws with a texture that is known by a number
//! after the game let it go, as Blaze & Blade does. The color that is not drawn comes with the description of a surface,
//! and depths are cleared by a copy, as in B-Hunter.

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

macro_rules! call {
    ($object:expr, $position:expr $(, $argument:expr => $kind:ty)*) => {{
        let object: Object = $object;
        let function = transmute::<u32, extern "stdcall" fn(Object $(, $kind)*) -> u32>((**object)[$position]);
        function(object $(, $argument)*)
    }};
}

/// `IID_IDirect3D2`, `IID_IDirectDraw` and `IID_IDirect3DTexture2`.
const DIRECT3D2: [u8; 16] = *b"\xc1\x1e\xae\x6a\x2a\x66\xd0\x11\x88\x9d\x00\xaa\x00\xbb\xb7\x6a";
const DRAW: [u8; 16] = *b"\x80\xdb\x14\x6c\x33\xa7\xce\x11\xa5\x21\x00\x20\xaf\x0b\xe5\x60";
const TEXTURE2: [u8; 16] = *b"\x02\x15\x28\x93\xf8\x8c\xd0\x11\x89\xab\x00\xa0\xc9\x05\x41\x29";
/// The first number of `IID_IDirect3DHALDevice` and of `IID_IDirect3DMMXDevice`.
const CARD: u32 = 0x84E6_3DE0;
const FASTER: u32 = 0x8819_49A1;
const INVALID_PARAMETERS: u32 = 0x8007_0057;
const NOT_FOUND: u32 = 0x8876_00FF;

const GREEN: u16 = 0x07E0;
const BLUE: u16 = 0x001F;
const ONE: u32 = 0x3F80_0000;
const EIGHT: u32 = 0x4100_0000;

/// The first numbers of the devices that the game was told about, and of the formats.
static mut DEVICES: [u32; 4] = [0; 4];
static mut COUNT: usize = 0;
static mut FORMATS: u32 = 0;

extern "stdcall" fn device(
    id: *const u32,
    _: u32,
    _: u32,
    card: *const u32,
    software: *const u32,
    context: u32,
) -> u32 {
    // SAFETY: the pointers are valid during the call, and the list is only used in this thread.
    unsafe {
        let count = read_volatile(&raw const COUNT);
        check("room", count < 4 && context == 7);
        // Games made with DirectX 6 copy descriptions of its size.
        check("size", *card == 252 && *software == 252 && *card.add(2) != 0);
        write_volatile((&raw mut DEVICES).cast::<u32>().add(count), *id);
        write_volatile(&raw mut COUNT, count + 1);
    }
    1
}

/// `DDSURFACEDESC`, and not only the format.
extern "stdcall" fn format(description: *const Description, _: u32) -> u32 {
    // SAFETY: as above.
    unsafe {
        let description = *description;
        check("format", description[0] == 108 && description[18] == 32 && description[21] == 16);
        write_volatile(&raw mut FORMATS, read_volatile(&raw const FORMATS) + 1);
    }
    1
}

/// A surface with 16 bits, 8 by 8, all of one color, which may be the one that is not drawn.
unsafe fn surface(draw: Object, kind: u32, color: u16, is_key: bool) -> Object {
    let mut wanted: Description = [0; 27];
    (wanted[0], wanted[1], wanted[2], wanted[3], wanted[26]) = (108, 0x1007, 8, 8, kind);
    wanted[18..26].copy_from_slice(&[32, 0x40, 0, 16, 0xF800, 0x07E0, 0x001F, 0]);
    if is_key {
        wanted[1] |= 0x1_0000;
        wanted[16..18].fill(color.into());
    }
    let mut surface: Object = null();
    // SAFETY: every pointer is valid during the call that receives it.
    unsafe {
        check("surface", call!(draw, 6, &wanted => *const Description, &mut surface => *mut Object, 0 => u32) == 0);
        each_point(surface, |point| point.write_volatile(color));
    }
    surface
}

unsafe fn each_point(surface: Object, mut action: impl FnMut(*mut u16)) {
    let mut locked: Description = [0; 27];
    locked[0] = 108;
    // SAFETY: the surface has 8 lines of 8 points while it is locked.
    unsafe {
        check("lock", call!(surface, 25, 0 => u32, &mut locked => *mut Description, 1 => u32, 0 => u32) == 0);
        for at in 0..64 {
            action((locked[9] + at / 8 * locked[4] + at % 8 * 2) as *mut u16);
        }
        check("unlock", call!(surface, 32, 0 => u32) == 0);
    }
}

/// The surface with the depths of another one.
unsafe fn depths_of(draw: Object, target: Object) -> Object {
    let mut wanted: Description = [0; 27];
    (wanted[0], wanted[1], wanted[2], wanted[3]) = (108, 0x47, 8, 8);
    (wanted[6], wanted[26]) = (16, 0x2_0000);
    let mut depths: Object = null();
    // SAFETY: every pointer is valid during the call that receives it.
    unsafe {
        check("depths", call!(draw, 6, &wanted => *const Description, &mut depths => *mut Object, 0 => u32) == 0);
        check("of the target", call!(target, 3, depths => Object) == 0);
    }
    depths
}

unsafe fn middle(surface: Object) -> u16 {
    let (mut at, mut found) = (0, 0);
    // SAFETY: as in `each_point`.
    unsafe {
        each_point(surface, |point| {
            found = if at == 4 * 8 + 4 { point.read_volatile() } else { found };
            at += 1;
        });
    }
    found
}

/// By its number, by whether it is a card, and with the size of the answer of DirectX 5 or 6.
unsafe fn find(direct3d: Object) {
    // SAFETY: every pointer is valid during the call that receives it.
    unsafe {
        let mut answer = [0u32; 131];
        let mut search = [0u32; 23];
        (search[0], search[1], search[2]) = (92, 4, 1);
        for (size, second) in [(428, 5 + 51), (524, 5 + 63)] {
            answer[0] = size;
            let result = call!(direct3d, 7, &search => *const [u32; 23], &mut answer => *mut [u32; 131]);
            check("card", result == 0 && answer[1] == CARD);
            check("both descriptions", answer[5] == (size - 20) / 2 && answer[second] == answer[5]);
        }
        answer[0] = 500;
        let result = call!(direct3d, 7, &search => *const [u32; 23], &mut answer => *mut [u32; 131]);
        check("another size", result == INVALID_PARAMETERS);
        (search[1], search[4], answer[0]) = (2, 0x1234, 524);
        let result = call!(direct3d, 7, &search => *const [u32; 23], &mut answer => *mut [u32; 131]);
        check("no such device", result == NOT_FOUND);
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during the call that receives it, and every object while it is used.
    unsafe {
        let mut draw: Object = null();
        check("draw", DirectDrawCreate(0, &mut draw, 0) == 0);
        let mut direct3d: Object = null();
        check("direct3d", call!(draw, 0, &DIRECT3D2 => *const [u8; 16], &mut direct3d => *mut Object) == 0);
        let mut back: Object = null();
        check("its draw", call!(direct3d, 0, &DRAW => *const [u8; 16], &mut back => *mut Object) == 0);
        check("devices", call!(direct3d, 3, device as *const () as u32 => u32, 7 => u32) == 0);
        let devices = read_volatile(&raw const DEVICES);
        check("all of them", COUNT == 3 && devices.contains(&CARD) && devices.contains(&FASTER));
        find(direct3d);

        let target = surface(draw, 0x2000 | 0x40, BLUE, false);
        let depths = depths_of(draw, target);
        let mut device: Object = null();
        let made = call!(direct3d, 8, 0 => u32, target => Object, &mut device => *mut Object);
        check("device", made == 0);
        check("formats", call!(device, 9, format as *const () as u32 => u32, 0 => u32) == 0 && FORMATS == 3);

        // The game only keeps the number of the texture.
        let picture = surface(draw, 0x1000, GREEN, false);
        let mut texture: Object = null();
        check("texture", call!(picture, 0, &TEXTURE2 => *const [u8; 16], &mut texture => *mut Object) == 0);
        let mut number = 0;
        check("number", call!(texture, 3, device => Object, &mut number => *mut u32) == 0 && number != 0);
        check("let go", call!(texture, 2) == 0);

        // No depth and both sides; mixed by how opaque the corners are.
        for (kind, value) in [(7, 0), (22, 1), (27, 1), (19, 5), (20, 6), (21, 2), (1, number)] {
            check("state", call!(device, 23, kind => u32, value => u32) == 0);
        }
        let mut told = 0;
        check("which texture", call!(device, 22, 1 => u32, &mut told => *mut u32) == 0 && told == number);
        // Two triangles around a point, over all of the surface: place, colors, and place in the texture.
        let square = |color: u32| {
            let corners = [
                [0, 0, 0, ONE, color, 0, 0, 0],
                [EIGHT, 0, 0, ONE, color, 0, ONE, 0],
                [EIGHT, EIGHT, 0, ONE, color, 0, ONE, ONE],
                [0, EIGHT, 0, ONE, color, 0, 0, ONE],
            ];
            check("scene", call!(device, 10) == 0);
            let result = call!(device, 29, 6 => u32, 3 => u32, &corners => *const [[u32; 8]; 4], 4 => u32, 0 => u32);
            check("square", result == 0 && call!(device, 11) == 0);
        };
        square(0x00FF_FFFF);
        check("the texture has no opacity: it is the one of the corners", middle(target) == BLUE);
        square(0xFFFF_FFFF);
        check("texture", middle(target) == GREEN);
        check("no texture", call!(device, 23, 1 => u32, 0 => u32) == 0);
        square(0xFF00_00FF);
        check("only the corners", middle(target) == BLUE);

        // A texture whose only color is not drawn.
        let hidden = surface(draw, 0x1000, GREEN, true);
        check("its texture", call!(hidden, 0, &TEXTURE2 => *const [u8; 16], &mut texture => *mut Object) == 0);
        check("its number", call!(texture, 3, device => Object, &mut number => *mut u32) == 0);
        for (kind, value) in [(1, number), (41, 1)] {
            check("key", call!(device, 23, kind => u32, value => u32) == 0);
        }
        square(0xFFFF_FFFF);
        check("not drawn", middle(target) == BLUE);

        // Only what is nearer than the depth that is there: the square is at 0.
        for (kind, value) in [(1, 0), (7, 1), (23, 2)] {
            check("depth", call!(device, 23, kind => u32, value => u32) == 0);
        }
        let mut effects = [0u32; 25];
        effects[0] = 100;
        for (depth, color) in [(0, BLUE), (0xFFFF, GREEN)] {
            effects[20] = depth;
            let result = call!(depths, 5, 0 => u32, 0 => u32, 0 => u32, 0x0300_0000 => u32,
                &effects => *const [u32; 25]);
            check("clear the depths", result == 0);
            square(0xFF00_FF00);
            check("nearer", middle(target) == color);
        }
        let result = call!(device, 29, 6 => u32, 4 => u32, 0 => u32, 4 => u32, 0 => u32);
        check("no such corners", result == INVALID_PARAMETERS);
    }
    print(b"ok");
    finish(0)
}
