//! Threads of the game: each one is a thread of Linux that moves to a stack of its own, where Windows would put it.

use std::arch::{asm, global_asm};
use std::collections::BTreeMap;
use std::io;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::api;
use crate::call::call_game;
use crate::exception;
use crate::guest::Address;
use crate::linux::{self, Access, FaultStack};
use crate::memory::{self, Memory};
use crate::modules::{self, Reason};
use crate::report;
use crate::signal::Signal;
use crate::state;
use crate::teb;

const PAGE: u32 = 0x1000;
/// Smaller stacks do not leave room for our own functions, which run on the stack of the game.
const MIN_STACK: u32 = 0x10_0000;
const MAX_STACK: u32 = 0x1000_0000;
/// The stack that Rust uses before and after the game.
const HOST_STACK: usize = 0x4_0000;

/// A thread, as other threads see it.
pub struct Thread {
    pub id: u32,
    pub ended: Signal,
    code: AtomicU32,
    /// Its number for Linux, zero until it starts.
    number: AtomicU32,
    /// How many times `SuspendThread` was called more than `ResumeThread`.
    suspended: AtomicU32,
    /// Where it is: `RUNNING`, `WAITING` or `STOPPED`.
    place: AtomicU32,
}

/// How many times a thread was suspended, when it was ended in the middle of it: it never runs again. It cannot leave its
/// stack from where it stopped, so it stays there until the program ends.
const FOREVER: u32 = u32::MAX;

/// In the game, or in our code but not waiting.
const RUNNING: u32 = 0;
/// Waiting for something in our code. It stops, if it was suspended, before going back to the game.
const WAITING: u32 = 1;
/// Suspended, and not running.
const STOPPED: u32 = 2;

impl Thread {
    /// The code that `GetExitCodeThread` gives while the thread runs.
    const STILL_ACTIVE: u32 = 259;

    /// A suspended one waits for `ResumeThread` before its first instruction.
    fn new(is_suspended: bool) -> Self {
        /// Windows uses multiples of four, and zero is never a thread.
        static NEXT_ID: AtomicU32 = AtomicU32::new(0x100);
        let id = NEXT_ID.fetch_add(4, Ordering::Relaxed);
        Self {
            id,
            ended: Signal::new(false, true),
            code: AtomicU32::new(Self::STILL_ACTIVE),
            number: AtomicU32::new(0),
            suspended: AtomicU32::new(is_suspended.into()),
            place: AtomicU32::new(if is_suspended { STOPPED } else { RUNNING }),
        }
    }

    pub fn code(&self) -> u32 {
        self.code.load(Ordering::Acquire)
    }
}

/// The threads that are alive, and the slots of `TlsAlloc`.
#[derive(Default)]
pub struct Threads {
    /// Includes the ones that were created and did not start yet.
    count: u32,
    tebs: Vec<Address>,
    /// One bit for each slot in use.
    slots: u64,
}

impl Threads {
    /// Takes a slot, with zero in every thread.
    pub fn take_slot(&mut self) -> Option<u32> {
        let index = self.slots.trailing_ones();
        if index >= teb::SLOT_COUNT {
            return None;
        }
        self.slots |= 1 << index;
        for teb in &self.tebs {
            // The structures are ours while they are in the list, so this cannot fail.
            let _ = teb.after(teb::slot(index)).and_then(|slot| slot.write_u32(0));
        }
        Some(index)
    }

    pub fn free_slot(&mut self, index: u32) -> bool {
        let was_used = index < teb::SLOT_COUNT && self.slots & (1 << index) != 0;
        if was_used {
            self.slots &= !(1 << index);
        }
        was_used
    }
}

/// Where a thread starts.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Start {
    pub function: u32,
    pub argument: u32,
    pub stack_size: u32,
}

/// Creates a thread that starts at once, or, if suspended, when it is resumed. `announce` receives its number before
/// that.
pub fn spawn<E: From<io::Error>>(
    start: Start,
    is_suspended: bool,
    announce: impl FnOnce(u32) -> Result<(), E>,
) -> Result<Arc<Thread>, E> {
    let thread = Arc::new(Thread::new(is_suspended));
    announce(thread.id)?;
    let own = Arc::clone(&thread);
    state::get().threads().count += 1;
    let body = move || {
        if let Err(error) = run(&own, &start, begin) {
            // The creator already has its answer, so there is no one to tell.
            report::fail(&format!("a thread of the program could not start: {error}"));
            report::end(1);
        }
    };
    match std::thread::Builder::new().stack_size(HOST_STACK).spawn(body) {
        Ok(_) => Ok(thread),
        Err(error) => {
            state::get().threads().count -= 1;
            Err(error.into())
        }
    }
}

