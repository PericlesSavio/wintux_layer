//! Uses what the programs made with Delphi ask for, such as the ones of RPG Maker 2003.

#![no_std]
#![no_main]

mod windows;
use core::ptr::null;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows::*;

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GlobalAddAtomA(text: *const i8) -> u16;
    fn GlobalFindAtomA(text: *const i8) -> u16;
    fn InterlockedCompareExchange(number: *mut u32, value: u32, expected: u32) -> u32;
    fn InterlockedExchangeAdd(number: *mut u32, value: u32) -> u32;
    fn LoadLibraryExA(name: *const i8, file: u32, flags: u32) -> u32;
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn AppendMenuA(menu: u32, flags: u32, id: u32, text: *const i8) -> i32;
    fn BeginPaint(window: u32, to: *mut [u32; 16]) -> u32;
    fn CreateMenu() -> u32;
    fn EndPaint(window: u32, paint: *const [u32; 16]) -> i32;
    fn GetClassInfoA(module: u32, name: *const i8, to: *mut [u32; 10]) -> i32;
    fn GetFocus() -> u32;
    fn GetKeyboardType(what: i32) -> i32;
    fn GetMenu(window: u32) -> u32;
    fn SetMenu(window: u32, menu: u32) -> i32;
    fn GetMenuItemCount(menu: u32) -> i32;
    fn GetMenuItemID(menu: u32, place: i32) -> u32;
    fn GetScrollInfo(window: u32, kind: i32, to: *mut [u32; 7]) -> i32;
    fn GetSystemMenu(window: u32, is_reset: i32) -> u32;
    fn GetSystemMetrics(what: i32) -> i32;
    fn InsertMenuA(menu: u32, item: u32, flags: u32, id: u32, text: *const i8) -> i32;
    fn RemoveMenu(menu: u32, item: u32, flags: u32) -> i32;
    fn SetFocus(window: u32) -> u32;
    fn SetScrollInfo(window: u32, kind: i32, from: *const [u32; 7], is_drawn: i32) -> i32;
    fn WindowFromPoint(x: i32, y: i32) -> u32;
}

#[link(name = "gdi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CreateDIBSection(context: u32, from: *const [u32; 11], usage: u32, to: *mut u32, file: u32, at: u32) -> u32;
    fn CreateHalftonePalette(context: u32) -> u32;
    fn GetObjectA(object: u32, size: i32, to: *mut u32) -> i32;
    fn GetPaletteEntries(palette: u32, first: u32, count: u32, to: *mut [u8; 4]) -> u32;
}

#[link(name = "winmm", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn mmioStringToFOURCCA(text: *const i8, flags: u32) -> u32;
}

#[link(name = "ddraw", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DirectDrawCreate(driver: u32, to: *mut *const *const usize, outer: u32) -> u32;
}

const VISIBLE: u32 = 0x9000_0000;
const VISIBLE_INSIDE: u32 = 0x5000_0000;
const PAINT: u32 = 0xF;
const ERASE: u32 = 0x14;
static ERASED: AtomicU32 = AtomicU32::new(0);

extern "stdcall" fn procedure(window: u32, number: u32, first: u32, second: u32) -> u32 {
    match number {
        ERASE => _ = ERASED.fetch_add(1, Relaxed),
        PAINT => {
            let mut paint = [0; 16];
            // SAFETY: there is room for a `PAINTSTRUCT`.
            unsafe { BeginPaint(window, &mut paint) };
            // SAFETY: as above.
            unsafe { EndPaint(window, &paint) };
            return 0;
        }
        _ => {}
    }
    // SAFETY: the arguments are the ones received.
    unsafe { DefWindowProcA(window, number, first, second) }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer given is valid during the call, or the function accepts what is given.
    unsafe {
        numbers();
        pictures();
        classes();
        let window = windows();
        menus(window);
        bars(window);
        screen(window);
    }
    print(b"ok");
    finish(0)
}

