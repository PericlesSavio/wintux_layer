//! `msvcr120.dll`: the C library of Visual C++ 2013, which Windows does not bring. Only what the DLLs that games bring
//! with them use, as the ones that decode Ogg Vorbis in the versions of GOG.

use std::collections::BTreeMap;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use crate::api::crtdll::{qsort, toupper};
use crate::api::kernel32::{files, heaps, process};
use crate::api::{Error, Export, export_c};
use crate::call::call_game;
use crate::guest::{Address, BadAddress};
use crate::{linux, state, thread};

pub fn exports() -> Vec<Export> {
    vec![
        export_c("_calloc_crt", calloc as extern "C" fn(_, _) -> _),
        export_c("__clean_type_info_names_internal", clean_type_names as extern "C" fn(_)),
        export_c("__dllonexit", dll_on_exit as extern "C" fn(_, _, _) -> _),
        export_c("_errno", errno as extern "C" fn() -> _),
        export_c("_initterm", initterm as extern "C" fn(_, _)),
        export_c("_initterm_e", initterm_e as extern "C" fn(_, _) -> _),
        export_c("_libm_sse2_atan_precise", sse2_atan as extern "C" fn()),
        export_c("_libm_sse2_cos_precise", sse2_cos as extern "C" fn()),
        export_c("_libm_sse2_exp_precise", sse2_exp as extern "C" fn()),
        export_c("_libm_sse2_log_precise", sse2_log as extern "C" fn()),
        export_c("_libm_sse2_pow_precise", sse2_pow as extern "C" fn()),
        export_c("_libm_sse2_sin_precise", sse2_sin as extern "C" fn()),
        export_c("_libm_sse2_sqrt_precise", sse2_sqrt as extern "C" fn()),
        export_c("_lock", lock as extern "C" fn(_)),
        export_c("_malloc_crt", malloc as extern "C" fn(_) -> _),
        export_c("_unlock", unlock as extern "C" fn(_)),
        export_c("calloc", calloc as extern "C" fn(_, _) -> _),
        export_c("ceil", ceil as extern "C" fn(_) -> _),
        export_c("exit", exit as extern "C" fn(_)),
        export_c("fclose", fclose as extern "C" fn(_) -> _),
        export_c("floor", floor as extern "C" fn(_) -> _),
        export_c("fopen", fopen as extern "C" fn(_, _) -> _),
        export_c("fread", fread as extern "C" fn(_, _, _, _) -> _),
        export_c("free", free as extern "C" fn(_)),
        export_c("fseek", fseek as extern "C" fn(_, _, _) -> _),
        export_c("ftell", ftell as extern "C" fn(_) -> _),
        export_c("ldexp", ldexp as extern "C" fn(_, _) -> _),
        export_c("malloc", malloc as extern "C" fn(_) -> _),
        export_c("memchr", memchr as extern "C" fn(_, _, _) -> _),
        export_c("memcpy", memmove as extern "C" fn(_, _, _) -> _),
        export_c("memmove", memmove as extern "C" fn(_, _, _) -> _),
        export_c("memset", memset as extern "C" fn(_, _, _) -> _),
        export_c("qsort", qsort as extern "C" fn(_, _, _, _)),
        export_c("realloc", realloc as extern "C" fn(_, _) -> _),
        export_c("toupper", toupper as extern "C" fn(_) -> _),
    ]
}

const NULL: Address = Address(0);

/// Memory comes from the heap of the process, as in Windows.
fn allocate(size: u32, zeroed: bool) -> Address {
    const HEAP_ZERO_MEMORY: u32 = 0x08;
    let heap = heaps::process_heap();
    Address(heap.and_then(|heap| heaps::allocate(heap, if zeroed { HEAP_ZERO_MEMORY } else { 0 }, size)).unwrap_or(0))
}

extern "C" fn malloc(size: u32) -> Address {
    allocate(size, false)
}

extern "C" fn calloc(count: u32, size: u32) -> Address {
    count.checked_mul(size).map_or(NULL, |size| allocate(size, true))
}

extern "C" fn realloc(address: Address, size: u32) -> Address {
    if address == NULL {
        return malloc(size);
    }
    if size == 0 {
        free(address);
        return NULL;
    }
    let heap = heaps::process_heap();
    Address(heap.and_then(|heap| heaps::reallocate(heap, 0, address.0, size)).unwrap_or(0))
}

extern "C" fn free(address: Address) {
    // C has no way to tell that the address was wrong.
    let _ = heaps::process_heap().and_then(|heap| heaps::free(heap, address.0));
}

/// The two may overlap, which `memcpy` does not promise but is no harm.
extern "C" fn memmove(to: Address, from: Address, size: u32) -> Address {
    let mut data = vec![0; size as usize];
    // C has no way to fail: a wrong address in a game of Windows would have crashed it.
    let _ = from.read(&mut data).and_then(|()| to.write(&data));
    to
}

