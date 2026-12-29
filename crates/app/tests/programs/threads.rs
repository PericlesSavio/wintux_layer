//! Threads, each with its own `fs`, and the ways of waiting for each other.

#![no_std]
#![no_main]

mod windows;
use core::arch::asm;
use core::ptr::{null_mut, read_volatile, write_volatile};
use windows::*;

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GetCurrentThread() -> u32;
    fn DuplicateHandle(
        from_process: u32,
        handle: u32,
        to_process: u32,
        to: *mut u32,
        access: u32,
        inherited: i32,
        options: u32,
    ) -> u32;
    fn InterlockedDecrement(number: *mut i32) -> i32;
    fn InterlockedExchange(number: *mut i32, value: i32) -> i32;
    fn InterlockedIncrement(number: *mut i32) -> i32;
    fn GetThreadPriority(thread: u32) -> i32;
    fn SetThreadPriority(thread: u32, priority: i32) -> i32;
    fn TerminateThread(thread: u32, code: u32) -> i32;
    fn SuspendThread(thread: u32) -> u32;
    fn ResumeThread(thread: u32) -> u32;
    fn WaitForMultipleObjects(count: u32, objects: *const u32, needs_all: i32, milliseconds: u32) -> u32;
}

const INFINITE: u32 = u32::MAX;
const TIMEOUT: u32 = 258;
const ROUNDS: u32 = 20_000;

static mut SECTION: [u32; 6] = [0; 6];
/// With a section that starts at its third byte, as the packed structures of Icewind Dale have.
static mut PACKED: [u32; 7] = [0; 7];
static mut PACKED_COUNTER: u32 = 0;

fn packed() -> *mut [u32; 6] {
    (&raw mut PACKED).cast::<u8>().wrapping_add(2).cast()
}

extern "stdcall" fn count_packed(_: u32) -> u32 {
    for _ in 0..ROUNDS {
        // SAFETY: only who has the section changes the counter.
        unsafe {
            EnterCriticalSection(packed());
            write_volatile(&raw mut PACKED_COUNTER, read_volatile(&raw const PACKED_COUNTER) + 1);
            LeaveCriticalSection(packed());
        }
    }
    0
}
static mut INSISTED: u32 = 0;
static mut COUNTER: u32 = 0;
static mut SLOT: u32 = 0;
static mut EVENT: u32 = 0;
static mut LEAF: u32 = 0;
/// Counted by threads that are suspended: one that only counts, and one that also sleeps.
static mut BUSY: u32 = 0;
static mut SLEEPY: u32 = 0;
static mut STOP_COUNTING: u32 = 0;
/// Set by the thread that is created suspended, when it runs.
static mut WOKEN: u32 = 0;
/// How many times the thread that is ended by another one went round.
static mut ROUNDS_LEFT: u32 = 0;

fn fs(offset: u32) -> u32 {
    let value;
    // SAFETY: reads what every Windows program may read.
    unsafe { asm!("mov {0:e}, fs:[{1:e}]", out(reg) value, in(reg) offset) };
    value
}

/// What must be true in every thread.
fn check_thread() {
    let here = 0u32;
    let address = &raw const here as u32;
    // SAFETY: the functions have no requirements.
    let id = unsafe { GetCurrentThreadId() };
    check("its own structure", fs(0x24) == id && unsafe { *((fs(0x18) + 0x24) as *const u32) } == id);
    check("no exception handler", fs(0) == INFINITE);
    check("inside its stack", fs(8) <= address && address < fs(4) && fs(4) < 0x8000_0000);
}

extern "stdcall" fn go_round(_argument: u32) -> u32 {
    loop {
        // SAFETY: only this thread writes it.
        unsafe {
            write_volatile(&raw mut ROUNDS_LEFT, read_volatile(&raw const ROUNDS_LEFT) + 1);
            Sleep(1);
        }
    }
}

extern "stdcall" fn count(argument: u32) -> u32 {
    check_thread();
    // SAFETY: the critical section protects the counter.
    unsafe {
        check("clean slot", TlsGetValue(SLOT) == 0);
        TlsSetValue(SLOT, argument);
        SetLastError(argument);
        for _ in 0..ROUNDS {
            EnterCriticalSection(&raw mut SECTION);
            EnterCriticalSection(&raw mut SECTION);
            write_volatile(&raw mut COUNTER, read_volatile(&raw const COUNTER) + 1);
            LeaveCriticalSection(&raw mut SECTION);
            LeaveCriticalSection(&raw mut SECTION);
        }
        check("its own last error", GetLastError() == argument);
        check("its own slot", TlsGetValue(SLOT) == argument);
    }
    argument * 10
}

