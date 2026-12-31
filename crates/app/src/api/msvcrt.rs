//! `msvcrt.dll`: the C library of Windows 98, which programs made with Visual C++ 6 use. What it shares with the later
//! ones is in `msvcr120.rs`. It uses the "C" locale, where only the letters of English have two cases.

mod mingw;
mod windows;

use std::cmp::Ordering as Order;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use wintux_core::format::{self, Values};
use wintux_core::{calendar, scan, text};

use crate::api::crtdll::{qsort, read_text, strstr, tolower, toupper};
use crate::api::kernel32::system;
use crate::api::kernel32::time::SECONDS_FROM_1601_TO_1970;
use crate::api::msvcr120::{
    self, calloc, dll_on_exit, errno, exit, fclose, fopen, fread, free, fseek, ftell, fwrite, initterm, malloc, memchr,
    memmove, memset, realloc,
};
use crate::api::{Export, export_c, export_data};
use crate::clock;
use crate::guest::Address;
use crate::thread::with_whole_precision;
use crate::{linux, report, state};

pub fn exports() -> Vec<Export> {
    let mut all = vec![
        export_c("??2@YAPAXI@Z", malloc as extern "C" fn(_) -> _),
        export_c("??3@YAXPAX@Z", free as extern "C" fn(_)),
        export_c("_CIpow", ci_pow as extern "C" fn()),
        export_c("__CxxFrameHandler", cxx_frame_handler as extern "C" fn(_, _, _, _) -> _),
        export_c("__dllonexit", dll_on_exit as extern "C" fn(_, _, _) -> _),
        export_data("_adjust_fdiv", data().no_defect),
        export_c("_ftol", ftol as extern "C" fn()),
        export_c("_initterm", initterm as extern "C" fn(_, _)),
        export_data("__mb_cur_max", data().bytes_of_a_character),
        export_c("_errno", errno as extern "C" fn() -> _),
        export_c("_isctype", is_of_kind as extern "C" fn(_, _) -> _),
        export_data("_pctype", data().kinds),
        export_c("_vsnprintf", print_some as extern "C" fn(_, _, _, _) -> _),
        export_data("_iob", data().streams),
        export_c("_isnan", is_nan as extern "C" fn(_) -> _),
        export_c("_itoa", itoa as extern "C" fn(_, _, _) -> _),
        export_c("_onexit", on_exit as extern "C" fn(_) -> _),
        export_c("_setjmp3", setjmp as extern "C" fn(_, _)),
        export_c("_strdup", strdup as extern "C" fn(_) -> _),
        export_c("_stricmp", stricmp as extern "C" fn(_, _) -> _),
        export_c("_strlwr", strlwr as extern "C" fn(_) -> _),
        export_c("_strnicmp", strnicmp as extern "C" fn(_, _, _) -> _),
        export_c("abort", abort as extern "C" fn()),
        export_c("calloc", calloc as extern "C" fn(_, _) -> _),
        export_c("clock", time as extern "C" fn() -> _),
        export_c("exit", exit as extern "C" fn(_)),
        export_c("fclose", fclose as extern "C" fn(_) -> _),
        export_c("ferror", ferror as extern "C" fn(_) -> _),
        export_c("fflush", fflush as extern "C" fn(_) -> _),
        export_c("fgetc", fgetc as extern "C" fn(_) -> _),
        export_c("fopen", fopen as extern "C" fn(_, _) -> _),
        export_c("fprintf", fprintf as extern "C" fn(_, _) -> _),
        export_c("fread", fread as extern "C" fn(_, _, _, _) -> _),
        export_c("free", free as extern "C" fn(_)),
        export_c("fseek", fseek as extern "C" fn(_, _, _) -> _),
        export_c("ftell", ftell as extern "C" fn(_) -> _),
        export_c("fwrite", fwrite as extern "C" fn(_, _, _, _) -> _),
        export_c("getenv", getenv as extern "C" fn(_) -> _),
        export_c("gmtime", gmtime as extern "C" fn(_) -> _),
        export_c("localtime", localtime as extern "C" fn(_) -> _),
        export_c("longjmp", longjmp as extern "C" fn(_, _)),
        export_c("malloc", malloc as extern "C" fn(_) -> _),
        export_c("memchr", memchr as extern "C" fn(_, _, _) -> _),
        export_c("memcmp", memcmp as extern "C" fn(_, _, _) -> _),
        export_c("memcpy", memmove as extern "C" fn(_, _, _) -> _),
        export_c("memmove", memmove as extern "C" fn(_, _, _) -> _),
        export_c("memset", memset as extern "C" fn(_, _, _) -> _),
        export_c("mktime", mktime as extern "C" fn(_) -> _),
        export_c("printf", printf as extern "C" fn(_) -> _),
        export_c("qsort", qsort as extern "C" fn(_, _, _, _)),
        export_c("rand", rand as extern "C" fn() -> _),
        export_c("realloc", realloc as extern "C" fn(_, _) -> _),
        export_c("sprintf", sprintf as extern "C" fn(_, _) -> _),
        export_c("srand", srand as extern "C" fn(_)),
        export_c("sscanf", sscanf as extern "C" fn(_, _) -> _),
        export_c("strcat", strcat as extern "C" fn(_, _) -> _),
        export_c("strchr", strchr as extern "C" fn(_, _) -> _),
        export_c("strcmp", strcmp as extern "C" fn(_, _) -> _),
        export_c("strcpy", strcpy as extern "C" fn(_, _) -> _),
        export_c("strlen", strlen as extern "C" fn(_) -> _),
        export_c("strncmp", strncmp as extern "C" fn(_, _, _) -> _),
        export_c("strncpy", strncpy as extern "C" fn(_, _, _) -> _),
        export_c("strrchr", strrchr as extern "C" fn(_, _) -> _),
        export_c("strpbrk", strpbrk as extern "C" fn(_, _) -> _),
        export_c("strstr", strstr as extern "C" fn(_, _) -> _),
        export_c("strtod", strtod as extern "C" fn(_, _) -> _),
        export_c("strtol", strtol as extern "C" fn(_, _, _) -> _),
        export_c("strtoul", strtoul as extern "C" fn(_, _, _) -> _),
        export_c("vsprintf", print_to_text as extern "C" fn(_, _, _) -> _),
        export_c("wcslen", wcslen as extern "C" fn(_) -> _),
        export_c("wcstombs", wide_to_bytes as extern "C" fn(_, _, _) -> _),
        export_c("tolower", tolower as extern "C" fn(_) -> _),
        export_c("toupper", toupper as extern "C" fn(_) -> _),
    ];
    all.extend(numbers());
    all.extend(mingw::exports());
    all.extend(windows::exports());
    all
}

