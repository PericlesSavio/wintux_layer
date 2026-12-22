//! Uses the drives, with a disc in the second one.

#![no_std]
#![no_main]

mod windows;
use core::ptr::{null, null_mut};
use windows::*;

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CreateProcessA(
        file: *const i8,
        command: *const i8,
        a: u32,
        b: u32,
        c: i32,
        d: u32,
        e: u32,
        f: u32,
        start: u32,
        created: u32,
    ) -> i32;
    fn GetDiskFreeSpaceA(root: *const i8, a: *mut u32, b: *mut u32, c: *mut u32, d: *mut u32) -> i32;
    fn GetDriveTypeA(root: *const i8) -> u32;
    fn GetLogicalDriveStringsA(size: u32, to: *mut u8) -> u32;
    fn GetLogicalDrives() -> u32;
    fn GetVolumeInformationA(
        root: *const i8,
        name: *mut u8,
        name_size: u32,
        serial: *mut u32,
        longest: *mut u32,
        flags: *mut u32,
        system: *mut u8,
        system_size: u32,
    ) -> i32;
}

#[link(name = "advapi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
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
    fn RegQueryValueExA(key: u32, name: *const i8, reserved: u32, kind: *mut u32, data: *mut u8, size: *mut u32)
    -> u32;
}

const DISC: *const i8 = c"D:\\".as_ptr();
const READ: u32 = 0x8000_0000;
const WRITE: u32 = 0x4000_0000;
const CREATE_ALWAYS: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const PROTECTED: u32 = 19;

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during its call.
    unsafe {
        check("drives", GetLogicalDrives() == 0b1100);
        let mut list = [7; 16];
        check("size of the list", GetLogicalDriveStringsA(8, list.as_mut_ptr()) == 9 && list[0] == 7);
        check("list", GetLogicalDriveStringsA(9, list.as_mut_ptr()) == 8 && list[..9] == *b"C:\\\0D:\\\0\0");
        check("kinds", GetDriveTypeA(c"C:\\".as_ptr()) == 3 && GetDriveTypeA(DISC) == 5);
        check("no drive", GetDriveTypeA(c"E:\\".as_ptr()) == 1);

        let (mut sectors, mut bytes, mut free, mut all) = (0, 0, 7, 0);
        check("space", GetDiskFreeSpaceA(DISC, &mut sectors, &mut bytes, &mut free, &mut all) == 1);
        check("full", [sectors, bytes, free] == [1, 2048, 0] && all > 0);
        check("some", GetDiskFreeSpaceA(null(), null_mut(), &mut bytes, &mut free, null_mut()) == 1);
        check("free", bytes == 512 && free > 0);
        let mut system = [0; 8];
        let volume = |root, size, system| {
            GetVolumeInformationA(root, null_mut(), 0, null_mut(), null_mut(), null_mut(), system, size)
        };
        check("volume", volume(DISC, 8, system.as_mut_ptr()) == 1 && text(&system) == b"CDFS");
        check("hard disk", volume(c"C:\\".as_ptr(), 8, system.as_mut_ptr()) == 1 && text(&system) == b"FAT32");
        let mut name = [7; 32];
        let nothing = null_mut::<u32>();
        check(
            "name",
            GetVolumeInformationA(DISC, name.as_mut_ptr(), 32, nothing, nothing, nothing, null_mut(), 0) == 1,
        );
        print(text(&name));
        check_error("small", volume(DISC, 2, system.as_mut_ptr()) == 0, 234);
        check_error("no volume", volume(c"E:\\".as_ptr(), 8, system.as_mut_ptr()) == 0, 3);

        let open = |path: &core::ffi::CStr, access, how| CreateFileA(path.as_ptr(), access, 0, 0, how, 0, 0);
        let file = open(c"D:\\DATA\\Install.EXE", READ, OPEN_EXISTING);
        let (mut data, mut count) = ([0; 8], 0);
        check("read", ReadFile(file, data.as_mut_ptr(), 8, &mut count, 0) == 1 && data == *b"disc\0\0\0\0");
        check("size", GetFileSize(file, null_mut()) == 4);
        check("back", SetFilePointer(file, -3, null_mut(), 2) == 1);
        check("again", ReadFile(file, data.as_mut_ptr(), 8, &mut count, 0) == 1 && count == 3 && data[..3] == *b"isc");
        let mut found = [0; 320];
        let search = FindFirstFileA(c"D:\\data\\*.exe".as_ptr(), found.as_mut_ptr());
        check("search", search != INVALID && text(&found[44..]).eq_ignore_ascii_case(b"install.exe"));
        check(
            "found",
            found[0] & 1 == 1 && found[32..36] == [4, 0, 0, 0] && FindNextFileA(search, found.as_mut_ptr()) == 0,
        );
        check_error("write", open(c"D:\\data\\install.exe", READ | WRITE, OPEN_EXISTING) == INVALID, PROTECTED);
        check_error("create", open(c"D:\\new.txt", WRITE, CREATE_ALWAYS) == INVALID, PROTECTED);
        check_error("folder", CreateDirectoryA(c"D:\\new".as_ptr(), 0) == 0, PROTECTED);
        check_error("delete", DeleteFileA(c"D:\\data\\install.exe".as_ptr()) == 0, PROTECTED);
        check("read-only", GetFileAttributesA(c"D:\\data\\install.exe".as_ptr()) & 1 == 1);
        check_error("stays read-only", SetFileAttributesA(c"D:\\data\\install.exe".as_ptr(), 0) == 0, PROTECTED);

        check("go there", SetCurrentDirectoryA(c"D:\\data".as_ptr()) == 1 && GetDriveTypeA(null()) == 5);
        check("from there", GetFileAttributesA(c"install.exe".as_ptr()) != INVALID);
        check("not there", GetFileAttributesA(c"\\disc.exe".as_ptr()) == INVALID);
        check("the game", GetFileAttributesA(c"C:\\disc.exe".as_ptr()) != INVALID);
        check_error("run", CreateProcessA(null(), c"Editor.exe".as_ptr(), 0, 0, 0, 0, 0, 0, 0, 0) == 0, 2);

        // Where the installer would have said that the disc is, which only the fix answers. The game may have written
        // other things in the same key.
        let mut key = 0;
        let name = c"Software\\Maker\\Game\\Paths".as_ptr();
        check("key", RegCreateKeyExA(0x8000_0002, name, 0, 0, 0, 0, 0, &mut key, null_mut()) == 0);
        let (mut kind, mut data, mut size) = (0, [7; 8], 8);
        let query = |name: &core::ffi::CStr, kind: &mut u32, data: &mut [u8; 8], size: &mut u32| {
            RegQueryValueExA(key, name.as_ptr(), 0, kind, data.as_mut_ptr(), size)
        };
        check("other", query(c"Music", &mut kind, &mut data, &mut size) == 2);
        if query(c"SourceDir", &mut kind, &mut data, &mut size) == 0 {
            check("path", kind == 1 && size == 4 && data[..4] == *b"D:\\\0");
            print(b"fixed");
        }
    }
    print(b"ok");
    finish(0)
}
