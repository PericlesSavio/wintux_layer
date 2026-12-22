//! Calls a function of `helper.dll`, which must be next to the program.

#![no_std]
#![no_main]

#[link(name = "HELPER", kind = "raw-dylib")]
unsafe extern "C" {
    fn helper_time() -> u32;
}

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn ExitProcess(code: u32) -> !;
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: neither function takes a pointer.
    unsafe {
        helper_time();
        ExitProcess(0)
    }
}