fn numbers() -> Vec<Export> {
    vec![
        export_c("abs", abs as extern "C" fn(_) -> _),
        export_c("acos", acos as extern "C" fn(_) -> _),
        export_c("asin", asin as extern "C" fn(_) -> _),
        export_c("atan", atan as extern "C" fn(_) -> _),
        export_c("atof", atof as extern "C" fn(_) -> _),
        export_c("atoi", atoi as extern "C" fn(_) -> _),
        export_c("atol", atoi as extern "C" fn(_) -> _),
        export_c("ceil", ceil as extern "C" fn(_) -> _),
        export_c("cos", cos as extern "C" fn(_) -> _),
        export_c("exp", exp as extern "C" fn(_) -> _),
        export_c("fabs", fabs as extern "C" fn(_) -> _),
        export_c("floor", floor as extern "C" fn(_) -> _),
        export_c("fmod", rest_of_division as extern "C" fn(_, _) -> _),
        export_c("frexp", frexp as extern "C" fn(_, _) -> _),
        export_c("labs", abs as extern "C" fn(_) -> _),
        export_c("ldexp", ldexp as extern "C" fn(_, _) -> _),
        export_c("log", log as extern "C" fn(_) -> _),
        export_c("log10", log10 as extern "C" fn(_) -> _),
        export_c("pow", pow as extern "C" fn(_, _) -> _),
        export_c("sin", sin as extern "C" fn(_) -> _),
        export_c("sqrt", sqrt as extern "C" fn(_) -> _),
    ]
}

