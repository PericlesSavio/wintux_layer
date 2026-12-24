//! The C library of Windows 98, as programs made with Visual C++ 6 use it. Numbers with a fraction are given by their
//! bits, since the program has no support for them.

#![no_std]
#![no_main]

mod windows;
use core::arch::{asm, naked_asm};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows::*;

#[link(name = "msvcrt", kind = "raw-dylib")]
unsafe extern "C" {
    #[link_name = "__CIpow"]
    fn _CIpow();
    #[link_name = "__ftol"]
    fn _ftol();
    #[link_name = "__itoa"]
    fn _itoa(value: i32, to: *mut u8, base: u32) -> *mut u8;
    #[link_name = "__setjmp3"]
    fn _setjmp3(place: *mut [u32; 16], count: u32) -> i32;
    #[link_name = "__strdup"]
    fn _strdup(text: *const u8) -> *mut u8;
    #[link_name = "__stricmp"]
    fn _stricmp(first: *const u8, second: *const u8) -> i32;
    #[link_name = "__strlwr"]
    fn _strlwr(text: *mut u8) -> *mut u8;
    fn atoi(text: *const u8) -> i32;
    fn fclose(file: u32) -> i32;
    fn fgetc(file: u32) -> i32;
    fn fopen(path: *const u8, mode: *const u8) -> u32;
    fn fprintf(file: u32, model: *const u8, ...) -> i32;
    fn fread(to: *mut u8, size: u32, count: u32, file: u32) -> u32;
    fn free(memory: *mut u8);
    fn frexp();
    fn fseek(file: u32, offset: i32, origin: u32) -> i32;
    fn ftell(file: u32) -> i32;
    fn fwrite(from: *const u8, size: u32, count: u32, file: u32) -> u32;
    fn gmtime(time: *const u32) -> *const [u32; 9];
    fn longjmp(place: *const [u32; 16], value: i32) -> !;
    fn pow();
    fn rand() -> u32;
    fn sprintf(to: *mut u8, model: *const u8, ...) -> i32;
    fn srand(start: u32);
    fn sscanf(text: *const u8, model: *const u8, ...) -> i32;
    fn strcat(to: *mut u8, from: *const u8) -> *mut u8;
    fn strchr(text: *const u8, character: i32) -> *const u8;
    fn strcmp(first: *const u8, second: *const u8) -> i32;
    fn strcpy(to: *mut u8, from: *const u8) -> *mut u8;
    fn strncpy(to: *mut u8, from: *const u8, size: u32) -> *mut u8;
    fn strrchr(text: *const u8, character: i32) -> *const u8;
    fn strtod();
}

const ONE_AND_HALF: u64 = 0x3FF8_0000_0000_0000;
const TWO: u64 = 0x4000_0000_0000_0000;
const THREE: u64 = 0x4008_0000_0000_0000;
const EIGHT: u64 = 0x4020_0000_0000_0000;

fn halves(value: u64) -> [u32; 2] {
    [value as u32, (value >> 32) as u32]
}

/// Calls a function that gives a number with a fraction, with the FPU of the program at 24 bits, as games leave it.
/// Two other values wait in the FPU, and must be there after.
fn x87(function: unsafe extern "C" fn(), arguments: [u32; 4]) -> u64 {
    // The result, what waited, and the controls of the FPU: less precision, and the usual one.
    let mut found = [0u32, 0, 0, 0, 0x007F, 0x037F];
    // SAFETY: the function takes four numbers at most, and leaves one more value in the FPU. All are taken here.
    unsafe {
        asm!(
            "fldcw [edi + 16]", "fld1", "fldpi",
            "push [{from} + 12]", "push [{from} + 8]", "push [{from} + 4]", "push [{from}]",
            "call {function}", "add esp, 16",
            "fstp qword ptr [edi]", "fistp dword ptr [edi + 8]", "fistp dword ptr [edi + 12]", "fldcw [edi + 20]",
            from = in(reg) arguments.as_ptr(),
            function = in(reg) function, in("edi") found.as_mut_ptr(),
            clobber_abi("C"),
        );
    }
    check("values that waited in the FPU", found[2..4] == [3, 1]);
    u64::from(found[1]) << 32 | u64::from(found[0])
}