/// Leaves the section only to enter it again at once, as the thread of Audiere does.
extern "stdcall" fn insist(_argument: u32) -> u32 {
    // SAFETY: the critical section protects the counter.
    unsafe {
        for _ in 0..100 {
            EnterCriticalSection(&raw mut SECTION);
            write_volatile(&raw mut INSISTED, read_volatile(&raw const INSISTED) + 1);
            Sleep(20);
            LeaveCriticalSection(&raw mut SECTION);
        }
    }
    0
}

/// A thread created by a thread created by a thread.
extern "stdcall" fn nest(depth: u32) -> u32 {
    check_thread();
    if depth > 0 {
        // SAFETY: the function takes a number.
        unsafe {
            let inner = CreateThread(0, 0, nest, depth - 1, 0, null_mut());
            check("inner thread", inner != 0 && WaitForSingleObject(inner, INFINITE) == 0);
            CloseHandle(inner);
            ExitThread(depth);
        }
    }
    // SAFETY: only the last thread writes.
    unsafe { write_volatile(&raw mut LEAF, 1) };
    0
}

/// Counts without calling Windows, until it is told to stop.
extern "stdcall" fn count_busily(_: u32) -> u32 {
    // SAFETY: only this thread writes it, and the other one only reads.
    unsafe {
        while read_volatile(&raw const STOP_COUNTING) == 0 {
            write_volatile(&raw mut BUSY, read_volatile(&raw const BUSY) + 1);
        }
    }
    0
}

/// Counts, and sleeps between counts.
extern "stdcall" fn count_sleepily(_: u32) -> u32 {
    // SAFETY: as in `count_busily`.
    unsafe {
        while read_volatile(&raw const STOP_COUNTING) == 0 {
            write_volatile(&raw mut SLEEPY, read_volatile(&raw const SLEEPY) + 1);
            Sleep(1);
        }
    }
    0
}

/// Suspends a thread that counts, and checks that it does not count until it is resumed.
unsafe fn suspend_counting(name: &str, function: extern "stdcall" fn(u32) -> u32, counter: *const u32) {
    // SAFETY: the counter is a static, which the other thread writes.
    unsafe {
        let thread = CreateThread(0, 0, function, 0, 0, null_mut());
        while read_volatile(counter) < 3 {
            Sleep(1);
        }
        check(name, SuspendThread(thread) == 0 && SuspendThread(thread) == 1);
        let stopped = read_volatile(counter);
        Sleep(30);
        check("does not count", read_volatile(counter) == stopped);
        check("still suspended", ResumeThread(thread) == 2 && ResumeThread(thread) == 1);
        Sleep(30);
        check("counts again", read_volatile(counter) > stopped && ResumeThread(thread) == 0);
        write_volatile(&raw mut STOP_COUNTING, 1);
        check("stops", WaitForSingleObject(thread, INFINITE) == 0);
        write_volatile(&raw mut STOP_COUNTING, 0);
    }
}

/// Suspends a thread again right after letting it go, which finds it while it wakes. The library of sound of Revenant does
/// it many times each second, and then changes what the thread was using.
unsafe fn suspend_waking(function: extern "stdcall" fn(u32) -> u32, counter: *const u32) {
    const TIMES: u32 = 30_000;
    // SAFETY: the counter is a static, which the other thread writes.
    unsafe {
        let thread = CreateThread(0, 0, function, 0, 0, null_mut());
        SuspendThread(thread);
        let mut ran = 0;
        for time in 0..TIMES {
            ResumeThread(thread);
            // From nothing to some 20 microseconds, to find it in every place.
            for _ in 0..time % 400 * 20 {
                core::hint::spin_loop();
            }
            SuspendThread(thread);
            let stopped = read_volatile(counter);
            for _ in 0..300 {
                core::hint::spin_loop();
            }
            ran += u32::from(read_volatile(counter) != stopped);
        }
        check("suspended while it wakes", ran == 0);
        write_volatile(&raw mut STOP_COUNTING, 1);
        ResumeThread(thread);
        check("ends after it", WaitForSingleObject(thread, INFINITE) == 0);
        write_volatile(&raw mut STOP_COUNTING, 0);
    }
}

extern "stdcall" fn signal_later(_: u32) -> u32 {
    // SAFETY: the event was created before the thread.
    unsafe {
        Sleep(30);
        SetEvent(EVENT);
    }
    0
}

extern "stdcall" fn wake(_: u32) -> u32 {
    // SAFETY: only this thread writes it, and the other one reads it after waiting for this one.
    unsafe { write_volatile(&raw mut WOKEN, 1) };
    7
}

extern "stdcall" fn quick(_: u32) -> u32 {
    0
}