const NULL: Address = Address(0);

/// What programs read from the library by its address, and not by a function.
struct Data {
    /// Whether the processor has the defect of the first Pentiums in divisions: zero.
    no_defect: u32,
    /// The three `FILE` of 32 bytes for the input, the output and the errors.
    streams: u32,
    /// How many bytes the largest character has: one.
    bytes_of_a_character: u32,
    /// The address of the list with the kinds of each character.
    kinds: u32,
}

/// The kinds that a character is of, in the "C" locale: `_UPPER`, `_LOWER`, `_DIGIT`, `_SPACE`, `_PUNCT`, `_CONTROL`,
/// `_BLANK` and `_HEX`.
fn kinds_of(byte: u8) -> u16 {
    let kinds = [
        byte.is_ascii_uppercase(),
        byte.is_ascii_lowercase(),
        byte.is_ascii_digit(),
        matches!(byte, 9..=13 | b' '),
        byte.is_ascii_punctuation(),
        byte.is_ascii_control(),
        byte == b' ',
        byte.is_ascii_hexdigit(),
    ];
    (0..).zip(kinds).map(|(bit, is_it)| u16::from(is_it) << bit).sum()
}

extern "C" fn is_of_kind(character: i32, kinds: u32) -> u32 {
    u8::try_from(character).map_or(0, |byte| u32::from(kinds_of(byte)) & kinds)
}

fn data() -> &'static Data {
    static DATA: OnceLock<Data> = OnceLock::new();
    const STREAMS_SIZE: u32 = 96;
    DATA.get_or_init(|| {
        // With `--check` no program runs, and only the names matter.
        const LIST: u32 = 4 + STREAMS_SIZE + 8;
        const SIZE: u32 = LIST + 257 * 2;
        let block = if state::try_get().is_some() { calloc(1, SIZE).0 } else { 0 };
        if block != 0 {
            // The list starts with the end of a file, which is minus one and of no kind.
            let list: Vec<u8> = (0..=u8::MAX).flat_map(|byte| kinds_of(byte).to_le_bytes()).collect();
            // It was just taken.
            let _ = Address(block + LIST + 2).write(&list);
            let _ = Address(block + LIST - 8).write_numbers(&[1, block + LIST + 2]);
        }
        let numbers = block + LIST - 8;
        Data { no_defect: block, streams: block + 4, bytes_of_a_character: numbers, kinds: numbers + 4 }
    })
}

// The mathematics. The values are received as whole numbers, so that nothing is in the FPU before its state is kept.

/// Calculates with all the precision, whatever the program chose.
fn calculate(action: impl FnOnce() -> f64) -> f64 {
    f64::from_bits(with_whole_precision(|| action().to_bits()))
}

macro_rules! of_one_value {
    ($($name:ident => $method:ident),*) => {$(
        extern "C" fn $name(value: u64) -> f64 {
            calculate(|| f64::from_bits(value).$method())
        }
    )*};
}
of_one_value!(
    acos => acos, asin => asin, atan => atan, ceil => ceil, cos => cos, exp => exp, fabs => abs, floor => floor, log => ln,
    log10 => log10, sin => sin, sqrt => sqrt
);

extern "C" fn is_nan(value: u64) -> i32 {
    f64::from_bits(value).is_nan().into()
}

extern "C" fn pow(base: u64, exponent: u64) -> f64 {
    calculate(|| f64::from_bits(base).powf(f64::from_bits(exponent)))
}

/// With the sign of the first one.
extern "C" fn rest_of_division(value: u64, by: u64) -> f64 {
    calculate(|| f64::from_bits(value) % f64::from_bits(by))
}

extern "C" fn ldexp(value: u64, exponent: i32) -> f64 {
    calculate(|| f64::from_bits(value) * 2_f64.powi(exponent))
}

