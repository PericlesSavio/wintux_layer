//! Uses files as a game does. Expects `Data/Map.dat`, with "0123456789", in its folder.

#![no_std]
#![no_main]

mod windows;
use core::ptr::null_mut;
use windows::*;

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CopyFileA(from: *const i8, to: *const i8, must_be_new: i32) -> i32;
    fn FlushFileBuffers(file: u32) -> i32;
    fn GetFullPathNameA(name: *const i8, size: u32, to: *mut u8, name_at: *mut *mut u8) -> u32;
    fn SetStdHandle(which: i32, handle: u32) -> i32;
    fn GetFileTime(file: u32, created: *mut [u32; 2], accessed: *mut [u32; 2], modified: *mut [u32; 2]) -> i32;
    fn GetFileInformationByHandle(file: u32, information: *mut [u32; 13]) -> i32;
    fn SetEndOfFile(file: u32) -> i32;
}

const READ: u32 = 0x8000_0000;
const WRITE: u32 = 0x4000_0000;
const CREATE_NEW: u32 = 1;
const CREATE_ALWAYS: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const OPEN_ALWAYS: u32 = 4;
const TRUNCATE_EXISTING: u32 = 5;
const BEGIN: u32 = 0;
const CURRENT: u32 = 1;
const END: u32 = 2;

fn open(path: &core::ffi::CStr, access: u32, disposition: u32) -> u32 {
    // SAFETY: the path ends with a zero.
    unsafe { CreateFileA(path.as_ptr(), access, 0, 0, disposition, 0x80, 0) }
}

fn read<'a>(file: u32, buffer: &'a mut [u8]) -> &'a [u8] {
    let mut count = 0;
    // SAFETY: the buffer is valid for its size.
    let read = unsafe { ReadFile(file, buffer.as_mut_ptr(), buffer.len() as u32, &mut count, 0) };
    check("read", read != 0);
    // `[..]` could panic, and the text of a panic needs a C library.
    buffer.get(..count as usize).unwrap_or(b"too many")
}

fn write(file: u32, data: &[u8]) -> bool {
    let mut count = 0;
    // SAFETY: the data is valid for its size.
    let written = unsafe { WriteFile(file, data.as_ptr(), data.len() as u32, &mut count, 0) };
    written != 0 && count as usize == data.len()
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer given to Windows is valid for the size given, or is null on purpose.
    unsafe {
        reading();
        writing();
        folders();
        searching();
        copying();
    }
    print(b"ok");
    finish(0)
}

unsafe fn reading() {
    let mut buffer = [0; 32];
    unsafe {
        let file = open(c"DATA\\MAP.DAT", READ, OPEN_EXISTING);
        check("open with another case", file != INVALID);
        check("size", GetFileSize(file, null_mut()) == 10);
        let mut information = [7; 13];
        check("information", GetFileInformationByHandle(file, &mut information) != 0);
        check("attributes, size and links", information[0] == 0x20 && information[8..11] == [0, 10, 1]);
        check("dates", information[1..7].iter().all(|&half| half != 0) && information[7] != 0);
        let (mut created, mut modified) = ([0; 2], [0; 2]);
        check("times", GetFileTime(file, &mut created, core::ptr::null_mut(), &mut modified) != 0);
        check("same dates", created[..] == information[1..3] && modified[..] == information[5..7]);
        check("first bytes", read(file, &mut buffer[..4]) == b"0123");
        check("rest", read(file, &mut buffer) == b"456789");
        check("end of the file", read(file, &mut buffer).is_empty());
        check("back from the end", SetFilePointer(file, -3, null_mut(), END) == 7);
        check("back from here", SetFilePointer(file, -2, null_mut(), CURRENT) == 5);
        check("bytes from there", read(file, &mut buffer[..2]) == b"56");
        check_error("before the start", SetFilePointer(file, -1, null_mut(), BEGIN) == INVALID, 131);
        let mut high = 1;
        check("beyond 4 GB", SetFilePointer(file, 5, &mut high, BEGIN) == 5 && high == 1);
        check("write to a read-only file", !write(file, b"x"));
        check_error("and its reason", true, 5);
        let mut count = 7;
        check_error(
            "null buffer",
            {
                SetFilePointer(file, 0, null_mut(), BEGIN);
                ReadFile(file, null_mut(), 4, &mut count, 0) == 0 && count == 0
            },
            998,
        );
        check("close", CloseHandle(file) != 0);
        check_error("closed twice", CloseHandle(file) == 0, 6);
        check_error("size of a closed file", GetFileSize(file, null_mut()) == INVALID, 6);
        check_error("information of a closed file", GetFileInformationByHandle(file, &mut information) == 0, 6);
        check_error("no file", open(c"none.dat", READ, OPEN_EXISTING) == INVALID, 2);
        let long = c"Ai\\Sumeria Catapults.ai";
        check_error("long name copied short", open(long, READ, OPEN_EXISTING) == INVALID, 2);
        check_error("and again", open(long, READ, OPEN_EXISTING) == INVALID, 2);
        check_error("no folder", open(c"none\\none.dat", READ, OPEN_EXISTING) == INVALID, 3);
        check_error("other drive", open(c"D:\\x.dat", READ, OPEN_EXISTING) == INVALID, 3);
        check_error("folder as a file", open(c"Data", READ, OPEN_EXISTING) == INVALID, 5);
        check_error("outside the folder", open(c"..\\..\\outside.txt", READ, OPEN_EXISTING) == INVALID, 2);
    }
}

