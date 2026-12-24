//! Uses the functions of texts of 16 bits, as the programs made for Windows XP: files, a window and its messages,
//! semaphores, and the devices of DirectInput 8 and DirectSound 8.

#![no_std]
#![no_main]

mod windows;
use core::mem::transmute;
use core::ptr::null;
use windows::*;

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CreateDirectoryW(path: *const u16, security: u32) -> i32;
    fn CreateFileW(path: *const u16, access: u32, share: u32, _: u32, disposition: u32, _: u32, _: u32) -> u32;
    fn CreateSemaphoreW(security: u32, count: i32, limit: i32, name: *const u16) -> u32;
    fn DeleteFileW(path: *const u16) -> i32;
    fn FindFirstFileW(path: *const u16, data: *mut [u16; 296]) -> u32;
    fn FindNextFileW(search: u32, data: *mut [u16; 296]) -> i32;
    fn GetConsoleMode(console: u32, mode: *mut u32) -> i32;
    fn GetCurrentDirectoryW(size: u32, to: *mut u16) -> u32;
    fn GetLocaleInfoA(language: u32, kind: u32, to: *mut u8, size: i32) -> i32;
    fn GetFullPathNameW(name: *const u16, size: u32, to: *mut u16, name_at: *mut *const u16) -> u32;
    fn GetFileTime(file: u32, created: u32, accessed: u32, modified: *mut [u32; 2]) -> i32;
    fn GetVersionExA(to: *mut [u32; 69]) -> i32;
    fn GetVersionExW(to: *mut [u32; 69]) -> i32;
    fn LocalFileTimeToFileTime(from: *const [u32; 2], to: *mut [u32; 2]) -> i32;
    fn FileTimeToLocalFileTime(from: *const [u32; 2], to: *mut [u32; 2]) -> i32;
    fn ReleaseSemaphore(semaphore: u32, more: i32, before: *mut i32) -> i32;
    fn SetFileTime(file: u32, created: u32, accessed: u32, modified: *const [u32; 2]) -> i32;
    fn lstrcmpiW(first: *const u16, second: *const u16) -> i32;
    fn lstrcpynW(to: *mut u16, from: *const u16, size: i32) -> *mut u16;
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CreateWindowExW(
        extended_style: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: u32,
        menu: u32,
        module: u32,
        parameter: u32,
    ) -> u32;
    fn DefWindowProcW(window: u32, number: u32, first: u32, second: u32) -> u32;
    fn GetDesktopWindow() -> u32;
    fn EnumDisplaySettingsW(device: u32, number: u32, to: *mut [u32; 55]) -> i32;
    fn GetQueueStatus(kinds: u32) -> u32;
    fn MsgWaitForMultipleObjects(count: u32, objects: *const u32, all: i32, milliseconds: u32, kinds: u32) -> u32;
    fn PeekMessageW(message: *mut [u32; 7], window: u32, first: u32, last: u32, flags: u32) -> i32;
    fn PostMessageW(window: u32, number: u32, first: u32, second: u32) -> i32;
    fn PostThreadMessageW(thread: u32, number: u32, first: u32, second: u32) -> i32;
    fn RegisterClassW(class: *const [u32; 10]) -> u16;
    fn SendMessageW(window: u32, number: u32, first: u32, second: u32) -> u32;
}

#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "C" {
    fn wsprintfW(to: *mut u16, model: *const u16, ...) -> i32;
}

#[link(name = "dinput8", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DirectInput8Create(module: u32, version: u32, id: *const [u8; 16], to: *mut Object, outer: u32) -> u32;
}

#[link(name = "dsound", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DirectSoundCreate8(card: u32, to: *mut Object, outer: u32) -> u32;
    fn DirectSoundEnumerateW(callback: extern "stdcall" fn(u32, *const u16, *const u16, u32) -> i32, _: u32) -> u32;
}

/// An object of COM: the address of its functions.
type Object = *const *const [u32; 11];

/// A text of characters of 16 bits, with its zero.
fn wide<const SIZE: usize>(text: &str) -> [u16; SIZE] {
    let mut units = [0; SIZE];
    text.encode_utf16().zip(&mut units).for_each(|(unit, place)| *place = unit);
    units
}

fn starts(text: &[u16], wanted: &str) -> bool {
    text.iter().copied().take_while(|&unit| unit != 0).eq(wanted.encode_utf16())
}

static mut TITLE_SEEN: bool = false;

extern "stdcall" fn procedure(window: u32, number: u32, first: u32, second: u32) -> u32 {
    const WM_CREATE: u32 = 1;
    // SAFETY: the message brings a `CREATESTRUCTW`.
    unsafe {
        if number == WM_CREATE {
            let title = (second as *const [u32; 12]).read()[9] as *const [u16; 5];
            TITLE_SEEN = starts(&title.read(), "Ação");
        }
        DefWindowProcW(window, number, first, second)
    }
}