/// Splits a number in a part from a half to one, which it returns, and a power of two.
extern "C" fn frexp(value: u64, exponent: Address) -> f64 {
    const BITS: u64 = 0x7FF << 52;
    const HALF: u64 = 1022 << 52;
    let number = f64::from_bits(value);
    let is_whole = number == 0.0 || !number.is_finite();
    // The smallest numbers have no exponent of their own until they grow.
    let (bits, less) =
        if value & BITS == 0 { (calculate(|| number * 2_f64.powi(64)).to_bits(), 64) } else { (value, 0) };
    let power = if is_whole { 0 } else { i32::try_from((bits & BITS) >> 52).unwrap_or(0) - 1022 - less };
    // C has no way to fail.
    let _ = exponent.write_u32(power.cast_unsigned());
    if is_whole { number } else { f64::from_bits(bits & !BITS | HALF) }
}

extern "C" fn abs(value: i32) -> i32 {
    value.wrapping_abs()
}

/// `pow` for values that are already in the FPU: the exponent on the top, and the base under it.
#[unsafe(naked)]
extern "C" fn ci_pow() {
    core::arch::naked_asm!(
        "sub esp, 16",
        "fstp qword ptr [esp + 8]",
        "fstp qword ptr [esp]",
        "call {pow}",
        "add esp, 16",
        "ret",
        pow = sym pow,
    );
}

/// Takes a value from the FPU and gives its whole part, in 64 bits. Only `eax` and `edx` change.
#[unsafe(naked)]
extern "C" fn ftol() {
    core::arch::naked_asm!(
        "sub esp, 12",
        "fnstcw [esp]",
        "movzx eax, word ptr [esp]",
        // Rounds to zero.
        "or eax, 0x0C00",
        "mov [esp + 2], ax",
        "fldcw [esp + 2]",
        "fistp qword ptr [esp + 4]",
        "fldcw [esp]",
        "mov eax, [esp + 4]",
        "mov edx, [esp + 8]",
        "add esp, 12",
        "ret",
    );
}

/// The state of the numbers by chance, which each program starts at the same place.
static CHANCE: AtomicU32 = AtomicU32::new(1);

extern "C" fn srand(start: u32) {
    CHANCE.store(start, Ordering::Relaxed);
}

/// The same sequence as in Windows: some programs count on it.
extern "C" fn rand() -> u32 {
    let next = CHANCE.load(Ordering::Relaxed).wrapping_mul(214_013).wrapping_add(2_531_011);
    CHANCE.store(next, Ordering::Relaxed);
    next >> 16 & 0x7FFF
}

// Leaving functions from inside others.

/// Keeps where the program is, for `longjmp` to come back: `ebp`, `ebx`, `edi`, `esi`, `esp`, `eip`, the list of
/// handlers and the level of the last one.
#[unsafe(naked)]
pub(super) extern "C" fn setjmp(_place: Address, _count: u32) {
    core::arch::naked_asm!(
        "mov edx, [esp + 4]",
        "mov [edx], ebp",
        "mov [edx + 4], ebx",
        "mov [edx + 8], edi",
        "mov [edx + 12], esi",
        "mov [edx + 16], esp",
        "mov eax, [esp]",
        "mov [edx + 20], eax",
        "mov eax, fs:[0]",
        "mov [edx + 24], eax",
        "xor eax, eax",
        "ret",
    );
}

/// Goes back to where `_setjmp3` was called, which returns again, now with this value. The handlers of the functions
/// that are left are taken from the list, and not told.
#[unsafe(naked)]
extern "C" fn longjmp(_place: Address, _value: u32) {
    core::arch::naked_asm!(
        "mov edx, [esp + 4]",
        "mov eax, [esp + 8]",
        // Zero would look like the first return.
        "cmp eax, 1",
        "adc eax, 0",
        "mov ecx, [edx + 24]",
        "mov fs:[0], ecx",
        "mov ebp, [edx]",
        "mov ebx, [edx + 4]",
        "mov edi, [edx + 8]",
        "mov esi, [edx + 12]",
        "mov esp, [edx + 16]",
        "mov ecx, [edx + 20]",
        "mov [esp], ecx",
        "ret",
    );
}

