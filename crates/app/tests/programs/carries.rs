//! Uses what it carries inside, and what else a game does with its window.

#![no_std]
#![no_main]

mod windows;
use core::ptr::null;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows::*;

#[link(name = "version", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GetFileVersionInfoA(file: *const i8, unused: u32, size: u32, to: *mut u8) -> i32;
    fn GetFileVersionInfoSizeA(file: *const i8, unused: *mut u32) -> u32;
    fn VerQueryValueA(version: *const u8, part: *const i8, to: *mut *const u32, size: *mut u32) -> i32;
}

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn FindResourceA(module: u32, name: *const i8, kind: *const i8) -> u32;
    fn FreeResource(resource: u32) -> i32;
    fn LoadResource(module: u32, resource: u32) -> u32;
    fn LockResource(resource: u32) -> *const [u8; 4];
    fn SizeofResource(module: u32, resource: u32) -> u32;
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn AdjustWindowRectEx(rectangle: *mut [i32; 4], style: u32, has_menu: i32, extended_style: u32) -> i32;
    fn CheckMenuItem(menu: u32, item: u32, flags: u32) -> u32;
    fn CreateIconIndirect(description: *const [u32; 5]) -> u32;
    fn DestroyAcceleratorTable(table: u32) -> i32;
    fn EnableMenuItem(menu: u32, item: u32, flags: u32) -> u32;
    fn GetParent(window: u32) -> u32;
    fn IsChild(parent: u32, window: u32) -> i32;
    fn IsWindow(window: u32) -> i32;
    fn IsWindowVisible(window: u32) -> i32;
    fn LoadMenuA(module: u32, name: u32) -> u32;
    fn OffsetRect(rectangle: *mut [i32; 4], x: i32, y: i32) -> i32;
    fn SetMenu(window: u32, menu: u32) -> i32;
    fn ToAscii(code: u32, scan: u32, keys: *const [u8; 256], to: *mut u16, flags: u32) -> i32;
    fn GetClassInfoA(module: u32, name: *const i8, to: *mut [u32; 10]) -> i32;
    fn GetCursorPos(to: *mut [i32; 2]) -> i32;
    fn GetForegroundWindow() -> u32;
    fn GetKeyState(key: i32) -> i16;
    fn CloseWindow(window: u32) -> i32;
    fn OpenIcon(window: u32) -> i32;
    fn IsIconic(window: u32) -> i32;
    fn KillTimer(window: u32, number: u32) -> i32;
    fn LoadAcceleratorsA(module: u32, name: u32) -> u32;
    fn LoadStringA(module: u32, number: u32, to: *mut u8, size: i32) -> i32;
    fn PtInRect(rectangle: *const [i32; 4], x: i32, y: i32) -> i32;
    fn ReleaseCapture() -> i32;
    fn SetCapture(window: u32) -> u32;
    fn MessageBeep(sound: u32) -> i32;
    fn BringWindowToTop(window: u32) -> i32;
    fn SetCursor(cursor: u32) -> u32;
    fn SetCursorPos(x: i32, y: i32) -> i32;
    fn SetFocus(window: u32) -> u32;
    fn SetRect(to: *mut [i32; 4], left: i32, top: i32, right: i32, bottom: i32) -> i32;
    fn SetTimer(window: u32, number: u32, milliseconds: u32, function: u32) -> u32;
    fn TranslateAcceleratorA(window: u32, table: u32, message: *const [u32; 7]) -> i32;
    fn UnregisterClassA(name: *const i8, module: u32) -> i32;
}

#[link(name = "gdi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CreateBitmapIndirect(description: *const [u32; 6]) -> u32;
    fn CreatePalette(from: *const u32) -> u32;
    fn GdiSetBatchLimit(limit: u32) -> u32;
    fn DeleteObject(object: u32) -> i32;
    fn GetDeviceCaps(context: u32, what: i32) -> i32;
    fn GetStockObject(number: i32) -> u32;
    fn GetSystemPaletteUse(context: u32) -> u32;
    fn RealizePalette(context: u32) -> u32;
    fn SelectPalette(context: u32, palette: u32, is_background: i32) -> u32;
    fn SetPaletteEntries(palette: u32, first: u32, count: u32, colors: *const u32) -> u32;
}

/// The last command, the window that took the mouse, and how many times the timer called.
static COMMAND: AtomicU32 = AtomicU32::new(0);
static TAKEN: AtomicU32 = AtomicU32::new(0);
static CALLED: AtomicU32 = AtomicU32::new(0);

extern "stdcall" fn procedure(window: u32, number: u32, first: u32, second: u32) -> u32 {
    match number {
        0x111 => COMMAND.store(first, Relaxed),
        0x215 => TAKEN.store(second, Relaxed),
        _ => {}
    }
    // SAFETY: the function takes numbers.
    unsafe { DefWindowProcA(window, number, first, second) }
}

extern "stdcall" fn on_time(_window: u32, number: u32, timer: u32, _time: u32) {
    check("timer", number == 0x113 && timer == 3);
    CALLED.fetch_add(1, Relaxed);
}