unsafe fn numbers() {
    // SAFETY: as in `start`.
    unsafe {
        let mut number = 5;
        check("not expected", InterlockedCompareExchange(&mut number, 9, 4) == 5 && number == 5);
        check("expected", InterlockedCompareExchange(&mut number, 9, 5) == 5 && number == 9);
        check("add", InterlockedExchangeAdd(&mut number, 3) == 9 && number == 12);
        check_error("no atom", GlobalFindAtomA(c"Delphi".as_ptr()) == 0, 2);
        let atom = GlobalAddAtomA(c"Delphi".as_ptr());
        check("atom", atom != 0 && GlobalFindAtomA(c"DELPHI".as_ptr()) == atom);
        let library = LoadLibraryExA(c"user32.dll".as_ptr(), 0, 0);
        check("library", library != 0 && library == GetModuleHandleA(c"user32.dll".as_ptr()));
        check("letters", mmioStringToFOURCCA(c"fmt".as_ptr(), 0) == u32::from_le_bytes(*b"fmt "));
        check("large letters", mmioStringToFOURCCA(c"riff".as_ptr(), 0x10) == u32::from_le_bytes(*b"RIFF"));
        check("keyboard", GetKeyboardType(0) == 4 && GetKeyboardType(2) == 12);
    }
}

unsafe fn pictures() {
    // SAFETY: as in `start`.
    unsafe {
        // 6 by 4 points of 16 bits.
        let description = [40, 6, 4, 0x10_0001, 0, 0, 0, 0, 0, 0, 0];
        let mut points = 0;
        let bitmap = CreateDIBSection(0, &description, 0, &mut points, 0, 0);
        let mut found = [0; 21];
        check("short", GetObjectA(bitmap, 24, found.as_mut_ptr()) == 24 && found[6] == 0);
        check("long", GetObjectA(bitmap, 84, found.as_mut_ptr()) == 84);
        check("bitmap", found[1..6] == [6, 4, 12, 0x10_0001, points]);
        check("header", found[6..12] == [40, 6, 4, 0x10_0001, 0, 48] && found[16..19] == [0x7C00, 0x3E0, 0x1F]);

        let palette = CreateHalftonePalette(0);
        let mut count = 0;
        check("colors", GetObjectA(palette, 2, &mut count) == 2 && count == 256);
        let mut color = [[0; 4]; 2];
        check("two colors", GetPaletteEntries(palette, 0xFE, 2, color.as_mut_ptr()) == 2);
        check("white", color == [[0, 255, 255, 0], [255, 255, 255, 0]]);
    }
}

unsafe fn classes() {
    // SAFETY: as in `start`.
    unsafe {
        let mut class = [0; 10];
        let name = c"TForm".as_ptr();
        check_error("no class", GetClassInfoA(0, name, &mut class) == 0, 1411);
        RegisterClassA(&[8, procedure as *const () as u32, 0, 0, 0, 0, 0, 6, 0, name as u32]);
        check("class", GetClassInfoA(0, name, &mut class) == 1);
        check("what it is", class[..2] == [8, procedure as *const () as u32] && class[7] == 6);
        check("button", GetClassInfoA(0, c"BUTTON".as_ptr(), &mut class) == 1);
        // As Delphi does: a class of the program, which starts as the one of Windows.
        class[9] = c"TButton".as_ptr() as u32;
        check("own button", RegisterClassA(&class) != 0);
    }
}

unsafe fn create(name: *const i8, style: u32, [x, y, width, height]: [i32; 4], parent: u32) -> u32 {
    // SAFETY: as in `start`.
    unsafe { CreateWindowExA(0, name, null(), style, x, y, width, height, parent, 0, 0, 0) }
}

/// Returns a window that stays.
unsafe fn windows() -> u32 {
    // SAFETY: as in `start`.
    unsafe {
        let window = create(c"TForm".as_ptr(), VISIBLE, [0, 0, 640, 480], 0);
        let inside = create(c"TForm".as_ptr(), VISIBLE_INSIDE, [100, 50, 200, 100], window);
        let button = create(c"TButton".as_ptr(), VISIBLE_INSIDE, [0, 0, 0, 0], inside);
        check("made", window != 0 && inside != 0 && button != 0);
        UpdateWindow(button);
        check("point", WindowFromPoint(120, 60) == inside && WindowFromPoint(20, 60) == window);
        check("no window", WindowFromPoint(-1, 60) == 0);

        SetFocus(button);
        check("focus", GetFocus() == button);
        DestroyWindow(inside);
        check("focus of the one outside", GetFocus() == window);
        check("nothing there", WindowFromPoint(120, 60) == window);
        window
    }
}