/// The handler of the functions of C++. It passes every exception on, to the handlers of who called them: a `catch`
/// is never used.
extern "C" fn cxx_frame_handler(record: Address, _frame: u32, _context: u32, _other: u32) -> u32 {
    const CONTINUE_SEARCH: u32 = 1;
    const CXX_EXCEPTION: u32 = 0xE06D_7363;
    if record.read_u32() == Ok(CXX_EXCEPTION) {
        state::get().report.add_not_found("msvcrt.dll: a `catch` of C++".to_owned());
    }
    CONTINUE_SEARCH
}

extern "C" fn abort() {
    const ABORTED: u32 = 3;
    report::fail("the program gave up (abort)");
    report::end(ABORTED)
}

/// The functions to call at the end are not called: Windows takes back all that they would give back.
extern "C" fn on_exit(function: u32) -> u32 {
    function
}

/// Milliseconds since the start.
extern "C" fn time() -> u32 {
    clock::milliseconds()
}

/// `struct tm`, in a place of the library, for seconds since 1970.
fn write_parts(seconds: i64) -> Address {
    static PLACE: OnceLock<u32> = OnceLock::new();
    const SIZE: u32 = 36;
    let place = Address(*PLACE.get_or_init(|| malloc(SIZE).0));
    if place.write_numbers(&calendar::parts(seconds)).is_ok() { place } else { NULL }
}

extern "C" fn gmtime(from: Address) -> Address {
    from.read_u32().map_or(NULL, |seconds| write_parts(seconds.into()))
}

/// How far the clock of the user is from the universal time.
fn seconds_east(seconds: u32) -> i32 {
    linux::local_date(seconds.into()).map_or(0, |date| date.seconds_east)
}

/// The same as `gmtime`, in the time of the user.
extern "C" fn localtime(from: Address) -> Address {
    from.read_u32().map_or(NULL, |seconds| write_parts(i64::from(seconds) + i64::from(seconds_east(seconds))))
}

/// The seconds since 1970 of a `struct tm` in the time of the user, or minus one. Its days of the week and of the year
/// are written.
extern "C" fn mktime(place: Address) -> i32 {
    let convert = || {
        let [second, minute, hour, day, month, year] = place.read_numbers::<6>().ok()?;
        let [year, month] = [year.checked_add(1900)?, month.checked_add(1)?];
        let fields = [year, month, 0, day, hour, minute, second].map(u16::try_from);
        let [Ok(a), Ok(b), Ok(c), Ok(d), Ok(e), Ok(f), Ok(g)] = fields else { return None };
        let since_1601 = calendar::seconds_since_1601([a, b, c, d, e, f, g])?;
        let local = u32::try_from(since_1601.checked_sub(SECONDS_FROM_1601_TO_1970)?).ok()?;
        place.write_numbers(&calendar::parts(local.into())).ok()?;
        i32::try_from(local.checked_add_signed(-seconds_east(local))?).ok()
    };
    convert().unwrap_or(-1)
}

/// The value of a variable, in a place that stays the same for each one. Null when it does not exist.
extern "C" fn getenv(name: Address) -> Address {
    static PLACES: Mutex<BTreeMap<Vec<u8>, u32>> = Mutex::new(BTreeMap::new());
    let Some(name) = read_text(name) else { return NULL };
    let Some(value) = system::environment_variable(&name) else { return NULL };
    let mut places = PLACES.lock().unwrap_or_else(PoisonError::into_inner);
    let old = places.get(&name).copied().unwrap_or(0);
    let place = realloc(Address(old), u32::try_from(value.len() + 1).unwrap_or(0));
    places.insert(name, place.0);
    if place == NULL { NULL } else { write_text(place, value) }
}

// Texts.

extern "C" fn strlen(text: Address) -> u32 {
    read_text(text).and_then(|text| u32::try_from(text.len()).ok()).unwrap_or(0)
}

/// Writes a text with its final zero.
fn write_text(to: Address, mut text: Vec<u8>) -> Address {
    text.push(0);
    // C has no way to fail: a wrong address would have crashed the program in Windows.
    let _ = to.write(&text);
    to
}

extern "C" fn strcpy(to: Address, from: Address) -> Address {
    write_text(to, read_text(from).unwrap_or_default())
}

