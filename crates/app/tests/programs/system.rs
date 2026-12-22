//! Asks about the computer, the text and the time, and uses the registry and a mutex.

#![no_std]
#![no_main]

mod windows;
use core::ptr::null;
use windows::*;

#[link(name = "advapi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn RegCloseKey(key: u32) -> u32;
    fn RegCreateKeyExA(
        parent: u32,
        name: *const i8,
        reserved: u32,
        class: u32,
        options: u32,
        access: u32,
        security: u32,
        to: *mut u32,
        disposition: *mut u32,
    ) -> u32;
    fn RegOpenKeyExA(parent: u32, name: *const i8, options: u32, access: u32, to: *mut u32) -> u32;
    fn RegQueryValueExA(key: u32, name: *const i8, reserved: u32, kind: *mut u32, data: *mut u8, size: *mut u32)
    -> u32;
    fn RegSetValueExA(key: u32, name: *const i8, reserved: u32, kind: u32, data: *const u8, size: u32) -> u32;
}

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CompareStringW(locale: u32, flags: u32, a: u32, a_size: i32, b: u32, b_size: i32) -> i32;
    fn CreateMutexA(security: u32, is_owned: i32, name: *const i8) -> u32;
    fn FreeEnvironmentStringsA(strings: *const u8) -> i32;
    fn GetACP() -> u32;
    fn GetCurrentProcessId() -> u32;
    fn GetDriveTypeA(root: *const i8) -> u32;
    fn GetEnvironmentStrings() -> *const u8;
    fn GetFileType(file: u32) -> u32;
    fn GetLocalTime(to: *mut [u16; 8]);
    fn GetLogicalDrives() -> u32;
    fn GetOEMCP() -> u32;
    fn GetProfileIntA(section: *const i8, key: *const i8, usual: u32) -> u32;
    fn GetStartupInfoA(to: *mut [u32; 17]);
    fn GetSystemTime(to: *mut [u16; 8]);
    fn GetTickCount() -> u32;
    fn GetTimeZoneInformation(to: *mut [u32; 43]) -> u32;
    fn GetVersion() -> u32;
    fn LCMapStringA(locale: u32, flags: u32, from: *const i8, size: i32, to: *mut u8, space: i32) -> i32;
    fn OutputDebugStringA(text: *const i8);
    fn ReleaseMutex(mutex: u32) -> i32;
    fn SetErrorMode(mode: u32) -> u32;
    fn SetHandleCount(count: u32) -> u32;
    fn lstrcatA(to: *mut u8, from: *const i8) -> *mut u8;
    fn lstrcpyA(to: *mut u8, from: *const i8) -> *mut u8;
    fn lstrlenA(text: *const u8) -> i32;
}

const LOCAL_MACHINE: u32 = 0x8000_0002;
const FILE_NOT_FOUND: u32 = 2;
const INVALID_HANDLE: u32 = 6;
const MORE_DATA: u32 = 234;

extern "stdcall" fn waits(mutex: u32) -> u32 {
    // SAFETY: the functions take numbers.
    unsafe {
        check("not the owner", ReleaseMutex(mutex) == 0 && GetLastError() == 288);
        check("busy", WaitForSingleObject(mutex, 1) == 258);
        check("free", WaitForSingleObject(mutex, 5000) == 0);
        ReleaseMutex(mutex).cast_unsigned()
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        computer();
        texts();
        registry();
        mutex();
        time();
        OutputDebugStringA(c"a note".as_ptr());
    }
    print(b"ok");
    finish(0)
}

unsafe fn computer() {
    // SAFETY: as in `start`.
    unsafe {
        check("Windows 98", GetVersion() == 0xC000_0A04);
        check("one drive", GetLogicalDrives() == 4);
        check("its kind", GetDriveTypeA(c"C:\\".as_ptr()) == 3 && GetDriveTypeA(null()) == 3);
        check("no other drive", GetDriveTypeA(c"D:\\".as_ptr()) == 1);
        check("no kind of file", GetFileType(0x1234) == 0 && GetLastError() == INVALID_HANDLE);
        let mut start = [7; 17];
        GetStartupInfoA(&mut start);
        check("start", start[0] == 68 && start[1..].iter().all(|&number| number == 0));
        check("WIN.INI", GetProfileIntA(c"Game".as_ptr(), c"Speed".as_ptr(), 77) == 77);
        check("program", GetCurrentProcessId() != 0 && SetHandleCount(50) == 50);
        check("error mode", SetErrorMode(5) == 0 && SetErrorMode(0) == 5);
        let environment = GetEnvironmentStrings();
        check("environment", environment.read() == b'P' && FreeEnvironmentStringsA(environment) == 1);
    }
}

