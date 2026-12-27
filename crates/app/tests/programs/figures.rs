//! Draws figures in a window smaller than the desktop, with a context taken before the window has its place, as games
//! made with authoring tools do.

#![no_std]
#![no_main]

mod windows;
use windows::*;

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn FrameRect(context: u32, rect: *const [i32; 4], brush: u32) -> i32;
    fn GetDC(window: u32) -> u32;
    fn GetKeyboardState(to: *mut [u8; 256]) -> i32;
    fn InvertRect(context: u32, rect: *const [i32; 4]) -> i32;
    fn GetAsyncKeyState(code: i32) -> i16;
    fn keybd_event(code: u8, scan: u8, flags: u32, own: u32);
    fn SendInput(count: u32, from: *const [u32; 7], size: u32) -> u32;
    fn SetKeyboardState(from: *const [u8; 256]) -> i32;
    fn SetWindowPos(window: u32, after: u32, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
}

#[link(name = "gdi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CreateCompatibleBitmap(context: u32, width: i32, height: i32) -> u32;
    fn CreateCompatibleDC(context: u32) -> u32;
    fn CreatePen(style: u32, width: i32, color: u32) -> u32;
    fn CreateSolidBrush(color: u32) -> u32;
    fn DPtoLP(context: u32, points: *mut [i32; 2], count: i32) -> i32;
    fn Ellipse(context: u32, left: i32, top: i32, right: i32, bottom: i32) -> i32;
    fn GetDIBits(
        context: u32,
        bitmap: u32,
        first: u32,
        count: u32,
        to: *mut u32,
        info: *mut [u32; 10],
        usage: u32,
    ) -> u32;
    fn LPtoDP(context: u32, points: *mut [i32; 2], count: i32) -> i32;
    fn Polygon(context: u32, points: *const [i32; 2], count: i32) -> i32;
    fn Polyline(context: u32, points: *const [i32; 2], count: i32) -> i32;
    fn Rectangle(context: u32, left: i32, top: i32, right: i32, bottom: i32) -> i32;
    fn SelectObject(context: u32, object: u32) -> u32;
    fn SetPixel(context: u32, x: i32, y: i32, color: u32) -> u32;
    fn SetViewportOrgEx(context: u32, x: i32, y: i32, old: u32) -> i32;
    fn StretchDIBits(
        context: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        from_x: i32,
        from_y: i32,
        from_width: i32,
        from_height: i32,
        points: *const u32,
        info: *const [u32; 10],
        usage: u32,
        operation: u32,
    ) -> i32;
}

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn MoveFileA(from: *const i8, to: *const i8) -> i32;
}

const RED: u32 = 0xFF;
const BLUE: u32 = 0xFF_0000;

unsafe fn keys_and_files() {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        let mut keys = [0u8; 256];
        (keys[0x10], keys[0x14]) = (0x80, 1);
        check("keys are set", SetKeyboardState(&keys) == 1);
        keys = [9; 256];
        check("and read", GetKeyboardState(&mut keys) == 1 && [keys[0x10], keys[0x14], keys[0x41]] == [0x80, 1, 0]);
        // The key A, down and up.
        let actions = [[1, 0x1E_0041, 0, 0, 0, 0, 0], [1, 0x1E_0041, 2, 0, 0, 0, 0]];
        check("keys are pressed", SendInput(2, actions.as_ptr(), 28) == 2);
        keybd_event(0x42, 0x30, 0, 0);
        check("one key is down", GetAsyncKeyState(0x42) < 0);
        keybd_event(0x42, 0x30, 2, 0);
        check("and up", GetAsyncKeyState(0x42) == 0);

        check("folder", CreateDirectoryA(c"old".as_ptr(), 0) == 1);
        check("moved", MoveFileA(c"old".as_ptr(), c"new".as_ptr()) == 1);
        check(
            "is there",
            GetFileAttributesA(c"new".as_ptr()) == 0x10 && GetFileAttributesA(c"old".as_ptr()) == u32::MAX,
        );
        check_error("nothing to move", MoveFileA(c"old".as_ptr(), c"other".as_ptr()) == 0, 2);
        check_error("over another", MoveFileA(c"new".as_ptr(), c"figures.exe".as_ptr()) == 0, 183);
    }
}

