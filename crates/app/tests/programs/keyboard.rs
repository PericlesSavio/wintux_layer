//! Reads the keyboard with DirectInput, as a list of the keys that went down and up.

#![no_std]
#![no_main]

mod windows;
use core::mem::transmute;
use core::ptr::null;
use windows::*;

#[link(name = "dinput", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DirectInputCreateA(module: u32, version: u32, to: *mut Object, outer: u32) -> u32;
}

type Object = *const *const [u32; 18];

macro_rules! call {
    ($object:expr, $position:expr $(, $argument:expr => $kind:ty)*) => {{
        let object: Object = $object;
        let function = transmute::<u32, extern "stdcall" fn(Object $(, $kind)*) -> u32>((**object)[$position]);
        function(object $(, $argument)*)
    }};
}

const KEYBOARD: [u8; 16] = *b"\x61\x2b\x1d\x6f\xa0\xd5\xcf\x11\xbf\xc7\x44\x45\x53\x54\x00\x00";
const CREATE_DEVICE: usize = 3;
const SET_PROPERTY: usize = 6;
const ACQUIRE: usize = 7;
const GET_DEVICE_DATA: usize = 10;
const SET_DATA_FORMAT: usize = 11;
const NOT_BUFFERED: u32 = 0x8004_0207;
const PEEK: u32 = 1;

/// Changes of the keys, as `DIDEVICEOBJECTDATA`: the key, down or up, when, and their order.
type Changes = [[u32; 4]; 8];

/// Reads the changes, and how many there were.
unsafe fn read(keyboard: Object, changes: &mut Changes, flags: u32) -> (u32, u32) {
    let mut count = 8;
    // SAFETY: there is room for 8 changes.
    let code = unsafe {
        call!(keyboard, GET_DEVICE_DATA, 16 => u32, changes.as_mut_ptr() => *mut [u32; 4], &mut count => *mut u32,
            flags => u32)
    };
    (code, count)
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        let class = [0, DefWindowProcA as *const () as u32, 0, 0, 0, 0, 0, 0, 0, c"Game".as_ptr() as u32];
        RegisterClassA(&class);
        CreateWindowExA(0, c"Game".as_ptr(), null(), 0x9000_0000, 0, 0, 640, 480, 0, 0, 0, 0);

        let mut input: Object = null();
        check("input", DirectInputCreateA(0x40_0000, 0x500, &mut input, 0) == 0);
        let mut keyboard: Object = null();
        let created = call!(input, CREATE_DEVICE, &KEYBOARD => *const [u8; 16], &mut keyboard => *mut Object, 0 => u32);
        check("keyboard", created == 0);
        let format = [24, 16, 2, 256, 0, 0];
        check("format", call!(keyboard, SET_DATA_FORMAT, &format => *const [u32; 6]) == 0);
        check("acquire", call!(keyboard, ACQUIRE) == 0);
        let mut changes: Changes = [[0; 4]; 8];
        check("only the state", read(keyboard, &mut changes, 0).0 == NOT_BUFFERED);
        let buffer = [20, 16, 0, 0, 8];
        check("buffer", call!(keyboard, SET_PROPERTY, 1 => u32, &buffer => *const [u32; 5]) == 0);
        let axes = [20, 16, 0, 0, 0];
        check("no axes", call!(keyboard, SET_PROPERTY, 2 => u32, &axes => *const [u32; 5]) != 0);

        // The script presses and lets go of A and then of the left arrow.
        let mut all = [[0; 4]; 8];
        let mut found = 0;
        for _ in 0..100 {
            let mut message = [0; 7];
            while PeekMessageA(&mut message, 0, 0x100, 0x109, 1) != 0 {}
            if found == 0 && read(keyboard, &mut changes, PEEK).1 > 0 {
                check("peek again", read(keyboard, &mut changes, PEEK).1 > 0);
            }
            let (code, count) = read(keyboard, &mut changes, 0);
            check("read", code == 0);
            for change in changes.iter().take(count as usize) {
                if let Some(place) = all.get_mut(found) {
                    *place = *change;
                }
                found += 1;
            }
            if found >= 4 {
                break;
            }
            Sleep(50);
        }
        check("four changes", found == 4);
        let keys = [all[0], all[1], all[2], all[3]].map(|[key, data, _, _]| [key, data]);
        check("keys", keys == [[0x1E, 0x80], [0x1E, 0], [0xCB, 0x80], [0xCB, 0]]);
        check("in order", all[0][3] < all[1][3] && all[1][3] < all[2][3] && all[2][3] < all[3][3]);
        check("times", all[0][2] <= all[2][2] && all[2][2] > 0);
        check("nothing more", read(keyboard, &mut changes, 0).1 == 0);
    }
    print(b"ok");
    finish(0)
}
