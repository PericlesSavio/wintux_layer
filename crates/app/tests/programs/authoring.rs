//! The functions that games made with authoring tools take from Windows for their menus, boxes, pictures and sounds, and
//! rarely call.

#![no_std]
#![no_main]

mod windows;
use core::ptr::{null, null_mut, without_provenance};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows::*;

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn AppendMenuA(menu: u32, flags: u32, id: u32, text: *const i8) -> i32;
    fn CheckDlgButton(dialog: u32, item: i32, state: u32) -> i32;
    fn CreateDialogParamA(module: u32, name: *const i8, owner: u32, procedure: u32, parameter: u32) -> u32;
    fn CreatePopupMenu() -> u32;
    fn DestroyMenu(menu: u32) -> i32;
    fn DrawFocusRect(context: u32, rect: *const [i32; 4]) -> i32;
    fn ExcludeUpdateRgn(context: u32, window: u32) -> i32;
    fn GetDlgItemInt(dialog: u32, item: i32, is_right: *mut i32, is_signed: i32) -> u32;
    fn GetDlgItemTextA(dialog: u32, item: i32, to: *mut u8, size: i32) -> u32;
    fn GetMenuItemCount(menu: u32) -> i32;
    fn GetMenuItemID(menu: u32, position: i32) -> u32;
    fn GetMenuState(menu: u32, item: u32, flags: u32) -> u32;
    fn GetMenuStringA(menu: u32, item: u32, to: *mut u8, size: i32, flags: u32) -> i32;
    fn GetSubMenu(menu: u32, position: i32) -> u32;
    fn GetTabbedTextExtentA(context: u32, text: *const u8, count: i32, stops: i32, places: *const i32) -> u32;
    fn HideCaret(window: u32) -> i32;
    fn IsDialogMessageA(dialog: u32, message: *const [u32; 7]) -> i32;
    fn IsDlgButtonChecked(dialog: u32, item: i32) -> u32;
    fn IsWindow(window: u32) -> i32;
    fn LoadBitmapA(module: u32, name: *const i8) -> u32;
    fn ModifyMenuA(menu: u32, item: u32, flags: u32, id: u32, text: *const i8) -> i32;
    fn OemToCharA(from: *const u8, to: *mut u8) -> i32;
    fn SendDlgItemMessageA(dialog: u32, item: i32, number: u32, first: u32, second: u32) -> u32;
    fn SetDlgItemInt(dialog: u32, item: i32, value: u32, is_signed: i32) -> i32;
    fn SetScrollPos(window: u32, bar: i32, position: i32, is_drawn: i32) -> i32;
    fn SetScrollRange(window: u32, bar: i32, first: i32, last: i32, is_drawn: i32) -> i32;
    fn ShowCaret(window: u32) -> i32;
    fn TabbedTextOutA(
        context: u32,
        x: i32,
        y: i32,
        text: *const u8,
        count: i32,
        stops: i32,
        places: *const i32,
        origin: i32,
    ) -> u32;
    fn TrackPopupMenu(menu: u32, flags: u32, x: i32, y: i32, reserved: i32, window: u32, rect: u32) -> i32;
    fn TranslateMDISysAccel(inside: u32, message: *const [u32; 7]) -> i32;
    fn WinHelpA(window: u32, file: *const i8, command: u32, data: u32) -> i32;
}

#[link(name = "gdi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CreateBitmap(width: i32, height: i32, planes: u32, bits: u32, points: u32) -> u32;
    fn CreateCompatibleDC(context: u32) -> u32;
    fn GetCharWidthA(context: u32, first: u32, last: u32, to: *mut i32) -> i32;
    fn GetPixel(context: u32, x: i32, y: i32) -> u32;
    fn GetTextExtentPointA(context: u32, text: *const u8, count: i32, to: *mut [i32; 2]) -> i32;
    fn SelectObject(context: u32, object: u32) -> u32;
}

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DebugBreak();
    fn EnumSystemLocalesA(callback: extern "stdcall" fn(*const u8) -> i32, flags: u32) -> i32;
    fn GetDateFormatA(locale: u32, flags: u32, date: *const [u16; 8], model: *const i8, to: *mut u8, size: i32) -> i32;
    fn GetLocaleInfoW(locale: u32, kind: u32, to: *mut u16, size: i32) -> i32;
    fn GetTimeFormatA(locale: u32, flags: u32, date: *const [u16; 8], model: *const i8, to: *mut u8, size: i32) -> i32;
    fn HeapValidate(heap: u32, flags: u32, block: u32) -> i32;
    fn IsValidCodePage(page: u32) -> i32;
    fn IsValidLocale(locale: u32, flags: u32) -> i32;
    fn WinExec(command: *const i8, shown: u32) -> u32;
}

