//! What Return to Krondor, made with MFC, asks of Windows: whole paths of what is searched, the origins of drawings,
//! places left out of them, the size of centered texts, boxes whose messages it takes, pictures with fewer colors, and the converters of sound.

#![no_std]
#![no_main]

mod windows;
use core::ptr::{null, null_mut};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows::*;

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GetFullPathNameA(name: *const i8, size: u32, to: *mut u8, last: *mut *const u8) -> u32;
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CallNextHookEx(hook: u32, code: u32, first: u32, second: u32) -> u32;
    fn CallWindowProcA(procedure: u32, window: u32, number: u32, first: u32, second: u32) -> u32;
    fn CreateDialogIndirectParamA(
        module: u32,
        template: *const Template,
        owner: u32,
        procedure: u32,
        value: u32,
    ) -> u32;
    fn EndDialog(dialog: u32, result: i32) -> i32;
    fn SendDlgItemMessageA(dialog: u32, item: i32, number: u32, first: u32, second: *const i8) -> u32;
    fn SetWindowsHookExA(kind: i32, function: u32, module: u32, thread: u32) -> u32;
    fn UnhookWindowsHookEx(hook: u32) -> i32;
    fn DrawTextA(context: u32, text: *const u8, count: i32, rect: *mut [i32; 4], flags: u32) -> i32;
}

#[link(name = "gdi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CreateCompatibleDC(context: u32) -> u32;
    fn CreateDIBSection(
        context: u32,
        info: *const [u32; 10],
        usage: u32,
        points: *mut *mut u8,
        section: u32,
        at: u32,
    ) -> u32;
    fn ExcludeClipRect(context: u32, left: i32, top: i32, right: i32, bottom: i32) -> u32;
    fn GetDIBits(
        context: u32,
        bitmap: u32,
        first: u32,
        count: u32,
        points: *mut u8,
        info: *mut Colors,
        usage: u32,
    ) -> u32;
    fn GetPixel(context: u32, x: i32, y: i32) -> u32;
    fn GetViewportOrgEx(context: u32, to: *mut [i32; 2]) -> i32;
    fn OffsetViewportOrgEx(context: u32, x: i32, y: i32, old: *mut [i32; 2]) -> i32;
    fn PatBlt(context: u32, x: i32, y: i32, width: i32, height: i32, operation: u32) -> i32;
    fn PtVisible(context: u32, x: i32, y: i32) -> i32;
    fn SelectClipRgn(context: u32, region: u32) -> u32;
    fn SelectObject(context: u32, object: u32) -> u32;
    fn SetPixel(context: u32, x: i32, y: i32, color: u32) -> u32;
    fn SetWindowExtEx(context: u32, x: i32, y: i32, old: *mut [i32; 2]) -> i32;
}

#[link(name = "msacm32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn acmFormatEnumA(
        driver: u32,
        details: *mut Details,
        callback: extern "stdcall" fn(u32, *const Details, *mut u32, u32) -> i32,
        value: *mut u32,
        flags: u32,
    ) -> u32;
    fn acmMetrics(driver: u32, what: u32, to: *mut u32) -> u32;
}

#[link(name = "ole32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn IIDFromString(text: *const u16, to: *mut [u8; 16]) -> u32;
}

#[link(name = "winmm", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn OpenDriver(name: *const i8, section: *const i8, value: u32) -> u32;
}

/// `BITMAPINFO` with room for 256 colors.
#[repr(C)]
struct Colors {
    header: [u32; 10],
    table: [u32; 256],
}

/// `ACMFORMATDETAILSA`.
#[repr(C)]
struct Details {
    size: u32,
    index: u32,
    kind: u32,
    support: u32,
    format: *mut u8,
    room: u32,
    name: [u8; 128],
}

/// Stops at "MS ADPCM", as the game does.
extern "stdcall" fn is_microsoft(_driver: u32, details: *const Details, found: *mut u32, support: u32) -> i32 {
    // SAFETY: both are the ones of `sounds`.
    unsafe {
        if support & 1 == 0 || (*details).kind != 2 {
            return 1;
        }
        *found += 1;
    }
    0
}

