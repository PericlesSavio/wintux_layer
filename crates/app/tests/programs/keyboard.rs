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
const MOUSE: [u8; 16] = *b"\x60\x2b\x1d\x6f\xa0\xd5\xcf\x11\xbf\xc7\x44\x45\x53\x54\x00\x00";
const SET_EVENT_NOTIFICATION: usize = 12;
const WAIT_TIMEOUT: u32 = 258;
const GET_CAPABILITIES: usize = 3;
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
        let mut mouse: Object = null();
        check(
            "mouse",
            call!(input, CREATE_DEVICE, &MOUSE => *const [u8; 16], &mut mouse => *mut Object, 0 => u32) == 0,
        );
        let events = [CreateEventA(0, 0, 0, 0), CreateEventA(0, 0, 0, 0)];
        check("no such event", call!(mouse, SET_EVENT_NOTIFICATION, 0x7777 => u32) == 0x8007_0006);
        check("event of keys", call!(keyboard, SET_EVENT_NOTIFICATION, events[0] => u32) == 0);
        check("event of mouse", call!(mouse, SET_EVENT_NOTIFICATION, events[1] => u32) == 0);
        check("still", WaitForSingleObject(events[0], 0) == WAIT_TIMEOUT);
        check("acquire", call!(keyboard, ACQUIRE) == 0);
        let format = [24, 16, 2, 16, 0, 0];
        check("format of the mouse", call!(mouse, SET_DATA_FORMAT, &format => *const [u32; 6]) == 0);
        let buffer = [20, 16, 0, 0, 8];
        check("buffer of the mouse", call!(mouse, SET_PROPERTY, 1 => u32, &buffer => *const [u32; 5]) == 0);
        check("acquire the mouse", call!(mouse, ACQUIRE) == 0);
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
        check("told of the keys", WaitForSingleObject(events[0], 0) == 0);
        let mut caps = [24, 0, 0, 0, 0, 0];
        check("mouse abilities", call!(mouse, GET_CAPABILITIES, &mut caps => *mut [u32; 6]) == 0);
        check("two axes and three buttons", caps == [24, 1, 0x102, 2, 3, 0]);
        check("told once", WaitForSingleObject(events[0], 0) == WAIT_TIMEOUT);
        check("told of the mouse", WaitForSingleObject(events[1], 5000) == 0);
        // Told of the keys, the mouse had only its event. Now it is read as a list: it goes to 20, 30 and is clicked.
        // Before that, it goes very far, to bring the cursor of the game to where the pointer is.
        let far = (-4096_i32).cast_unsigned();
        for change in [[0, far], [4, far], [0, 20], [4, 30], [12, 0x80], [12, 0]] {
            let mut count = 0;
            for _ in 0..100 {
                count = 1;
                let changes = changes.as_mut_ptr();
                let code = call!(mouse, GET_DEVICE_DATA, 16 => u32, changes => *mut [u32; 4], &mut count => *mut u32,
                    0 => u32);
                check("read the mouse", code == 0);
                if count > 0 {
                    break;
                }
                Sleep(50);
            }
            check("what the mouse did", count == 1 && changes[0][..2] == change);
        }
        check("no more events", call!(mouse, SET_EVENT_NOTIFICATION, 0 => u32) == 0);
        check("nothing more", read(keyboard, &mut changes, 0).1 == 0);
    }
    print(b"ok");
    finish(0)
}