unsafe fn bitmaps(context: u32) {
    // SAFETY: every pointer is valid during its call, and each picture has the size that it says.
    unsafe {
        let memory = CreateCompatibleDC(context);
        let bitmap = CreateCompatibleBitmap(context, 2, 2);
        SelectObject(memory, bitmap);
        SetPixel(memory, 0, 0, RED);
        SetPixel(memory, 1, 1, BLUE);
        let mut info = [40, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        check("how it is", GetDIBits(memory, bitmap, 0, 0, core::ptr::null_mut(), &mut info, 0) == 1);
        check("its size", info[1..3] == [2, 2] && info[3] == 0x10_0001);
        // 32 bits, first from the lowest row and then from the highest one.
        info = [40, 2, 2, 0x20_0001, 0, 0, 0, 0, 0, 0];
        let mut points = [7; 4];
        check("rows", GetDIBits(memory, bitmap, 0, 2, points.as_mut_ptr(), &mut info, 0) == 2);
        check("points", points.map(|point| point & 0xFF_FFFF) == [0, 0xFF, 0xFF_0000, 0]);
        points = [7; 4];
        check("one row", GetDIBits(memory, bitmap, 1, 1, points.as_mut_ptr(), &mut info, 0) == 1);
        check("the highest", points.map(|point| point & 0xFF_FFFF) == [0xFF_0000, 0, 7, 7]);
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    const COPY: u32 = 0xCC_0020;
    // SAFETY: every pointer is valid during its call, and the picture has 4 points.
    unsafe {
        let class = [0, DefWindowProcA as *const () as u32, 0, 0, 0, 0, 0, 0, 0, c"Game".as_ptr() as u32];
        RegisterClassA(&class);
        let window = CreateWindowExA(0, c"Game".as_ptr(), c"".as_ptr(), 0x8000_0000, 0, 0, 10, 10, 0, 0, 0, 0);
        let context = GetDC(window);
        check("window", window != 0 && context != 0);
        check("place", SetWindowPos(window, 0, 300, 100, 200, 150, 4) == 1);
        ShowWindow(window, 1);
        keys_and_files();
        bitmaps(context);

        SelectObject(context, CreatePen(0, 1, RED));
        SelectObject(context, CreateSolidBrush(BLUE));
        check("rectangle", Rectangle(context, 10, 10, 30, 20) == 1);
        check("ellipse", Ellipse(context, 40, 10, 60, 30) == 1);
        check("polygon", Polygon(context, [[70, 10], [90, 10], [70, 30]].as_ptr(), 3) == 1);
        check("polyline", Polyline(context, [[100, 10], [110, 10], [110, 20]].as_ptr(), 3) == 1);
        check("frame", FrameRect(context, &[120, 10, 130, 20], CreateSolidBrush(0xFF00)) == 1);
        check("inverted", InvertRect(context, &[140, 10, 150, 20]) == 1);
        // From the lowest row: blue and white, and then red and green above them.
        let points = [0xFF, 0xFF_FFFF, 0xFF_0000, 0xFF00];
        let info = [40, 2, 2, 0x20_0001, 0, 0, 0, 0, 0, 0];
        let all = StretchDIBits(context, 10, 40, 20, 20, 0, 0, 2, 2, points.as_ptr(), &info, 0, COPY);
        let lowest = StretchDIBits(context, 40, 40, 10, 10, 1, 0, 1, 1, points.as_ptr(), &info, 0, COPY);
        check("pictures", all == 2 && lowest == 1);

        SetViewportOrgEx(context, 5, 6, 0);
        let mut point = [[1, 2]];
        check("to the window", LPtoDP(context, point.as_mut_ptr(), 1) == 1 && point == [[6, 8]]);
        check("and back", DPtoLP(context, point.as_mut_ptr(), 1) == 1 && point == [[1, 2]]);
    }
    print(b"ok");
    finish(0)
}