/// Creates a thread of ours that can call the game, and that does not keep the program running.
pub fn spawn_ours(function: extern "stdcall" fn(&Start)) -> io::Result<()> {
    let start = Start { function: 0, argument: 0, stack_size: MIN_STACK };
    std::thread::Builder::new().stack_size(HOST_STACK).spawn(move || {
        if let Err(error) = run(&Arc::new(Thread::new(false)), &start, function) {
            report::fail(&format!("a thread for the program could not start: {error}"));
            report::end(1);
        }
    })?;
    Ok(())
}

/// Prepares a thread of ours to calculate. It starts with the precision of the thread that created it, and with the one
/// of the games the mathematics of Rust gives wrong results: `f32::round` loses the last bits.
pub fn use_whole_precision() {
    // SAFETY: only for threads that just started, which have nothing in the FPU.
    unsafe { asm!("fninit") }
}

/// Calculates with the FPU as our threads have it, in a thread of the game: the state that the game chose is kept
/// aside, and comes back after. Games choose less precision, with which the mathematics of Rust is wrong.
pub fn with_whole_precision<T>(calculate: impl FnOnce() -> T) -> T {
    /// The whole state of the FPU, as `fnsave` writes it.
    #[repr(C, align(4))]
    struct Kept([u8; 108]);
    let mut kept = Kept([0; 108]);
    // SAFETY: `fnsave` writes 108 bytes into `kept`, and leaves the FPU as `fninit` does. The compiler is told that all
    // its registers change, so that it keeps nothing in them.
    unsafe {
        asm!("fnsave [{}]", in(reg) kept.0.as_mut_ptr(), out("st(0)") _, out("st(1)") _, out("st(2)") _, out("st(3)") _, out("st(4)") _, out("st(5)") _, out("st(6)") _, out("st(7)") _, options(nostack))
    }
    let result = calculate();
    // SAFETY: `kept` has the state that `fnsave` wrote; the calculation left nothing that we need in the FPU.
    // The result must not wait in a register of the FPU, which would be lost: the compiler is told that all change.
    unsafe {
        asm!("frstor [{}]", in(reg) kept.0.as_ptr(), out("st(0)") _, out("st(1)") _, out("st(2)") _, out("st(3)") _, out("st(4)") _, out("st(5)") _, out("st(6)") _, out("st(7)") _, options(nostack))
    }
    result
}

/// Runs the first thread. Returns only if it cannot start.
pub fn run_first(start: Start) -> Result<std::convert::Infallible, String> {
    state::get().threads().count += 1;
    run(&Arc::new(Thread::new(false)), &start, begin_first).map_err(|error| error.to_string())?;
    // Another thread is still running: the last one ends the process.
    loop {
        std::thread::park();
    }
}

/// What it takes is given back only when the program ends.
fn set_thread_data() {
    if let Some(list) = modules::give_thread_data() {
        teb::set(teb::THREAD_DATA, list);
    }
}

/// What a new thread does before it calls the game: it gets its own copy of the variables of each thread, and then the
/// libraries learn of it, once it runs, as in Windows. They may use those variables at once.
pub fn introduce() {
    set_thread_data();
    modules::notify(Reason::ThreadStarts);
}

/// The first function in the stack of a new thread.
extern "stdcall" fn begin(start: &Start) {
    if let Some(thread) = current() {
        stop_while_suspended(&thread);
    }
    introduce();
    exit(call_game(start.function, [start.argument]))
}

/// The same for the first thread of the program.
extern "stdcall" fn begin_first(start: &Start) {
    set_thread_data();
    modules::start_all();
    exit(call_game(start.function, [start.argument]))
}

std::thread_local! {
    static CURRENT: std::cell::RefCell<Option<Arc<Thread>>> = const { std::cell::RefCell::new(None) };
}

/// The thread that calls, when it runs the game.
pub fn current() -> Option<Arc<Thread>> {
    CURRENT.with_borrow(Clone::clone)
}

