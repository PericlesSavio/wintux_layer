//! Draws with DirectDraw, as games do. With an argument, in 16 bits and without giving anything back.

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

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GetDC(window: u32) -> u32;
    fn GetWindowDC(window: u32) -> u32;
    fn ReleaseDC(window: u32, context: u32) -> i32;
}

#[link(name = "gdi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GetSystemPaletteEntries(context: u32, first: u32, count: u32, to: *mut [[u8; 4]; 256]) -> u32;
}

type Object = *const *const [u32; 36];
type Rect = [i32; 4];
type Description = [u32; 27];

const WAIT: u32 = 0x0100_0000;

/// Calls a function of an object by its position in the table.
macro_rules! call {
    ($object:expr, $position:expr $(, $argument:expr => $kind:ty)*) => {{
        let object: Object = $object;
        let function = transmute::<u32, extern "stdcall" fn(Object $(, $kind)*) -> u32>((**object)[$position]);
        function(object $(, $argument)*)
    }};
}

/// Checks that a function worked.
fn done(name: &str, code: u32) {
    check(name, code == 0);
}

/// The surfaces that it was told about are kept in the array that it receives, after their count.
extern "stdcall" fn attached(surface: u32, description: *const Description, found: *mut [u32; 3]) -> u32 {
    // SAFETY: both pointers are valid during the call.
    unsafe {
        check("attached description", (*description)[0] == 108 && (*description)[3] == 640);
        (*found)[0] += 1;
        (*found)[1] = surface;
        (*found)[2] = (*description)[26];
    }
    1
}

fn description(flags: u32) -> Description {
    let mut description = [0; 27];
    description[0] = 108;
    description[1] = flags;
    description
}

fn effects(color: u32) -> [u32; 25] {
    let mut effects = [0; 25];
    effects[0] = 100;
    effects[20] = color;
    effects
}

unsafe fn fill(surface: Object, rect: *const Rect, color: u32) {
    // SAFETY: position 5 is `Blt`.
    let code = unsafe {
        call!(surface, 5, rect => *const Rect, null() => Object, null() => *const Rect,
        0x400 | WAIT => u32, &effects(color) => *const [u32; 25])
    };
    done("fill", code);
}

unsafe fn create_surface(draw: Object, description: &Description) -> Object {
    let mut surface = null();
    // SAFETY: position 6 is `CreateSurface`.
    done("surface", unsafe {
        call!(draw, 6, description => *const Description, &mut surface => *mut Object, 0 => u32)
    });
    surface
}

extern "stdcall" fn procedure(window: u32, number: u32, first: u32, second: u32) -> u32 {
    if number == 0x7E {
        check("size of the screen", (first, second) == (8, 480 << 16 | 640) || first == 16);
    }
    // SAFETY: the function takes numbers.
    unsafe { DefWindowProcA(window, number, first, second) }
}

/// Whether the command line ends with "16".
unsafe fn has_argument(mut line: *const i8) -> bool {
    let mut last = [0; 2];
    // SAFETY: the text of Windows ends with a zero.
    unsafe {
        while line.read_volatile() != 0 {
            last = [last[1], line.read() as u8];
            line = line.add(1);
        }
    }
    last == *b"16"
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: the positions and the types are the ones of `ddraw.h`, and every pointer is valid during its call.
    unsafe {
        let class = [0, procedure as *const () as u32, 0, 0, 0, 0, 0, 0, 0, c"Game".as_ptr() as u32];
        RegisterClassA(&class);
        let window = CreateWindowExA(0, c"Game".as_ptr(), null(), 0x9000_0000, 0, 0, 100, 100, 0, 0, 0, 0);
        let mut draw = null();
        done("create", DirectDrawCreate(0, &mut draw, 0));
        done("level", call!(draw, 20, window => u32, 0x11 => u32));
        if has_argument(GetCommandLineA()) {
            in_16_bits(draw)
        }
        in_8_bits(draw, window)
    }
}

