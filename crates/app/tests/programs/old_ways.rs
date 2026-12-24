//! Uses the ways of Windows 3.1 that Age of Empires still uses: files, memory, temporary files and `.wav` files read
//! with `mmio`.

#![no_std]
#![no_main]

mod windows;
use core::ptr::{null, null_mut};
use windows::*;

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GetTempPathA(size: u32, to: *mut u8) -> u32;
    fn GetSystemDirectoryA(to: *mut u8, size: u32) -> u32;
    fn GetTempFileNameA(folder: *const u8, prefix: *const i8, number: u32, to: *mut u8) -> u32;
    fn OpenFile(path: *const u8, details: *mut [u8; 136], style: u32) -> u32;
    fn _lread(file: u32, to: *mut u8, size: u32) -> u32;
    fn _hread(file: u32, to: *mut u8, size: u32) -> u32;
    fn _llseek(file: u32, distance: i32, origin: u32) -> u32;
    fn _lclose(file: u32) -> u32;
    fn GlobalAlloc(flags: u32, size: u32) -> u32;
    fn GlobalLock(memory: u32) -> *mut u8;
    fn GlobalUnlock(memory: u32) -> i32;
    fn GlobalHandle(memory: u32) -> u32;
    fn GlobalSize(memory: u32) -> u32;
    fn GlobalReAlloc(memory: u32, size: u32, flags: u32) -> u32;
    fn GlobalFree(memory: u32) -> u32;
    fn LocalAlloc(flags: u32, size: u32) -> u32;
    fn LocalLock(memory: u32) -> *mut u8;
    fn LocalUnlock(memory: u32) -> i32;
    fn LocalFree(memory: u32) -> u32;
}

#[link(name = "winmm", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn mmioOpenA(path: *const i8, info: *mut [u32; 18], flags: u32) -> u32;
    fn mmioDescend(file: u32, chunk: *mut [u32; 5], parent: *const [u32; 5], flags: u32) -> u32;
    fn mmioAscend(file: u32, chunk: *const [u32; 5], flags: u32) -> u32;
    fn mmioRead(file: u32, to: *mut u8, size: i32) -> i32;
    fn mmioSeek(file: u32, distance: i32, origin: i32) -> i32;
    fn mmioGetInfo(file: u32, info: *mut [u32; 18], flags: u32) -> u32;
    fn mmioAdvance(file: u32, info: *mut [u32; 18], flags: u32) -> u32;
    fn mmioSetBuffer(file: u32, buffer: *mut u8, size: i32, flags: u32) -> u32;
    fn mmioSetInfo(file: u32, info: *const [u32; 18], flags: u32) -> u32;
    fn mmioClose(file: u32, flags: u32) -> u32;
    fn timeBeginPeriod(milliseconds: u32) -> u32;
    fn timeGetDevCaps(to: *mut [u32; 2], size: u32) -> u32;
}

const OF_EXIST: u32 = 0x4000;
const HFILE_ERROR: u32 = u32::MAX;
const WAVE: &[u8; 52] =
    b"RIFF\x2C\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x22\x56\0\0\x22\x56\0\0\x01\0\x08\0data\x08\0\0\0abcdefgh";

