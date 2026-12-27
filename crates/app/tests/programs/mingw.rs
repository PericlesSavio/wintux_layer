//! Functions of `msvcrt.dll` that the DLLs made with MinGW use, as the one of a modified RPG Maker 2003 does.

#![no_std]
#![no_main]

mod windows;
use core::mem::transmute;
use core::ptr::null;
use windows::*;

/// The linker asks for it in programs with numbers with a fraction.
#[unsafe(no_mangle)]
static _fltused: i32 = 0;

/// Finds a function, as the linker takes the first `_` away from the names.
unsafe fn find(library: u32, name: &core::ffi::CStr) -> u32 {
    // SAFETY: the name ends with a zero.
    let found = unsafe { GetProcAddress(library, name.as_ptr()) };
    if found == 0 {
        print(name.to_bytes());
        finish(1);
    }
    found
}

/// SAFETY: the types are the ones of the headers of C.
unsafe fn numbers(library: u32) {
    const PRECISION: u32 = 0x3_0000;
    const OF_24_BITS: u32 = 0x2_0000;
    const OF_53_BITS: u32 = 0x1_0000;
    unsafe {
        let control: extern "C" fn(u32, u32) -> u32 = transmute(find(library, c"_controlfp"));
        check("how it starts", control(0, 0) & PRECISION == OF_53_BITS);
        check("less precision", control(OF_24_BITS, PRECISION) & PRECISION == OF_24_BITS);
        check("is kept", control(0, 0) & PRECISION == OF_24_BITS);
        check("back", control(OF_53_BITS, PRECISION) & PRECISION == OF_53_BITS);

        let part: extern "C" fn(f64, *mut f64) -> f64 = transmute(find(library, c"modf"));
        let mut whole = 0.0;
        check("parts", part(-2.75, &mut whole) == -0.75 && whole == -2.0);
        check("no part", part(f64::INFINITY, &mut whole) == 0.0 && whole == f64::INFINITY);

        let write: extern "C" fn(u32, *mut u8, u32) -> *const u8 = transmute(find(library, c"_ultoa"));
        let mut line = [0; 16];
        write(u32::MAX, line.as_mut_ptr(), 10);
        check("without a sign", text(&line) == b"4294967295");
    }
}

/// SAFETY: as in `numbers`.
unsafe fn texts(library: u32) {
    unsafe {
        let kinds = [c"islower", c"isupper"].map(|name| {
            let is_it: extern "C" fn(i32) -> i32 = transmute(find(library, name));
            [b'a', b'Z', b'5'].map(|letter| is_it(letter.into()) != 0)
        });
        check("kinds", kinds == [[true, false, false], [false, true, false]]);

        let locale: extern "C" fn(u32, *const i8) -> *const u8 = transmute(find(library, c"setlocale"));
        let is_c = |name| locale(0, name).cast::<[u8; 2]>().read() == *b"C\0";
        check("locale", is_c(null()) && is_c(c"".as_ptr()) && is_c(c"C".as_ptr()));
        check("no other", locale(0, c"Klingon".as_ptr()).is_null());

        let open: extern "C" fn(*const i8, *const i8) -> u32 = transmute(find(library, c"fopen"));
        let close: extern "C" fn(u32) -> i32 = transmute(find(library, c"fclose"));
        let put: extern "C" fn(*const i8, u32) -> i32 = transmute(find(library, c"fputs"));
        let get: extern "C" fn(*mut u8, i32, u32) -> *const u8 = transmute(find(library, c"fgets"));
        let print_all: extern "C" fn(u32, *const i8, *const u32) -> i32 = transmute(find(library, c"vfprintf"));
        let file = open(c"lines.txt".as_ptr(), c"wb".as_ptr());
        check("put", file != 0 && put(c"first\nsec".as_ptr(), file) >= 0);
        check("written", print_all(file, c"ond %d".as_ptr(), &12) == 6 && close(file) == 0);
        let file = open(c"lines.txt".as_ptr(), c"rb".as_ptr());
        let mut line = [9; 16];
        let mut next = |size: i32| (!get(line.as_mut_ptr(), size, file).is_null()).then_some(line);
        check("a line", next(16).is_some_and(|line| text(&line) == b"first\n"));
        check("what fits", next(4).is_some_and(|line| text(&line) == b"sec"));
        check("the last one", next(16).is_some_and(|line| text(&line) == b"ond 12"));
        check("no more", next(16).is_none() && close(file) == 0);
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: the types are the ones of the headers of C, and every pointer is valid during its call.
    unsafe {
        let library = LoadLibraryA(c"msvcrt.dll".as_ptr());
        check("library", library != 0);
        numbers(library);
        texts(library);
        let [lock, unlock] =
            [c"_lock", c"_unlock"].map(|name| transmute::<u32, extern "C" fn(i32)>(find(library, name)));
        lock(8);
        unlock(8);
        let at_exit: extern "C" fn(u32) -> i32 = transmute(find(library, c"atexit"));
        check("at the end", at_exit(start as *const () as u32) == 0);
    }
    print(b"ok");
    finish(0)
}
