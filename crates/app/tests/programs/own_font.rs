//! Finds and uses a font of its own, makes identifiers, and asks for music that cannot be played, as Valhalla
//! Chronicles does.

#![no_std]
#![no_main]

mod windows;
use core::mem::transmute;
use core::ptr::{null, null_mut};
use windows::*;

#[link(name = "gdi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn AddFontMemResourceEx(data: *const u8, size: u32, reserved: u32, count: *mut u32) -> u32;
    fn AddFontResourceA(path: *const u8) -> i32;
    fn CreateCompatibleDC(like: u32) -> u32;
    fn CreateFontIndirectA(font: *const LogFont) -> u32;
    fn EnumFontFamiliesA(context: u32, name: *const i8, function: Callback, value: u32) -> i32;
    fn GetTextMetricsA(context: u32, metrics: *mut [i32; 14]) -> i32;
    fn RemoveFontMemResourceEx(font: u32) -> i32;
    fn RemoveFontResourceA(path: *const u8) -> i32;
    fn SelectObject(context: u32, object: u32) -> u32;
}

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GetCurrentProcess() -> u32;
    fn GetExitCodeProcess(process: u32, code: *mut u32) -> i32;
    fn SearchPathA(
        folders: *const i8,
        name: *const i8,
        ending: *const i8,
        size: u32,
        to: *mut u8,
        name_at: *mut *mut u8,
    ) -> u32;
    fn lstrlenW(text: *const u16) -> i32;
}

#[link(name = "ole32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CoCreateInstance(class: *const [u8; 16], outer: u32, context: u32, id: *const [u8; 16], to: *mut Object) -> u32;
}

#[link(name = "rpcrt4", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn RpcStringFreeA(text: *mut *mut u8) -> u32;
    fn UuidCreate(to: *mut [u8; 16]) -> u32;
    fn UuidFromStringA(text: *const u8, to: *mut [u8; 16]) -> u32;
    fn UuidToStringA(from: *const [u8; 16], to: *mut *mut u8) -> u32;
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GetActiveWindow() -> u32;
    fn SetActiveWindow(window: u32) -> u32;
}

#[repr(C)]
struct LogFont {
    height: i32,
    width: i32,
    others: [i32; 2],
    weight: i32,
    flags: [u8; 8],
    name: [u8; 32],
}

type Callback = extern "stdcall" fn(*const LogFont, *const [i32; 14], u32, u32) -> i32;
type Object = *const *const [u32; 36];

/// Calls a function of an object by its position in the table.
macro_rules! call {
    ($object:expr, $position:expr $(, $argument:expr => $kind:ty)*) => {{
        let object: Object = $object;
        let function = transmute::<u32, extern "stdcall" fn(Object $(, $kind)*) -> u32>((**object)[$position]);
        function(object $(, $argument)*)
    }};
}

static mut FOUND: u32 = 0;

/// Counts the fonts, and stops when it counted `limit`.
extern "stdcall" fn count(font: *const LogFont, metrics: *const [i32; 14], kind: u32, limit: u32) -> i32 {
    // SAFETY: the test has one thread, and the descriptions are valid during the call.
    unsafe {
        FOUND += 1;
        check("font", (*font).name[0] != 0 && (*font).height == (*metrics)[0] && matches!(kind, 1 | 4));
        if FOUND == limit { 0 } else { 500 }
    }
}

unsafe fn fonts() {
    // SAFETY: as in `start`.
    unsafe {
        let context = CreateCompatibleDC(0);
        let name = c"kiberation sans".as_ptr();
        check("not there", EnumFontFamiliesA(context, name, count, 0) != 500 && FOUND == 0);
        check("arial", EnumFontFamiliesA(context, c"Arial".as_ptr(), count, 0) == 500 && FOUND == 1);
        check("all", EnumFontFamiliesA(context, null(), count, 0) == 500 && FOUND > 5);
        FOUND = 0;
        check("stopped", EnumFontFamiliesA(context, null(), count, 3) == 0 && FOUND == 3);

        let (mut path, mut name_at) = ([0; 64], null_mut());
        let to = path.as_mut_ptr();
        let size = SearchPathA(c"Nowhere;fonts\\".as_ptr(), c"own".as_ptr(), c".ttf".as_ptr(), 64, to, &mut name_at);
        check("path", size == 16 && text(&path) == b"C:\\fonts\\own.ttf" && name_at == to.add(9));
        let search = |folders, name| SearchPathA(folders, name, null(), 8, to, null_mut());
        check("no room", search(c"Fonts".as_ptr(), c"Own.ttf".as_ptr()) == 17);
        check_error("no file", search(null(), c"Own.ttf".as_ptr()) == 0, 2);
        check("beside the program", search(null(), c"Fonts\\Own.ttf".as_ptr()) == 17);

        check("add", AddFontResourceA(to) == 1);
        check("bad font", AddFontResourceA(c"Fonts\\Bad.ttf".as_ptr().cast()) == 0);
        check("no font", AddFontResourceA(c"Fonts\\None.ttf".as_ptr().cast()) == 0);
        FOUND = 0;
        check("there", EnumFontFamiliesA(context, name, count, 0) == 500 && FOUND == 1);
        let mut wanted = LogFont { height: -13, width: 0, others: [0; 2], weight: 700, flags: [0; 8], name: [0; 32] };
        wanted.name[..15].copy_from_slice(b"Kiberation Sans");
        SelectObject(context, CreateFontIndirectA(&wanted));
        let mut metrics = [0; 14];
        check("metrics", GetTextMetricsA(context, &mut metrics) == 1 && metrics[..4] == [15, 12, 3, 2]);
        check("remove", RemoveFontResourceA(c"fonts\\OWN.ttf".as_ptr().cast()) == 1);
        check("removed", EnumFontFamiliesA(context, name, count, 0) != 500 && RemoveFontResourceA(to) == 0);

        // The same font, now from the memory of the program.
        let file = CreateFileA(to.cast(), 0x8000_0000, 1, 0, 3, 0, 0);
        let memory = CreateFileMappingA(file, 0, 2, 0, 0, 0);
        let data = MapViewOfFile(memory, 4, 0, 0, 0) as *const u8;
        let mut added = 0;
        let font = AddFontMemResourceEx(data, GetFileSize(file, null_mut()), 0, &mut added);
        check("from the memory", font != 0 && added == 1);
        SelectObject(context, CreateFontIndirectA(&wanted));
        metrics = [0; 14];
        check("same metrics", GetTextMetricsA(context, &mut metrics) == 1 && metrics[..4] == [15, 12, 3, 2]);
        check("away", RemoveFontMemResourceEx(font) == 1 && RemoveFontMemResourceEx(0) == 0);
        check("no font in it", AddFontMemResourceEx(data, 0, 0, &mut added) == 0);
        check("bad memory", AddFontMemResourceEx(name.cast(), 8, 0, &mut added) == 0);
    }
}