fn name(text: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*text)
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during the call that receives it, and memory is only used while it is given.
    unsafe {
        let mut folder = [0u8; 64];
        check(
            "temporary folder",
            GetTempPathA(64, folder.as_mut_ptr()) == 16 && text(&folder) == b"C:\\WINDOWS\\TEMP\\",
        );
        let mut system = [0u8; 64];
        check(
            "system folder",
            GetSystemDirectoryA(system.as_mut_ptr(), 64) == 17 && text(&system) == b"C:\\WINDOWS\\SYSTEM",
        );
        check("system folder, too small", GetSystemDirectoryA(system.as_mut_ptr(), 17) == 18);
        check("too small", GetTempPathA(5, folder.as_mut_ptr()) == 17);
        let mut path = [0u8; 64];
        let number = GetTempFileNameA(folder.as_ptr(), c"AOEX".as_ptr(), 0, path.as_mut_ptr());
        let mut details = [0u8; 136];
        check(
            "temporary file",
            number != 0 && text(&path).starts_with(b"C:\\WINDOWS\\TEMP\\AOE") && text(&path).ends_with(b".TMP"),
        );
        check("made", OpenFile(path.as_ptr(), &mut details, OF_EXIST) == 1 && details[0] == 136);
        check("given number", GetTempFileNameA(folder.as_ptr(), c"AOE".as_ptr(), 0x12, path.as_mut_ptr()) == 0x12);
        check(
            "not made",
            text(&path) == b"C:\\WINDOWS\\TEMP\\AOE0012.TMP"
                && OpenFile(path.as_ptr(), &mut details, OF_EXIST) == HFILE_ERROR,
        );
        check("why", details[2] == 2 && text(&details[8..]) == b"C:\\WINDOWS\\TEMP\\AOE0012.TMP");

        let file = CreateFileA(c"sound.wav".as_ptr(), 0x4000_0000, 0, 0, 2, 0, 0);
        let mut count = 0;
        WriteFile(file, WAVE.as_ptr(), 52, &mut count, 0);
        CloseHandle(file);
        let old = OpenFile(b"sound.wav\0".as_ptr(), &mut details, 0);
        let mut read = [0u8; 8];
        check("old file", old != HFILE_ERROR && _llseek(old, 0, 2) == 52 && _llseek(old, 8, 0) == 8);
        check("old read", _lread(old, read.as_mut_ptr(), 4) == 4 && read[..4] == *b"WAVE");
        check(
            "huge read",
            _llseek(old, -4, 2) == 48 && _hread(old, read.as_mut_ptr(), 8) == 4 && read[..4] == *b"efgh",
        );
        check("old close", _lclose(old) == 0 && _lclose(old) == HFILE_ERROR);

        let memory = GlobalAlloc(0x42, 100);
        let place = GlobalLock(memory);
        check(
            "global",
            memory != 0 && place as u32 == memory && GlobalHandle(memory) == memory && GlobalSize(memory) >= 100,
        );
        check("zeros", (0..100).all(|index| place.add(index).read() == 0));
        place.write(7);
        check("unlocked", GlobalUnlock(memory) == 0 && GetLastError() == 0);
        let larger = GlobalReAlloc(memory, 5000, 2);
        check("larger", larger != 0 && GlobalSize(larger) >= 5000 && GlobalLock(larger).read() == 7);
        check("freed", GlobalFree(larger) == 0 && GlobalFree(larger) == larger);
        // A block made moveable may move later without saying it again; a fixed one stays where it is.
        let moveable = GlobalAlloc(2, 16);
        let blocker = GlobalAlloc(0, 16);
        let moved = GlobalReAlloc(moveable, 0x6000, 0);
        check("moveable grows", moved != 0 && GlobalSize(moved) >= 0x6000);
        check("fixed stays", GlobalReAlloc(blocker, 0x6000, 0) == 0 || GlobalHandle(blocker) == blocker);
        check("freed again", GlobalFree(moved) == 0 && GlobalFree(blocker) == 0);
        let local = LocalAlloc(0x42, 64);
        check("local", local != 0 && LocalLock(local) as u32 == local && LocalLock(local).add(63).read() == 0);
        check("local unlocked", LocalUnlock(local) == 0 && LocalFree(local) == 0 && LocalFree(local) == local);

        check("no wave", mmioOpenA(c"none.wav".as_ptr(), null_mut(), 0) == 0);
        let wave = mmioOpenA(c"sound.wav".as_ptr(), null_mut(), 0);
        let mut riff = [0, 0, name(b"WAVE"), 0, 0];
        check(
            "riff",
            wave != 0
                && mmioDescend(wave, &mut riff, null(), 0x20) == 0
                && riff[..4] == [name(b"RIFF"), 44, name(b"WAVE"), 8],
        );
        let mut format = [name(b"fmt "), 0, 0, 0, 0];
        check("format", mmioDescend(wave, &mut format, &riff, 0x10) == 0 && format[1] == 16);
        let mut header = [0u8; 16];
        check("its numbers", mmioRead(wave, header.as_mut_ptr(), 16) == 16 && header[..4] == [1, 0, 1, 0]);
        check("out", mmioAscend(wave, &format, 0) == 0);
        let mut missing = [name(b"junk"), 0, 0, 0, 0];
        check("missing", mmioDescend(wave, &mut missing, &riff, 0x10) == 265 && mmioSeek(wave, 36, 0) == 36);
        let mut data = [name(b"data"), 0, 0, 0, 0];
        check("data", mmioDescend(wave, &mut data, &riff, 0x10) == 0 && data[1] == 8);
        let mut info = [0u32; 18];
        check("info", mmioGetInfo(wave, &mut info, 0) == 0 && info[7] == info[8] && info[17] == wave);
        check("advance", mmioAdvance(wave, &mut info, 0) == 0 && info[8] - info[7] == 8);
        let first = info[7] as *const u8;
        check("buffer", first.read() == b'a' && first.add(7).read() == b'h');
        info[7] += 3;
        check(
            "set",
            mmioSetInfo(wave, &info, 0) == 0 && mmioRead(wave, header.as_mut_ptr(), 9) == 5 && header[..5] == *b"defgh",
        );
        // A buffer that Windows makes, and one of the game, both smaller than the data.
        check("back", mmioSeek(wave, 44, 0) == 44 && mmioSetBuffer(wave, null_mut(), 4, 0) == 0);
        check("small", mmioGetInfo(wave, &mut info, 0) == 0 && mmioAdvance(wave, &mut info, 0) == 0);
        check("its bytes", info[5] == 4 && (info[7] as *const [u8; 4]).read() == *b"abcd" && info[8] - info[7] == 4);
        let mut own = [0u8; 2];
        check("back again", mmioSeek(wave, 46, 0) == 46 && mmioSetBuffer(wave, own.as_mut_ptr(), 2, 0) == 0);
        check("own", mmioGetInfo(wave, &mut info, 0) == 0 && mmioAdvance(wave, &mut info, 0) == 0 && own == *b"cd");
        check("closed", mmioClose(wave, 0) == 0 && mmioClose(wave, 0) == 5);
        check("period", timeBeginPeriod(1) == 0);
        let mut periods = [0; 2];
        check("periods", timeGetDevCaps(&mut periods, 8) == 0 && periods == [1, 1_000_000]);
        check("no room", timeGetDevCaps(&mut periods, 4) == 97);
    }
    print(b"ok");
    finish(0)
}