unsafe fn sounds() {
    unsafe {
        let mut largest = 0;
        check("largest format", acmMetrics(0, 50, &raw mut largest) == 0 && largest == 50);
        let (mut format, mut found) = ([0_u8; 50], 0);
        let mut details =
            Details { size: 152, index: 0, kind: 0, support: 0, format: format.as_mut_ptr(), room: 50, name: [0; 128] };
        check("listed", acmFormatEnumA(0, &raw mut details, is_microsoft, &raw mut found, 0) == 0);
        check("found once", found == 1 && format[0] == 2 && format[20] == 7);
        check("no driver", OpenDriver(c"joystick".as_ptr(), null(), 0) == 0);
    }
}

unsafe fn paths() {
    unsafe {
        let (mut to, mut last) = ([0_u8; 32], null());
        let length = GetFullPathNameA(c"SAVE\\*.DAT".as_ptr(), 32, to.as_mut_ptr(), &raw mut last);
        check("a pattern", length == 13 && &to[..14] == b"C:\\SAVE\\*.DAT\0" && last == to[8..].as_ptr());
        check("not a pattern", GetFullPathNameA(c"SA*E\\A.DAT".as_ptr(), 32, to.as_mut_ptr(), null_mut()) == 0);
        let mut text = [0_u16; 39];
        for (to, &from) in text.iter_mut().zip(b"{00000102-0000-0000-C000-000000000046}") {
            *to = from.into();
        }
        let mut number = [0; 16];
        check(
            "an interface",
            IIDFromString(text.as_ptr(), &raw mut number) == 0 && number[0] == 2 && number[15] == 0x46,
        );
        text[0] = 0;
        check("not one", IIDFromString(text.as_ptr(), &raw mut number) == 0x8004_01F4);
    }
}

unsafe fn drawings() {
    const WHITENESS: u32 = 0x00FF_0062;
    const WHITE: u32 = 0xFF_FFFF;
    const CENTERED: u32 = 0x401;
    unsafe {
        let context = CreateCompatibleDC(0);
        let mut points = null_mut();
        // Four by two dots of 32 bits, the first row above.
        let info = [40, 4, 2_u32.wrapping_neg(), 32 << 16 | 1, 0, 0, 0, 0, 0, 0];
        let bitmap = CreateDIBSection(context, &raw const info, 0, &raw mut points, 0, 0);
        SelectObject(context, bitmap);

        check("a hole", ExcludeClipRect(context, 1, 0, 3, 1) == 3);
        check("painted", PatBlt(context, 0, 0, 4, 2, WHITENESS) != 0);
        check("around it", GetPixel(context, 0, 0) == WHITE && GetPixel(context, 3, 0) == WHITE);
        check(
            "not inside",
            GetPixel(context, 1, 0) == 0 && GetPixel(context, 2, 0) == 0 && GetPixel(context, 1, 1) == WHITE,
        );
        SelectClipRgn(context, 0);
        PatBlt(context, 0, 0, 4, 2, WHITENESS);
        check("no hole", GetPixel(context, 1, 0) == WHITE);

        let mut old = [9; 2];
        check("moved", OffsetViewportOrgEx(context, 2, 1, &raw mut old) != 0 && old == [0, 0]);
        check("where", GetViewportOrgEx(context, &raw mut old) != 0 && old == [2, 1]);
        check("seen", PtVisible(context, 1, 0) != 0 && PtVisible(context, 2, 0) == 0);
        check("in dots", SetWindowExtEx(context, 640, 480, &raw mut old) != 0 && old == [1, 1]);
        OffsetViewportOrgEx(context, -2, -1, null_mut());

        let mut rect = [10, 5, 10, 5];
        DrawTextA(context, c"Middle".as_ptr().cast(), -1, &raw mut rect, CENTERED);
        check("only measured", rect[0] == 10 && rect[2] > 10);

        SetPixel(context, 0, 0, 0x0000FF);
        SetPixel(context, 1, 0, 0);
        SelectObject(context, SelectObject(context, bitmap));
        let mut colors = Colors { header: info, table: [0; 256] };
        colors.header[3] = 8 << 16 | 1;
        let mut dots = [0_u8; 8];
        let rows = GetDIBits(context, bitmap, 0, 2, dots.as_mut_ptr(), &raw mut colors, 0);
        let color = |at: usize| colors.table[usize::from(dots[at])] & 0xFF_FFFF;
        check("fewer colors", rows == 2 && color(0) == 0xFF_0000 && color(1) == 0 && color(2) == WHITE);
    }
}

