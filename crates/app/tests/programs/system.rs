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
    fn FileTimeToLocalFileTime(from: *const [u32; 2], to: *mut [u32; 2]) -> i32;
    fn CompareStringA(
        locale: u32,
        flags: u32,
        first: *const u8,
        first_size: i32,
        second: *const u8,
        second_size: i32,
    ) -> i32;
    fn FileTimeToSystemTime(from: *const [u32; 2], to: *mut [u16; 8]) -> i32;
    fn FreeEnvironmentStringsA(strings: *const u8) -> i32;
    fn GetACP() -> u32;
    fn GetCurrentProcessId() -> u32;
    fn GetDriveTypeA(root: *const i8) -> u32;
    fn GetEnvironmentStrings() -> *const u8;
    fn GetEnvironmentVariableA(name: *const i8, to: *mut u8, size: u32) -> u32;
    fn SetEnvironmentVariableA(name: *const i8, value: *const i8) -> i32;
    fn GetFileType(file: u32) -> u32;
    fn GetLocalTime(to: *mut [u16; 8]);
    fn QueryPerformanceCounter(to: *mut u64) -> i32;
    fn QueryPerformanceFrequency(to: *mut u64) -> i32;
    fn GetLocaleInfoA(language: u32, kind: u32, to: *mut u8, space: i32) -> i32;
    fn GetLogicalDrives() -> u32;
    fn GetOEMCP() -> u32;
    fn GetProfileIntA(section: *const i8, key: *const i8, usual: u32) -> u32;
    fn GetStartupInfoA(to: *mut [u32; 17]);
    fn GetSystemTime(to: *mut [u16; 8]);
    fn GetSystemTimeAsFileTime(to: *mut [u32; 2]);
    fn GetSystemDefaultLangID() -> u16;
    fn GetTickCount() -> u32;
    fn GetUserDefaultLCID() -> u32;
    fn GetTimeZoneInformation(to: *mut [u32; 43]) -> u32;
    fn GetVersion() -> u32;
    fn GetVersionExA(to: *mut [u32; 37]) -> i32;
    fn MulDiv(a: i32, b: i32, c: i32) -> i32;
    fn LCMapStringA(locale: u32, flags: u32, from: *const i8, size: i32, to: *mut u8, space: i32) -> i32;
    fn OutputDebugStringA(text: *const i8);
    fn ReleaseMutex(mutex: u32) -> i32;
    fn SetErrorMode(mode: u32) -> u32;
    fn SetHandleCount(count: u32) -> u32;
    fn lstrcatA(to: *mut u8, from: *const i8) -> *mut u8;
    fn lstrcmpA(first: *const i8, second: *const i8) -> i32;
    fn lstrcmpiA(first: *const i8, second: *const i8) -> i32;
    fn lstrcpyA(to: *mut u8, from: *const i8) -> *mut u8;
    fn lstrcpynA(to: *mut u8, from: *const i8, size: i32) -> *mut u8;
    fn lstrlenA(text: *const u8) -> i32;
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CharNextA(text: *const u8) -> *const u8;
    fn CharPrevA(start: *const u8, text: *const u8) -> *const u8;
    fn CharUpperA(text: *mut u8) -> *mut u8;
    fn GetDoubleClickTime() -> u32;
    fn SystemParametersInfoA(action: u32, number: u32, data: *mut u32, change: u32) -> i32;
}

#[link(name = "rpcrt4", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn UuidFromStringA(text: *const i8, to: *mut [u8; 16]) -> u32;
}

#[link(name = "shell32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn ShellExecuteA(window: u32, verb: *const i8, file: *const i8, parameters: u32, folder: u32, show: i32) -> u32;
}

#[link(name = "imm32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn ImmAssociateContext(window: u32, context: u32) -> u32;
}

#[link(name = "msvfw32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn ICInfo(kind: u32, handler: u32, to: *mut u8) -> i32;
}