/// Runs the game in this thread, from the given function until `exit`.
fn run(thread: &Arc<Thread>, start: &Start, function: extern "stdcall" fn(&Start)) -> io::Result<()> {
    CURRENT.set(Some(Arc::clone(thread)));
    thread.number.store(linux::thread_number(), Ordering::SeqCst);
    let stack_size = start.stack_size.clamp(MIN_STACK, MAX_STACK).next_multiple_of(PAGE);
    let fault_stack = FaultStack::install()?;
    // From low to high: a page that is never accessible, the stack and the structure of the thread.
    let no_memory = |_| io::Error::from(io::ErrorKind::OutOfMemory);
    let (region, stack) = {
        let mut memory = state::get().memory();
        reserve(&mut memory, stack_size).map_err(no_memory)?
    };
    let teb = Address(stack.end);
    teb::install(teb, stack.clone(), thread.id)?;
    // The structure lives in `CURRENT` until the thread ends.
    teb::set(teb::THREAD, u32::try_from(Arc::as_ptr(thread).addr()).unwrap_or(0));
    state::get().threads().tebs.push(teb);

    // SAFETY: the stack was just reserved, `fs` points to the structure where the assembly keeps ours, and `start`
    // lives until the thread comes back here.
    let code = unsafe { wintux_enter(function, start, stack.end) };

    state::get().threads().tebs.retain(|&other| other != teb);
    drop(fault_stack);
    state::get().memory().release(region).map_err(no_memory)?;
    // One that was asked to end already has the code that it was given.
    if !thread.ended.wait(Some(Duration::ZERO)) {
        thread.code.store(code, Ordering::Release);
        thread.ended.set();
    }
    Ok(())
}

/// Returns the first address of the region and the part of it that is the stack.
fn reserve(memory: &mut Memory, stack_size: u32) -> Result<(u32, std::ops::Range<u32>), memory::Error> {
    let region = memory.reserve(0, PAGE + stack_size + teb::SIZE)?;
    let bottom = region.base + PAGE;
    memory.commit(bottom, stack_size + teb::SIZE, Access::Write)?;
    Ok((region.base, bottom..bottom + stack_size))
}

// Suspended threads. Linux cannot stop a thread from outside, so a signal asks it to stop itself, when it is in the
// code of the game. In our code it may have locks taken: there it stops only when it waits, before going back to the
// game, as a thread of Windows does when it is in Windows.

/// Starts to receive the signal that stops the current thread.
pub fn install_suspension() -> io::Result<()> {
    // SAFETY: `on_suspend_signal` only uses atomic numbers and Linux.
    unsafe { linux::handle_signal(linux::SUSPEND_SIGNAL, on_suspend_signal) }
}

extern "C" fn on_suspend_signal(_signal: i32, _information: *const std::ffi::c_void, context: *mut std::ffi::c_void) {
    if !exception::is_in_game(context) {
        return;
    }
    let address = teb::get(teb::THREAD);
    if address == 0 {
        return;
    }
    // SAFETY: the thread put there its own structure, which lives until it ends, and the signal came to this thread.
    let thread = unsafe { &*std::ptr::with_exposed_provenance::<Thread>(address as usize) };
    stop_while_suspended(thread);
}

/// Stops until no one asks the thread to be suspended.
fn stop_while_suspended(thread: &Thread) {
    loop {
        let count = thread.suspended.load(Ordering::SeqCst);
        if count == 0 {
            thread.place.store(RUNNING, Ordering::SeqCst);
            // Another thread may have suspended it again before that line, and gone on because it was still stopped.
            if thread.suspended.load(Ordering::SeqCst) == 0 {
                return;
            }
            continue;
        }
        thread.place.store(STOPPED, Ordering::SeqCst);
        linux::wait_while_equal(&thread.suspended, count);
    }
}

/// Waits for something in our code, where a suspended thread is as good as stopped. Called without any lock.
pub fn waiting<T>(action: impl FnOnce() -> T) -> T {
    let Some(thread) = current() else { return action() };
    thread.place.store(WAITING, Ordering::SeqCst);
    let result = action();
    thread.place.store(RUNNING, Ordering::SeqCst);
    stop_while_suspended(&thread);
    result
}