#[link(name = "comdlg32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn ChooseColorA(description: *mut [u32; 9]) -> i32;
    fn GetOpenFileNameA(description: *mut [u32; 19]) -> i32;
    fn GetSaveFileNameA(description: *mut [u32; 19]) -> i32;
}

#[link(name = "msacm32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn acmStreamClose(stream: u32, flags: u32) -> u32;
    fn acmStreamConvert(stream: u32, header: *mut [u32; 21], flags: u32) -> u32;
    fn acmStreamOpen(
        to: *mut u32,
        driver: u32,
        from: *const [u16; 9],
        target: *const [u16; 9],
        filter: u32,
        callback: u32,
        context: u32,
        flags: u32,
    ) -> u32;
    fn acmStreamPrepareHeader(stream: u32, header: *mut [u32; 21], flags: u32) -> u32;
    fn acmStreamSize(stream: u32, size: u32, to: *mut u32, flags: u32) -> u32;
    fn acmStreamUnprepareHeader(stream: u32, header: *mut [u32; 21], flags: u32) -> u32;
}

const BY_POSITION: u32 = 0x400;

unsafe fn menus() {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        let (menu, inside) = (CreatePopupMenu(), CreatePopupMenu());
        check("entries", AppendMenuA(menu, 0, 10, c"&New".as_ptr()) == 1 && AppendMenuA(menu, 0x800, 0, null()) == 1);
        check("inside", AppendMenuA(inside, 0, 20, c"Loud".as_ptr()) == 1);
        check("opens", AppendMenuA(menu, 0x10, inside, c"Sound".as_ptr()) == 1 && GetMenuItemCount(menu) == 3);
        check("no menu", AppendMenuA(5, 0, 1, c"x".as_ptr()) == 0);
        check("numbers", GetMenuItemID(menu, 0) == 10 && GetMenuItemID(menu, 2) == u32::MAX);
        check("sub menu", GetSubMenu(menu, 2) == inside && GetSubMenu(menu, 0) == 0);
        check("state", GetMenuState(menu, 2, BY_POSITION) == 0x110);
        let mut name = [0; 8];
        check("name inside", GetMenuStringA(menu, 20, name.as_mut_ptr(), 4, 0) == 3 && text(&name) == b"Lou");
        check("length", GetMenuStringA(menu, 0, null_mut(), 0, BY_POSITION) == 4);
        // Drawn by the program, with something else in the place of the text.
        check("drawn", ModifyMenuA(menu, 0, BY_POSITION | 0x100, 11, without_provenance(1)) == 1);
        check("keeps", GetMenuStringA(menu, 11, name.as_mut_ptr(), 8, 0) == 4 && text(&name) == b"&New");
        check("change", ModifyMenuA(menu, 11, 8, 12, c"Old".as_ptr()) == 1 && GetMenuState(menu, 12, 0) == 8);
        check("nothing chosen", TrackPopupMenu(menu, 0x100, 0, 0, 0, 0, 0) == 0);
        check("destroy", DestroyMenu(menu) == 1 && DestroyMenu(inside) == 0);
    }
}

static COMMAND: AtomicU32 = AtomicU32::new(0);

extern "stdcall" fn procedure(dialog: u32, number: u32, first: u32, _second: u32) -> i32 {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        match number {
            0x110 => {
                let mut name = [0; 8];
                check("start", GetDlgItemTextA(dialog, 100, name.as_mut_ptr(), 8) == 4 && text(&name) == b"Name");
                check("number", SetDlgItemInt(dialog, 100, -12i32 as u32, 1) == 1);
                let mut is_right = 0;
                check("read", GetDlgItemInt(dialog, 100, &mut is_right, 1) as i32 == -12 && is_right == 1);
                check("not signed", GetDlgItemInt(dialog, 100, &mut is_right, 0) == 0 && is_right == 0);
                check("length", SendDlgItemMessageA(dialog, 100, 0x0E, 0, 0) == 3);
                check("mark", CheckDlgButton(dialog, 101, 1) == 1 && IsDlgButtonChecked(dialog, 101) == 1);
                check("take off", CheckDlgButton(dialog, 101, 0) == 1 && IsDlgButtonChecked(dialog, 101) == 0);
                check("no item", CheckDlgButton(dialog, 999, 1) == 0);
            }
            0x111 => COMMAND.store(first & 0xFFFF, Relaxed),
            _ => {}
        }
        1
    }
}