unsafe fn in_16_bits(draw: Object) -> ! {
    // SAFETY: as in `start`.
    unsafe {
        done("mode", call!(draw, 21, 320 => u32, 240 => u32, 16 => u32));
        let mut screen = description(1);
        screen[26] = 0x200;
        let screen = create_surface(draw, &screen);
        fill(screen, null(), 0xF800);
        fill(screen, &[10, 20, 30, 40], 0x07E0);
        let mut there = description(0);
        done("lock", call!(screen, 25, null() => *const Rect, &mut there => *mut Description, 0 => u32, 0 => u32));
        check("format", there[4] == 640 && there[21..25] == [16, 0xF800, 0x07E0, 0x001F]);
        // A surface on memory of the program, with rows longer than its pixels.
        let mut own = [0u16; 14];
        let mut lent = description(0x180F);
        (lent[2], lent[3], lent[4], lent[9], lent[26]) = (2, 4, 14, (&raw mut own) as u32, 0x840);
        lent[18..26].copy_from_slice(&[32, 0x40, 0, 16, 0xF800, 0x07E0, 0x001F, 0]);
        let surface = create_surface(draw, &lent);
        fill(surface, &[1, 0, 4, 2], 0x1234);
        let row = [0, 0x1234, 0x1234, 0x1234, 0, 0, 0];
        let own = (&raw const own).read_volatile();
        check("drawn in its memory", own[..7] == row && own[7..] == row);
        done("gone", call!(surface, 2));
        lent[4] = 7;
        let mut none = null();
        let code = call!(draw, 6, &lent => *const Description, &mut none => *mut Object, 0 => u32);
        check("rows too short", code == 0x8007_0057);
        // Drawn while locked, as the games that never unlock.
        (there[9] as *mut u16).add(319).write_volatile(0x001F);
        // Longer than the test waits.
        loop {
            Sleep(1000);
        }
    }
}

