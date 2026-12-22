//! A DLL that takes one function from Windows and offers one to `uses_helper`.

#![no_std]

#[link(name = "winmm", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn midiOutGetNumDevs() -> u32;
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

#[unsafe(no_mangle)]
extern "stdcall" fn start(_module: u32, _reason: u32, _reserved: u32) -> i32 {
    1
}

#[unsafe(no_mangle)]
extern "C" fn helper_time() -> u32 {
    // SAFETY: takes no arguments and touches no memory of ours.
    unsafe { midiOutGetNumDevs() }
}
