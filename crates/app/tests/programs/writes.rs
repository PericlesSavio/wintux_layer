//! Writes and draws with GDI on the screen of DirectDraw, as Age of Empires does.

#![no_std]
#![no_main]

mod windows;
use core::arch::asm;
use core::mem::transmute;
use core::ptr::{null, null_mut};
use windows::*;

#[link(name = "ddraw", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DirectDrawCreate(driver: u32, to: *mut Object, outer: u32) -> u32;
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DrawTextA(context: u32, text: *const u8, count: i32, rect: *mut [i32; 4], flags: u32) -> i32;
    fn FillRect(context: u32, rect: *const [i32; 4], brush: u32) -> i32;
    fn GetDC(window: u32) -> u32;
    fn GetFocus() -> u32;
    fn GetWindowTextA(window: u32, to: *mut u8, size: i32) -> i32;
    fn MoveWindow(window: u32, x: i32, y: i32, width: i32, height: i32, repaint: i32) -> i32;
    fn ReleaseDC(window: u32, context: u32) -> i32;
    fn SetFocus(window: u32) -> u32;
}

#[link(name = "gdi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn BitBlt(to: u32, x: i32, y: i32, width: i32, height: i32, from: u32, x: i32, y: i32, operation: u32) -> i32;
    fn CreateBitmap(width: i32, height: i32, planes: u32, bits: u32, points: *const u8) -> u32;
    fn CreateCompatibleDC(like: u32) -> u32;
    fn DeleteDC(context: u32) -> i32;
    fn GetDeviceCaps(context: u32, what: u32) -> u32;
    fn RestoreDC(context: u32, level: i32) -> i32;
    fn SaveDC(context: u32) -> i32;
    fn CreateFontIndirectA(font: *const [u32; 15]) -> u32;
    fn SetTextCharacterExtra(context: u32, extra: i32) -> i32;
    fn CreateFontA(
        height: i32,
        width: i32,
        angle: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike_out: u32,
        characters: u32,
        precision: u32,
        clip: u32,
        quality: u32,
        family: u32,
        name: *const i8,
    ) -> u32;
    fn CreatePalette(colors: *const [u32; 4]) -> u32;
    fn GetNearestPaletteIndex(palette: u32, color: u32) -> u32;
    fn GetPaletteEntries(palette: u32, first: u32, count: u32, to: *mut [u32; 3]) -> u32;
    fn SetPaletteEntries(palette: u32, first: u32, count: u32, from: *const [u32; 3]) -> u32;
    fn CreatePen(style: u32, width: u32, color: u32) -> u32;
    fn CreateRectRgn(left: i32, top: i32, right: i32, bottom: i32) -> u32;
    fn DeleteObject(object: u32) -> i32;
    fn GetStockObject(number: u32) -> u32;
    fn GetTextExtentPoint32A(context: u32, text: *const u8, count: i32, size: *mut [u32; 2]) -> i32;
    fn GetTextExtentExPointA(
        context: u32,
        text: *const u8,
        count: i32,
        room: i32,
        fit: *mut u32,
        widths: *mut [u32; 5],
        size: *mut [u32; 2],
    ) -> i32;
    fn SetTextAlign(context: u32, align: u32) -> u32;
    fn SetViewportOrgEx(context: u32, x: i32, y: i32, old: *mut [i32; 2]) -> i32;
    fn GetTextMetricsA(context: u32, metrics: *mut [u32; 14]) -> i32;
    fn LineTo(context: u32, x: i32, y: i32) -> i32;
    fn MoveToEx(context: u32, x: i32, y: i32, old: *mut [i32; 2]) -> i32;
    fn GetCurrentPositionEx(context: u32, to: *mut [i32; 2]) -> i32;
    fn SelectClipRgn(context: u32, region: u32) -> i32;
    fn SelectObject(context: u32, object: u32) -> u32;
    fn SetBkColor(context: u32, color: u32) -> u32;
    fn SetBkMode(context: u32, mode: u32) -> u32;
    fn SetTextColor(context: u32, color: u32) -> u32;
    fn TextOutA(context: u32, x: i32, y: i32, text: *const u8, count: i32) -> i32;
}