extern "C" fn memset(to: Address, value: i32, size: u32) -> Address {
    // Only the lowest byte counts.
    let _ = to.write(&vec![value.to_le_bytes()[0]; size as usize]);
    to
}

extern "C" fn memchr(place: Address, value: i32, size: u32) -> Address {
    let mut data = vec![0; size as usize];
    if place.read(&mut data).is_err() {
        return NULL;
    }
    let found = data.iter().position(|&byte| byte == value.to_le_bytes()[0]);
    found.and_then(|offset| place.after(u32::try_from(offset).ok()?).ok()).unwrap_or(NULL)
}

/// Calls the functions of a table, as the start of the C library of a DLL does for its own.
extern "C" fn initterm(start: Address, end: Address) {
    // A function that fails ends the table.
    let _ = call_each(start, end, false);
}

extern "C" fn initterm_e(start: Address, end: Address) -> u32 {
    call_each(start, end, true).unwrap_or(0)
}

/// Returns the first result that is not zero, when the results count.
fn call_each(start: Address, end: Address, results_count: bool) -> Result<u32, BadAddress> {
    for at in (start.0..end.0).step_by(4) {
        let function = Address(at).read_u32()?;
        if function == 0 {
            continue;
        }
        let result = call_game(function, []);
        if results_count && result != 0 {
            return Ok(result);
        }
    }
    Ok(0)
}

/// The functions that a DLL calls when it ends are in a table of its own, between two addresses that it keeps: one
/// more is added at the end.
extern "C" fn dll_on_exit(function: u32, start: Address, end: Address) -> u32 {
    let added = (|| -> Result<(), BadAddress> {
        let (first, last) = (start.read_u32()?, end.read_u32()?);
        let size = last.checked_sub(first).ok_or(BadAddress)?;
        let table = realloc(Address(first), size + 4);
        if table == NULL {
            return Err(BadAddress);
        }
        table.after(size)?.write_u32(function)?;
        start.write_u32(table.0)?;
        end.write_u32(table.0 + size + 4)
    })();
    if added.is_ok() { function } else { 0 }
}

/// The locks of the library, by their number. Each may be taken again by the thread that has it.
struct Locks {
    /// The thread that has each lock taken, and how many times.
    taken: BTreeMap<u32, (u32, u32)>,
}

static LOCKS: Mutex<Locks> = Mutex::new(Locks { taken: BTreeMap::new() });
static LOCK_FREED: Condvar = Condvar::new();

fn locks() -> MutexGuard<'static, Locks> {
    LOCKS.lock().unwrap_or_else(PoisonError::into_inner)
}

extern "C" fn lock(number: u32) {
    let me = linux::thread_number();
    let mut locks = locks();
    loop {
        match locks.taken.get_mut(&number) {
            None => {
                locks.taken.insert(number, (me, 1));
                return;
            }
            Some((owner, count)) if *owner == me => {
                *count += 1;
                return;
            }
            // Another thread may suspend this one while it waits.
            Some(_) => {
                locks = thread::waiting(|| LOCK_FREED.wait(locks).unwrap_or_else(PoisonError::into_inner));
            }
        }
    }
}

extern "C" fn unlock(number: u32) {
    let mut locks = locks();
    if let Some((_, count)) = locks.taken.get_mut(&number) {
        *count -= 1;
        if *count == 0 {
            locks.taken.remove(&number);
            LOCK_FREED.notify_all();
        }
    }
}

/// Where each thread has the number of its last error. What is ours never sets it: only the game does.
static ERRORS: Mutex<BTreeMap<u32, u32>> = Mutex::new(BTreeMap::new());

extern "C" fn errno() -> Address {
    let mut errors = ERRORS.lock().unwrap_or_else(PoisonError::into_inner);
    let me = linux::thread_number();
    // A thread that ends leaves its four bytes, as there is no place to learn of it.
    let place = *errors.entry(me).or_insert_with(|| allocate(4, true).0);
    Address(place)
}

/// The names of the types of C++ that this library made, when a DLL ends: it makes none.
extern "C" fn clean_type_names(_list: Address) {}

extern "C" fn exit(code: u32) {
    process::exit(code);
}

/// The open files, by the address of their `FILE`, which the game never looks into.
static FILES: Mutex<BTreeMap<u32, u32>> = Mutex::new(BTreeMap::new());

fn open_files() -> MutexGuard<'static, BTreeMap<u32, u32>> {
    FILES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Only for reading: the games that use this library do not write files with it.