/// `DLGTEMPLATE` with a list and the button "OK", and no title.
#[repr(C, align(4))]
struct Template([u16; 40]);

static TEMPLATE: Template = {
    let mut words = [0; 40];
    // Its style, two items, where it is, and neither menu, class nor title. Then a word to fill the double word.
    (words[1], words[4], words[7], words[8]) = (0x8000, 2, 100, 50);
    // The item: style, place, size, number, class, text and nothing more.
    (words[13], words[18], words[19], words[20]) = (0x5000, 90, 30, 1454);
    (words[21], words[22]) = (0xFFFF, 0x83);
    // The next one, at the next double word.
    (words[26], words[27], words[32], words[33], words[34]) = (1, 0x5000, 40, 14, 1);
    (words[35], words[36]) = (0xFFFF, 0x80);
    Template(words)
};

/// What the program put before the procedure of the box received, by bits.
static RECEIVED: AtomicU32 = AtomicU32::new(0);
static BEFORE: AtomicU32 = AtomicU32::new(0);

extern "stdcall" fn put_before(window: u32, number: u32, first: u32, second: u32) -> u32 {
    let bit = match number {
        0x110 => 1,
        0x111 => 2,
        0x02 => 4,
        0x82 => 8,
        0x7000 => return first + second,
        _ => 0,
    };
    RECEIVED.fetch_or(bit, Relaxed);
    // SAFETY: the procedure is the one that the box had, and the box exists.
    unsafe {
        if number == 0x02 {
            // It is closing already.
            DestroyWindow(window);
        }
        CallWindowProcA(BEFORE.load(Relaxed), window, number, first, second)
    }
}

/// Takes the messages of the window that is being made, as MFC does.
extern "stdcall" fn hook(code: u32, window: u32, details: u32) -> u32 {
    // SAFETY: the window exists, and nothing else is pointed to.
    unsafe {
        if code == 3 {
            BEFORE.store(SetWindowLongA(window, -4, put_before as *const () as u32), Relaxed);
        }
        CallNextHookEx(0, code, window, details)
    }
}

extern "stdcall" fn box_procedure(dialog: u32, number: u32, first: u32, second: u32) -> i32 {
    // SAFETY: the texts are valid during each call.
    unsafe {
        match number {
            0x110 => {
                check("its value", second == 5);
                check("in the list", SendDlgItemMessageA(dialog, 1454, 0x180, 0, c"Software".as_ptr()) == 0);
                SendDlgItemMessageA(dialog, 1454, 0x186, 0, null());
                1
            }
            0x111 => EndDialog(dialog, first as i32),
            _ => 0,
        }
    }
}

unsafe fn boxes() {
    unsafe {
        let hook = SetWindowsHookExA(5, hook as *const () as u32, 0, GetCurrentThreadId());
        let dialog = CreateDialogIndirectParamA(0, &raw const TEMPLATE, 0, box_procedure as *const () as u32, 5);
        check("a box", dialog != 0 && UnhookWindowsHookEx(hook) != 0);
        check("started and answered", RECEIVED.load(Relaxed) == 3);
        check("asked", SendMessageA(dialog, 0x7000, 3, 4) == 7);
        check("chosen", SendDlgItemMessageA(dialog, 1454, 0x188, 0, null()) == 0);
        check("closed", DestroyWindow(dialog) != 0 && RECEIVED.load(Relaxed) == 15);
        check("gone", SendMessageA(dialog, 0x7000, 3, 4) == 0);
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: each function gets what Windows says that it needs.
    unsafe {
        paths();
        sounds();
        drawings();
        boxes();
    }
    print(b"ok");
    finish(0)
}