unsafe fn texts() {
    // SAFETY: as in `start`.
    unsafe {
        check("code pages", GetACP() == 1252 && GetOEMCP() == 437);
        check("no wide text, as in Windows 98", CompareStringW(0, 0, 0, 0, 0, 0) == 0 && GetLastError() == 120);
        let mut place = [0; 16];
        let copied = lstrcpyA(place.as_mut_ptr(), c"ab".as_ptr());
        check("copy", copied == place.as_mut_ptr());
        lstrcatA(place.as_mut_ptr(), c"\xE7d".as_ptr());
        check("join", text(&place) == b"ab\xE7d" && lstrlenA(place.as_ptr()) == 4 && lstrlenA(null()) == 0);
        let mut upper = [0; 8];
        let size = LCMapStringA(0x409, 0x200, place.as_ptr().cast(), -1, upper.as_mut_ptr(), 8);
        check("upper case", size == 5 && text(&upper) == b"AB\xC7D");
    }
}

unsafe fn registry() {
    // SAFETY: as in `start`.
    unsafe {
        let (mut key, mut other, mut disposition) = (0, 0, 0);
        let name = c"Software\\Game".as_ptr();
        check("absent", RegOpenKeyExA(LOCAL_MACHINE, name, 0, 1, &mut key) == FILE_NOT_FOUND);
        let create = |to, disposition| RegCreateKeyExA(LOCAL_MACHINE, name, 0, 0, 0, 0xF003F, 0, to, disposition);
        check("create", create(&mut key, &mut disposition) == 0 && disposition == 1);
        check("again", create(&mut other, &mut disposition) == 0 && disposition == 2);
        check("set", RegSetValueExA(key, c"Path".as_ptr(), 0, 1, c"C:\\".as_ptr().cast(), 4) == 0);
        let (mut kind, mut data, mut size) = (0, [0; 8], 3);
        let mut query = |name: &core::ffi::CStr, data: *mut u8, size: &mut u32| {
            RegQueryValueExA(other, name.as_ptr(), 0, &mut kind, data, size)
        };
        check("no space", query(c"PATH", data.as_mut_ptr(), &mut size) == MORE_DATA && size == 4);
        check("get", query(c"PATH", data.as_mut_ptr(), &mut size) == 0 && data[..4] == *b"C:\\\0");
        check("absent value", query(c"Speed", data.as_mut_ptr(), &mut size) == FILE_NOT_FOUND);
        check("kind", kind == 1);
        check("close", RegCloseKey(key) == 0 && RegCloseKey(key) == INVALID_HANDLE);
        check(
            "root stays open",
            RegCloseKey(LOCAL_MACHINE) == 0 && RegOpenKeyExA(LOCAL_MACHINE, name, 0, 1, &mut key) == 0,
        );
    }
}

unsafe fn mutex() {
    // SAFETY: as in `start`.
    unsafe {
        SetLastError(5);
        let mutex = CreateMutexA(0, 1, c"Game".as_ptr());
        check("mutex is new", mutex != 0 && GetLastError() == 0);
        check("mine again", WaitForSingleObject(mutex, 0) == 0 && ReleaseMutex(mutex) == 1);
        let mut id = 0;
        let thread = CreateThread(0, 0, waits, mutex, 0, &mut id);
        Sleep(50);
        check("release", ReleaseMutex(mutex) == 1 && WaitForSingleObject(thread, 5000) == 0);
        let mut code = 0;
        check("the other had it", GetExitCodeThread(thread, &mut code) == 1 && code == 1);
        check("too many", ReleaseMutex(mutex) == 0);
    }
}

unsafe fn time() {
    // SAFETY: as in `start`.
    unsafe {
        let before = GetTickCount();
        Sleep(30);
        check("ticks", (30..5000).contains(&(GetTickCount() - before)));
        let (mut local, mut universal, mut zone) = ([0; 8], [0; 8], [1; 43]);
        GetLocalTime(&mut local);
        GetSystemTime(&mut universal);
        let is_date = |date: &[u16; 8]| date[0] >= 2026 && (1..=12).contains(&date[1]) && date[2] < 7;
        check("dates", is_date(&local) && is_date(&universal) && (1..=31).contains(&local[3]));
        // The test runs three hours behind the universal time.
        check("zone", GetTimeZoneInformation(&mut zone) == 0 && zone[0] == 180 && zone[1..].iter().all(|&n| n == 0));
        check("hours", (universal[4] + 24 - local[4]) % 24 == 3 || universal[5] != local[5]);
    }
}