unsafe fn boxes() {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        let dialog = CreateDialogParamA(0, without_provenance(5), 0, procedure as *const () as u32, 0);
        check("beside", dialog != 0 && COMMAND.load(Relaxed) == 1 && IsWindow(dialog) == 1);
        check("message", IsDialogMessageA(dialog, &[0; 7]) == 0);
        check("close", DestroyWindow(dialog) == 1 && IsWindow(dialog) == 0);
        check("missing", CreateDialogParamA(0, without_provenance(6), 0, procedure as *const () as u32, 0) == 0);
        check("no file", GetOpenFileNameA(&mut [0; 19]) == 0 && GetSaveFileNameA(&mut [0; 19]) == 0);
        check("no color", ChooseColorA(&mut [0; 9]) == 0);
    }
}

unsafe fn drawing() {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        let context = CreateCompatibleDC(0);
        let mut widths = [0; 2];
        let mut size = [0; 2];
        check("letters", GetCharWidthA(context, 65, 66, widths.as_mut_ptr()) == 1);
        check("same", GetTextExtentPointA(context, b"A".as_ptr(), 1, &mut size) == 1 && size[0] == widths[0]);
        check("no such letter", GetCharWidthA(context, 65, 256, widths.as_mut_ptr()) == 0);
        let tabbed = GetTabbedTextExtentA(context, b"A\tA".as_ptr(), 3, 1, &100);
        check("tabs", tabbed == (100 + size[0] as u32) | (size[1] as u32) << 16);
        SelectObject(context, CreateBitmap(130, 40, 1, 16, 0));
        // The tab is 100 after the origin, and the line starts 10 after it.
        let drawn = TabbedTextOutA(context, 10, 0, b"A\tA".as_ptr(), 3, 1, &100, 0);
        check("size of what was drawn", drawn == (90 + size[0] as u32) | (size[1] as u32) << 16);
        let has_ink = |from: i32, to: i32| (from..to).any(|x| (0..size[1]).any(|y| GetPixel(context, x, y) == 0));
        check("both letters", has_ink(10, 10 + size[0]) && has_ink(100, 100 + size[0]));
        check("only white between them", !has_ink(10 + size[0], 100));
        let bitmap = LoadBitmapA(0, without_provenance(98));
        check("bitmap", bitmap != 0 && LoadBitmapA(0, without_provenance(99)) == 0);
        SelectObject(context, bitmap);
        // The rows go from the bottom to the top: white over red and white.
        check("points", GetPixel(context, 0, 1) == 0xFF && GetPixel(context, 1, 1) == 0xFF_FFFF);
        check("above", GetPixel(context, 0, 0) == 0xFF_FFFF && GetPixel(context, 2, 1) == 0xFF);
        check("focus", DrawFocusRect(context, &[0, 0, 3, 2]) == 1 && GetPixel(context, 0, 0) == 0);
        check("again", DrawFocusRect(context, &[0, 0, 3, 2]) == 1 && GetPixel(context, 0, 0) == 0xFF_FFFF);
        let mut line = *b"\x87\x82a\0";
        check("text of ms-dos", OemToCharA(line.as_ptr(), line.as_mut_ptr()) == 1 && line == *b"\xE7\xE9a\0");
    }
}

unsafe fn windows_without_bars() {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        let window = CreateWindowExA(0, c"edit".as_ptr(), c"".as_ptr(), 0x1000_0000, 0, 0, 50, 20, 0, 0, 0, 0);
        check("window", window != 0);
        check("caret", HideCaret(window) == 1 && ShowCaret(window) == 1 && HideCaret(7) == 0);
        check("range", SetScrollRange(window, 1, 0, 100, 1) == 1 && SetScrollRange(7, 1, 0, 100, 1) == 0);
        check("bar", SetScrollPos(window, 1, 30, 1) == 0 && SetScrollPos(window, 1, 40, 1) == 30);
        check("region", ExcludeUpdateRgn(0, window) > 0 && ExcludeUpdateRgn(0, 7) == 0);
        check("keys", TranslateMDISysAccel(window, &[0; 7]) == 0);
        check("help", WinHelpA(window, c"GAME.HLP".as_ptr(), 1, 0) == 0 && WinHelpA(window, null(), 2, 0) == 1);
        DestroyWindow(window);
    }
}

static LANGUAGES: AtomicU32 = AtomicU32::new(0);

