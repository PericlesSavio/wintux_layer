//! Draws in its window only with GDI, from pictures that it describes, as games made with authoring tools do.

#![no_std]
#![no_main]

mod windows;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows::*;

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CallNextHookEx(hook: u32, code: i32, first: u32, second: u32) -> u32;
    fn ChangeDisplaySettingsA(mode: *const [u32; 37], flags: u32) -> i32;
    fn EnumChildWindows(parent: u32, function: extern "stdcall" fn(u32, u32) -> i32, user: u32) -> i32;
    fn EnumDisplaySettingsA(device: u32, number: u32, to: *mut [u32; 37]) -> i32;
    fn GetClassNameA(window: u32, to: *mut u8, size: i32) -> i32;
    fn GetDC(window: u32) -> u32;
    fn GetDlgCtrlID(window: u32) -> u32;
    fn GetPropA(window: u32, name: *const i8) -> u32;
    fn GetWindow(window: u32, relation: u32) -> u32;
    fn InflateRect(rect: *mut [i32; 4], x: i32, y: i32) -> i32;
    fn IntersectRect(to: *mut [i32; 4], first: *const [i32; 4], second: *const [i32; 4]) -> i32;
    fn EqualRect(first: *const [i32; 4], second: *const [i32; 4]) -> i32;
    fn IsRectEmpty(rect: *const [i32; 4]) -> i32;
    fn MapWindowPoints(from: u32, to: u32, points: *mut [i32; 2], count: u32) -> u32;
    fn ReleaseDC(window: u32, context: u32) -> i32;
    fn RemovePropA(window: u32, name: *const i8) -> u32;
    fn SetPropA(window: u32, name: *const i8, value: u32) -> i32;
    fn SetWindowPos(window: u32, after: u32, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
    fn SetWindowsHookExA(kind: i32, function: u32, module: u32, thread: u32) -> u32;
    fn UnhookWindowsHookEx(hook: u32) -> i32;
    fn SubtractRect(to: *mut [i32; 4], first: *const [i32; 4], second: *const [i32; 4]) -> i32;
    fn UnionRect(to: *mut [i32; 4], first: *const [i32; 4], second: *const [i32; 4]) -> i32;
}

#[link(name = "gdi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn BitBlt(
        to: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        from: u32,
        from_x: i32,
        from_y: i32,
        operation: u32,
    ) -> i32;
    fn CreateCompatibleDC(context: u32) -> u32;
    fn CreateDIBSection(context: u32, info: *const [u32; 10], usage: u32, to: *mut *mut u32, file: u32, at: u32)
    -> u32;
    fn CreateSolidBrush(color: u32) -> u32;
    fn DeleteDC(context: u32) -> i32;
    fn DeleteObject(object: u32) -> i32;
    fn ExtTextOutA(
        context: u32,
        x: i32,
        y: i32,
        options: u32,
        rect: *const [i32; 4],
        text: *const u8,
        count: u32,
        spaces: u32,
    ) -> i32;
    fn GetPixel(context: u32, x: i32, y: i32) -> u32;
    fn PatBlt(context: u32, x: i32, y: i32, width: i32, height: i32, operation: u32) -> i32;
    fn SelectObject(context: u32, object: u32) -> u32;
    fn SetBkColor(context: u32, color: u32) -> u32;
    fn SetPixel(context: u32, x: i32, y: i32, color: u32) -> u32;
    fn StretchBlt(
        to: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        from: u32,
        from_x: i32,
        from_y: i32,
        from_width: i32,
        from_height: i32,
        operation: u32,
    ) -> i32;
}

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GlobalAddAtomA(text: *const i8) -> u16;
    fn GlobalGetAtomNameA(atom: u16, to: *mut u8, size: i32) -> u32;
    fn GlobalDeleteAtom(atom: u32) -> u32;
}

#[link(name = "oleaut32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn SysAllocString(text: *const u16) -> *mut u16;
    fn SysFreeString(text: *mut u16);
    fn SysStringLen(text: *const u16) -> u32;
    fn VariantClear(variant: *mut [u32; 4]) -> u32;
}

#[link(name = "ole32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CLSIDFromString(text: *const u16, to: *mut [u32; 4]) -> u32;
    fn CoGetClassObject(class: *const [u32; 4], context: u32, server: u32, id: *const [u32; 4], to: *mut u32) -> u32;
}

static HOOK: AtomicU32 = AtomicU32::new(0);
static CREATED: AtomicU32 = AtomicU32::new(0);
static CHILDREN: AtomicU32 = AtomicU32::new(0);

/// Remembers the last window that is made, and refuses the ones 13 points wide.
extern "stdcall" fn hook(code: i32, window: u32, details: *const *const [i32; 12]) -> u32 {
    // SAFETY: Windows gives a `CBT_CREATEWND` with this code, and its first field is a `CREATESTRUCTA`.
    unsafe {
        if code != 3 {
            return CallNextHookEx(HOOK.load(Relaxed), code, window, details as u32);
        }
        CREATED.store(window, Relaxed);
        ((**details)[5] == 13).into()
    }
}

