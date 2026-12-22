//! Ends by returning from its first function, without calling `ExitProcess`.

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

#[unsafe(no_mangle)]
extern "C" fn start() -> u32 {
    5
}