fn files() {
    let (mut path, mut found) = ([0; 64], [0; 296]);
    // SAFETY: every pointer is valid during its call.
    unsafe {
        check("folder", CreateDirectoryW(wide::<8>("Saves").as_ptr(), 0) == 1);
        let name = wide::<20>("Saves\\Ação.sav");
        let file = CreateFileW(name.as_ptr(), 0xC000_0000, 0, 0, 1, 0, 0);
        check("file", file != u32::MAX);
        // 2001-09-09 01:46:40, in universal time.
        let (time, mut read) = ([0x6E3C_4000, 0x01C1_38D9], [0; 2]);
        check("time", SetFileTime(file, 0, 0, &time) == 1 && GetFileTime(file, 0, 0, &mut read) == 1 && read == time);
        let mut local = [0; 2];
        check("local time", FileTimeToLocalFileTime(&time, &mut local) == 1);
        check("and back", LocalFileTimeToFileTime(&local, &mut read) == 1 && read == time);
        check_error("not a console", GetConsoleMode(file, &mut read[0]) == 0, 6);
        CloseHandle(file);
        let search = FindFirstFileW(wide::<20>("Saves\\*.sav").as_ptr(), &mut found);
        check("found", search != u32::MAX && starts(&found[22..], "Ação.sav"));
        check_error("only one", FindNextFileW(search, &mut found) == 0, 18);
        FindClose(search);
        check("current folder", GetCurrentDirectoryW(64, path.as_mut_ptr()) == 3 && starts(&path, "C:\\"));
        let mut name_at = null();
        let size = GetFullPathNameW(name.as_ptr(), 64, path.as_mut_ptr(), &mut name_at);
        check("whole path", size == 17 && starts(&path, "C:\\Saves\\Ação.sav") && name_at == path.as_ptr().add(9));
        check("needs more", GetFullPathNameW(name.as_ptr(), 5, path.as_mut_ptr(), &mut name_at) == 18);
        check("deleted", DeleteFileW(name.as_ptr()) == 1);
        check_error("not there", DeleteFileW(name.as_ptr()) == 0, 2);
    }
}

fn texts() {
    let mut line = [7; 32];
    // SAFETY: every pointer is valid during its call.
    unsafe {
        let model = wide::<20>("%s %hs %d%%");
        let size = wsprintfW(line.as_mut_ptr(), model.as_ptr(), wide::<8>("Ação").as_ptr(), c"one".as_ptr(), 5);
        check("format", size == 11 && starts(&line, "Ação one 5%"));
        lstrcpynW(line.as_mut_ptr(), wide::<8>("Ωmega").as_ptr(), 3);
        check("copied as it is", starts(&line, "Ωm"));
        check("without case", lstrcmpiW(wide::<8>("AÇÃO").as_ptr(), wide::<8>("ação").as_ptr()) == 0);
        let mut version = [0; 69];
        version[0] = 276;
        check("Windows XP", GetVersionExW(&mut version) == 1 && version[1..5] == [5, 1, 2600, 2]);
        version[0] = 148;
        check("the same in 8 bits", GetVersionExA(&mut version) == 1 && version[1..5] == [5, 1, 2600, 2]);
        let past = HeapAlloc(GetProcessHeap(), 0, 20) as *const [u32; 12];
        check("zeros after a block", past.read()[5..] == [0; 7]);
        let mut mode = [0; 55];
        check("mode in use", EnumDisplaySettingsW(0, u32::MAX, &mut mode) == 1);
        check("its size", mode[17] & 0xFFFF == 220 && mode[42..45] == [16, 800, 600]);
        let mut screen = [7; 4];
        check("desktop", GetClientRect(GetDesktopWindow(), &mut screen) == 1 && screen == [0, 0, 800, 600]);
        let mut page = [7; 8];
        check("code page", GetLocaleInfoA(0x409, 0x1004, page.as_mut_ptr(), 8) == 5 && text(&page) == b"1252");
    }
}

