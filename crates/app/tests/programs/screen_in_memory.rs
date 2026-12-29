//! Asks for a screen in the memory of the computer, as games that draw by themselves do, and corrects only a part of
//! the next picture: what it had must still be there.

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

type Object = *const *const [u32; 36];
type Description = [u32; 27];

const PRIMARY: u32 = 0x218;
const IN_MEMORY: u32 = 0x800;

/// Calls a function of an object by its position in the table.
macro_rules! call {
    ($object:expr, $position:expr $(, $argument:expr => $kind:ty)*) => {{
        let object: Object = $object;
        let function = transmute::<u32, extern "stdcall" fn(Object $(, $kind)*) -> u32>((**object)[$position]);
        function(object $(, $argument)*)
    }};
}

/// The first point of a surface, before it becomes another one.
unsafe fn change(surface: Object, new: Option<u8>) -> u8 {
    let mut there: Description = [0; 27];
    there[0] = 108;
    // SAFETY: positions 25 and 32 are `Lock` and `Unlock`, and the pixels are valid between them.
    unsafe {
        check("lock", call!(surface, 25, 0 => u32, &mut there => *mut Description, 1 => u32, 0 => u32) == 0);
        let point = there[9] as *mut u8;
        let old = point.read_volatile();
        if let Some(new) = new {
            point.write_volatile(new);
        }
        check("unlock", call!(surface, 32, 0 => u32) == 0);
        old
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: the positions and the types are the ones of `ddraw.h`, and every pointer is valid during its call.
    unsafe {
        let mut draw = null();
        check("create", DirectDrawCreate(0, &mut draw, 0) == 0);
        check("level", call!(draw, 20, 0 => u32, 0x11 => u32) == 0);
        check("mode", call!(draw, 21, 640 => u32, 480 => u32, 8 => u32) == 0);
        for place in [0, IN_MEMORY] {
            let mut wanted: Description = [0; 27];
            (wanted[0], wanted[1], wanted[5], wanted[26]) = (108, 0x21, 1, PRIMARY | place);
            let mut screen: Object = null();
            check("screen", call!(draw, 6, &wanted => *const Description, &mut screen => *mut Object, 0 => u32) == 0);
            let mut back: Object = null();
            check("back", call!(screen, 12, &4 => *const u32, &mut back => *mut Object) == 0);
            let mut kind = 0;
            check("kind", call!(back, 14, &mut kind => *mut u32) == 0 && kind & IN_MEMORY == place);
            change(back, Some(7));
            check("flip", call!(screen, 11, 0 => u32, 1 => u32) == 0);
            check("shown", change(screen, None) == 7);
            // They change places in the memory of the card. In the one of the computer, the picture is copied.
            check("what is behind", change(back, None) == if place == 0 { 0 } else { 7 });
            check("release", call!(back, 2) < 2 && call!(screen, 2) == 0);
        }
    }
    print(b"ok");
    finish(0)
}
