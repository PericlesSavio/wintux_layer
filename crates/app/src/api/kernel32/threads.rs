//! Threads, what they wait for and what is only theirs.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crate::api::error::{Error, TRUE, success, value_or};
use crate::api::kernel32::process::THIS_PROCESS;
use crate::api::{Export, export};
use crate::guest::Address;
use crate::signal::{Lock, Signal};
use crate::state::{self, Object};
use crate::teb;
use crate::thread::{self, Start};

pub fn exports() -> Vec<Export> {
    vec![
        export("CreateEventA", 16, create_event as extern "stdcall" fn(_, _, _, _) -> _),
        export("CreateMutexA", 12, create_mutex as extern "stdcall" fn(_, _, _) -> _),
        export("CreateSemaphoreA", 16, create_semaphore as extern "stdcall" fn(_, _, _, _) -> _),
        export("CreateSemaphoreW", 16, create_semaphore as extern "stdcall" fn(_, _, _, _) -> _),
        export("ReleaseSemaphore", 12, release_semaphore as extern "stdcall" fn(_, _, _) -> _),
        // The names are not looked at.
        export("CreateEventW", 16, create_event as extern "stdcall" fn(_, _, _, _) -> _),
        export("CreateMutexW", 12, create_mutex as extern "stdcall" fn(_, _, _) -> _),
        export("CreateThread", 24, create_thread as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("DuplicateHandle", 28, duplicate_handle as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
        export("ExitThread", 4, exit_thread as extern "stdcall" fn(_) -> _),
        export("GetCurrentThread", 0, get_current_thread as extern "stdcall" fn() -> _),
        export("GetCurrentThreadId", 0, get_current_thread_id as extern "stdcall" fn() -> _),
        export("GetExitCodeThread", 8, get_exit_code_thread as extern "stdcall" fn(_, _) -> _),
        export("InterlockedCompareExchange", 12, interlocked_compare_exchange as extern "stdcall" fn(_, _, _) -> _),
        export("InterlockedExchangeAdd", 8, interlocked_exchange_add as extern "stdcall" fn(_, _) -> _),
        export("InterlockedDecrement", 4, interlocked_decrement as extern "stdcall" fn(_) -> _),
        export("InterlockedExchange", 8, interlocked_exchange as extern "stdcall" fn(_, _) -> _),
        export("InterlockedIncrement", 4, interlocked_increment as extern "stdcall" fn(_) -> _),
        export("OpenSemaphoreA", 12, open_mutex as extern "stdcall" fn(_, _, _) -> _),
        export("OpenMutexA", 12, open_mutex as extern "stdcall" fn(_, _, _) -> _),
        export("ReleaseMutex", 4, release_mutex as extern "stdcall" fn(_) -> _),
        export("ResetEvent", 4, reset_event as extern "stdcall" fn(_) -> _),
        export("PulseEvent", 4, pulse_event as extern "stdcall" fn(_) -> _),
        export("SwitchToThread", 0, switch_to_thread as extern "stdcall" fn() -> _),
        export("WaitForMultipleObjectsEx", 20, wait_for_many as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("SignalObjectAndWait", 16, signal_and_wait as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetEvent", 4, set_event as extern "stdcall" fn(_) -> _),
        export("GetThreadPriority", 4, get_thread_priority as extern "stdcall" fn(_) -> _),
        export("SetThreadPriority", 8, set_thread_priority as extern "stdcall" fn(_, _) -> _),
        export("SuspendThread", 4, suspend_thread as extern "stdcall" fn(_) -> _),
        export("ResumeThread", 4, resume_thread as extern "stdcall" fn(_) -> _),
        export("Sleep", 4, sleep as extern "stdcall" fn(_) -> _),
        export("TerminateThread", 8, terminate_thread as extern "stdcall" fn(_, _) -> _),
        export("TlsAlloc", 0, tls_alloc as extern "stdcall" fn() -> _),
        export("TlsFree", 4, tls_free as extern "stdcall" fn(_) -> _),
        export("TlsGetValue", 4, tls_get_value as extern "stdcall" fn(_) -> _),
        export("TlsSetValue", 8, tls_set_value as extern "stdcall" fn(_, _) -> _),
        export("WaitForMultipleObjects", 16, wait_for_multiple_objects as extern "stdcall" fn(_, _, _, _) -> _),
        export("WaitForSingleObject", 8, wait_for_single_object as extern "stdcall" fn(_, _) -> _),
    ]
}

const INFINITE: u32 = u32::MAX;
pub const WAIT_OBJECT_0: u32 = 0;
pub const WAIT_TIMEOUT: u32 = 258;
pub const WAIT_FAILED: u32 = u32::MAX;
const TLS_OUT_OF_INDEXES: u32 = u32::MAX;

extern "stdcall" fn create_thread(
    _security: Address,
    stack_size: u32,
    function: u32,
    argument: u32,
    flags: u32,
    id: Address,
) -> u32 {
    let stack_size =
        if stack_size == 0 { state::get().program.stack_size.get().copied().unwrap_or(0) } else { stack_size };
    let announce = |number| if id == Address(0) { Ok(()) } else { id.write_u32(number).map_err(Error::from) };
    // Windows looks only at this flag and at whether the size is reserved, which is the same here. The library of C
    // of Revenant gives 1.
    const SUSPENDED: u32 = 0x04;
    let created = thread::spawn(Start { function, argument, stack_size }, flags & SUSPENDED != 0, announce);
    value_or(0, created.and_then(|thread| add(Object::Thread(thread))))
}

pub fn add(object: Object) -> Result<u32, Error> {
    state::get().objects().add(object).ok_or(Error::NOT_ENOUGH_MEMORY)
}

extern "stdcall" fn exit_thread(code: u32) {
    thread::exit(code)
}

extern "stdcall" fn get_current_thread_id() -> u32 {
    teb::get(teb::THREAD_ID)
}

extern "stdcall" fn get_exit_code_thread(handle: u32, code: Address) -> i32 {
    let object = state::get().objects().get(handle);
    success(match object {
        Some(Object::Thread(thread)) => code.write_u32(thread.code()).map_err(Error::from),
        _ => Err(Error::INVALID_HANDLE),
    })
}

extern "stdcall" fn sleep(milliseconds: u32) {
    thread::end_if_asked();
    thread::waiting(|| match milliseconds {
        0 => std::thread::yield_now(),
        _ => std::thread::sleep(Duration::from_millis(milliseconds.into())),
    });
    thread::end_if_asked();
}

/// The thread ends when it next waits, which is when the threads of games that are ended usually are.
extern "stdcall" fn terminate_thread(handle: u32, code: u32) -> i32 {
    let object = state::get().objects().get(handle);
    success(match object {
        Some(Object::Thread(thread)) if thread.id == get_current_thread_id() => thread::exit(code),
        Some(Object::Thread(thread)) => {
            thread::ask_to_end(&thread, code);
            Ok(())
        }
        _ => Err(Error::INVALID_HANDLE),
    })
}

/// Names share an event between programs, and there is only one program here.
extern "stdcall" fn create_event(_security: Address, stays_set: i32, is_set: i32, _name: Address) -> u32 {
    add_named(Object::Event(Arc::new(Signal::new(is_set != 0, stays_set != 0))))
}

extern "stdcall" fn create_semaphore(_security: Address, count: i32, limit: i32, _name: Address) -> u32 {
    match (u32::try_from(count), u32::try_from(limit)) {
        (Ok(count), Ok(limit)) if limit > 0 && count <= limit => {
            add_named(Object::Semaphore(Arc::new(Signal::counted(count)), limit))
        }
        _ => value_or(0, Err(Error::INVALID_PARAMETER)),
    }
}

/// Tells how many waits it ended before, if the program wants to know.
extern "stdcall" fn release_semaphore(handle: u32, more: i32, before: Address) -> i32 {
    let release = || {
        let object = state::get().objects().get(handle);
        let Some(Object::Semaphore(semaphore, limit)) = object else { return Err(Error::INVALID_HANDLE) };
        let more = u32::try_from(more).ok().filter(|&more| more > 0).ok_or(Error::INVALID_PARAMETER)?;
        let old = semaphore.release(more, limit).ok_or(Error::TOO_MANY_POSTS)?;
        if before != Address(0) {
            before.write_u32(old)?;
        }
        Ok(())
    };
    success(release())
}

/// A clean last error is how programs find out that they are the first ones with this name.
fn add_named(object: Object) -> u32 {
    let created = add(object);
    if created.is_ok() {
        state::set_last_error(0);
    }
    value_or(0, created)
}

fn event(handle: u32) -> Result<Arc<Signal>, Error> {
    let object = state::get().objects().get(handle);
    match object {
        Some(Object::Event(event)) => Ok(event),
        _ => Err(Error::INVALID_HANDLE),
    }
}

extern "stdcall" fn set_event(handle: u32) -> i32 {
    success(event(handle).map(|event| event.set()))
}

/// Lets others go on, and waits.
extern "stdcall" fn signal_and_wait(first: u32, second: u32, milliseconds: u32, _is_alertable: i32) -> u32 {
    if set_event(first) == 0 {
        return WAIT_FAILED;
    }
    wait_for_single_object(second, milliseconds)
}

extern "stdcall" fn reset_event(handle: u32) -> i32 {
    success(event(handle).map(|event| event.reset()))
}

extern "stdcall" fn pulse_event(handle: u32) -> i32 {
    success(event(handle).map(|event| event.pulse()))
}

/// As the names of events, the one of a mutex finds no other program.
extern "stdcall" fn create_mutex(_security: Address, is_owned: i32, _name: Address) -> u32 {
    let owner = if is_owned == 0 { 0 } else { get_current_thread_id() };
    add_named(Object::Lock(Arc::new(Lock::new(owner))))
}

/// Games ask for the mutex, or the semaphore, of another copy of themselves, or of their installer, to know whether it is running.
pub extern "stdcall" fn open_mutex(_access: u32, _is_inherited: i32, _name: Address) -> u32 {
    value_or(0, Err(Error::FILE_NOT_FOUND))
}

extern "stdcall" fn release_mutex(handle: u32) -> i32 {
    let object = state::get().objects().get(handle);
    success(match object {
        Some(Object::Lock(lock)) => lock.release(get_current_thread_id()).then_some(()).ok_or(Error::NOT_OWNER),
        _ => Err(Error::INVALID_HANDLE),
    })
}

/// Linux shares the processors by itself, so the wish is only accepted.
/// The handle that always means the thread that uses it, as in Windows.
const THIS_THREAD: u32 = 0xFFFF_FFFE;

/// Another handle of the same object, in the only process. The handle of the thread that calls, which is the same
/// number for every thread, becomes one of that thread.
extern "stdcall" fn duplicate_handle(
    from_process: u32,
    handle: u32,
    to_process: u32,
    to: Address,
    _access: u32,
    _inherited: i32,
    options: u32,
) -> i32 {
    const CLOSE_SOURCE: u32 = 0x01;
    let duplicate = || {
        if from_process != THIS_PROCESS || to_process != THIS_PROCESS {
            return Err(Error::INVALID_HANDLE);
        }
        let new = if handle == THIS_PROCESS {
            THIS_PROCESS
        } else {
            let object = if handle == THIS_THREAD {
                thread::current().map(Object::Thread)
            } else if options & CLOSE_SOURCE == 0 {
                state::get().objects().get(handle)
            } else {
                state::get().objects().remove(handle)
            };
            add(object.ok_or(Error::INVALID_HANDLE)?)?
        };
        Ok(to.write_u32(new)?)
    };
    success(duplicate())
}

extern "stdcall" fn get_current_thread() -> u32 {
    THIS_THREAD
}

/// The thread of a handle, which may be the one of the thread that calls.
fn thread_of(handle: u32) -> Result<Arc<thread::Thread>, Error> {
    let object =
        if handle == THIS_THREAD { thread::current().map(Object::Thread) } else { state::get().objects().get(handle) };
    match object {
        Some(Object::Thread(thread)) => Ok(thread),
        _ => Err(Error::INVALID_HANDLE),
    }
}

/// Returns how many times it was suspended before, or `u32::MAX`. It is stopped when this returns, unless it waits in
/// Windows, from where it does not come back until it is resumed.
extern "stdcall" fn suspend_thread(handle: u32) -> u32 {
    value_or(u32::MAX, thread_of(handle).map(|thread| thread::suspend(&thread)))
}

extern "stdcall" fn resume_thread(handle: u32) -> u32 {
    value_or(u32::MAX, thread_of(handle).map(|thread| thread::resume(&thread)))
}

/// Linux decides how long each thread runs.
extern "stdcall" fn set_thread_priority(handle: u32, _priority: i32) -> i32 {
    success(find_thread(handle))
}

/// All the threads have the normal priority, which is zero.
extern "stdcall" fn get_thread_priority(handle: u32) -> i32 {
    /// `THREAD_PRIORITY_ERROR_RETURN`.
    const FAILED: i32 = i32::MAX;
    value_or(FAILED, find_thread(handle).map(|()| 0))
}

fn find_thread(handle: u32) -> Result<(), Error> {
    let is_thread = handle == THIS_THREAD || matches!(state::get().objects().get(handle), Some(Object::Thread(_)));
    if is_thread { Ok(()) } else { Err(Error::INVALID_HANDLE) }
}

pub fn time_limit(milliseconds: u32) -> Option<Duration> {
    (milliseconds != INFINITE).then(|| Duration::from_millis(milliseconds.into()))
}

extern "stdcall" fn wait_for_multiple_objects(count: u32, handles: Address, all: i32, milliseconds: u32) -> u32 {
    thread::end_if_asked();
    value_or(
        WAIT_FAILED,
        read_signals(count, handles).map(|signals| {
            let signals: Vec<&Signal> = signals.iter().map(Waited::signal).collect();
            let found = thread::waiting(|| Signal::wait_for(&signals, all != 0, time_limit(milliseconds)));
            found.map_or(WAIT_TIMEOUT, |index| WAIT_OBJECT_0 + u32::try_from(index).unwrap_or(0))
        }),
    )
}

/// Keeps what a thread waits for alive meanwhile.
pub enum Waited {
    Event(Arc<Signal>),
    Thread(Arc<thread::Thread>),
    Process(Arc<super::child::Child>),
}

impl Waited {
    pub fn signal(&self) -> &Signal {
        match self {
            Self::Event(event) => event,
            Self::Thread(thread) => &thread.ended,
            Self::Process(process) => &process.ended,
        }
    }
}

pub fn read_signals(count: u32, handles: Address) -> Result<Vec<Waited>, Error> {
    const LIMIT: u32 = 64;
    if count == 0 || count > LIMIT {
        return Err(Error::INVALID_PARAMETER);
    }
    let read = |index: u32| {
        let handle = handles.after(index * 4)?.read_u32()?;
        let object = state::get().objects().get(handle);
        match object {
            Some(Object::Event(event) | Object::Semaphore(event, _)) => Ok(Waited::Event(event)),
            Some(Object::Thread(thread)) => Ok(Waited::Thread(thread)),
            Some(Object::Process(process)) => Ok(Waited::Process(process)),
            Some(Object::Lock(_)) => {
                state::get().report.add_not_found("WaitForMultipleObjects with a mutex".to_owned());
                Err(Error::INVALID_HANDLE)
            }
            _ => Err(Error::INVALID_HANDLE),
        }
    };
    (0..count).map(read).collect()
}

extern "stdcall" fn wait_for_single_object(handle: u32, milliseconds: u32) -> u32 {
    thread::end_if_asked();
    let limit = time_limit(milliseconds);
    let object = state::get().objects().get(handle);
    let done = match object {
        Some(Object::Event(event) | Object::Semaphore(event, _)) => thread::waiting(|| event.wait(limit)),
        Some(Object::Lock(lock)) => thread::waiting(|| lock.take(get_current_thread_id(), limit)),
        Some(Object::Thread(other)) => thread::waiting(|| other.ended.wait(limit)),
        Some(Object::Process(other)) => thread::waiting(|| other.ended.wait(limit)),
        _ => return value_or(WAIT_FAILED, Err(Error::INVALID_HANDLE)),
    };
    if done { WAIT_OBJECT_0 } else { WAIT_TIMEOUT }
}

extern "stdcall" fn interlocked_increment(number: Address) -> u32 {
    // A program that passes a bad address would have failed in Windows.
    number.with_shared(|number| number.fetch_add(1, Ordering::SeqCst).wrapping_add(1)).unwrap_or(0)
}

extern "stdcall" fn interlocked_decrement(number: Address) -> u32 {
    number.with_shared(|number| number.fetch_sub(1, Ordering::SeqCst).wrapping_sub(1)).unwrap_or(0)
}

/// Returns the number that was there.
extern "stdcall" fn interlocked_exchange(number: Address, value: u32) -> u32 {
    number.with_shared(|number| number.swap(value, Ordering::SeqCst)).unwrap_or(0)
}

/// Adds to a number, and returns the one that was there.
extern "stdcall" fn interlocked_exchange_add(number: Address, value: u32) -> u32 {
    number.with_shared(|number| number.fetch_add(value, Ordering::SeqCst)).unwrap_or(0)
}

/// Changes a number only if it is the expected one. Returns the number that was there.
extern "stdcall" fn interlocked_compare_exchange(number: Address, value: u32, expected: u32) -> u32 {
    let change = |number: &AtomicU32| {
        number.compare_exchange(expected, value, Ordering::SeqCst, Ordering::SeqCst).unwrap_or_else(|found| found)
    };
    number.with_shared(change).unwrap_or(0)
}

extern "stdcall" fn tls_alloc() -> u32 {
    let slot = state::get().threads().take_slot();
    value_or(TLS_OUT_OF_INDEXES, slot.ok_or(Error::NOT_ENOUGH_MEMORY))
}

extern "stdcall" fn tls_free(index: u32) -> i32 {
    let was_used = state::get().threads().free_slot(index);
    success(was_used.then_some(()).ok_or(Error::INVALID_PARAMETER))
}

/// Zero is a valid value, so success is told by a clean last error. Windows does not check if the slot is in use.
extern "stdcall" fn tls_get_value(index: u32) -> u32 {
    if index >= teb::SLOT_COUNT {
        return value_or(0, Err(Error::INVALID_PARAMETER));
    }
    state::set_last_error(0);
    teb::get(teb::slot(index))
}

extern "stdcall" fn tls_set_value(index: u32, value: u32) -> i32 {
    if index >= teb::SLOT_COUNT {
        return success(Err(Error::INVALID_PARAMETER));
    }
    teb::set(teb::slot(index), value);
    success(Ok(()))
}

extern "stdcall" fn switch_to_thread() -> i32 {
    std::thread::yield_now();
    TRUE
}

/// No function is ever called while a thread waits.
extern "stdcall" fn wait_for_many(count: u32, handles: Address, all: i32, milliseconds: u32, _alertable: i32) -> u32 {
    wait_for_multiple_objects(count, handles, all, milliseconds)
}
