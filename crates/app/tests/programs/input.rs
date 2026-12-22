//! Checks what a window receives from the keyboard and the mouse.

#![no_std]
#![no_main]

mod windows;
use core::ptr::null;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows::*;

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn BeginPaint(window: u32, to: *mut [u32; 16]) -> u32;
    fn EndPaint(window: u32, paint: *const [u32; 16]) -> i32;
    fn GetActiveWindow() -> u32;
    fn GetCursorPos(to: *mut [i32; 2]) -> i32;
    fn GetMessageTime() -> u32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn SystemParametersInfoA(action: u32, number: u32, data: *mut [u32; 4], change: u32) -> i32;
    fn GetTopWindow(parent: u32) -> u32;
    fn GetWindow(window: u32, relation: u32) -> u32;
    fn GetWindowThreadProcessId(window: u32, process: *mut u32) -> u32;
    fn LoadCursorA(module: u32, name: u32) -> u32;
    fn MessageBoxA(window: u32, text: *const i8, title: *const i8, kind: u32) -> i32;
    fn SetCursor(cursor: u32) -> u32;
    fn ShowCursor(is_visible: i32) -> i32;
    fn WaitMessage() -> i32;
}

/// How many times the window was asked for a cursor, and painted.
static ASKED: AtomicU32 = AtomicU32::new(0);
static PAINTED: AtomicU32 = AtomicU32::new(0);

extern "stdcall" fn procedure(window: u32, number: u32, first: u32, second: u32) -> u32 {
    // SAFETY: the pointer is valid during the calls.
    unsafe {
        match number {
            0x0F => {
                let mut paint = [0; 16];
                check("paint", BeginPaint(window, &mut paint) == paint[0] && paint[0] != 0);
                check("area", paint[2..6] == [0, 0, 640, 480]);
                EndPaint(window, &paint);
                PAINTED.fetch_add(1, Relaxed);
                0
            }
            0x20 => {
                check("cursor for", first == window && second & 0xFFFF == 1);
                ASKED.fetch_add(1, Relaxed);
                DefWindowProcA(window, number, first, second)
            }
            _ => DefWindowProcA(window, number, first, second),
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        let arrow = LoadCursorA(0, 32_512);
        let class = [0, procedure as *const () as u32, 0, 0, 0, 0, arrow, 0, 0, c"Game".as_ptr() as u32];
        RegisterClassA(&class);
        check("screen", GetSystemMetrics(0) == 800 && GetSystemMetrics(1) == 600);
        let mut area = [1; 4];
        check("work area", SystemParametersInfoA(0x30, 0, &mut area, 0) == 1 && area == [0, 0, 800, 600]);
        let create = || CreateWindowExA(0, c"Game".as_ptr(), null(), 0x9000_0000, 0, 0, 640, 480, 0, 0, 0, 0);
        let other = create();
        let window = create();
        check("active", GetActiveWindow() == window);
        check("order", GetTopWindow(0) == window && GetWindow(window, 2) == other && GetWindow(other, 2) == 0);
        let mut process = 0;
        check("owner", GetWindowThreadProcessId(window, &mut process) == GetCurrentThreadId() && process != 0);
        check("counter", ShowCursor(0) == -1 && ShowCursor(1) == 0);
        SetCursor(0);
        UpdateWindow(window);
        check("painted", PAINTED.load(Relaxed) == 1);
        DestroyWindow(other);

        // `Alt` alone and with another key, and then the mouse.
        let expected: [[u32; 3]; 9] = [
            [0x100, 0x41, 0x001E_0001],
            [0x101, 0x41, 0xC01E_0001],
            [0x100, 0x25, 0x014B_0001],
            [0x101, 0x25, 0xC14B_0001],
            [0x200, 0, 0x001E_0014],
            [0x201, 1, 0x001E_0014],
            [0x202, 0, 0x001E_0014],
            [0x204, 2, 0x001E_0014],
            [0x205, 0, 0x001E_0014],
        ];
        let mut last_time = 0;
        for wanted in expected {
            check("wait", WaitMessage() == 1);
            let mut message = [0; 7];
            check("message", GetMessageA(&mut message, 0, 0x100, 0x20F) == 1);
            check("what happened", message[0] == window && message[1..4] == wanted);
            check("when", message[4] >= last_time && message[4] == GetMessageTime());
            last_time = message[4];
            let mut position = [0; 2];
            GetCursorPos(&mut position);
            let expected = if wanted[0] < 0x200 { [0, 0] } else { [20, 30] };
            check("where", position == expected && message[5..] == position.map(i32::cast_unsigned));
        }
        check("asked for the cursor", ASKED.load(Relaxed) == 5);
        check("cursor of the class", SetCursor(0) == arrow);
        check("box", MessageBoxA(window, c"No disc".as_ptr(), c"Game".as_ptr(), 0) == 1);
    }
    print(b"ok");
    finish(0)
}
