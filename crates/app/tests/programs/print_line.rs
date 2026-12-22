//! Writes one line and exits with code 7.

#![no_std]
#![no_main]

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GetStdHandle(id: i32) -> u32;
    fn WriteFile(file: u32, data: *const u8, size: u32, written: *mut u32, overlapped: u32) -> i32;
    fn ExitProcess(code: u32) -> !;
}

const STD_OUTPUT_HANDLE: i32 = -11;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    let text = b"hello from a test program\n";
    let mut written = 0;
    // SAFETY: the pointers are valid for the size given and only used during the call.
    unsafe {
        WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text.as_ptr(), text.len() as u32, &mut written, 0);
        ExitProcess(7)
    }
}
