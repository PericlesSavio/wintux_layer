//! Starts itself again, as an installer starts the program that it brings inside, and waits for the end of the other.

#![no_std]
#![no_main]

mod windows;
use core::ptr::null;
use windows::*;

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CreateProcessA(
        program: *const i8,
        line: *mut u8,
        security: u32,
        thread_security: u32,
        inherits: i32,
        flags: u32,
        variables: u32,
        folder: *const i8,
        start: *const [u32; 17],
        made: *mut [u32; 4],
    ) -> i32;
    fn GetExitCodeProcess(process: u32, code: *mut u32) -> i32;
    fn GetFileSizeEx(file: u32, size: *mut [u32; 2]) -> i32;
    fn InitializeCriticalSectionAndSpinCount(section: *mut [u32; 6], spins: u32) -> i32;
    fn MultiByteToWideChar(page: u32, flags: u32, from: *const u8, size: i32, to: *mut u16, room: i32) -> i32;
    fn WinExec(line: *const i8, show: u32) -> u32;
    fn WideCharToMultiByte(
        page: u32,
        flags: u32,
        from: *const u16,
        size: i32,
        to: *mut u8,
        room: i32,
        other: u32,
        used: u32,
    ) -> i32;
}

const UTF_8: u32 = 65001;

/// The second program: it answers with a file, in the folder where it was told to start, and with its code.
unsafe fn second() -> ! {
    // SAFETY: the pointers are valid during each call.
    unsafe {
        let file = CreateFileA(c"made.txt".as_ptr(), 0x4000_0000, 0, 0, 2, 0, 0);
        let mut count = 0;
        check("file of the second", WriteFile(file, b"made".as_ptr(), 4, &mut count, 0) != 0);
        CloseHandle(file);
    }
    finish(7)
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: the pointers are valid during each call.
    unsafe {
        if *GetCommandLineA() == b's' as i8 && *GetCommandLineA().add(11) == b's' as i8 {
            second();
        }
        check("folder", CreateDirectoryA(c"C:\\inside".as_ptr(), 0) != 0);
        let mut line = *b"starts.exe second\0";
        let mut start = [0; 17];
        start[0] = 68;
        let mut made = [0; 4];
        let folder = c"C:\\inside".as_ptr();
        let started = CreateProcessA(null(), line.as_mut_ptr(), 0, 0, 0, 0, 0, folder, &start, &mut made);
        check("start", started != 0 && made[0] != 0 && made[2] != 0);
        check("wait", WaitForSingleObject(made[0], 60_000) == 0);
        let mut code = 0;
        check("code", GetExitCodeProcess(made[0], &mut code) != 0 && code == 7);
        check("close", CloseHandle(made[0]) != 0 && CloseHandle(made[1]) != 0);

        let file = CreateFileA(c"C:\\inside\\made.txt".as_ptr(), 0x8000_0000, 0, 0, 3, 0, 0);
        let mut size = [9; 2];
        check("file in the same C:", GetFileSizeEx(file, &mut size) != 0 && size == [4, 0]);
        CloseHandle(file);

        let missing = c"C:\\missing.exe".as_ptr();
        let failed = CreateProcessA(missing, line.as_mut_ptr(), 0, 0, 0, 0, 0, null(), &start, &mut made) == 0;
        check_error("program that is not there", failed, 2);

        // Nothing tells when this one ends, except its file.
        check("the oldest way", WinExec(c"starts.exe second".as_ptr(), 1) > 31);
        let mut turns = 0;
        while GetFileAttributesA(c"C:\\made.txt".as_ptr()) == u32::MAX && turns < 600 {
            Sleep(100);
            turns += 1;
        }
        check("file of the oldest way", turns < 600);
        check("the oldest way, missing", WinExec(c"missing.exe".as_ptr(), 1) == 2);

        let mut section = [1; 6];
        check("section", InitializeCriticalSectionAndSpinCount(&mut section, 4000) != 0);
        EnterCriticalSection(&mut section);
        LeaveCriticalSection(&mut section);

        let mut wide = [0; 8];
        let utf_8 = "a\u{e9}\u{20ac}";
        let count = MultiByteToWideChar(UTF_8, 0, utf_8.as_ptr(), utf_8.len() as i32, wide.as_mut_ptr(), 8);
        check("from UTF-8", count == 3 && wide[..3] == [0x61, 0xE9, 0x20AC]);
        let mut back = [0; 8];
        let count = WideCharToMultiByte(UTF_8, 0, wide.as_ptr(), 3, back.as_mut_ptr(), 8, 0, 0);
        check("to UTF-8", count == 6 && &back[..6] == utf_8.as_bytes());
    }
    print(b"ok");
    finish(3)
}