/// `_CIpow` and `_ftol` take their values from the FPU.
fn from_fpu(first: u64, second: u64) -> (u64, i64) {
    let (mut result, mut low, mut high) = (0u64, 0u32, 0u32);
    // SAFETY: each function takes what was loaded for it.
    unsafe {
        asm!(
            "fld qword ptr [{first}]", "fld qword ptr [{second}]", "call {pow}", "fst qword ptr [edi]", "call {ftol}",
            first = in(reg) &raw const first, second = in(reg) &raw const second, pow = sym _CIpow,
            ftol = sym _ftol, in("edi") &raw mut result, out("eax") low, out("edx") high,
            out("st(0)") _, out("st(1)") _, out("st(2)") _, out("st(3)") _, out("st(4)") _, out("st(5)") _,
            out("st(6)") _, out("st(7)") _,
        );
    }
    (result, (u64::from(high) << 32 | u64::from(low)) as i64)
}

static PLACE: Shared = Shared(core::cell::UnsafeCell::new([0; 16]));
struct Shared(core::cell::UnsafeCell<[u32; 16]>);
// SAFETY: the program has one thread.
unsafe impl Sync for Shared {}
static JUMPS: AtomicU32 = AtomicU32::new(0);

extern "C" fn leave(value: i32) {
    JUMPS.fetch_add(1, Relaxed);
    // SAFETY: `jump_back` filled the place, and has not returned.
    unsafe { longjmp(PLACE.0.get(), value) }
}

/// Returns what `_setjmp3` gives the second time. Rust cannot call a function that returns twice.
#[unsafe(naked)]
extern "C" fn jump_back(value: i32) -> i32 {
    naked_asm!(
        "push 0",
        "lea eax, [{place}]",
        "push eax",
        "call {set}",
        "add esp, 8",
        "test eax, eax",
        "jnz 2f",
        "push [esp + 4]",
        "call {leave}",
        "2:",
        "ret",
        place = sym PLACE,
        set = sym set_jump,
        leave = sym leave,
    )
}

/// Goes to the function of the DLL with the same stack.
#[unsafe(naked)]
extern "C" fn set_jump() {
    naked_asm!("jmp {set}", set = sym _setjmp3)
}

/// The compiler calls it by itself, and does not take it from the DLL.
///
/// # Safety
/// As in C.
#[unsafe(no_mangle)]
unsafe extern "C" fn strlen(text: *const i8) -> usize {
    // SAFETY: the text ends with a zero.
    (0..).find(|&index| unsafe { text.add(index).read_volatile() } == 0).unwrap_or(0)
}

unsafe fn is_text(text: *const u8, expected: &[u8]) -> bool {
    // SAFETY: the texts of this program end with a zero.
    unsafe { strcmp(text, expected.as_ptr()) == 0 }
}

unsafe fn texts() {
    let mut place = [0xFFu8; 64];
    let to = place.as_mut_ptr();
    // SAFETY: every text ends with a zero and every place is large enough.
    unsafe {
        strcat(strcpy(to, b"Save\0".as_ptr()), b" Game\0".as_ptr());
        check("strcat", is_text(to, b"Save Game\0"));
        let address = GetProcAddress(GetModuleHandleA(c"msvcrt.dll".as_ptr()), c"strlen".as_ptr());
        let length: extern "C" fn(*const u8) -> u32 = core::mem::transmute(address);
        check("strlen", length(to) == 9);
        check("_strlwr", is_text(_strlwr(to), b"save game\0"));
        check("strchr", strchr(to, b'a'.into()) == to.add(1) && strrchr(to, b'a'.into()) == to.add(6));
        check("strchr of the end", strchr(to, 0) == to.add(9) && strchr(to, b'z'.into()).is_null());
        check("_stricmp", _stricmp(b"NOITU\0".as_ptr(), b"noitu\0".as_ptr()) == 0);
        check("strcmp", strcmp(b"a\0".as_ptr(), b"b\0".as_ptr()) < 0 && strcmp(b"b\0".as_ptr(), b"a\0".as_ptr()) > 0);
        place = [0xFF; 64];
        strncpy(to, b"ab\0".as_ptr(), 4);
        check("strncpy of a short text", place[..5] == [b'a', b'b', 0, 0, 0xFF]);
        strncpy(to, b"abcdef\0".as_ptr(), 3);
        check("strncpy of a long text", place[..4] == [b'a', b'b', b'c', 0]);
        let copy = _strdup(b"copy\0".as_ptr());
        check("_strdup", is_text(copy, b"copy\0"));
        free(copy);
        check("_itoa", is_text(_itoa(-42, to, 10), b"-42\0") && is_text(_itoa(-1, to, 16), b"ffffffff\0"));
        check("atoi", atoi(b" -12x\0".as_ptr()) == -12 && atoi(b"x\0".as_ptr()) == 0);

        let [low, high] = halves(ONE_AND_HALF);
        let length = sprintf(to, b"%s %03d|%5.2f|%g|%-4u|%+d\0".as_ptr(), c"L".as_ptr(), 7, low, high, low, high, 5, 6);
        check("sprintf", length == 23 && is_text(to, b"L 007| 1.50|1.5|5   |+6\0"));
        let (mut number, mut word, mut real) = (0, [0u8; 8], 0u64);
        let read = sscanf(
            b"level 3 0.0 1.5\0".as_ptr(),
            b"%s %d %*f %lf\0".as_ptr(),
            word.as_mut_ptr(),
            &raw mut number,
            &raw mut real,
        );
        check("sscanf", read == 3 && word[..6] == *b"level\0" && number == 3 && real == ONE_AND_HALF);
        let time = *gmtime(&951_782_400);
        check("gmtime", time == [0, 0, 0, 29, 1, 100, 2, 59, 0]);
    }
}

