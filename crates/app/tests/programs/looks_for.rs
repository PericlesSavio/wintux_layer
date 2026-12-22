//! Looks for what does not exist, and then calls a function that is not implemented.

#![no_std]
#![no_main]

mod windows;
use windows::*;

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn MessageBeep(kind: u32) -> i32;
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: the names end with a zero.
    unsafe {
        LoadLibraryA(c"absent.dll".as_ptr());
        GetProcAddress(GetModuleHandleA(c"kernel32".as_ptr()), c"Nothing".as_ptr());
        check("missing function has no address", GetLastError() == 127);
        SetLastError(1234);
        MessageBeep(0);
    }
    finish(0)
}
