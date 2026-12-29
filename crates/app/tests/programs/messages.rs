//! Creates a window and exchanges messages with it.

#![no_std]
#![no_main]

mod windows;
use core::ptr::null;
use windows::*;

static mut HISTORY: [u8; 32] = [0; 32];
static mut LENGTH: usize = 0;

/// Remembers one letter for each message.
fn remember(number: u32) {
    let letter = match number {
        0x81 => b'n',
        0x01 => b'c',
        0x18 => b's',
        0x1C => b'A',
        0x06 => b'a',
        0x07 => b'f',
        0x05 => b'S',
        0x03 => b'M',
        0x0F => b'p',
        0x02 => b'd',
        0x82 => b'e',
        0x400 => b'!',
        _ => b'?',
    };
    // SAFETY: the messages of this program all come in one thread, and the last place stays zero.
    unsafe {
        let length = LENGTH;
        if length < 31 {
            (&raw mut HISTORY).cast::<u8>().add(length).write(letter);
            LENGTH = length + 1;
        }
    }
}

/// The letters since the last call.
fn came(name: &str, expected: &[u8]) {
    // SAFETY: as above.
    unsafe {
        let history = (&raw const HISTORY).read_volatile();
        check(name, text(&history) == expected);
        (&raw mut HISTORY).write_volatile([0; 32]);
        LENGTH = 0;
    }
}

extern "stdcall" fn procedure(window: u32, number: u32, first: u32, second: u32) -> u32 {
    remember(number);
    // SAFETY: the functions take numbers, and a creation message brings its structure.
    unsafe {
        match number {
            0x01 => {
                let details = &*(second as *const [u32; 12]);
                check("details", details[0] == 77 && details[4..8] == [200, 300, 20, 10] && details[8] == 0x9000_0000);
                0
            }
            0x02 => {
                // Some programs ask again for what is happening.
                DestroyWindow(window);
                PostQuitMessage(9);
                0
            }
            0x400 => first + second,
            0x401 => u32::MAX,
            _ => DefWindowProcA(window, number, first, second),
        }
    }
}

extern "stdcall" fn refuses(_window: u32, number: u32, _first: u32, _second: u32) -> u32 {
    if number == 1 { u32::MAX } else { 1 }
}

/// Sends to the window of the first thread, which sends back to the one of this thread before it answers.
extern "stdcall" fn sends(window: u32) -> u32 {
    // SAFETY: every pointer is valid during its call, and the other thread waits for this one.
    unsafe {
        let own = CreateWindowExA(0, c"Echo".as_ptr(), null(), 0, 0, 0, 9, 9, 0, 0, 1, 0);
        SendMessageA(window, 0x402, own, 7)
    }
}

/// Answers another thread only with what a window of that thread answers.
extern "stdcall" fn echo(window: u32, number: u32, first: u32, second: u32) -> u32 {
    // SAFETY: the functions take numbers.
    unsafe {
        match number {
            0x402 => SendMessageA(first, 0x403, second, GetCurrentThreadId()),
            0x403 => first * 100 + u32::from(second != GetCurrentThreadId()),
            _ => DefWindowProcA(window, number, first, second),
        }
    }
}

extern "stdcall" fn posts(window: u32) -> u32 {
    // SAFETY: the functions take numbers.
    unsafe {
        Sleep(50);
        PostMessageA(window, 0x400, 5, 6) as u32
    }
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn FindWindowA(class: *const i8, title: *const i8) -> u32;
    fn GetSysColor(index: u32) -> u32;
    fn InvalidateRect(window: u32, rect: *const [i32; 4], erase: i32) -> i32;
    fn SetClassLongA(window: u32, index: i32, value: u32) -> u32;
    fn SetWindowsHookExA(kind: i32, function: u32, module: u32, thread: u32) -> u32;
    fn UnhookWindowsHookEx(hook: u32) -> i32;
    fn ValidateRect(window: u32, rect: *const [i32; 4]) -> i32;
}