fn windows() {
    const WM_SETTEXT: u32 = 0x0C;
    const WM_GETTEXT: u32 = 0x0D;
    const WM_CHAR: u32 = 0x102;
    let mut message = [0; 7];
    // SAFETY: every pointer is valid during its call, and one thread uses the static.
    unsafe {
        let class = wide::<8>("Game");
        let mut description = [0; 10];
        (description[1], description[9]) = (procedure as *const () as u32, class.as_ptr() as u32);
        check("class", RegisterClassW(&description) != 0);
        let title = wide::<8>("Ação");
        let window = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), 0, 0, 0, 100, 100, 0, 0, 0, 0);
        check("window", window != 0 && TITLE_SEEN);
        let mut text = [7; 8];
        check("title", SendMessageW(window, WM_GETTEXT, 8, text.as_mut_ptr() as u32) == 4 && starts(&text, "Ação"));
        SendMessageW(window, WM_SETTEXT, 0, wide::<8>("Fim").as_ptr() as u32);
        check("changed", SendMessageW(window, WM_GETTEXT, 3, text.as_mut_ptr() as u32) == 2 && starts(&text, "Fi"));
        while PeekMessageW(&mut message, 0, 0, 0, 1) != 0 {}

        let semaphore = CreateSemaphoreW(0, 1, 2, null());
        let mut before = 7;
        check("released", ReleaseSemaphore(semaphore, 1, &mut before) == 1 && before == 1);
        check_error("full", ReleaseSemaphore(semaphore, 1, &mut before) == 0, 298);
        check("nothing waits", GetQueueStatus(0xFF) == 0);
        PostMessageW(window, WM_CHAR, 0x80, 0);
        PostThreadMessageW(GetCurrentThreadId(), 0x401, 5, 6);
        check("posted", GetQueueStatus(0x08) == 0x8_0008);
        for expected in [0, 0, 1] {
            check("object, then message", MsgWaitForMultipleObjects(1, &semaphore, 0, 1000, 0xFF) == expected);
        }
        check("character", PeekMessageW(&mut message, 0, 0, 0, 1) == 1 && message[1..3] == [WM_CHAR, 0x20AC]);
        check("of the thread", PeekMessageW(&mut message, 0, 0, 0, 1) == 1 && message[..4] == [0, 0x401, 5, 6]);
        check("time ends", MsgWaitForMultipleObjects(1, &semaphore, 0, 20, 0xFF) == 258);
    }
}

static mut DEVICES: u32 = 0;

extern "stdcall" fn found_device(device: *const [u16; 550], count: u32) -> i32 {
    // SAFETY: the function gives a `DIDEVICEINSTANCEW`, and one thread uses the static.
    unsafe {
        let device = device.read();
        let is_mouse = starts(&device[20..], "Mouse") && starts(&device[280..], "Mouse") && device[18] == 0x112;
        let is_keyboard = starts(&device[20..], "Keyboard") && device[18] == 0x413;
        DEVICES += count * u32::from(device[0] == 1100 && (is_mouse || is_keyboard));
    }
    1
}

static mut CARDS: u32 = 0;

extern "stdcall" fn found_card(_id: u32, name: *const u16, module: *const u16, _context: u32) -> i32 {
    // SAFETY: both texts end with a zero, and one thread uses the static.
    unsafe {
        CARDS += u32::from(starts(&name.cast::<[u16; 21]>().read(), "Primary Sound Driver") && module.read() == 0)
    };
    1
}

fn devices() {
    let id = *b"\x31\x80\x79\xbf\x3a\x48\xa2\x4d\xaa\x99\x5d\x64\xed\x36\x97\x00";
    let mouse_id = *b"\x60\x2b\x1d\x6f\xa0\xd5\xcf\x11\xbf\xc7\x44\x45\x53\x54\x00\x00";
    let mut input: Object = null();
    let mut mouse: Object = null();
    // SAFETY: the functions are the ones of `dinput.h`, at their places, and every pointer is valid during its call.
    unsafe {
        check("another interface", DirectInput8Create(0, 0x800, &mouse_id, &mut input, 0) == 0x8000_4002);
        check("input", DirectInput8Create(0, 0x800, &id, &mut input, 0) == 0);
        type Callback = extern "stdcall" fn(*const [u16; 550], u32) -> i32;
        let list = transmute::<u32, extern "stdcall" fn(Object, u32, Callback, u32, u32) -> u32>((**input)[4]);
        check("all devices", list(input, 0, found_device, 1, 1) == 0 && DEVICES == 2);
        check("keyboards", list(input, 3, found_device, 10, 1) == 0 && DEVICES == 12);
        check("no joystick", list(input, 4, found_device, 100, 1) == 0 && DEVICES == 12);
        let create =
            transmute::<u32, extern "stdcall" fn(Object, *const [u8; 16], *mut Object, u32) -> u32>((**input)[3]);
        check("mouse", create(input, &mouse_id, &mut mouse, 0) == 0);
        let functions = mouse.read().cast::<[u32; 32]>().read();
        let format = [24u32, 16, 2, 20, 0, 0];
        let set_format = transmute::<u32, extern "stdcall" fn(Object, *const [u32; 6]) -> u32>(functions[11]);
        let [acquire, poll] = [functions[7], functions[25]]
            .map(|function| transmute::<u32, extern "stdcall" fn(Object) -> u32>(function));
        let read = transmute::<u32, extern "stdcall" fn(Object, u32, *mut [u32; 5]) -> u32>(functions[9]);
        let mut state = [7; 5];
        check("eight buttons", set_format(mouse, &format) == 0 && acquire(mouse) == 0 && poll(mouse) == 1);
        check("already there", acquire(mouse) == 1);
        check("its state", read(mouse, 20, &mut state) == 0 && state == [0; 5]);

        check("cards", DirectSoundEnumerateW(found_card, 0) == 0 && CARDS == 1);
        let mut sound: Object = null();
        check("sound", DirectSoundCreate8(0, &mut sound, 0) == 0 && !sound.is_null());
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    files();
    texts();
    windows();
    devices();
    print(b"ok");
    finish(0)
}
