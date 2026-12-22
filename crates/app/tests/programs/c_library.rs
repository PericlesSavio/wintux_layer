//! The C library of Visual C++ 2013, as the DLLs that decode Ogg Vorbis use it. Numbers with a fraction are given by
//! their bits, since the program has no support for them.

#![no_std]
#![no_main]

mod windows;
use core::arch::asm;
use core::ffi::CStr;
use core::mem::transmute;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicU32, Ordering::SeqCst};
use windows::*;

#[link(name = "msvcr120", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "C" {
    fn calloc(count: u32, size: u32) -> *mut u8;
    fn ceil();
    fn fclose(file: u32) -> i32;
    fn floor();
    fn fopen(path: *const u8, mode: *const u8) -> u32;
    fn fread(to: *mut u8, size: u32, count: u32, file: u32) -> u32;
    fn free(memory: *mut u8);
    fn fseek(file: u32, offset: i32, origin: u32) -> i32;
    fn ftell(file: u32) -> i32;
    fn ldexp();
    fn malloc(size: u32) -> *mut u8;
    fn memchr(place: *const u8, value: i32, size: u32) -> *const u8;
    fn realloc(memory: *mut u8, size: u32) -> *mut u8;
}

/// Calls a function of C that gives a number with a fraction, which comes in the FPU.
fn x87(function: unsafe extern "C" fn(), arguments: [u32; 3]) -> u64 {
    let mut result = 0u64;
    // SAFETY: the function takes three numbers at most, and leaves the stack of the FPU with one value, taken here.
    unsafe {
        asm!(
            "push {third}", "push {second}", "push {first}", "call {function}", "add esp, 12", "fstp qword ptr [edi]",
            function = in(reg) function, first = in(reg) arguments[0], second = in(reg) arguments[1],
            third = in(reg) arguments[2], in("edi") &raw mut result, clobber_abi("C"),
        );
    }
    result
}

/// Calls a function made for SSE2, with the values in `xmm0` and `xmm1`.
fn sse2(function: unsafe extern "C" fn(), first: u64, second: u64) -> u64 {
    let mut result = 0u64;
    // SAFETY: the function reads two registers and writes one.
    unsafe {
        asm!(
            "movsd xmm0, qword ptr [{first}]", "movsd xmm1, qword ptr [{second}]", "call {function}",
            "movsd qword ptr [edi], xmm0",
            function = in(reg) function, first = in(reg) &raw const first, second = in(reg) &raw const second,
            in("edi") &raw mut result, clobber_abi("C"),
        );
    }
    result
}

fn halves(value: u64) -> [u32; 2] {
    [value as u32, (value >> 32) as u32]
}

static CALLED: AtomicU32 = AtomicU32::new(0);

extern "C" fn first() -> u32 {
    CALLED.fetch_add(1, SeqCst);
    0
}

extern "C" fn second() -> u32 {
    CALLED.fetch_add(10, SeqCst);
    7
}

static LOCKED_BY_OTHER: AtomicU32 = AtomicU32::new(0);
/// The addresses of `_lock`, `_unlock` and `_errno`, for the other threads.
static LOCK: AtomicU32 = AtomicU32::new(0);
static UNLOCK: AtomicU32 = AtomicU32::new(0);
static ERRNO: AtomicU32 = AtomicU32::new(0);

extern "stdcall" fn take_lock(_: u32) -> u32 {
    // SAFETY: the addresses are of these functions, which take a number.
    unsafe {
        transmute::<u32, extern "C" fn(u32)>(LOCK.load(SeqCst))(8);
        LOCKED_BY_OTHER.store(1, SeqCst);
        transmute::<u32, extern "C" fn(u32)>(UNLOCK.load(SeqCst))(8);
    }
    0
}