fn class(name: &core::ffi::CStr, procedure: extern "stdcall" fn(u32, u32, u32, u32) -> u32) -> [u32; 10] {
    [0, procedure as *const () as u32, 0, 8, 0, 0, 0, 0, 0, name.as_ptr() as u32]
}

/// What the hook was last told.
static mut TOLD: [u32; 3] = [0; 3];

/// Refuses the key B.
extern "stdcall" fn key_hook(code: u32, key: u32, details: u32) -> u32 {
    // SAFETY: the hooks run in the only thread that reads this.
    unsafe { (&raw mut TOLD).write_volatile([code, key, details]) };
    (key == 0x42).into()
}

/// Refuses the right button.
extern "stdcall" fn mouse_hook(code: u32, number: u32, details: *const [u32; 5]) -> u32 {
    // SAFETY: as above, and Windows gives a `MOUSEHOOKSTRUCT`.
    unsafe { (&raw mut TOLD).write_volatile([code, number, (*details)[2]]) };
    (number == 0x204).into()
}

/// The hooks hear of the keys and of the mouse before the program, which receives only what they let.
unsafe fn hooks(window: u32) {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        let mut message = [0; 7];
        let told = || (&raw const TOLD).read_volatile();
        let keys = SetWindowsHookExA(2, key_hook as *const () as u32, 0, GetCurrentThreadId());
        let mouse = SetWindowsHookExA(7, mouse_hook as *const () as u32, 0, GetCurrentThreadId());
        check("hooks", keys != 0 && mouse != 0);
        PostMessageA(window, 0x100, 0x41, 7);
        check("key stays", PeekMessageA(&mut message, 0, 0x100, 0x109, 0) != 0 && told() == [3, 0x41, 7]);
        check("key", PeekMessageA(&mut message, 0, 0x100, 0x109, 1) != 0 && told() == [0, 0x41, 7]);
        PostMessageA(window, 0x201, 1, 0);
        check("button", PeekMessageA(&mut message, 0, 0x200, 0x209, 1) != 0 && told() == [0, 0x201, window]);
        PostMessageA(window, 0x100, 0x42, 0);
        PostMessageA(window, 0x204, 2, 0);
        check("refused", PeekMessageA(&mut message, 0, 0x100, 0x209, 0) == 0 && told() == [3, 0x204, window]);
        PostMessageA(window, 0x100, 0x42, 0);
        PostMessageA(window, 0x100, 0x43, 0);
        check("next", GetMessageA(&mut message, 0, 0x100, 0x109) == 1 && message[2] == 0x43);
        check("no hooks", UnhookWindowsHookEx(keys) == 1 && UnhookWindowsHookEx(mouse) == 1);
        PostMessageA(window, 0x100, 0x42, 0);
        check("let", PeekMessageA(&mut message, 0, 0x100, 0x109, 1) != 0 && told()[1] == 0x43);
        (&raw mut HISTORY).write_volatile([0; 32]);
        LENGTH = 0;
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during the call that receives it.
    unsafe {
        let atom = RegisterClassA(&class(c"Game", procedure));
        check("class", atom != 0);
        check_error("same class", RegisterClassA(&class(c"GAME", procedure)) == 0, 1410);
        let create = |class: *const i8, style| CreateWindowExA(8, class, null(), style, 10, 20, 300, 200, 0, 0, 1, 77);
        check_error("no such class", create(c"Other".as_ptr(), 0) == 0, 1407);
        RegisterClassA(&class(c"Refuses", refuses));
        check("refused", create(c"Refuses".as_ptr(), 0) == 0);

        // Popup and visible.
        let window = create(atom as usize as *const i8, 0x9000_0000);
        check("window", window != 0);
        came("created", b"ncsAafSM");
        let mut rect = [9; 4];
        check("size", GetClientRect(window, &mut rect) != 0 && rect == [0, 0, 300, 200]);
        check("styles", GetWindowLongA(window, -16) == 0x9000_0000 && GetWindowLongA(window, -20) == 8);
        check("own bytes", SetWindowLongA(window, 4, 55) == 0 && GetWindowLongA(window, 4) == 55);
        check_error("no more bytes", GetWindowLongA(window, 6) == 0, 1413);
        check("user data", SetWindowLongA(window, -21, 3) == 0 && SetWindowLongA(window, -21, 4) == 3);

        check("paint", UpdateWindow(window) != 0);
        came("painted", b"p");
        check("paint once", UpdateWindow(window) != 0);
        came("not again", b"");
        check("invalid", InvalidateRect(window, null(), 1) != 0 && UpdateWindow(window) != 0);
        came("painted again", b"p");
        check("valid", InvalidateRect(window, &[1, 2, 3, 4], 0) != 0 && ValidateRect(window, null()) != 0);
        check("no window", InvalidateRect(0x1234, null(), 0) == 0 && GetLastError() == 1400);
        UpdateWindow(window);
        came("valid again", b"");
        check("cursor", SetClassLongA(window, -12, 0x55) == 0 && SetClassLongA(window, -12, 0x66) == 0x55);
        check(
            "found",
            FindWindowA(c"gAmE".as_ptr(), null()) == window && FindWindowA(c"MS_WINHELP".as_ptr(), null()) == 0,
        );
        check("colors", GetSysColor(5) == 0xFF_FFFF && GetSysColor(15) == 0xC0_C0C0 && GetSysColor(99) == 0);
        check("answer", SendMessageA(window, 0x400, 30, 12) == 42);
        came("sent", b"!");

        let mut message = [0; 7];
        check("nothing", PeekMessageA(&mut message, 0, 0, 0, 1) == 0);
        PostMessageA(window, 0x400, 1, 2);
        check("look", PeekMessageA(&mut message, window, 0, 0, 0) != 0 && message[..4] == [window, 0x400, 1, 2]);
        check("outside", PeekMessageA(&mut message, window, 0x500, 0x600, 1) == 0);
        check("take", PeekMessageA(&mut message, 0, 0x400, 0x400, 1) != 0);
        check("gone", PeekMessageA(&mut message, 0, 0, 0, 1) == 0);
        check("dispatch", TranslateMessage(&message) == 0 && DispatchMessageA(&message) == 3);
        came("dispatched", b"!");

        let mut id = 0;
        CloseHandle(CreateThread(0, 0, posts, window, 0, &mut id));
        check("wait", GetMessageA(&mut message, 0, 0, 0) == 1 && message[1..4] == [0x400, 5, 6]);

        check("echo", RegisterClassA(&class(c"Echo", echo)) != 0);
        let own = create(c"Echo".as_ptr(), 0);
        let other = CreateThread(0, 0, sends, own, 0, &mut id);
        let (mut code, mut tries) = (0, 0);
        while WaitForSingleObject(other, 5) != 0 && tries < 1000 {
            PeekMessageA(&mut message, 0, 0, 0, 1);
            tries += 1;
        }
        check("sent by a thread", GetExitCodeThread(other, &mut code) != 0 && code == 701);
        DestroyWindow(own);

        hooks(window);
        check("hide", ShowWindow(window, 0) != 0 && ShowWindow(window, 5) == 0);
        came("hidden and back", b"ssAafSM");
        PostMessageA(window, 0x10, 0, 0);
        while GetMessageA(&mut message, 0, 0, 0) > 0 {
            DispatchMessageA(&message);
        }
        check("code", message[1] == 0x12 && message[2] == 9);
        came("closed", b"?sde");
        check_error("window is gone", SendMessageA(window, 0x400, 0, 0) == 0, 1400);
    }
    print(b"ok");
    finish(0)
}