unsafe fn in_8_bits(draw: Object, window: u32) -> ! {
    // SAFETY: as in `start`.
    unsafe {
        check("no such mode", call!(draw, 21, 641 => u32, 480 => u32, 8 => u32) == 0x8876_0078);
        done("mode", call!(draw, 21, 640 => u32, 480 => u32, 8 => u32));
        let mut rect = [0; 4];
        GetClientRect(window, &mut rect);
        check("window covers the screen", rect == [0, 0, 640, 480]);
        let mut point = [10, 20];
        check("same point", ClientToScreen(window, &mut point) == 1 && point == [10, 20]);
        check_error("no window", ClientToScreen(0x1234, &mut point) == 0, 1400);
        let mut mode = description(0);
        done("get mode", call!(draw, 12, &mut mode => *mut Description));
        check("mode is", (mode[3], mode[2], mode[4], mode[21]) == (640, 480, 640, 8));

        // The screen and one more surface to draw on.
        let mut wanted = description(0x21);
        wanted[26] = 0x218;
        wanted[5] = 1;
        let screen = create_surface(draw, &wanted);
        let mut other = null::<*const [u32; 36]>();
        check("only one screen", {
            call!(draw, 6, &wanted => *const Description, &mut other => *mut Object, 0 => u32) == 0x8876_0234
        });
        let mut back = null();
        done("back", call!(screen, 12, &4 => *const u32, &mut back => *mut Object));

        // The two take turns on the screen: each has the other.
        for (surface, next, kind) in [(screen, back, 0x04), (back, screen, 0x200)] {
            let mut found = [0; 3];
            let callback = attached as *const () as u32;
            done("attached", call!(surface, 9, &mut found => *mut [u32; 3], callback => u32));
            check("the next one", found[..2] == [1, next as u32] && found[2] & kind != 0);
            call!(next, 2);
        }

        let mut colors = [[0u8; 4]; 256];
        for (index, color) in colors.iter_mut().enumerate() {
            *color = [index as u8, 255 - index as u8, index as u8 / 2, 0];
        }
        let mut palette = null();
        done("palette", {
            call!(draw, 5, 0x44 => u32, &colors => *const [[u8; 4]; 256], &mut palette => *mut Object, 0 => u32)
        });
        done("set palette", call!(screen, 31, palette => Object));
        let white = [255u8; 4];
        done("change color", call!(palette, 6, 0 => u32, 200 => u32, 1 => u32, &white => *const [u8; 4]));
        let mut read = [[0u8; 4]; 2];
        done("read colors", call!(palette, 4, 0 => u32, 199 => u32, 2 => u32, &mut read => *mut [[u8; 4]; 2]));
        check("colors", read == [[199, 56, 99, 0], [255, 255, 255, 0]]);
        check(
            "too many colors",
            call!(palette, 6, 0 => u32, 200 => u32, 57 => u32, &colors => *const _) == 0x8007_0057,
        );

        let mut clipper = null();
        done("clipper", call!(draw, 4, 0 => u32, &mut clipper => *mut Object, 0 => u32));
        done("clipper of", call!(clipper, 8, 0 => u32, window => u32));
        let mut found = 0;
        done("window", call!(clipper, 4, &mut found => *mut u32));
        check("same window", found == window);
        check("no clipper", call!(screen, 28, null() => Object) == 0x8876_0238);
        done("set clipper", call!(screen, 28, clipper => Object));
        check("clipper has two users", call!(clipper, 2) == 1);

        let context = GetDC(window);
        check("the whole window", GetWindowDC(window) == context);
        let mut system = [[9u8; 4]; 256];
        check("system colors", GetSystemPaletteEntries(context, 0, 256, &mut system) == 256);
        check(
            "ends",
            system[1] == [128, 0, 0, 0] && system[249] == [255, 0, 0, 0] && system[255] == [255, 255, 255, 0],
        );
        check(
            "some colors",
            GetSystemPaletteEntries(context, 250, 10, &mut system) == 6 && system[0] == [0, 255, 0, 0],
        );
        check("context", ReleaseDC(window, context) == 1);

        // A small picture with the value 0 around the diagonal.
        let mut wanted = description(7);
        (wanted[2], wanted[3], wanted[26]) = (4, 4, 0x40);
        let sprite = create_surface(draw, &wanted);
        let mut there = description(0);
        done("lock", call!(sprite, 25, null() => *const Rect, &mut there => *mut Description, 1 => u32, 0 => u32));
        check(
            "locked",
            call!(sprite, 25, null() => *const Rect, &mut there => *mut Description, 1 => u32, 0 => u32) == 0x8876_01AE,
        );
        for index in 0..4 {
            ((there[9] + index * (there[4] + 1)) as *mut u8).write_volatile(200 + index as u8);
        }
        done("unlock", call!(sprite, 32, 0 => u32));
        check("not locked", call!(sprite, 32, 0 => u32) == 0x8876_0248);

        fill(back, null(), 7);
        check(
            "no color key",
            call!(back, 7, 0 => u32, 0 => u32, sprite => Object, null() => *const Rect, 1 => u32) == 0x8876_00D7,
        );
        done("color key", call!(sprite, 29, 8 => u32, &[0, 0] => *const [u32; 2]));
        done("sprite", call!(back, 7, 100 => u32, 50 => u32, sprite => Object, null() => *const Rect, 0x11 => u32));
        done(
            "without the key",
            call!(back, 7, 110 => u32, 50 => u32, sprite => Object, null() => *const Rect, 0 => u32),
        );
        done(
            "larger",
            call!(back, 5, &[200, 100, 208, 108] => *const Rect, sprite => Object, null() => *const Rect,
            0x8000 | WAIT => u32, null() => *const u32),
        );
        // From right to left, and also upside down.
        for (left, effects) in [(300, 2), (310, 6)] {
            let mut details = [0u32; 25];
            (details[0], details[1]) = (100, effects);
            done(
                "mirrored",
                call!(back, 5, &[left, 100, left + 4, 104] => *const Rect, sprite => Object, null() => *const Rect,
                0x8800 | WAIT => u32, details.as_ptr() => *const u32),
            );
        }
        check(
            "outside",
            call!(back, 7, 638 => u32, 0 => u32, sprite => Object, null() => *const Rect, 0 => u32) == 0x8876_0096,
        );
        // Over itself, one pixel to the side.
        done(
            "same surface",
            call!(back, 5, &[101, 50, 105, 54] => *const Rect, back => Object,
            &[100, 50, 104, 54] => *const Rect, WAIT => u32, null() => *const u32),
        );

        done("flip", call!(screen, 11, null() => Object, 1 => u32));
        // What was on the screen can be drawn on now, and does not appear.
        fill(back, null(), 9);
        // Three frames of the screen take two whole periods at least.
        for _ in 0..3 {
            done("wait", call!(draw, 22, 1 => u32, 0 => u32));
        }

        check("palette has two users", call!(palette, 2) == 1);
        check("back has two users", call!(back, 2) == 1);
        check("screen", call!(screen, 2) == 0 && call!(screen, 24) == 0x8876_0082);
        check("palette went with it", call!(palette, 1) == 0);
        check("clipper went with it", call!(clipper, 1) == 0);
        check("sprite", call!(sprite, 2) == 0);
        done("restore", call!(draw, 19));
        check("draw", call!(draw, 2) == 0);
    }
    print(b"ok");
    finish(0)
}