extern "C" fn fopen(path: Address, mode: Address) -> Address {
    const GENERIC_READ: u32 = 0x8000_0000;
    const OPEN_EXISTING: u32 = 3;
    // The size of a `FILE` of this library.
    const FILE_SIZE: u32 = 32;
    let mode = mode.read_text(16).ok().flatten().unwrap_or_default();
    if mode.iter().any(|byte| b"wa+".contains(byte)) {
        let mode = String::from_utf8_lossy(&mode);
        state::get().report.add_not_found(format!("msvcr120.dll: fopen, with the mode {mode}"));
        return NULL;
    }
    let Ok(handle) = files::open(path, GENERIC_READ, OPEN_EXISTING) else { return NULL };
    let file = allocate(FILE_SIZE, true);
    if file == NULL {
        // It was just opened.
        let _ = files::close(handle);
        return NULL;
    }
    open_files().insert(file.0, handle);
    file
}

fn handle(file: Address) -> Option<u32> {
    open_files().get(&file.0).copied()
}

const END_OF_FILE: i32 = -1;

extern "C" fn fclose(file: Address) -> i32 {
    let Some(handle) = open_files().remove(&file.0) else { return END_OF_FILE };
    // It is open while it is in the list.
    let _ = files::close(handle);
    free(file);
    0
}

/// Reads whole elements: one that is not whole is read, but not counted.
extern "C" fn fread(to: Address, size: u32, count: u32, file: Address) -> u32 {
    let (Some(handle), Some(total)) = (handle(file), size.checked_mul(count)) else { return 0 };
    if total == 0 {
        return 0;
    }
    files::read_into(handle, to, total).0 / size
}

extern "C" fn fseek(file: Address, offset: i32, origin: u32) -> i32 {
    let moved =
        handle(file).ok_or(Error::INVALID_HANDLE).and_then(|handle| files::move_position(handle, offset, NULL, origin));
    if moved.is_ok() { 0 } else { -1 }
}

extern "C" fn ftell(file: Address) -> i32 {
    const FROM_CURRENT: u32 = 1;
    let place = handle(file)
        .ok_or(Error::INVALID_HANDLE)
        .and_then(|handle| files::move_position(handle, 0, NULL, FROM_CURRENT));
    place.ok().and_then(|place| i32::try_from(place).ok()).unwrap_or(-1)
}

extern "C" fn floor(value: f64) -> f64 {
    value.floor()
}

extern "C" fn ceil(value: f64) -> f64 {
    value.ceil()
}

extern "C" fn ldexp(value: f64, exponent: i32) -> f64 {
    value * 2_f64.powi(exponent)
}

extern "C" fn atan(value: f64) -> f64 {
    value.atan()
}

extern "C" fn cos(value: f64) -> f64 {
    value.cos()
}

extern "C" fn exp(value: f64) -> f64 {
    value.exp()
}

extern "C" fn log(value: f64) -> f64 {
    value.ln()
}

extern "C" fn pow(base: f64, exponent: f64) -> f64 {
    base.powf(exponent)
}

extern "C" fn sin(value: f64) -> f64 {
    value.sin()
}

extern "C" fn sqrt(value: f64) -> f64 {
    value.sqrt()
}

/// The functions that Visual C++ calls for code made for SSE2: they receive the value in `xmm0` (and the second in
/// `xmm1`) and give the result in `xmm0`, which `extern "C"` cannot say. The instructions of SSE2 are written as bytes,
/// since our code is made for processors without it: they move the values to the stack, where C has them.
macro_rules! sse2_functions {
    ($($name:ident => $function:ident),*) => {$(
        #[unsafe(naked)]
        extern "C" fn $name() {
            core::arch::naked_asm!(
                "sub esp, 8",
                // movsd [esp], xmm0
                ".byte 0xF2, 0x0F, 0x11, 0x04, 0x24",
                "call {function}",
                "fstp qword ptr [esp]",
                // movsd xmm0, [esp]
                ".byte 0xF2, 0x0F, 0x10, 0x04, 0x24",
                "add esp, 8",
                "ret",
                function = sym $function,
            );
        }
    )*};
}

sse2_functions!(sse2_atan => atan, sse2_cos => cos, sse2_exp => exp, sse2_log => log, sse2_sin => sin, sse2_sqrt => sqrt);

#[unsafe(naked)]
extern "C" fn sse2_pow() {
    core::arch::naked_asm!(
        "sub esp, 16",
        // movsd [esp], xmm0
        ".byte 0xF2, 0x0F, 0x11, 0x04, 0x24",
        // movsd [esp + 8], xmm1
        ".byte 0xF2, 0x0F, 0x11, 0x4C, 0x24, 0x08",
        "call {function}",
        "fstp qword ptr [esp]",
        // movsd xmm0, [esp]
        ".byte 0xF2, 0x0F, 0x10, 0x04, 0x24",
        "add esp, 16",
        "ret",
        function = sym pow,
    );
}