extern "C" fn strcat(to: Address, from: Address) -> Address {
    if let Ok(end) = to.after(strlen(to)) {
        strcpy(end, from);
    }
    to
}

/// Writes exactly this many bytes: zeros after a short text, and no zero after a long one.
extern "C" fn strncpy(to: Address, from: Address, size: u32) -> Address {
    let mut text = from.read_text(size).ok().flatten().unwrap_or_else(|| {
        let mut all = vec![0; size as usize];
        let _ = from.read(&mut all);
        all
    });
    text.resize(size as usize, 0);
    let _ = to.write(&text);
    to
}

extern "C" fn strdup(text: Address) -> Address {
    let Some(copy) = read_text(text) else { return NULL };
    let place = malloc(strlen(text) + 1);
    if place == NULL { NULL } else { write_text(place, copy) }
}

extern "C" fn strlwr(to: Address) -> Address {
    if let Some(mut text) = read_text(to) {
        text.make_ascii_lowercase();
        let _ = to.write(&text);
    }
    to
}

fn as_number(order: Order) -> i32 {
    match order {
        Order::Less => -1,
        Order::Equal => 0,
        Order::Greater => 1,
    }
}

/// Compares two texts, up to a size, after changing each byte.
fn compare(first: Address, second: Address, size: u32, change: fn(&u8) -> u8) -> i32 {
    let read = |from| {
        let mut text = read_text(from).unwrap_or_default();
        text.truncate(size as usize);
        text
    };
    as_number(read(first).iter().map(change).cmp(read(second).iter().map(change)))
}

extern "C" fn strcmp(first: Address, second: Address) -> i32 {
    compare(first, second, u32::MAX, u8::clone)
}

extern "C" fn strncmp(first: Address, second: Address, size: u32) -> i32 {
    compare(first, second, size, u8::clone)
}

extern "C" fn stricmp(first: Address, second: Address) -> i32 {
    compare(first, second, u32::MAX, u8::to_ascii_lowercase)
}

extern "C" fn strnicmp(first: Address, second: Address, size: u32) -> i32 {
    compare(first, second, size, u8::to_ascii_lowercase)
}

extern "C" fn memcmp(first: Address, second: Address, size: u32) -> i32 {
    let (mut one, mut other) = (vec![0; size as usize], vec![0; size as usize]);
    let _ = first.read(&mut one).and_then(|()| second.read(&mut other));
    as_number(one.cmp(&other))
}

/// Where a character is in a text. The final zero is part of it.
fn find(text: Address, choose: impl FnOnce(&[u8]) -> Option<usize>) -> Address {
    let Some(mut bytes) = read_text(text) else { return NULL };
    bytes.push(0);
    choose(&bytes).and_then(|at| text.after(u32::try_from(at).ok()?).ok()).unwrap_or(NULL)
}

extern "C" fn strchr(text: Address, character: i32) -> Address {
    find(text, |bytes| bytes.iter().position(|&byte| byte == character.to_le_bytes()[0]))
}

extern "C" fn strrchr(text: Address, character: i32) -> Address {
    find(text, |bytes| bytes.iter().rposition(|&byte| byte == character.to_le_bytes()[0]))
}

/// The first character of a text that is one of these, or null.
extern "C" fn strpbrk(text: Address, wanted: Address) -> Address {
    let Some(wanted) = read_text(wanted) else { return NULL };
    find(text, |bytes| bytes.iter().position(|byte| wanted.contains(byte)))
}

/// How many characters of 16 bits a text has, without its final zero.
extern "C" fn wcslen(text: Address) -> u32 {
    let mut unit = [0; 2];
    let is_character = |&at: &u32| text.after(at * 2).and_then(|place| place.read(&mut unit)).is_ok() && unit != [0; 2];
    u32::try_from((0..u32::MAX / 2).take_while(is_character).count()).unwrap_or(0)
}

extern "C" fn itoa(value: i32, to: Address, base: u32) -> Address {
    let (rest, is_negative) =
        if base == 10 { (value.unsigned_abs(), value < 0) } else { (value.cast_unsigned(), false) };
    write_digits(rest, is_negative, to, base)
}