extern "stdcall" fn count(_window: u32, user: u32) -> i32 {
    CHILDREN.fetch_add(user, Relaxed);
    1
}

fn wide<const N: usize>(text: &[u8; N]) -> [u16; N] {
    text.map(u16::from)
}

unsafe fn numbers() {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        let mut rect = [10, 20, 30, 40];
        check("inflate", InflateRect(&mut rect, 5, -5) == 1 && rect == [5, 25, 35, 35]);
        let both = IntersectRect(&mut rect, &[0, 0, 10, 10], &[5, 6, 20, 20]);
        check("intersect", both == 1 && rect == [5, 6, 10, 10]);
        let none = IntersectRect(&mut rect, &[0, 0, 10, 10], &[10, 0, 20, 20]);
        check("no intersection", none == 0 && rect == [0; 4] && IsRectEmpty(&rect) == 1);
        check("equal", EqualRect(&rect, &[0; 4]) == 1 && EqualRect(&rect, &[0, 0, 0, 1]) == 0);
        check("union", UnionRect(&mut rect, &[0, 0, 0, 0], &[5, 6, 20, 20]) == 1 && rect == [5, 6, 20, 20]);
        let mut subtract = |second, left| SubtractRect(&mut rect, &[10, 10, 50, 40], &second) == 1 && rect == left;
        check("without the top", subtract([0, 0, 60, 15], [10, 15, 50, 40]));
        check("without the right", subtract([45, 10, 50, 40], [10, 10, 45, 40]));
        check("nothing taken out", subtract([10, 10, 20, 20], [10, 10, 50, 40]));
        check("a hole", subtract([0, 20, 60, 30], [10, 10, 50, 40]));
        check("beside", subtract([50, 0, 60, 60], [10, 10, 50, 40]));
        check("all of it", SubtractRect(&mut rect, &[1, 1, 2, 2], &[0, 0, 9, 9]) == 0 && rect == [0; 4]);

        let atom = GlobalAddAtomA(c"Game".as_ptr());
        check("atom", atom >= 0xC000 && GlobalAddAtomA(c"GAME".as_ptr()) == atom);
        let mut name = [0; 8];
        check("its text", GlobalGetAtomNameA(atom, name.as_mut_ptr(), 8) == 4 && &name[..5] == b"Game\0");
        check("cut", GlobalGetAtomNameA(atom, name.as_mut_ptr(), 3) == 2 && &name[..3] == b"Ga\0");
        check("a number", GlobalGetAtomNameA(0x8002, name.as_mut_ptr(), 8) == 6 && &name[..7] == b"#32770\0");
        check("atom freed", GlobalDeleteAtom(atom.into()) == 0 && GlobalDeleteAtom(atom.into()) == 0);

        let text = SysAllocString(wide(b"film\0").as_ptr());
        check("text", !text.is_null() && SysStringLen(text) == 4 && *text.add(3) == u16::from(b'm'));
        SysFreeString(text);
        check("no text", SysAllocString(core::ptr::null()).is_null() && SysStringLen(core::ptr::null()) == 0);
        let mut variant = [3, 0, 7, 0];
        check("value", VariantClear(&mut variant) == 0 && variant == [0; 4]);

        let mut class = [0; 4];
        let text = wide(b"{22D6F312-B0F6-11D0-94AB-0080C74C7E95}\0");
        check("class", CLSIDFromString(text.as_ptr(), &mut class) == 0);
        check("its number", class == [0x22D6_F312, 0x11D0_B0F6, 0x8000_AB94, 0x957E_4CC7]);
        check("not a class", CLSIDFromString(text[1..].as_ptr(), &mut [0; 4]) == 0x8004_01F3);
        let mut object = 9;
        check("missing", CoGetClassObject(&class, 1, 0, &class, &mut object) == 0x8004_0154 && object == 0);
    }
}