/// The place of its error, which belongs to each thread.
extern "stdcall" fn error_place(_: u32) -> u32 {
    // SAFETY: the address is of `_errno`.
    unsafe { transmute::<u32, extern "C" fn() -> *mut i32>(ERRNO.load(SeqCst))() as u32 }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during its call, and the functions are given what C gives them.
    unsafe {
        // The linker would take the first `_` away from these names.
        let library = LoadLibraryA(c"msvcr120.dll".as_ptr());
        let find = |name: &CStr| GetProcAddress(library, name.as_ptr());
        let clean_type_info_names: extern "C" fn(*mut u32) = transmute(find(c"__clean_type_info_names_internal"));
        let dll_on_exit: extern "C" fn(u32, *mut u32, *mut u32) -> u32 = transmute(find(c"__dllonexit"));
        let errno: extern "C" fn() -> *mut i32 = transmute(find(c"_errno"));
        let initterm: extern "C" fn(*const u32, *const u32) = transmute(find(c"_initterm"));
        let initterm_e: extern "C" fn(*const u32, *const u32) -> u32 = transmute(find(c"_initterm_e"));
        let lock: extern "C" fn(u32) = transmute(find(c"_lock"));
        let unlock: extern "C" fn(u32) = transmute(find(c"_unlock"));
        LOCK.store(find(c"_lock"), SeqCst);
        UNLOCK.store(find(c"_unlock"), SeqCst);
        ERRNO.store(find(c"_errno"), SeqCst);
        let memory = malloc(4);
        check("malloc", !memory.is_null());
        memory.cast::<u32>().write(0x1234_5678);
        let memory = realloc(memory, 4000);
        check("realloc keeps", memory.cast::<u32>().read() == 0x1234_5678);
        let zeros = calloc(100, 10);
        check("calloc", (0..1000).all(|at| *zeros.add(at) == 0));
        // The compiler takes it as one that never fails, unless the result is hidden from it.
        check("calloc too much", core::hint::black_box(calloc(0x1_0000, 0x1_0000)).is_null());
        free(zeros);
        free(null_mut());
        check("realloc to nothing", realloc(memory, 0).is_null());
        let made = realloc(null_mut(), 8);
        check("realloc of nothing", !made.is_null());

        // Found by name: the names of these belong to the compiler.
        let set_memory: extern "C" fn(*mut u8, i32, u32) -> *mut u8 = transmute(find(c"memset"));
        let move_memory: extern "C" fn(*mut u8, *const u8, u32) -> *mut u8 = transmute(find(c"memmove"));
        let mut bytes = *b"abcdefgh";
        check("memset", set_memory(bytes.as_mut_ptr(), 0x17A, 3) == bytes.as_mut_ptr() && bytes == *b"zzzdefgh");
        move_memory(bytes.as_mut_ptr().add(1), bytes.as_ptr(), 6);
        check("memmove over itself", bytes == *b"zzzzdefh");
        check("memchr", memchr(bytes.as_ptr(), i32::from(b'e'), 8) == bytes.as_ptr().add(5));
        check("memchr not there", memchr(bytes.as_ptr(), i32::from(b'e'), 5).is_null());

        let table = [first as *const () as u32, 0, second as *const () as u32, first as *const () as u32];
        initterm(table.as_ptr(), table.as_ptr().add(4));
        check("initterm", CALLED.load(SeqCst) == 12);
        check("initterm_e", initterm_e(table.as_ptr(), table.as_ptr().add(4)) == 7 && CALLED.load(SeqCst) == 23);

        // A table of the functions that a DLL calls when it ends, which grows.
        let mut table_start = malloc(16) as u32;
        let mut table_end = table_start;
        check(
            "added",
            dll_on_exit(first as *const () as u32, &mut table_start, &mut table_end) == first as *const () as u32,
        );
        check(
            "added again",
            dll_on_exit(second as *const () as u32, &mut table_start, &mut table_end) == second as *const () as u32,
        );
        let table = table_start as *const u32;
        check(
            "the table",
            table_end == table_start + 8
                && *table == first as *const () as u32
                && *table.add(1) == second as *const () as u32,
        );

        // Taken twice by this thread, so the other one waits until it is freed twice.
        lock(8);
        lock(8);
        let other = CreateThread(0, 0, take_lock, 0, 0, null_mut());
        Sleep(50);
        unlock(8);
        Sleep(50);
        check("the other waits", LOCKED_BY_OTHER.load(SeqCst) == 0);
        unlock(8);
        check("then takes it", WaitForSingleObject(other, 5000) == 0 && LOCKED_BY_OTHER.load(SeqCst) == 1);
        lock(9);
        unlock(9);
        let mut names = [0u32; 2];
        clean_type_info_names(names.as_mut_ptr());

        let place = errno();
        place.write(34);
        check("errno", errno() == place && *place == 34);
        let other = CreateThread(0, 0, error_place, 0, 0, null_mut());
        let mut code = 0;
        check(
            "errno of another thread",
            WaitForSingleObject(other, 5000) == 0 && GetExitCodeThread(other, &mut code) != 0,
        );
        check("is another", code != 0 && code != place as u32);

        let file = fopen(b"c_library.exe\0".as_ptr(), b"rb\0".as_ptr());
        check("fopen", file != 0);
        let mut start = [0u8; 4];
        check("fread", fread(start.as_mut_ptr(), 2, 2, file) == 2 && start[..2] == *b"MZ");
        check("fseek", fseek(file, 0x3C, 0) == 0 && ftell(file) == 0x3C);
        check("fseek to the end", fseek(file, 0, 2) == 0 && ftell(file) > 0x400);
        check("whole elements", fseek(file, -3, 2) == 0 && fread(start.as_mut_ptr(), 2, 2, file) == 1);
        check("fseek before the start", fseek(file, -1, 0) != 0);
        check("fclose", fclose(file) == 0 && fclose(file) != 0);
        check("no such file", fopen(b"nothing.bin\0".as_ptr(), b"rb\0".as_ptr()) == 0);
        check("no writing", fopen(b"c_library.exe\0".as_ptr(), b"r+b\0".as_ptr()) == 0);
        check("no file", ftell(1234) == -1 && fread(start.as_mut_ptr(), 1, 1, 1234) == 0);

        // 2.5, -2.5 and 1.5.
        check("floor", x87(floor, [0, 0x4004_0000, 0]) == 0x4000_0000_0000_0000);
        check("ceil", x87(ceil, [0, 0xC004_0000, 0]) == 0xC000_0000_0000_0000);
        let [low, high] = halves(0x3FF8_0000_0000_0000);
        check("ldexp", x87(ldexp, [low, high, 3]) == 0x4028_0000_0000_0000);
        check(
            "sqrt",
            sse2(transmute(find(c"_libm_sse2_sqrt_precise")), 0x4030_0000_0000_0000, 0) == 0x4010_0000_0000_0000,
        );
        // Two to the tenth.
        check(
            "pow",
            sse2(transmute(find(c"_libm_sse2_pow_precise")), 0x4000_0000_0000_0000, 0x4024_0000_0000_0000)
                == 0x4090_0000_0000_0000,
        );
    }
    print(b"ok");
    finish(0)
}