fn write_digits(mut rest: u32, is_negative: bool, to: Address, base: u32) -> Address {
    let mut digits = Vec::new();
    while (2..=36).contains(&base) && (rest > 0 || digits.is_empty()) {
        digits.extend(char::from_digit(rest % base, base).map(|digit| digit as u8));
        rest /= base;
    }
    digits.extend(is_negative.then_some(b'-'));
    digits.reverse();
    write_text(to, digits)
}

extern "C" fn atoi(text: Address) -> i32 {
    // What does not fit goes around, as in Windows.
    read_text(text).and_then(|text| scan::whole(&text, 10)).map_or(0, |(value, _)| {
        let [a, b, c, d, ..] = value.to_le_bytes();
        i32::from_le_bytes([a, b, c, d])
    })
}

/// Reads the number of `strtol` and `strtoul`, tells where it ends, and gives it without its sign.
fn read_whole(text: Address, end: Address, base: u32) -> (u64, bool) {
    let is_base = base == 0 || (2..=36).contains(&base);
    let found = read_text(text).filter(|_| is_base).and_then(|text| scan::whole_without_sign(&text, base));
    let (value, is_negative, size) = found.unwrap_or((0, false, 0));
    if end != NULL {
        let _ = end.write_u32(text.0.wrapping_add(u32::try_from(size).unwrap_or(0)));
    }
    (value, is_negative)
}

/// The nearest number, for one that does not fit.
fn out_of_range(nearest: u32) -> u32 {
    const ERANGE: u32 = 34;
    let _ = errno().write_u32(ERANGE);
    nearest
}

extern "C" fn strtol(text: Address, end: Address, base: u32) -> u32 {
    let (value, is_negative) = read_whole(text, end, base);
    let limit = if is_negative { i32::MIN } else { i32::MAX }.unsigned_abs();
    let value = u32::try_from(value).ok().filter(|&value| value <= limit).unwrap_or_else(|| out_of_range(limit));
    if is_negative { value.wrapping_neg() } else { value }
}

/// A negative number goes around.
extern "C" fn strtoul(text: Address, end: Address, base: u32) -> u32 {
    let (value, is_negative) = read_whole(text, end, base);
    match u32::try_from(value) {
        Ok(value) if is_negative => value.wrapping_neg(),
        Ok(value) => value,
        Err(_) => out_of_range(u32::MAX),
    }
}

extern "C" fn atof(text: Address) -> f64 {
    strtod(text, NULL)
}

/// Reads a number at the start of a text, and tells where it ends.
extern "C" fn strtod(text: Address, end: Address) -> f64 {
    let bits = with_whole_precision(|| {
        let (value, size) = read_text(text).and_then(|text| scan::real(&text)).unwrap_or((0.0, 0));
        if end != NULL {
            let _ = end.write_u32(text.0.wrapping_add(u32::try_from(size).unwrap_or(0)));
        }
        value.to_bits()
    });
    f64::from_bits(bits)
}

/// The values, one after the other in the stack of the program.
pub(super) struct Stack {
    pub next: Address,
}

impl Values for Stack {
    fn number(&mut self) -> Option<u32> {
        let number = self.next.read_u32().ok()?;
        self.next = self.next.after(4).ok()?;
        Some(number)
    }

    fn text(&mut self) -> Option<Vec<u8>> {
        read_text(Address(self.number()?))
    }

    fn real(&mut self) -> Option<f64> {
        let (low, high) = (self.number()?, self.number()?);
        Some(f64::from_bits(u64::from(high) << 32 | u64::from(low)))
    }
}

fn fill(function: &str, model: Address, values: Address) -> Vec<u8> {
    let model = read_text(model).unwrap_or_default();
    with_whole_precision(|| format::fill(&model, &mut Stack { next: values }, usize::MAX)).unwrap_or_else(|field| {
        state::get().report.add_not_found(format!("msvcrt.dll: {function}, the field \"{field}\""));
        Vec::new()
    })
}