type Object = *const *const [u32; 36];
type Description = [u32; 27];

/// Calls a function of an object by its position in the table.
macro_rules! call {
    ($object:expr, $position:expr $(, $argument:expr => $kind:ty)*) => {{
        let object: Object = $object;
        let function = transmute::<u32, extern "stdcall" fn(Object $(, $kind)*) -> u32>((**object)[$position]);
        function(object $(, $argument)*)
    }};
}

fn done(name: &str, code: u32) {
    check(name, code == 0);
}

static mut MODES: u32 = 0;

/// Counts the modes, and stops at the tenth.
extern "stdcall" fn count_mode(mode: *const Description, context: u32) -> u32 {
    // SAFETY: the test has one thread, and the description is valid during the call.
    unsafe {
        MODES += 1;
        check("mode", context == 7 && (*mode)[0] == 108 && [8, 16].contains(&(*mode)[21]));
        u32::from(MODES < 10)
    }
}

fn control() -> u16 {
    let mut word = 0u16;
    // SAFETY: writes two bytes in the variable.
    unsafe { asm!("fnstcw [{0:e}]", in(reg) &raw mut word) };
    word
}

fn set_control(word: u16) {
    // SAFETY: reads two bytes from the variable.
    unsafe { asm!("fldcw [{0:e}]", in(reg) &raw const word) };
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: the positions and the types are the ones of `ddraw.h` and `wingdi.h`, and every pointer is valid during
    // its call.
    unsafe {
        let class = [0, DefWindowProcA as *const () as u32, 0, 0, 0, 0, 0, 0, 0, c"Game".as_ptr() as u32];
        RegisterClassA(&class);
        let window = CreateWindowExA(0, c"Game".as_ptr(), null(), 0x9000_0000, 0, 0, 100, 100, 0, 0, 0, 0);
        let mut draw = null();
        done("create", DirectDrawCreate(0, &mut draw, 0));
        done("level", call!(draw, 20, window => u32, 0x11 => u32));

        let mut caps = [0u32; 79];
        caps[0] = 316;
        done("caps", call!(draw, 11, &mut caps => *mut [u32; 79], null::<u32>() => *const u32));
        check("copies with a key", caps[1] & 0x40_0040 == 0x40_0040 && caps[3] & 0x200 != 0);
        let mut like = [0; 27];
        (like[0], like[1], like[21]) = (108, 0x1000, 8);
        done(
            "modes",
            call!(draw, 8, 0 => u32, &like => *const Description, 7 => u32, count_mode as *const () as u32 => u32),
        );
        check("modes of 8 bits", MODES == 6);
        MODES = 0;
        done(
            "all modes",
            call!(draw, 8, 0 => u32, null::<u32>() => *const u32, 7 => u32, count_mode as *const () as u32 => u32),
        );
        check("stopped", MODES == 10);

        done("mode", call!(draw, 21, 640 => u32, 480 => u32, 8 => u32));
        let mut wanted = [0; 27];
        (wanted[0], wanted[1], wanted[26]) = (108, 1, 0x200);
        let mut screen = null();
        done("screen", call!(draw, 6, &wanted => *const Description, &mut screen => *mut Object, 0 => u32));
        // Black, white, red, green and blue, and then gray.
        let mut colors = [[100u8, 100, 100, 0]; 256];
        colors[..5].copy_from_slice(&[
            [0, 0, 0, 0],
            [255, 255, 255, 0],
            [255, 0, 0, 0],
            [0, 255, 0, 0],
            [0, 0, 255, 0],
        ]);
        let mut palette = null();
        done(
            "palette",
            call!(draw, 5, 0x44 => u32, &colors => *const [[u8; 4]; 256], &mut palette => *mut Object, 0 => u32),
        );
        done("set palette", call!(screen, 31, palette => Object));
        let mut clipper = null();
        check("no clipper", call!(screen, 15, &mut clipper => *mut Object) != 0);
        done("clipper", call!(draw, 4, 0 => u32, &mut clipper => *mut Object, 0 => u32));
        done("set clipper", call!(screen, 28, clipper => Object));
        let mut found = null();
        done("its clipper", call!(screen, 15, &mut found => *mut Object));
        check("same clipper", found == clipper && call!(clipper, 2) == 2);
        done("copies are done", call!(screen, 13, 2 => u32));
        done("flips are done", call!(screen, 18, 2 => u32));
        let mut effects = [0; 25];
        (effects[0], effects[20]) = (100, 5);
        done(
            "gray",
            call!(screen, 5, null::<u32>() => *const u32, null() => Object, null::<u32>() => *const u32,
            0x0100_0400 => u32, &effects => *const [u32; 25]),
        );

        let window_context = GetDC(window);
        check("black", FillRect(window_context, &[-5, -5, 40, 20], GetStockObject(4)) == 1);
        ReleaseDC(window, window_context);

        let mut context = 0;
        done("context", call!(screen, 17, &mut context => *mut u32));
        let mut metrics = [0; 14];
        check("metrics", GetTextMetricsA(context, &mut metrics) == 1 && metrics[..3] == [16, 13, 3]);
        let mut size = [0; 2];
        check("extent", GetTextExtentPoint32A(context, b"Age".as_ptr(), 3, &mut size) == 1 && size == [24, 16]);
        check("white letters", SetTextColor(context, 0xFF_FFFF) == 0);
        check("transparent", SetBkMode(context, 1) == 2);
        check("text", TextOutA(context, 100, 100, b"Ag".as_ptr(), 2) == 1);
        // As Valhalla Chronicles writes: a part of the screen goes to memory, is drawn there and comes back.
        const COPY: u32 = 0xCC_0020;
        let memory = CreateCompatibleDC(context);
        check("inch", GetDeviceCaps(memory, 88) == 96 && GetDeviceCaps(memory, 90) == 96);
        check("saved", SaveDC(memory) == 1 && SetTextColor(memory, 0xFF) == 0 && SaveDC(memory) == 2);
        check("drawn nowhere", TextOutA(memory, 0, 0, b"x".as_ptr(), 1) == 1);
        let bitmap = CreateBitmap(30, 16, 1, 8, null());
        check("only in memory", SelectObject(context, bitmap) == 0);
        let old = SelectObject(memory, bitmap);
        check("bitmap", old != 0 && SelectObject(memory, old) == bitmap && SelectObject(memory, bitmap) == old);
        check("to memory", BitBlt(memory, 0, 0, 30, 16, context, 100, 100, COPY) == 1);
        check("white in memory", FillRect(memory, &[24, -9, 99, 99], GetStockObject(0)) == 1);
        check("from memory", BitBlt(context, 200, 100, 30, 16, memory, 0, 0, COPY) == 1);
        // Cut by the corner of the screen, and by the one of the bitmap.
        check("cut copy", BitBlt(context, -10, 470, 60, 60, memory, 0, 0, COPY) == 1);
        check("part of it", BitBlt(context, 340, 100, 100, 100, memory, -8, -4, COPY) == 1);
        check("other operations", BitBlt(context, 0, 0, 9, 9, memory, 0, 0, 0x42) == 1);
        check("restored", RestoreDC(memory, -1) == 1 && SetTextColor(memory, 0xFF) == 0xFF);
        check("to the first", RestoreDC(memory, 1) == 1 && SetTextColor(memory, 0) == 0 && RestoreDC(memory, 1) == 0);
        check("deleted", DeleteObject(bitmap) == 1 && DeleteDC(memory) == 1 && DeleteDC(memory) == 0);
        check("no bitmap", CreateBitmap(0, 16, 1, 8, null()) == 0 && CreateBitmap(4, 4, 2, 8, null()) == 0);

        // As Revenant writes: moved by the viewport, and in the middle of the current position, which stays.
        check("viewport", SetViewportOrgEx(context, 10, 5, null_mut()) == 1);
        MoveToEx(context, 290, 395, null_mut());
        check("in the middle", SetTextAlign(context, 7) == 0 && TextOutA(context, 0, 0, b"Hi".as_ptr(), 2) == 1);
        let mut position = [0; 2];
        check("position stays", GetCurrentPositionEx(context, &mut position) == 1 && position == [290, 395]);
        MoveToEx(context, 0, 0, null_mut());
        let mut old = [0; 2];
        check(
            "back",
            SetTextAlign(context, 0) == 7 && SetViewportOrgEx(context, 0, 0, &mut old) == 1 && old == [10, 5],
        );
        check("no context", SetTextAlign(9, 0) == u32::MAX && SetViewportOrgEx(9, 0, 0, null_mut()) == 0);
        let (mut fit, mut widths) = (0, [0; 5]);
        let fits = GetTextExtentExPointA(context, b"Hello".as_ptr(), 5, 20, &mut fit, &mut widths, &mut size) == 1;
        check("what fits", fits && fit == 2 && widths[..2] == [8, 16] && size == [40, 16]);
        // In the middle, without the mark of its key, and cut by the rectangle.
        let mut rect = [500, 10, 540, 42];
        check("text in a rectangle", DrawTextA(context, b"&Hi\0".as_ptr(), -1, &mut rect, 0x25) == 16);
        let mut rect = [490, 10, 520, 42];
        check("cut", DrawTextA(context, b"Hello".as_ptr(), 5, &mut rect, 0x20) == 16);
        let mut measured = [0, 0, 20, 100];
        check(
            "measured",
            DrawTextA(context, b"a b c".as_ptr(), 5, &mut measured, 0x410) == 48 && measured == [0, 0, 8, 48],
        );

        let mut big = [0u32; 15];
        (big[0], big[4]) = (32, 700);
        let font = CreateFontIndirectA(&big);
        check("font", font != 0 && SelectObject(context, font) != 0);
        check("bold", GetTextMetricsA(context, &mut metrics) == 1 && metrics[..3] == [32, 26, 6] && metrics[5] == 17);
        check("opaque", SetBkMode(context, 2) == 1 && SetBkColor(context, 0xFF_0000) == 0xFF_FFFF);
        check("big text", TextOutA(context, 100, 200, b"W".as_ptr(), 1) == 1);
        // A TrueType font, measured with the FPU at 24 bits, as games keep it.
        let mut arial = [0u32; 15];
        (arial[0], arial[4], arial[7], arial[8]) =
            ((-13i32).cast_unsigned(), 400, u32::from_le_bytes(*b"Aria"), u32::from(b'l'));
        set_control(0x07F);
        let arial = CreateFontIndirectA(&arial);
        let big = SelectObject(context, arial);
        let truetype =
            GetTextMetricsA(context, &mut metrics) == 1 && metrics[..4] == [15, 12, 3, 2] && metrics[12] >> 24 == 0x27;
        check(
            "truetype",
            truetype && GetTextExtentPoint32A(context, b"Al".as_ptr(), 2, &mut size) == 1 && size == [12, 15],
        );
        check("the precision of the program stays", control() == 0x07F);
        // The same, with its fields one by one.
        let same = CreateFontA(-13, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 0, 0, c"Arial".as_ptr());
        SelectObject(context, same);
        let truetype = GetTextMetricsA(context, &mut metrics) == 1 && metrics[..4] == [15, 12, 3, 2];
        check(
            "font by fields",
            truetype && GetTextExtentPoint32A(context, b"Al".as_ptr(), 2, &mut size) == 1 && size == [12, 15],
        );
        check("space between letters", SetTextCharacterExtra(context, 3) == 0);
        check("wider", GetTextExtentPoint32A(context, b"Al".as_ptr(), 2, &mut size) == 1 && size == [18, 15]);
        check("no space", SetTextCharacterExtra(context, 0) == 3);
        check("no such context", SetTextCharacterExtra(0x1234, 1) == i32::MIN);
        set_control(0x27F);
        SelectObject(context, big);

        let pen = CreatePen(0, 1, 0x00_0AFA);
        check("pen", pen != 0 && SelectObject(context, pen) != 0);
        let region = CreateRectRgn(50, 0, 640, 480);
        check("clip", SelectClipRgn(context, region) == 2);
        let mut old = [9; 2];
        check("move", MoveToEx(context, 10, 300, &mut old) == 1 && old == [0, 0]);
        check("line", LineTo(context, 110, 300) == 1);
        let mut position = [0; 2];
        check("position", GetCurrentPositionEx(context, &mut position) == 1 && position == [110, 300]);
        check("unclip", SelectClipRgn(context, 0) == 1);
        check("not a context", TextOutA(0x1234, 0, 0, b"x".as_ptr(), 1) == 0);
        done("release", call!(screen, 26, context => u32));
        check("released", call!(screen, 26, context => u32) != 0);
        // A box to write in, which the window passes to its window, and which paints itself.
        let edit =
            CreateWindowExA(0, c"Edit".as_ptr(), c"Name".as_ptr(), 0x5000_0000, 300, 100, 100, 20, window, 5, 0, 0);
        let mut written = [0u8; 8];
        let text = |written: &mut [u8; 8], size| (GetWindowTextA(edit, written.as_mut_ptr(), size), *written);
        check("box", edit != 0 && text(&mut written, 8) == (4, *b"Name    "));
        check("focus", SetFocus(edit) == window && GetFocus() == edit);
        check("all", SendMessageA(edit, 0xB1, 0, u32::MAX) == 1);
        for character in *b"Joa" {
            SendMessageA(edit, 0x102, character.into(), 1);
        }
        check("limit", SendMessageA(edit, 0xC5, 2, 0) == 0 && SendMessageA(edit, 0x102, b'x'.into(), 1) == 0);
        check("written", text(&mut written, 8).0 == 2 && written[..3] == *b"Ja ");
        check("cut", text(&mut written, 2).0 == 1 && written[..2] == *b"J ");
        let mut ends = [9u32; 2];
        let [start, end] = &mut ends;
        check("selection", SendMessageA(edit, 0xB0, start as *mut u32 as u32, end as *mut u32 as u32) == 0x2_0002);
        check("ends", ends == [2, 2]);
        check("moved", MoveWindow(edit, 300, 150, 100, 20, 1) == 1 && UpdateWindow(edit) == 1);

        // Version and size, then three colors.
        let palette = CreatePalette(&[0x0003_0300, 0x11, 0x22, 0x33]);
        check("gdi palette", palette != 0 && SetPaletteEntries(palette, 1, 5, &[0x44, 0x55, 0x66]) == 2);
        let mut found = [0; 3];
        check("its colors", GetPaletteEntries(palette, 0, 3, &mut found) == 3 && found == [0x11, 0x44, 0x55]);
        check("how many", GetPaletteEntries(palette, 0, 0, core::ptr::null_mut()) == 3);
        check("nearest", GetNearestPaletteIndex(palette, 0x50) == 2 && GetNearestPaletteIndex(0x1234, 0) == u32::MAX);
        check(
            "objects",
            DeleteObject(palette) == 1
                && DeleteObject(font) == 1
                && DeleteObject(pen) == 1
                && DeleteObject(region) == 1,
        );
        check("once", DeleteObject(pen) == 0);
    }
    print(b"ok");
    finish(0)
}
