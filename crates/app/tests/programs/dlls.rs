//! Uses DLLs that came with it, by its table of imports and by `LoadLibrary`.

#![no_std]
#![no_main]

mod windows;
use core::ffi::CStr;
use core::mem::transmute;
use core::ptr::null_mut;
use windows::*;

#[link(name = "chain", kind = "raw-dylib")]
unsafe extern "C" {
    fn four_times(number: u32) -> u32;
}

extern "stdcall" fn nothing(_: u32) -> u32 {
    0
}

fn load(name: &CStr) -> u32 {
    // SAFETY: the name ends with a zero.
    unsafe { LoadLibraryA(name.as_ptr()) }
}

fn function(module: u32, name: &CStr) -> u32 {
    // SAFETY: as above.
    unsafe { GetProcAddress(module, name.as_ptr()) }
}

fn number(module: u32, name: &CStr, argument: u32) -> u32 {
    let address = function(module, name);
    check("function", address != 0);
    // SAFETY: the functions of `library.dll` that this program asks for have this type.
    unsafe { transmute::<u32, extern "C" fn(u32) -> u32>(address)(argument) }
}

fn by_table(module: u32, index: u32, argument: u32) -> u32 {
    // SAFETY: the function has this type.
    unsafe { transmute::<u32, extern "C" fn(u32, u32) -> u32>(function(module, c"by_table"))(index, argument) }
}

fn has_history(module: u32, expected: &[u8]) -> bool {
    // SAFETY: the function has this type, and its text has 32 bytes.
    unsafe {
        let history = transmute::<u32, extern "C" fn() -> *const [u8; 32]>(function(module, c"history"))();
        text(&history.read_volatile()) == expected
    }
}

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn VirtualProtect(address: u32, size: u32, protection: u32, old: *mut u32) -> i32;
}

extern "stdcall" fn instead() -> u32 {
    77
}

/// Writes over the first bytes of a function of Windows so that ours is called instead, and then puts them back.
fn take_the_place(address: u32) -> bool {
    const ANYTHING: u32 = 0x40;
    let mut old = 0;
    // SAFETY: the function has this type, and its first five bytes are changed while nobody else calls it.
    unsafe {
        let call = || transmute::<u32, extern "stdcall" fn() -> u32>(address)();
        let place = address as *mut [u8; 5];
        let is_allowed = VirtualProtect(address, 5, ANYTHING, &mut old) != 0;
        let first = place.read_volatile();
        let [a, b, c, d] = (instead as *const () as u32).wrapping_sub(address + 5).to_le_bytes();
        place.write_volatile([0xE9, a, b, c, d]);
        let is_ours = call() == 77;
        place.write_volatile(first);
        SetLastError(56);
        is_allowed && is_ours && call() == 56
    }
}

fn run_thread() {
    // SAFETY: the function takes a number.
    unsafe {
        let thread = CreateThread(0, 0, nothing, 0, 0, null_mut());
        WaitForSingleObject(thread, u32::MAX);
        CloseHandle(thread);
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    let mut path = [0; 260];
    // SAFETY: every pointer is valid for the size given.
    unsafe {
        check("two DLLs", four_times(3) == 12);
        let library = GetModuleHandleA(c"LIBRARY".as_ptr());
        check("where it asked to be", GetModuleHandleA(c"chain.dll".as_ptr()) == 0x1000_0000);
        check("moved, with its headers", library != 0x1000_0000 && *(library as *const u8) == b'M');
        check("started with the program", has_history(library, b"S"));

        let other = load(c"plugins/OTHER");
        check("another place", other != 0 && other != library && other % 0x1_0000 == 0);
        check("started by the program", has_history(other, b"L"));
        check("addresses inside it", by_table(other, 0, 5) == 10 && by_table(other, 1, 5) == 25);
        check("and in the first", by_table(library, 1, 6) == 36);
        check(
            "path",
            GetModuleFileNameA(other, path.as_mut_ptr(), 260) != 0 && text(&path) == b"C:\\plugins\\OTHER.dll",
        );

        let by_ordinal = GetProcAddress(other, 50 as *const i8);
        check("by number", by_ordinal != 0 && by_ordinal == function(other, c"twice"));
        check_error("no such function", function(other, c"Twice") == 0, 127);

        run_thread();
        check("both know the thread", has_history(library, b"S+-") && has_history(other, b"L+-"));
        check("ignore threads", DisableThreadLibraryCalls(other) != 0);
        run_thread();
        check("only one knows", has_history(library, b"S+-+-") && has_history(other, b"L+-"));

        check("same DLL again", load(c"other.dll") == other && FreeLibrary(other) != 0);
        check("still there", number(other, c"square", 3) == 9);
        check("free", FreeLibrary(other) != 0);
        check_error("no longer there", FreeLibrary(other) == 0, 6);
        check_error("nor by name", GetModuleHandleA(c"other".as_ptr()) == 0, 126);
        check("its memory came back", VirtualAlloc(other, 0x1000, 0x2000, 4) == other);

        check_error("refuses to start", load(c"refuses") == 0, 1114);
        check_error("and does not stay", GetModuleHandleA(c"refuses".as_ptr()) == 0, 126);
        check_error("cannot move", load(c"fixed.dll") == 0, 487);
        check_error("absent", load(c"absent.dll") == 0, 126);
        check_error("damaged", load(c"damaged.dll") == 0, 193);

        let kernel = GetModuleHandleA(c"KERNEL32.DLL".as_ptr());
        let get_error = GetProcAddress(kernel, c"GetLastError".as_ptr());
        SetLastError(55);
        check("function of Windows", transmute::<u32, extern "stdcall" fn() -> u32>(get_error)() == 55);
        check("ours instead of the one of Windows", take_the_place(get_error));
        check("the program itself", GetModuleHandleA(core::ptr::null()) == 0x40_0000);
    }
    print(b"ok");
    finish(0)
}