extern "stdcall" fn on_language(number: *const u8) -> i32 {
    // SAFETY: Windows gives eight digits and a zero.
    let number = unsafe { &*number.cast::<[u8; 9]>() };
    LANGUAGES.fetch_add(1, Relaxed);
    // Stops at English.
    (number != b"00000409\0").into()
}

unsafe fn languages() {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        check("pages", IsValidCodePage(1252) == 1 && IsValidCodePage(932) == 0);
        check("languages", IsValidLocale(0x409, 1) == 1 && IsValidLocale(0x411, 1) == 0);
        check("list", EnumSystemLocalesA(on_language, 1) == 1 && LANGUAGES.load(Relaxed) > 1);
        check_error("wide", GetLocaleInfoW(0x409, 3, null_mut(), 0) == 0, 120);
        // Friday, 2006-03-10, 15:04:05.
        let date = [2006, 3, 5, 10, 15, 4, 5, 0];
        let mut line = [0; 40];
        let place = &raw mut line;
        let length = GetDateFormatA(0x409, 0, &date, null(), place.cast(), 40);
        check("short date", length == 8 && text(&*place) == b"3/10/06");
        let length = GetDateFormatA(0x409, 0, &date, c"ddd, dd MMM yyyy".as_ptr(), place.cast(), 40);
        check("date", length == 17 && text(&*place) == b"Fri, 10 Mar 2006");
        let length = GetTimeFormatA(0x409, 0, &date, null(), place.cast(), 40);
        check("time", length == 11 && text(&*place) == b"3:04:05 PM");
        check_error("no room", GetTimeFormatA(0x409, 0, &date, null(), place.cast(), 3) == 0, 122);
        let heap = GetProcessHeap();
        let block = HeapAlloc(heap, 0, 16);
        check("heap", HeapValidate(heap, 0, 0) == 1 && HeapValidate(heap, 0, block) == 1);
        check("not a block", HeapValidate(heap, 0, block + 4) == 0);
        check("no program", WinExec(c"OTHER.EXE".as_ptr(), 1) == 2);
    }
}

unsafe fn sounds() {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        // The kind, the channels, the rate and the bytes in a second in two halves each, a block, and the bits.
        let ima = [0x11, 1, 22050, 0, 0, 0, 8, 4, 0];
        let plain = [1, 1, 22050, 0, 0, 0, 2, 16, 0];
        let other = [0x55, 1, 22050, 0, 0, 0, 1, 0, 0];
        let mut stream = 0;
        check("ask", acmStreamOpen(null_mut(), 0, &ima, &plain, 0, 0, 0, 1) == 0);
        check("not known", acmStreamOpen(&mut stream, 0, &other, &plain, 0, 0, 0, 0) == 512);
        check("open", acmStreamOpen(&mut stream, 0, &ima, &plain, 0, 0, 0, 0) == 0);
        let mut size = 0;
        check("size", acmStreamSize(stream, 16, &mut size, 0) == 0 && size == 36);
        check("size from", acmStreamSize(stream, 36, &mut size, 1) == 0 && size == 16);
        let from = [100u8, 0, 0, 0, 0x84, 0, 0, 0, 1, 2];
        let mut to = [0i16; 9];
        let mut header = [0; 21];
        header[0] = 84;
        header[3] = from.as_ptr() as u32;
        header[4] = 10;
        header[7] = to.as_mut_ptr() as u32;
        header[8] = 18;
        check("not prepared", acmStreamConvert(stream, &mut header, 0) == 514);
        check("prepare", acmStreamPrepareHeader(stream, &mut header, 0) == 0);
        check("convert", acmStreamConvert(stream, &mut header, 0) == 0 && header[5] == 8 && header[9] == 18);
        check("samples", (&raw const to).read_volatile()[..4] == [100, 107, 106, 107]);
        check("done", acmStreamUnprepareHeader(stream, &mut header, 0) == 0 && header[1] == 0x1_0000);
        check("close", acmStreamClose(stream, 0) == 0 && acmStreamClose(stream, 0) == 5);
    }
}

extern "stdcall" fn on_breakpoint(pointers: *const [*mut u32; 2]) -> i32 {
    // SAFETY: Windows gives the record of the exception.
    let code = unsafe { (*pointers)[0].read() };
    check("breakpoint", code == 0x8000_0003);
    // The program goes on.
    -1
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        menus();
        boxes();
        drawing();
        windows_without_bars();
        languages();
        sounds();
        SetUnhandledExceptionFilter(Some(on_breakpoint));
        DebugBreak();
    }
    print(b"ok");
    finish(0)
}