/// Suspends a thread, and returns when it is stopped or waiting. Returns how many times it was suspended before.
pub fn suspend(thread: &Thread) -> u32 {
    let more = |count| (count != FOREVER).then(|| count + 1);
    let before = thread.suspended.try_update(Ordering::SeqCst, Ordering::SeqCst, more);
    // One that was ended is not suspended.
    let Ok(before) = before else { return 0 };
    if before != 0 {
        return before;
    }
    if teb::get(teb::THREAD_ID) == thread.id {
        stop_while_suspended(thread);
        return before;
    }
    while thread.place.load(Ordering::SeqCst) == RUNNING && !thread.ended.wait(Some(Duration::ZERO)) {
        let number = thread.number.load(Ordering::SeqCst);
        // One that did not start yet stops at its first instruction.
        if number != 0 {
            let _ = linux::send_signal(number, linux::SUSPEND_SIGNAL);
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    before
}

/// Returns how many times the thread was suspended before; it runs again at zero.
pub fn resume(thread: &Thread) -> u32 {
    let less = |count: u32| if count == FOREVER { None } else { count.checked_sub(1) };
    let before = thread.suspended.try_update(Ordering::SeqCst, Ordering::SeqCst, less).unwrap_or(0);
    if before == 1 {
        linux::wake_one(&thread.suspended);
    }
    before
}

/// The threads that another one asked to end, with their codes. A thread of Linux cannot be stopped from outside
/// without leaving locks taken, so each one ends by itself when it next waits for something.
static TO_END: Mutex<BTreeMap<u32, u32>> = Mutex::new(BTreeMap::new());

/// Asks a thread to end. Who waits for it sees it ended at once, as the game will not use it again.
pub fn ask_to_end(thread: &Thread, code: u32) {
    if thread.ended.wait(Some(Duration::ZERO)) {
        return;
    }
    let stay = |count| (count != 0).then_some(FOREVER);
    let is_suspended = thread.suspended.try_update(Ordering::SeqCst, Ordering::SeqCst, stay).is_ok();
    if !is_suspended {
        TO_END.lock().unwrap_or_else(PoisonError::into_inner).insert(thread.id, code);
    }
    thread.code.store(code, Ordering::Release);
    thread.ended.set();
    // It will not come to `exit`.
    if is_suspended && is_last() {
        api::exit(code);
    }
}

/// Ends the current thread if another one asked for it. Called where threads wait, without any lock.
pub fn end_if_asked() {
    let id = teb::get(teb::THREAD_ID);
    let asked = TO_END.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
    if let Some(code) = asked {
        exit(code);
    }
}

/// Counts one thread less, and tells whether it was the last one.
fn is_last() -> bool {
    let mut threads = state::get().threads();
    threads.count -= 1;
    threads.count == 0
}

/// Ends the current thread, which must belong to the game.
pub fn exit(code: u32) -> ! {
    if is_last() {
        api::exit(code);
    }
    modules::notify(Reason::ThreadEnds);
    state::get().windows().end_thread(teb::get(teb::THREAD_ID));
    // SAFETY: the thread is inside `wintux_enter`. The functions left behind are the ones of the game,
    // `begin` and `ExitThread`, which own nothing.
    unsafe { wintux_leave(code) }
}

// `wintux_enter(function, argument, stack)` calls the function in the given stack and returns the code of `wintux_leave`.
// The FPU starts as in Windows: 53 bits of precision and no exceptions.
global_asm!(
    ".globl wintux_enter",
    "wintux_enter:",
    "push ebp",
    "push ebx",
    "push esi",
    "push edi",
    "mov eax, [esp + 20]",
    "mov ecx, [esp + 24]",
    "mov edx, [esp + 28]",
    "mov fs:[{host_stack}], esp",
    "mov esp, edx",
    "fninit",
    "push 0x27F",
    "fldcw [esp]",
    "mov [esp], ecx",
    "xor ebp, ebp",
    "call eax",
    "ud2",
    "wintux_left:",
    "mov esp, fs:[{host_stack}]",
    "cld",
    "fninit",
    "pop edi",
    "pop esi",
    "pop ebx",
    "pop ebp",
    "ret",
    ".globl wintux_leave",
    "wintux_leave:",
    "mov eax, [esp + 4]",
    "jmp wintux_left",
    host_stack = const teb::HOST_STACK,
);

unsafe extern "C" {
    fn wintux_enter(function: extern "stdcall" fn(&Start), argument: *const Start, stack: u32) -> u32;
    fn wintux_leave(code: u32) -> !;
}