/// The values come after the two first arguments, as many as the model says. Rust cannot declare such a function, so
/// these only find where they are.
macro_rules! with_values {
    ($($name:ident => $function:ident),*) => {$(
        #[unsafe(naked)]
        extern "C" fn $name(_first: Address, _model: Address) -> i32 {
            core::arch::naked_asm!(
                "lea eax, [esp + 12]",
                "push eax",
                "push [esp + 12]",
                "push [esp + 12]",
                "call {function}",
                "add esp, 12",
                "ret",
                function = sym $function,
            )
        }
    )*};
}
with_values!(sprintf => print_to_text, fprintf => print_to_file, sscanf => scan_text);

fn length(text: &[u8]) -> i32 {
    i32::try_from(text.len()).unwrap_or(0)
}

extern "C" fn print_to_text(to: Address, model: Address, values: Address) -> i32 {
    let text = fill("sprintf", model, values);
    let length = length(&text);
    write_text(to, text);
    length
}

extern "C" fn print_to_file(file: Address, model: Address, values: Address) -> i32 {
    let text = fill("fprintf", model, values);
    if (data().streams..data().streams + 96).contains(&file.0) {
        state::get().report.add_message(&String::from_utf8_lossy(&text));
    } else if !msvcr120::write_bytes(file, &text) {
        return -1;
    }
    length(&text)
}

/// The values come after the model. Rust cannot declare such a function, as above.
#[unsafe(naked)]
extern "C" fn printf(_model: Address) -> i32 {
    core::arch::naked_asm!(
        "lea eax, [esp + 8]",
        "push eax",
        "push [esp + 8]",
        "call {function}",
        "add esp, 8",
        "ret",
        function = sym print_to_console,
    )
}

/// What a game writes in the console, which it does not have, is told in the report.
extern "C" fn print_to_console(model: Address, values: Address) -> i32 {
    let text = fill("printf", model, values);
    state::get().report.add_message(&String::from_utf8_lossy(&text));
    length(&text)
}

/// Writes at most this many characters, and the zero only when there is room. Minus one when the text is cut.
extern "C" fn print_some(to: Address, size: u32, model: Address, values: Address) -> i32 {
    let mut text = fill("_vsnprintf", model, values);
    let length = length(&text);
    let room = size as usize;
    let is_cut = text.len() > room;
    if text.len() < room {
        text.push(0);
    }
    text.truncate(room);
    let _ = to.write(&text);
    if is_cut { -1 } else { length }
}

/// Characters of 16 bits as the ones of 8, up to a size. Without a place, only tells how many.
extern "C" fn wide_to_bytes(to: Address, from: Address, size: u32) -> i32 {
    const FAILED: i32 = -1;
    let Ok(text) = from.read_wide_text() else { return FAILED };
    let Some(mut bytes) = text::encode(&text) else { return FAILED };
    if to == NULL {
        return length(&bytes);
    }
    bytes.truncate(size as usize);
    let written = length(&bytes);
    if bytes.len() < size as usize {
        bytes.push(0);
    }
    let _ = to.write(&bytes);
    written
}

/// Reads values from a text by a model, each to the address that comes in the stack. Returns how many.
extern "C" fn scan_text(text: Address, model: Address, values: Address) -> i32 {
    let (Some(text), Some(model)) = (read_text(text), read_text(model)) else { return -1 };
    let mut places = Stack { next: values };
    let found = with_whole_precision(|| scan::scan(&text, &model));
    let found = found.unwrap_or_else(|field| {
        state::get().report.add_not_found(format!("msvcrt.dll: sscanf, the field \"{field}\""));
        Vec::new()
    });
    for value in &found {
        let Some(place) = places.number() else { return -1 };
        let _ = Address(place).write(value);
    }
    if found.is_empty() && text.is_empty() { -1 } else { i32::try_from(found.len()).unwrap_or(0) }
}

/// A reading or a writing that goes wrong tells it at once.
extern "C" fn ferror(_file: Address) -> i32 {
    0
}

/// Nothing waits to be written.
extern "C" fn fflush(_file: Address) -> i32 {
    0
}

extern "C" fn fgetc(file: Address) -> i32 {
    msvcr120::read_byte(file).map_or(-1, i32::from)
}