/// A resource that is known by a number.
fn number(number: u32) -> *const i8 {
    core::ptr::without_provenance(number as usize)
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        resources();
        menus();
        palettes();
        cursors();
        window();
    }
    print(b"ok");
    finish(0)
}

unsafe fn resources() {
    // SAFETY: as in `start`.
    unsafe {
        let mut line = [7; 8];
        check("text", LoadStringA(0, 19, line.as_mut_ptr(), 8) == 3 && line[..5] == *b"Ol\xE1\0\x07");
        check("cut", LoadStringA(0, 19, line.as_mut_ptr(), 3) == 2 && text(&line) == b"Ol");
        check("empty", LoadStringA(0, 18, line.as_mut_ptr(), 8) == 0);
        check_error("no text", LoadStringA(0, 300, line.as_mut_ptr(), 8) == 0, 1814);

        let data = FindResourceA(0, c"#202".as_ptr(), c"Code".as_ptr());
        check("data", data != 0 && data == FindResourceA(GetModuleHandleA(null()), number(202), c"CODE".as_ptr()));
        let place = LoadResource(0, data);
        check("its size", SizeofResource(0, data) == 5 && *LockResource(place) == *b"data" && FreeResource(place) == 0);
        check_error("no data", FindResourceA(0, number(203), c"CODE".as_ptr()) == 0, 1814);

        let (mut unused, mut version) = (7, [0; 100]);
        let file = c"carries.exe".as_ptr();
        check("version", GetFileVersionInfoSizeA(file, &mut unused) == 92 && unused == 0);
        check("read it", GetFileVersionInfoA(file, 0, 100, version.as_mut_ptr()) == 1);
        let (mut numbers, mut size) = (null(), 0);
        check("numbers", VerQueryValueA(version.as_ptr(), c"\\".as_ptr(), &mut numbers, &mut size) == 1 && size == 52);
        check("1.2.3.4", numbers.add(2).read() == 0x1_0002 && numbers.add(3).read() == 0x3_0004);
        check_error("no version", GetFileVersionInfoSizeA(c"other.exe".as_ptr(), &mut unused) == 0, 2);
    }
}

unsafe fn menus() {
    // SAFETY: as in `start`.
    unsafe {
        const BY_POSITION: u32 = 0x400;
        const CHECKED: u32 = 0x08;
        const GRAYED: u32 = 0x01;
        let menu = LoadMenuA(0, 5);
        check("menu", menu != 0 && LoadMenuA(0, 6) == 0);
        check("uncheck", CheckMenuItem(menu, 102, 0) == CHECKED && CheckMenuItem(menu, 102, CHECKED) == 0);
        check("by place", EnableMenuItem(menu, 1, BY_POSITION) == GRAYED && EnableMenuItem(menu, 1, 0) == u32::MAX);
        check("no such item", CheckMenuItem(menu, 103, CHECKED) == u32::MAX && CheckMenuItem(7, 102, 0) == u32::MAX);
    }
}

/// The cursors that a game makes from bitmaps.
unsafe fn cursors() {
    // SAFETY: as in `start`.
    unsafe {
        let bits = [0u8; 256];
        let mask = CreateBitmapIndirect(&[0, 32, 64, 4, 0x1_0001, bits.as_ptr() as u32]);
        check("bitmap", mask != 0);
        check_error("no planes", CreateBitmapIndirect(&[0, 32, 64, 4, 0x1_0000, 0]) == 0, 87);
        check("cursor", CreateIconIndirect(&[0, 3, 4, mask, 0]) != 0);
        check_error("no bitmap", CreateIconIndirect(&[0, 3, 4, 7, 0]) == 0, 6);
        check("forget it", DeleteObject(mask) == 1 && CreateIconIndirect(&[0, 3, 4, mask, 0]) == 0);
        check("batches", GdiSetBatchLimit(5) == 20 && GdiSetBatchLimit(0) == 5);
    }
}

unsafe fn palettes() {
    // SAFETY: as in `start`.
    unsafe {
        let usual = GetStockObject(15);
        let palette = CreatePalette([0x2_0300, 0, 0].as_ptr());
        check("choose", palette != 0 && SelectPalette(1, palette, 0) == usual && RealizePalette(1) == 0);
        check("change", SetPaletteEntries(palette, 1, 5, [0; 5].as_ptr()) == 1);
        check("give back", SelectPalette(1, usual, 0) == palette);
        check("delete", DeleteObject(palette) == 1 && DeleteObject(palette) == 0 && DeleteObject(usual) == 1);
        check("not there", SelectPalette(1, palette, 0) == 0);
        check("screen", GetSystemPaletteUse(1) == 1 && GetDeviceCaps(1, 14) == 1 && GetDeviceCaps(1, 12) >= 8);
    }
}