unsafe fn writing() {
    let mut buffer = [0; 32];
    unsafe {
        let file = open(c"C:\\Save.dat", READ | WRITE, CREATE_NEW);
        check("create", file != INVALID && write(file, b"abcdef"));
        SetFilePointer(file, 2, null_mut(), BEGIN);
        check("overwrite", write(file, b"XY"));
        SetFilePointer(file, 0, null_mut(), BEGIN);
        check("read back", read(file, &mut buffer) == b"abXYef");
        SetFilePointer(file, 4, null_mut(), BEGIN);
        check("shorter", SetEndOfFile(file) == 1 && GetFileSize(file, null_mut()) == 4 && FlushFileBuffers(file) == 1);
        SetFilePointer(file, 9, null_mut(), BEGIN);
        check("longer", SetEndOfFile(file) == 1 && GetFileSize(file, null_mut()) == 9);
        SetFilePointer(file, 0, null_mut(), BEGIN);
        check("with zeros", read(file, &mut buffer) == b"abXY\0\0\0\0\0");
        SetFilePointer(file, 6, null_mut(), BEGIN);
        SetEndOfFile(file);
        CloseHandle(file);
        check_error("closed", SetEndOfFile(file) == 0 && FlushFileBuffers(file) == 0, 6);
        check_error("create again", open(c"SAVE.DAT", WRITE, CREATE_NEW) == INVALID, 80);

        let file = open(c"SAVE.DAT", READ | WRITE, OPEN_ALWAYS);
        check_error("open or create", GetFileSize(file, null_mut()) == 6, 0);
        CloseHandle(file);
        let file = open(c"SAVE.DAT", WRITE, OPEN_ALWAYS);
        check_error("tells that it existed", file != INVALID, 183);
        CloseHandle(file);
        let file = open(c"SAVE.DAT", WRITE, TRUNCATE_EXISTING);
        check("empty", GetFileSize(file, null_mut()) == 0 && write(file, b"1234"));
        CloseHandle(file);
        let file = open(c"SAVE.DAT", READ, CREATE_ALWAYS);
        check("replaced", GetFileSize(file, null_mut()) == 0);
        CloseHandle(file);
        check("attributes of a file", GetFileAttributesA(c"save.dat".as_ptr()) == 0x20);
        check("read-only", SetFileAttributesA(c"save.dat".as_ptr(), 0x21) == 1);
        check("is read-only", GetFileAttributesA(c"save.dat".as_ptr()) == 0x21);
        check_error("cannot write", open(c"SAVE.DAT", WRITE, OPEN_EXISTING) == INVALID, 5);
        check("writable", SetFileAttributesA(c"save.dat".as_ptr(), 0x80) == 1);
        check("is writable", GetFileAttributesA(c"save.dat".as_ptr()) == 0x20);
        check_error("attributes of no file", SetFileAttributesA(c"none.dat".as_ptr(), 0) == 0, 2);
        check("delete", DeleteFileA(c"save.dat".as_ptr()) != 0);
        check_error("delete again", DeleteFileA(c"save.dat".as_ptr()) == 0, 2);
        check_error("delete a folder", DeleteFileA(c"data".as_ptr()) == 0, 5);
        check_error("attributes of nothing", GetFileAttributesA(c"save.dat".as_ptr()) == INVALID, 2);
    }
}

