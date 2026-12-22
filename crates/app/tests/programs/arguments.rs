//! Writes its command line, its own path and its current folder, one per line.

#![no_std]
#![no_main]

mod windows;
use windows::*;

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    let mut buffer = [0xAA; 300];
    // SAFETY: every pointer is valid for the size given.
    unsafe {
        let mut line = GetCommandLineA();
        while *line != 0 {
            print(&[*line as u8]);
            line = line.add(1);
        }
        print(b"\n");
        let length = GetModuleFileNameA(0, buffer.as_mut_ptr(), 300);
        check("length of the path", text(&buffer).len() == length as usize);
        print(text(&buffer));
        check("own address", GetModuleFileNameA(0x40_0000, buffer.as_mut_ptr(), 300) == length);
        let cut = GetModuleFileNameA(0, buffer.as_mut_ptr(), 4);
        check_error("cut path", cut == 4 && text(&buffer) == b"C:\\", 122);
        check_error("unknown module", GetModuleFileNameA(1, buffer.as_mut_ptr(), 300) == 0, 126);
        print(b"\n");
        // Asking with no buffer gives the size with the final zero.
        check("size of the folder", GetCurrentDirectoryA(0, core::ptr::null_mut()) == 4);
        check("folder", GetCurrentDirectoryA(300, buffer.as_mut_ptr()) == 3);
        print(text(&buffer));
    }
    finish(0)
}
