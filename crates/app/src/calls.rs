//! The last calls of the program to Windows, kept all the time for the report of an error. Nothing here waits for
//! another thread nor takes memory: it runs in each call.

#![deny(unsafe_code)]

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use crate::guest::Address;
use crate::teb;

/// How many of the last calls are kept.
const KEPT: usize = 200;
/// Of the arguments, only the first ones are kept.
const MOST_ARGUMENTS: usize = 12;
/// The thread, what `number` gives, who called, and the arguments.
const FIELDS: usize = 3 + MOST_ARGUMENTS;

static CALLS: [[AtomicU32; FIELDS]; KEPT] = [const { [const { AtomicU32::new(0) }; FIELDS] }; KEPT];
static COUNT: AtomicUsize = AtomicUsize::new(0);

/// The number that a stub gives to `record`: the one of the function, with how many arguments it has.
pub fn number(function: u32, argument_count: usize) -> u32 {
    function | u32::try_from(argument_count.min(MOST_ARGUMENTS)).unwrap_or_default() << 24
}

fn argument_count(number: u32) -> usize {
    (number >> 24) as usize
}

/// `stack` is where the return address of the call is, before its arguments.
pub fn record(number: u32, stack: Address) {
    let mut bytes = [[0; 4]; 1 + MOST_ARGUMENTS];
    let count = argument_count(number);
    // At the very end of the stack, a program may have given fewer arguments: they stay as zeros.
    let _ = stack.read(bytes[..=count].as_flattened_mut());
    let place = COUNT.fetch_add(1, Ordering::Relaxed) % KEPT;
    let [thread, function, caller_and_arguments @ ..] = &CALLS[place];
    thread.store(teb::get(teb::THREAD_ID), Ordering::Relaxed);
    function.store(number, Ordering::Relaxed);
    for (value, bytes) in caller_and_arguments.iter().zip(&bytes[..=count]) {
        value.store(u32::from_le_bytes(*bytes), Ordering::Relaxed);
    }
}

pub struct Call {
    pub thread: u32,
    pub function: u32,
    pub caller: u32,
    pub arguments: Vec<u32>,
}

/// How many calls there were, and the last ones, from the oldest.
pub fn last() -> (usize, Vec<Call>) {
    let count = COUNT.load(Ordering::Relaxed);
    let calls = (count.saturating_sub(KEPT)..count).map(|index| {
        let [thread, number, caller, arguments @ ..] =
            CALLS[index % KEPT].each_ref().map(|field| field.load(Ordering::Relaxed));
        let arguments = arguments[..argument_count(number).min(MOST_ARGUMENTS)].to_vec();
        Call { thread, function: number & 0xFF_FFFF, caller, arguments }
    });
    (count, calls.collect())
}

/// Functions that games call all the time and that tell nothing about an error: they would leave no place for the
/// others, and are only recorded with `--report`.
pub fn is_noisy(dll: &str, function: &str) -> bool {
    const NOISY: [&str; 22] = [
        "DeleteCriticalSection",
        "EnterCriticalSection",
        "GetCurrentThreadId",
        "GetLastError",
        "GetLocalTime",
        "GetSystemTimeAsFileTime",
        "GetTickCount",
        "InterlockedCompareExchange",
        "InterlockedDecrement",
        "InterlockedExchange",
        "InterlockedExchangeAdd",
        "InterlockedIncrement",
        "LeaveCriticalSection",
        "PeekMessageA",
        "PeekMessageW",
        "PtInRect",
        "QueryPerformanceCounter",
        "SetLastError",
        "Sleep",
        "TlsGetValue",
        "TlsSetValue",
        "timeGetTime",
    ];
    // The libraries of C and C++.
    ["msvc", "crtdll"].iter().any(|start| dll.starts_with(start)) || NOISY.contains(&function)
}