unsafe fn numbers() {
    let ([low2, high2], [low3, high3]) = (halves(TWO), halves(THREE));
    // SAFETY: the functions receive what they declare.
    unsafe {
        check("pow", x87(pow, [low2, high2, low3, high3]) == EIGHT);
        let mut power = 0u32;
        let half = x87(frexp, [low3, high3, &raw mut power as u32, 0]);
        check("frexp", half == 0x3FE8_0000_0000_0000 && power == 2);
        let (text, mut end) = (b"1.5e0;\0", 0u32);
        check("strtod", x87(strtod, [text.as_ptr() as u32, &raw mut end as u32, 0, 0]) == ONE_AND_HALF);
        check("the end of the number", end == text.as_ptr() as u32 + 5);
        check("_CIpow and _ftol", from_fpu(TWO, THREE) == (EIGHT, 8));
        // The square root of 3 rounded to zero, and of a negative exponent.
        check("_ftol rounds to zero", from_fpu(THREE, 0xBFE0_0000_0000_0000).1 == 0);
        let address = GetProcAddress(GetModuleHandleA(c"msvcrt.dll".as_ptr()), c"_adjust_fdiv".as_ptr());
        check("_adjust_fdiv", address != 0 && *(address as *const u32) == 0);
        srand(1);
        check("rand", [rand(), rand(), rand()] == [41, 18467, 6334]);
        check("longjmp", jump_back(5) == 5 && jump_back(0) == 1 && JUMPS.load(Relaxed) == 2);
    }
}

unsafe fn files() {
    let path = b"scores.txt\0".as_ptr();
    let mut place = [0u8; 32];
    let to = place.as_mut_ptr();
    // SAFETY: every text ends with a zero and the place is large enough.
    unsafe {
        check("no file", fopen(path, b"r\0".as_ptr()) == 0);
        let file = fopen(path, b"w\0".as_ptr());
        check("fprintf", fprintf(file, b"%d\n\0".as_ptr(), 12) == 3);
        check("fwrite", fwrite(b"ab\n".as_ptr(), 1, 3, file) == 3 && fclose(file) == 0);
        // Each line ends with two characters in the file.
        let file = fopen(path, b"rb\0".as_ptr());
        check("lines in the file", fread(to, 1, 32, file) == 8 && place[..8] == *b"12\r\nab\r\n");
        fclose(file);
        let file = fopen(path, b"r\0".as_ptr());
        check("lines in the program", fread(to, 1, 32, file) == 6 && place[..6] == *b"12\nab\n");
        check("the end", fgetc(file) == -1 && fseek(file, 2, 0) == 0 && fgetc(file) == 10 && ftell(file) == 4);
        fclose(file);
        let file = fopen(path, b"ab\0".as_ptr());
        check("more at the end", fwrite(b"!".as_ptr(), 1, 1, file) == 1 && fclose(file) == 0);
        let file = fopen(path, b"r+b\0".as_ptr());
        check("both ways", fseek(file, -1, 2) == 0 && fgetc(file) == b'!'.into() && fwrite(to, 1, 1, file) == 1);
        check("size", ftell(file) == 10 && fclose(file) == 0);
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: each part gives valid values to the functions.
    unsafe {
        texts();
        numbers();
        files();
    }
    print(b"ok");
    finish(0)
}