extern "stdcall" fn last(_: u32) -> u32 {
    // SAFETY: the function has no requirements.
    unsafe { Sleep(50) };
    print(b"ok");
    42
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    check_thread();
    // SAFETY: what the threads share is prepared before they start.
    unsafe {
        InitializeCriticalSection(&raw mut SECTION);
        SLOT = TlsAlloc();
        check("slot", SLOT != INFINITE);
        let (mut threads, mut ids) = ([0; 4], [0; 4]);
        for index in 0..4 {
            threads[index] = CreateThread(0, 0, count, index as u32 + 1, 0, &mut ids[index]);
            check("create", threads[index] != 0 && ids[index] != 0 && ids[index] != GetCurrentThreadId());
        }
        for (index, &thread) in threads.iter().enumerate() {
            let mut code = 0;
            check("wait for the end", WaitForSingleObject(thread, INFINITE) == 0);
            check("still ended", WaitForSingleObject(thread, 0) == 0);
            check("its code", GetExitCodeThread(thread, &mut code) != 0 && code == (index as u32 + 1) * 10);
            CloseHandle(thread);
        }
        check("no increment was lost", read_volatile(&raw const COUNTER) == 4 * ROUNDS);
        check("this thread", GetCurrentThread() == 0xFFFF_FFFE && SetThreadPriority(GetCurrentThread(), 1) != 0);
        check_error("priority of no thread", GetThreadPriority(0x1234) == i32::MAX, 6);
        check_error("no thread", SetThreadPriority(0x1234, 1) == 0, 6);
        let insistent = CreateThread(0, 0, insist, 0, 0, null_mut());
        while read_volatile(&raw const INSISTED) == 0 {
            Sleep(1);
        }
        EnterCriticalSection(&raw mut SECTION);
        check("in order", read_volatile(&raw const INSISTED) < 50);
        LeaveCriticalSection(&raw mut SECTION);
        check("the insistent ends", WaitForSingleObject(insistent, INFINITE) == 0);
        DeleteCriticalSection(&raw mut SECTION);

        write_volatile(&raw mut PACKED, [0x5555_5555; 7]);
        InitializeCriticalSection(packed());
        let packers = [0, 1].map(|_| CreateThread(0, 0, count_packed, 0, 0, null_mut()));
        for packer in packers {
            check("packed ends", WaitForSingleObject(packer, INFINITE) == 0);
        }
        check("packed", read_volatile(&raw const PACKED_COUNTER) == 2 * ROUNDS);
        DeleteCriticalSection(packed());
        let kept = read_volatile(&raw const PACKED);
        check("around it", kept[0] & 0xFFFF == 0x5555 && kept[6] >> 16 == 0x5555);

        // With a flag that Windows does not look at, as the library of C of Revenant gives.
        let nested = CreateThread(0, 0, nest, 5, 1, null_mut());
        check("nested threads", WaitForSingleObject(nested, INFINITE) == 0 && read_volatile(&raw const LEAF) == 1);
        let mut code = 0;
        let suspended = CreateThread(0, 0, wake, 0, 4, null_mut());
        Sleep(30);
        check("created suspended", suspended != 0 && WaitForSingleObject(suspended, 0) == TIMEOUT);
        check("does not run", read_volatile(&raw const WOKEN) == 0 && SuspendThread(suspended) == 1);
        check("resumed", ResumeThread(suspended) == 2 && ResumeThread(suspended) == 1);
        check("runs", WaitForSingleObject(suspended, INFINITE) == 0 && read_volatile(&raw const WOKEN) == 1);
        check("ended", GetExitCodeThread(suspended, &mut code) != 0 && code == 7 && ResumeThread(suspended) == 0);
        check("code of ExitThread", GetExitCodeThread(nested, &mut code) != 0 && code == 5);

        EVENT = CreateEventA(0, 0, 0, 0);
        check("time ends", WaitForSingleObject(EVENT, 10) == TIMEOUT);
        let thread = CreateThread(0, 0, signal_later, 0, 0, null_mut());
        check("running", GetExitCodeThread(thread, &mut code) != 0 && code == 259);
        check("woken by the event", WaitForSingleObject(EVENT, INFINITE) == 0);
        check("used only once", WaitForSingleObject(EVENT, 0) == TIMEOUT);
        let manual = CreateEventA(0, 1, 1, 0);
        check("stays set", WaitForSingleObject(manual, 0) == 0 && WaitForSingleObject(manual, 0) == 0);
        ResetEvent(manual);
        check("until it is reset", WaitForSingleObject(manual, 0) == TIMEOUT);
        check_error("not an event", SetEvent(thread) == 0, 6);
        // Another handle of the same event, which stays when the first one is closed.
        const PROCESS: u32 = u32::MAX;
        let mut copy = 0;
        check("copy", DuplicateHandle(PROCESS, manual, PROCESS, &mut copy, 0, 0, 2) == 1 && copy != manual);
        SetEvent(copy);
        suspend_waking(count_busily, &raw const BUSY);
        check("same event", CloseHandle(manual) == 1 && WaitForSingleObject(copy, 0) == 0);
        let mut moved = 0;
        check("moved", DuplicateHandle(PROCESS, copy, PROCESS, &mut moved, 0, 0, 3) == 1 && CloseHandle(copy) == 0);
        let manual = moved;
        ResetEvent(manual);
        // The handle of this thread is one of this thread for other threads too.
        let mut this = 0;
        check("this thread", DuplicateHandle(PROCESS, GetCurrentThread(), PROCESS, &mut this, 0, 0, 2) == 1);
        check("running too", this != GetCurrentThread() && GetExitCodeThread(this, &mut code) != 0 && code == 259);
        check_error("other process", DuplicateHandle(PROCESS, manual, 0x44, &mut moved, 0, 0, 2) == 0, 6);

        // One of them, and then both.
        let events = [EVENT, manual];
        let wait = |needs_all| WaitForMultipleObjects(2, events.as_ptr(), needs_all, 10);
        check("none of them", wait(0) == TIMEOUT);
        SetEvent(manual);
        check("the second", wait(0) == 1 && wait(1) == TIMEOUT);
        SetEvent(EVENT);
        check("both", wait(1) == 0 && wait(1) == TIMEOUT);
        check_error("not all exist", WaitForMultipleObjects(2, [EVENT, 0x9999].as_ptr(), 0, 0) == INFINITE, 6);
        let mut number = 1;
        check(
            "one more",
            InterlockedIncrement(&mut number) == 2 && InterlockedDecrement(&mut number) == 1 && number == 1,
        );
        check("exchange", InterlockedExchange(&mut number, 9) == 1 && number == 9);

        // Suspended in the code of the game, and when it leaves Windows.
        suspend_counting("suspended busy", count_busily, &raw const BUSY);
        suspend_counting("suspended sleeping", count_sleepily, &raw const SLEEPY);
        check_error("no thread to suspend", SuspendThread(0x1234) == u32::MAX, 6);

        // A thread that waits forever, as the ones that games end when they close.
        let forever = CreateThread(0, 0, go_round, 0, 0, null_mut());
        while read_volatile(&raw const ROUNDS_LEFT) == 0 {
            Sleep(1);
        }
        check("ended", TerminateThread(forever, 7) != 0 && WaitForSingleObject(forever, INFINITE) == 0);
        check("its given code", GetExitCodeThread(forever, &mut code) != 0 && code == 7);
        let rounds = read_volatile(&raw const ROUNDS_LEFT);
        Sleep(20);
        check("it went no further", read_volatile(&raw const ROUNDS_LEFT) <= rounds + 1);
        check("again", TerminateThread(forever, 8) != 0 && GetExitCodeThread(forever, &mut code) != 0 && code == 7);
        check_error("not a thread", TerminateThread(EVENT, 1) == 0, 6);

        // Ended while they are suspended, before and after they start: they never run, and the program ends without them.
        write_volatile(&raw mut WOKEN, 0);
        let unborn = CreateThread(0, 0, wake, 0, 4, null_mut());
        check("ended before it starts", TerminateThread(unborn, 9) != 0 && WaitForSingleObject(unborn, INFINITE) == 0);
        check("code of the one that did not start", GetExitCodeThread(unborn, &mut code) != 0 && code == 9);
        check("not suspended any more", ResumeThread(unborn) == 0 && SuspendThread(unborn) == 0);
        write_volatile(&raw mut BUSY, 0);
        let stopped = CreateThread(0, 0, count_busily, 0, 0, null_mut());
        while read_volatile(&raw const BUSY) < 3 {
            Sleep(1);
        }
        check("ended while suspended", SuspendThread(stopped) == 0 && TerminateThread(stopped, 9) != 0);
        let counted = read_volatile(&raw const BUSY);
        check("cannot be resumed", ResumeThread(stopped) == 0);
        Sleep(20);
        check("none ran", read_volatile(&raw const WOKEN) == 0 && read_volatile(&raw const BUSY) == counted);

        TlsSetValue(SLOT, 7);
        TlsFree(SLOT);
        check("slot again", TlsAlloc() == SLOT && TlsGetValue(SLOT) == 0);
        check_error("bad slot", TlsSetValue(64, 1) == 0, 87);

        // Memory of ended threads must come back: this is more than fits below 2 GB.
        for _ in 0..40 {
            let thread = CreateThread(0, 0x800_0000, quick, 0, 0, null_mut());
            check("big stack", thread != 0 && WaitForSingleObject(thread, INFINITE) == 0);
            CloseHandle(thread);
        }
        // The process continues until its last thread ends, and has its code.
        CreateThread(0, 0, last, 0, 0, null_mut());
        ExitThread(1)
    }
}