unsafe fn windows() -> u32 {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        let class = [0, DefWindowProcA as *const () as u32, 0, 0, 0, 0, 0, 0, 0, c"Game".as_ptr() as u32];
        RegisterClassA(&class);
        let create = |style, [x, y, width, height]: [i32; 4], parent, id| {
            CreateWindowExA(0, c"Game".as_ptr(), c"".as_ptr(), style, x, y, width, height, parent, id, 0, 0)
        };
        let main = create(0x9000_0000, [0, 0, 640, 480], 0, 0);
        let set = SetWindowsHookExA(5, hook as *const () as u32, 0, GetCurrentThreadId());
        HOOK.store(set, Relaxed);
        let inside = create(0x5000_0000, [100, 50, 200, 100], main, 7);
        check("hook", inside != 0 && CREATED.load(Relaxed) == inside);
        check("refused", create(0x5000_0000, [0, 0, 13, 13], main, 8) == 0);
        check("unhook", UnhookWindowsHookEx(set) == 1 && UnhookWindowsHookEx(set) == 0);
        let other = create(0x5000_0000, [0, 0, 5, 5], main, 9);
        check("no hook", CREATED.load(Relaxed) != other);
        check("children", EnumChildWindows(main, count, 1) == 1 && CHILDREN.load(Relaxed) == 2);
        check("in order", GetWindow(main, 5) == other && GetWindow(other, 2) == inside && GetWindow(inside, 2) == 0);
        check("destroyed", DestroyWindow(other) == 1 && GetDlgCtrlID(inside) == 7);

        let mut name = [0; 8];
        check("class name", GetClassNameA(inside, name.as_mut_ptr(), 8) == 4 && name[..5] == *b"Game\0");
        check("property", SetPropA(inside, c"Key".as_ptr(), 5) == 1 && GetPropA(inside, c"KEY".as_ptr()) == 5);
        check("removed", RemovePropA(inside, c"Key".as_ptr()) == 5 && GetPropA(inside, c"Key".as_ptr()) == 0);

        // Only the place, and then only the size.
        check("place", SetWindowPos(inside, 0, 120, 60, 9, 9, 1) == 1);
        check("size", SetWindowPos(inside, 0, 9, 9, 220, 110, 2) == 1);
        let mut size = [0; 4];
        check("both", GetClientRect(inside, &mut size) == 1 && size == [0, 0, 220, 110]);
        let mut point = [[1, 2]];
        MapWindowPoints(inside, 0, point.as_mut_ptr(), 1);
        check("on the screen", point == [[121, 62]]);
        check_error("no window", SetWindowPos(0x1234, 0, 0, 0, 0, 0, 0) == 0, 1400);
        inside
    }
}

unsafe fn modes() {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        let mut mode = [0; 37];
        check("first mode", EnumDisplaySettingsA(0, 0, &mut mode) == 1 && mode[26] == 8);
        check("last mode", EnumDisplaySettingsA(0, 1000, &mut mode) == 0);
        let mut wanted = [0; 37];
        (wanted[9], wanted[10]) = (148, 0x1C_0000);
        (wanted[26], wanted[27], wanted[28]) = (16, 641, 480);
        check("no such mode", ChangeDisplaySettingsA(&wanted, 0) == -2);
        wanted[27] = 640;
        check("mode", ChangeDisplaySettingsA(&wanted, 4) == 0);
        check("in use", EnumDisplaySettingsA(0, u32::MAX, &mut mode) == 1 && mode[26..29] == [16, 640, 480]);
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    const COPY: u32 = 0xCC_0020;
    // SAFETY: every pointer is valid during its call, and the picture has 4 points.
    unsafe {
        numbers();
        modes();
        let inside = windows();
        let context = GetDC(inside);
        // Two by two, from the bottom, in 32 bits: blue and white, and then red and green above them.
        let info = [40, 2, 2, 0x20_0001, 0, 0, 0, 0, 0, 0];
        let mut points = core::ptr::null_mut();
        let bitmap = CreateDIBSection(context, &info, 0, &mut points, 0, 0);
        check("picture", bitmap != 0 && !points.is_null());
        points.cast::<[u32; 4]>().write([0xFF, 0xFF_FFFF, 0xFF_0000, 0xFF00]);
        let memory = CreateCompatibleDC(context);
        SelectObject(memory, bitmap);
        check("upside down", GetPixel(memory, 0, 0) == 0xFF && GetPixel(memory, 0, 1) == 0xFF_0000);
        check("no point", GetPixel(memory, 2, 0) == u32::MAX);

        let brush = CreateSolidBrush(0xFF_0000);
        SelectObject(context, brush);
        check("filled", PatBlt(context, 0, 0, 220, 110, 0xF0_0021) == 1);
        check("copied", BitBlt(context, 10, 10, 2, 2, memory, 0, 0, COPY) == 1);
        check("stretched", StretchBlt(context, 20, 10, 20, 20, memory, 0, 0, 2, 2, COPY) == 1);
        // White over blue, only where the picture has it.
        check("painted over", BitBlt(context, 50, 10, 2, 2, memory, 0, 0, 0xEE_0086) == 1);
        check("point", SetPixel(context, 60, 10, 0xFFFF) == 0xFFFF && GetPixel(context, 60, 10) == 0xFFFF);
        SetBkColor(context, 0xFF00);
        check("box", ExtTextOutA(context, 0, 0, 2, &[70, 10, 80, 20], core::ptr::null(), 0, 0) == 1);
        check("deleted", DeleteDC(memory) == 1 && DeleteObject(bitmap) == 1 && DeleteObject(brush) == 1);
        check("released", ReleaseDC(inside, context) == 1);
    }
    print(b"ok");
    finish(0)
}