unsafe fn window() {
    // SAFETY: as in `start`.
    unsafe {
        let mut class = [7; 10];
        check("class of Windows", GetClassInfoA(0, c"STATIC".as_ptr(), &mut class) == 1 && class[1] != 0);
        class = [0, procedure as *const () as u32, 0, 0, 0, 0, 0, 0, 0, c"Game".as_ptr() as u32];
        RegisterClassA(&class);
        let create = || CreateWindowExA(0, c"Game".as_ptr(), null(), 0x9000_0000, 0, 0, 640, 480, 0, 0, 0, 0);
        let (other, window) = (create(), create());
        let inside = CreateWindowExA(0, c"Game".as_ptr(), null(), 0x5000_0000, 0, 0, 9, 9, window, 0, 0, 0);
        check("forget it", UnregisterClassA(c"Game".as_ptr(), 0) == 1 && create() == 0);
        check("focus", SetFocus(other) == window && GetForegroundWindow() == other && SetFocus(window) == other);
        check("close", CloseWindow(window) == 1 && CloseWindow(7) == 0 && IsWindow(window) == 1);
        check("icon", IsIconic(window) == 0 && OpenIcon(window) == 1 && OpenIcon(7) == 0);
        check("parent", GetParent(inside) == window && IsChild(window, inside) == 1 && IsChild(other, inside) == 0);
        check("visible", IsWindowVisible(inside) == 1 && IsWindow(inside) == 1 && IsWindow(7) == 0);
        check("no menu", SetMenu(window, 0) == 1 && SetMenu(7, 0) == 0);
        check("beep", MessageBeep(0) == 1);
        check("to the top", BringWindowToTop(window) == 1 && BringWindowToTop(7) == 0);
        // Its class has no cursor, so the one that the program chose stays.
        SetCursor(0x7F8A);
        DefWindowProcA(window, 0x20, window, 1);
        check("cursor stays", SetCursor(0x7F00) == 0x7F8A);

        check("capture", SetCapture(other) == 0 && SetCapture(window) == other && TAKEN.load(Relaxed) == window);
        check("release", ReleaseCapture() == 1 && TAKEN.load(Relaxed) == 0);

        let mut rectangle = [0; 4];
        SetRect(&mut rectangle, 1, 2, 5, 6);
        check("rectangle", rectangle == [1, 2, 5, 6]);
        check(
            "inside",
            PtInRect(&rectangle, 1, 5) == 1 && PtInRect(&rectangle, 5, 5) == 0 && PtInRect(&rectangle, 1, 6) == 0,
        );
        check("no frame", AdjustWindowRectEx(&mut rectangle, 0x00CF_0000, 1, 0) == 1 && rectangle == [1, 2, 5, 6]);
        check("moved", OffsetRect(&mut rectangle, -1, 3) == 1 && rectangle == [0, 5, 4, 9]);

        let mut message = [0; 7];
        while PeekMessageA(&mut message, 0, 0, 0, 1) == 1 {
            DispatchMessageA(&message);
        }
        let mut position = [0; 2];
        SetCursorPos(30, 40);
        check("pointer", GetCursorPos(&mut position) == 1 && position == [30, 40]);
        check("it moved", GetMessageA(&mut message, 0, 0, 0) == 1 && message[1] == 0x200);

        check("set", SetTimer(window, 3, 10, on_time as *const () as u32) == 3);
        while CALLED.load(Relaxed) < 2 {
            GetMessageA(&mut message, 0, 0, 0);
            DispatchMessageA(&message);
        }
        check("stop", KillTimer(window, 3) == 1 && KillTimer(window, 3) == 0);

        // The user presses `s` alone, and then with `Ctrl`.
        let table = LoadAcceleratorsA(0, 7);
        let mut next = |number: u32| {
            loop {
                GetMessageA(&mut message, 0, 0, 0);
                if message[1] == number {
                    return message;
                }
            }
        };
        let key = next(0x100);
        check("no command", TranslateAcceleratorA(window, table, &key) == 0 && TranslateMessage(&key) == 1);
        check("character", next(0x102)[2] == u32::from(b's'));
        check("control", next(0x100)[2] == 0x11 && GetKeyState(0x11) < 0 && GetKeyState(0x10) == 0);
        let (mut keys, mut written) = ([0u8; 256], 0u16);
        check("s", ToAscii(0x53, 0x1F, &keys, &mut written, 0) == 1 && written == u16::from(b's'));
        keys[0x10] = 0x80;
        check("S", ToAscii(0x53, 0x1F, &keys, &mut written, 0) == 1 && written == u16::from(b'S'));
        keys[0x11] = 0x80;
        check("Ctrl S", ToAscii(0x53, 0x1F, &keys, &mut written, 0) == 1 && written == 0x13);
        check("never pressed", ToAscii(0x41, 0x1E, &keys, &mut written, 0) == 0);
        let key = next(0x100);
        check("command", TranslateAcceleratorA(window, table, &key) == 1 && COMMAND.load(Relaxed) == 0x1_09C4);
        check("no more", DestroyAcceleratorTable(table) == 1);
    }
}