unsafe fn folders() {
    let mut buffer = [0; 64];
    unsafe {
        check("attributes of a folder", GetFileAttributesA(c"DATA".as_ptr()) == 0x10);
        check("new folder", CreateDirectoryA(c"Saves".as_ptr(), 0) != 0);
        check_error("folder again", CreateDirectoryA(c"SAVES".as_ptr(), 0) == 0, 183);
        check_error("enter nothing", SetCurrentDirectoryA(c"none".as_ptr()) == 0, 2);
        check_error("enter a file", SetCurrentDirectoryA(c"Data\\Map.dat".as_ptr()) == 0, 267);
        check("enter", SetCurrentDirectoryA(c"Saves".as_ptr()) != 0);
        check("where", GetCurrentDirectoryA(64, buffer.as_mut_ptr()) == 8 && text(&buffer) == b"C:\\Saves");
        let mut name_at = core::ptr::null_mut();
        let whole = GetFullPathNameA(c"..\\Data\\Map.dat".as_ptr(), 64, buffer.as_mut_ptr(), &mut name_at);
        check("whole path", whole == 15 && text(&buffer) == b"C:\\Data\\Map.dat");
        check("its name", name_at == buffer.as_mut_ptr().add(8));
        let whole = GetFullPathNameA(c"\\".as_ptr(), 64, buffer.as_mut_ptr(), &mut name_at);
        check("the root has no name", whole == 3 && text(&buffer) == b"C:\\" && name_at.is_null());
        let whole = GetFullPathNameA(c"New.sav".as_ptr(), 10, buffer.as_mut_ptr(), &mut name_at);
        check("whole path without room", whole == 17 && text(&buffer) == b"C:\\");
        check("console", SetStdHandle(-11, GetStdHandle(-11)) == 1);
        check_error("no console", SetStdHandle(5, 0) == 0, 6);
        let file = open(c"Kept.sav", WRITE, CREATE_ALWAYS);
        check("write in the folder", write(file, b"kept"));
        CloseHandle(file);
        check("from the other folder", GetFileAttributesA(c"..\\data\\map.dat".as_ptr()) == 0x20);
        check("back", SetCurrentDirectoryA(c"\\".as_ptr()) != 0);
        check("saved", GetFileAttributesA(c"saves\\kept.sav".as_ptr()) == 0x20);
    }
}

/// Offsets in `WIN32_FIND_DATAA`.
const WRITE_TIME_HIGH: usize = 24;
const SIZE_LOW: usize = 32;
const NAME: usize = 44;

unsafe fn searching() {
    let mut data = [0; 320];
    unsafe {
        let search = FindFirstFileA(c"data\\*.*".as_ptr(), data.as_mut_ptr());
        for name in [&b"."[..], b"..", b"a.txt", b"B.DAT", b"Map.dat"] {
            check("order of the names", search != INVALID && text(&data[NAME..]) == name);
            let more = FindNextFileA(search, data.as_mut_ptr());
            check("only the last ends the search", (more != 0) == (name != b"Map.dat"));
        }
        check_error("end of the search", true, 18);
        check("the last stays", data[0] == 0x20 && data[SIZE_LOW] == 10 && data[WRITE_TIME_HIGH + 3] == 1);
        check_error("a search is not a file", GetFileSize(search, null_mut()) == INVALID, 6);
        check("close the search", FindClose(search) != 0);
        check_error("close it again", FindClose(search) == 0, 6);

        let search = FindFirstFileA(c"C:\\DATA\\?.dat".as_ptr(), data.as_mut_ptr());
        check("pattern", text(&data[NAME..]) == b"B.DAT" && FindNextFileA(search, data.as_mut_ptr()) == 0);
        check_error("nothing found", FindFirstFileA(c"*.xyz".as_ptr(), data.as_mut_ptr()) == INVALID, 2);
        check_error("no folder to search", FindFirstFileA(c"none\\*".as_ptr(), data.as_mut_ptr()) == INVALID, 3);
    }
}

unsafe fn copying() {
    let (from, to) = (c"Data/Map.dat".as_ptr(), c"Copy.dat".as_ptr());
    // SAFETY: the paths end with a zero.
    unsafe {
        check("copy", CopyFileA(from, to, 1) != 0);
        let file = open(c"Copy.dat", READ, OPEN_EXISTING);
        check("the same inside", read(file, &mut [0; 20]) == b"0123456789");
        CloseHandle(file);
        check_error("already there", CopyFileA(from, to, 1) == 0, 80);
        check("over it", CopyFileA(from, to, 0) != 0);
        check_error("over itself", CopyFileA(from, c"data\\MAP.DAT".as_ptr(), 0) == 0, 32);
        check_error("nothing to copy", CopyFileA(c"Nothing.dat".as_ptr(), to, 0) == 0, 2);
        check_error("a folder", CopyFileA(c"Data".as_ptr(), to, 0) == 0, 5);
        check_error("to no folder", CopyFileA(from, c"Nowhere/Map.dat".as_ptr(), 0) == 0, 3);
        check("clean", DeleteFileA(to) != 0);
    }
}