#[link(name = "dplayx", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    #[link_ordinal(4)]
    fn DirectPlayLobbyCreateA(provider: u32, to: *mut u32, outer: u32, data: u32, size: u32) -> u32;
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
        let mut version = [0; 37];
        version[0] = 148;
        check("its version", GetVersionExA(&mut version) == 1 && version[..5] == [148, 4, 10, 0x040A_07CE, 1]);
        version[0] = 156;
        check("other size", GetVersionExA(&mut version) == 0 && GetLastError() == 87);
        let mut is_on = 1;
        check("no screen saver", SystemParametersInfoA(0x10, 0, &mut is_on, 0) == 1 && is_on == 0);
        check("turned off", SystemParametersInfoA(0x11, 0, null::<u32>().cast_mut(), 0) == 1);
        check("no writing of Asia", ImmAssociateContext(0x10004, 0) == 0);
        check(
            "no codec",
            ICInfo(u32::from_le_bytes(*b"vidc"), u32::from_le_bytes(*b"iv41"), null::<u8>().cast_mut()) == 0,
        );
        let mut lobby = 7;
        check("no network", DirectPlayLobbyCreateA(0, &mut lobby, 0, 0, 0) == 0x8877_00FA && lobby == 0);
        check("multiply and divide", MulDiv(10, 96, 72) == 13 && MulDiv(-3, 1, 2) == -2 && MulDiv(1, 1, 0) == -1);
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
        let mut value = [0xFF; 16];
        let found = GetEnvironmentVariableA(c"temp".as_ptr(), value.as_mut_ptr(), 16);
        check("a variable", found == 7 && value[..8] == *b"C:\\TEMP\0");
        value = [0xFF; 16];
        let found = GetEnvironmentVariableA(c"TEMP".as_ptr(), value.as_mut_ptr(), 7);
        check("a variable without room", found == 8 && value[0] == 0xFF);
        check_error("no variable", GetEnvironmentVariableA(c"HOME".as_ptr(), value.as_mut_ptr(), 16) == 0, 203);
        check("set a variable", SetEnvironmentVariableA(c"Game".as_ptr(), c"on".as_ptr()) == 1);
        let found = GetEnvironmentVariableA(c"GAME".as_ptr(), value.as_mut_ptr(), 16);
        check("what was set", found == 2 && value[..3] == *b"on\0");
        check("remove it", SetEnvironmentVariableA(c"Game".as_ptr(), core::ptr::null()) == 1);
        check_error("removed", GetEnvironmentVariableA(c"Game".as_ptr(), value.as_mut_ptr(), 16) == 0, 203);
        check("double click", GetDoubleClickTime() == 500);
        let mut uuid = [0xFF; 16];
        let read = UuidFromStringA(c"6B29FC40-CA47-1067-B31D-00DD010662DA".as_ptr(), &mut uuid);
        check("uuid", read == 0 && uuid[..4] == [0x40, 0xFC, 0x29, 0x6B] && uuid[8..10] == [0xB3, 0x1D]);
        check("no uuid", UuidFromStringA(c"6B29FC40".as_ptr(), &mut uuid) == 1705);
        check("uuid of zeros", UuidFromStringA(null(), &mut uuid) == 0 && uuid == [0; 16]);
        let opened = ShellExecuteA(0, c"open".as_ptr(), c"http://example.com".as_ptr(), 0, 0, 1);
        check("nothing opens documents", opened == 31);
    }
}