unsafe fn music() {
    const GRAPH: [u8; 16] = *b"\xb3\xeb\x36\xe4\x4f\x52\xce\x11\x9f\x53\x00\x20\xaf\x0b\xa7\x70";
    let interface = |first: u8| {
        let mut id = *b"\0\x68\xa8\x56\xd4\x0a\xce\x11\xb0\x3a\x00\x20\xaf\x0b\xa7\x70";
        id[0] = first;
        id
    };
    // SAFETY: the positions and the types are the ones of `strmif.h` and `control.h`.
    unsafe {
        let (mut graph, mut control, mut events, mut other) = (null(), null(), null(), null());
        check("graph", CoCreateInstance(&GRAPH, 0, 3, &interface(0xA9), &mut graph) == 0);
        let ask = |id: [u8; 16], to: &mut Object| call!(graph, 0, &id => *const [u8; 16], to => *mut Object);
        check("control", ask(interface(0xB1), &mut control) == 0 && ask(interface(0xC0), &mut events) == 0);
        check("no interface", ask(interface(0x01), &mut other) == 0x8000_4002 && other.is_null());
        let name = [0x61u16, 0x2E, 0x6D, 0x70, 0x33, 0];
        let plan = null::<u16>();
        check("cannot play", call!(graph, 13, name.as_ptr() => *const u16, plan => *const u16) == 0x8004_0218);
        check("run", call!(control, 7) == 0 && call!(control, 9) == 0);
        let mut values = [0u32; 3];
        let [event, first, second] = &mut values;
        let event = call!(events, 8, event => *mut u32, first => *mut u32, second => *mut u32, 0 => u32);
        check("no event", event == 0x8000_4004);
        check("released", call!(graph, 2) == 0 && call!(control, 2) == 0 && call!(events, 1) == 2);
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during its call, and the texts end with a zero.
    unsafe {
        fonts();
        music();

        let (mut first, mut second, mut back) = ([0; 16], [0; 16], [0; 16]);
        check("identifiers", UuidCreate(&mut first) == 0 && UuidCreate(&mut second) == 0 && first != second);
        let mut written = null_mut();
        check("as text", UuidToStringA(&first, &mut written) == 0 && *written.add(36) == 0);
        check("the same", UuidFromStringA(written, &mut back) == 0 && back == first);
        check(
            "given back",
            RpcStringFreeA(&mut written) == 0 && written.is_null() && RpcStringFreeA(&mut written) == 0,
        );

        let mut code = 0;
        check("runs", GetExitCodeProcess(GetCurrentProcess(), &mut code) == 1 && code == 0x103);
        check_error("no process", GetExitCodeProcess(0x1234, &mut code) == 0, 6);
        check("wide", lstrlenW([0x41, 0x20AC, 0x42, 0].as_ptr()) == 3 && lstrlenW(null()) == 0);

        let class = [0, DefWindowProcA as *const () as u32, 0, 0, 0, 0, 0, 0, 0, c"Game".as_ptr() as u32];
        RegisterClassA(&class);
        let create = || CreateWindowExA(0, c"Game".as_ptr(), null(), 0x9000_0000, 0, 0, 9, 9, 0, 0, 0, 0);
        let (one, two) = (create(), create());
        check("active", SetActiveWindow(one) == two && GetActiveWindow() == one && SetActiveWindow(one) == one);
        check_error("no window", SetActiveWindow(0x1234) == 0, 1400);
    }
    print(b"ok");
    finish(0)
}