unsafe fn menus(window: u32) {
    const BY_PLACE: u32 = 0x400;
    // SAFETY: as in `start`.
    unsafe {
        let menu = GetSystemMenu(window, 0);
        check("of the frame", GetMenuItemCount(menu) == 7 && GetSystemMenu(window, 0) == menu);
        check("close", GetMenuItemID(menu, 6) == 0xF060 && RemoveMenu(menu, 0xF060, 0) == 1);
        check("without it", GetMenuItemCount(menu) == 6 && RemoveMenu(menu, 0xF060, 0) == 0);
        check("as at first", GetSystemMenu(window, 1) == 0 && GetMenuItemCount(GetSystemMenu(window, 0)) == 7);

        let menu = CreateMenu();
        AppendMenuA(menu, 0, 1, c"One".as_ptr());
        AppendMenuA(menu, 0, 3, c"Three".as_ptr());
        check("before", InsertMenuA(menu, 3, 0, 2, c"Two".as_ptr()) == 1);
        check("at the end", InsertMenuA(menu, u32::MAX, BY_PLACE, 4, c"Four".as_ptr()) == 1);
        check("order", (0..4).all(|place| GetMenuItemID(menu, place) == place as u32 + 1));
        check("no menu", GetMenu(window) == 0 && SetMenu(window, menu + 1) == 0 && GetMenu(window) == 0);
        check("its menu", SetMenu(window, menu) == 1 && GetMenu(window) == menu);
        check("taken out", SetMenu(window, 0) == 1 && GetMenu(window) == 0 && GetMenuItemCount(menu) == 4);
        // `SC_MOUSEMENU`, with nothing open, does not wait.
        check("nobody opened it", DefWindowProcA(window, 0x112, 0xF090, 0) == 0);
        // `SC_KEYMENU` and Alt, without a menu to open.
        check("no menu to open", DefWindowProcA(window, 0x112, 0xF100, 0) == 0);
        check("Alt", DefWindowProcA(window, 0x105, 0x12, 0) == 0);
    }
}

unsafe fn bars(window: u32) {
    const ALL: u32 = 7;
    const VERTICAL: i32 = 1;
    // SAFETY: as in `start`.
    unsafe {
        // From 0 to 99, 10 at once: the last page starts at 90.
        let info = [28, ALL, 0, 99, 10, 95, 0];
        check("last page", SetScrollInfo(window, VERTICAL, &info, 0) == 90);
        let mut found = [28, ALL, 0, 0, 0, 0, 0];
        check("bar", GetScrollInfo(window, VERTICAL, &mut found) == 1 && found == [28, ALL, 0, 99, 10, 90, 0]);
        check("no window", GetScrollInfo(7, VERTICAL, &mut found) == 0);
    }
}

/// Calls a method of `IDirectDraw` with up to three numbers.
unsafe fn call(draw: *const *const usize, method: usize, arguments: &[u32]) -> u32 {
    use core::mem::transmute;
    // SAFETY: the caller gives as many numbers as the method takes.
    unsafe {
        let function = *(*draw).add(method);
        match *arguments {
            [a, b, c] => {
                transmute::<usize, extern "stdcall" fn(u32, u32, u32, u32) -> u32>(function)(draw as u32, a, b, c)
            }
            [a, b] => transmute::<usize, extern "stdcall" fn(u32, u32, u32) -> u32>(function)(draw as u32, a, b),
            _ => transmute::<usize, extern "stdcall" fn(u32) -> u32>(function)(draw as u32),
        }
    }
}

/// Leaves the full screen of DirectDraw without releasing it: the windows are drawn again.
unsafe fn screen(window: u32) {
    const RESTORE: usize = 19;
    const COOPERATE: usize = 20;
    const SET_MODE: usize = 21;
    const FULL: u32 = 0x11;
    const NORMAL: u32 = 8;
    // SAFETY: as in `start`.
    unsafe {
        let mut draw = null();
        check("draw", DirectDrawCreate(0, &mut draw, 0) == 0);
        let before = ERASED.load(Relaxed);
        check("in a window from the start", call(draw, COOPERATE, &[window, NORMAL]) == 0);
        UpdateWindow(window);
        check("also drawn by the windows", ERASED.load(Relaxed) > before);
        check("full", call(draw, COOPERATE, &[window, FULL]) == 0 && call(draw, SET_MODE, &[320, 240, 16]) == 0);
        check("largest", GetSystemMetrics(61) == 320 && GetSystemMetrics(62) == 240);
        let before = ERASED.load(Relaxed);
        check("restore", call(draw, RESTORE, &[]) == 0 && call(draw, COOPERATE, &[window, NORMAL]) == 0);
        UpdateWindow(window);
        check("drawn by the windows", ERASED.load(Relaxed) > before);
    }
}