unsafe fn texts() {
    // SAFETY: as in `start`.
    unsafe {
        check("code pages", GetACP() == 1252 && GetOEMCP() == 437);
        check("language of the user, Portuguese of Brazil", GetUserDefaultLCID() == 0x0416);
        check("and of the system", GetSystemDefaultLangID() == 0x0416);
        let mut copy = [0xFF_u8; 8];
        let to = copy.as_mut_ptr();
        check("copy a part", lstrcpynA(to, c"Setup".as_ptr(), 4) == to && copy[..5] == *b"Set\0\xFF");
        check("copy all", lstrcpynA(to, c"ab".as_ptr(), 8) == to && copy[..4] == *b"ab\0\0");
        check("copy nothing", lstrcpynA(to, c"xyz".as_ptr(), 0) == to && copy[0] == b'a');
        check(
            "compare",
            lstrcmpA(c"apple".as_ptr(), c"Banana".as_ptr()) == -1 && lstrcmpA(c"b".as_ptr(), c"a".as_ptr()) == 1,
        );
        check("compare with case", lstrcmpA(c"a".as_ptr(), c"A".as_ptr()) == -1);
        check("compare without case", lstrcmpiA(c"Setup".as_ptr(), c"SETUP".as_ptr()) == 0);
        let ab = c"ab".as_ptr().cast::<u8>();
        check(
            "next character",
            CharNextA(ab) == ab.wrapping_add(1) && CharNextA(ab.wrapping_add(2)) == ab.wrapping_add(2),
        );
        check("character before", CharPrevA(ab, ab.wrapping_add(2)) == ab.wrapping_add(1) && CharPrevA(ab, ab) == ab);
        let mut short = [0xFF; 8];
        check(
            "short name of a language",
            GetLocaleInfoA(0x0C0A, 3, short.as_mut_ptr(), 8) == 4 && short[..5] == *b"ESN\0\xFF",
        );
        check(
            "of the language of the user",
            GetLocaleInfoA(0x0400, 3, short.as_mut_ptr(), 4) == 4 && short[..4] == *b"PTB\0",
        );
        check("space needed", GetLocaleInfoA(0x0409, 3, short.as_mut_ptr(), 0) == 4 && short[..4] == *b"PTB\0");
        check_error("too little space", GetLocaleInfoA(0x0409, 3, short.as_mut_ptr(), 3) == 0, 122);
        check_error("unknown language", GetLocaleInfoA(0x0411, 3, short.as_mut_ptr(), 8) == 0, 87);
        check_error("something else", GetLocaleInfoA(0x0409, 0x1001, short.as_mut_ptr(), 8) == 0, 1004);
        check("no wide text, as in Windows 98", CompareStringW(0, 0, 0, 0, 0, 0) == 0 && GetLastError() == 120);
        let mut place = [0; 16];
        let copied = lstrcpyA(place.as_mut_ptr(), c"ab".as_ptr());
        check("copy", copied == place.as_mut_ptr());
        lstrcatA(place.as_mut_ptr(), c"\xE7d".as_ptr());
        check("join", text(&place) == b"ab\xE7d" && lstrlenA(place.as_ptr()) == 4 && lstrlenA(null()) == 0);
        let mut upper = [0; 8];
        let size = LCMapStringA(0x409, 0x200, place.as_ptr().cast(), -1, upper.as_mut_ptr(), 8);
        check("upper case", size == 5 && text(&upper) == b"AB\xC7D");
        check("upper in place", CharUpperA(place.as_mut_ptr()) == place.as_mut_ptr() && text(&place) == b"AB\xC7D");
        check("upper letter", CharUpperA(0xE7 as *mut u8) as u32 == 0xC7);
        let compare = |flags, first: &[u8], size, second: &[u8]| {
            CompareStringA(0x400, flags, first.as_ptr(), size, second.as_ptr(), second.len() as i32)
        };
        check("before", compare(0, b"Peri ", -1, b"peri") == 3 && compare(0, b"a", 1, b"B") == 1);
        check("same", compare(1, b"Peri ", -1, b"pERI") == 2 && compare(0, b"Peri", 3, b"Per") == 2);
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
        let (mut frequency, mut before, mut after) = (0, 0, 0);
        check("frequency of the counter", QueryPerformanceFrequency(&mut frequency) != 0 && frequency == 1_193_182);
        QueryPerformanceCounter(&mut before);
        Sleep(20);
        check(
            "counter goes on",
            QueryPerformanceCounter(&mut after) != 0 && (23_000..600_000).contains(&(after - before)),
        );
        GetSystemTime(&mut universal);
        let is_date = |date: &[u16; 8]| date[0] >= 2026 && (1..=12).contains(&date[1]) && date[2] < 7;
        check("dates", is_date(&local) && is_date(&universal) && (1..=31).contains(&local[3]));
        // The test runs three hours behind the universal time.
        check("zone", GetTimeZoneInformation(&mut zone) == 0 && zone[0] == 180 && zone[1..].iter().all(|&n| n == 0));
        check("hours", (universal[4] + 24 - local[4]) % 24 == 3 || universal[5] != local[5]);
        // Half a second after the start of 2000, a Saturday, in tenths of microseconds since 1601.
        let since_1601 = (946_684_800 + 11_644_473_600) * 10_000_000 + 5_000_000_u64;
        let file_time = [since_1601 as u32, (since_1601 >> 32) as u32];
        let mut date = [0; 8];
        let mut now = [0; 2];
        GetSystemTimeAsFileTime(&mut now);
        // The same day as the universal date, unless the day changed in between.
        let is_now = FileTimeToSystemTime(&now, &mut date) == 1 && date[..2] == universal[..2];
        check("now as the time of a file", is_now && date[3].abs_diff(universal[3]) <= 1);
        check(
            "date of a file",
            FileTimeToSystemTime(&file_time, &mut date) == 1 && date == [2000, 1, 6, 1, 0, 0, 0, 500],
        );
        let mut local = [0; 2];
        let local_time = since_1601 - 3 * 3600 * 10_000_000;
        let converted = FileTimeToLocalFileTime(&file_time, &mut local) == 1;
        check("local time of a file", converted && local == [local_time as u32, (local_time >> 32) as u32]);
    }
}
