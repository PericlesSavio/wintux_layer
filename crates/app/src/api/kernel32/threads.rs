//! Threads, what they wait for and what is only theirs.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::api::error::{Error, success, value_or};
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
        export("CreateThread", 24, create_thread as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("ExitThread", 4, exit_thread as extern "stdcall" fn(_) -> _),
        export("GetCurrentThreadId", 0, get_current_thread_id as extern "stdcall" fn() -> _),
        export("GetExitCodeThread", 8, get_exit_code_thread as extern "stdcall" fn(_, _) -> _),
        export("InterlockedDecrement", 4, interlocked_decrement as extern "stdcall" fn(_) -> _),
        export("InterlockedIncrement", 4, interlocked_increment as extern "stdcall" fn(_) -> _),
        export("ReleaseMutex", 4, release_mutex as extern "stdcall" fn(_) -> _),
        export("ResetEvent", 4, reset_event as extern "stdcall" fn(_) -> _),
        export("SetEvent", 4, set_event as extern "stdcall" fn(_) -> _),
        export("SetThreadPriority", 8, set_thread_priority as extern "stdcall" fn(_, _) -> _),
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
const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 258;
const WAIT_FAILED: u32 = u32::MAX;
const TLS_OUT_OF_INDEXES: u32 = u32::MAX;

/// The flags would create a stopped thread, which is not supported yet.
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
    let created = match flags {
        0 => thread::spawn(Start { function, argument, stack_size }, announce),
        _ => Err(Error::INVALID_PARAMETER),
    };
    value_or(0, created.and_then(|thread| add(Object::Thread(thread))))
}

fn add(object: Object) -> Result<u32, Error> {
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
    match milliseconds {
        0 => std::thread::yield_now(),
        _ => std::thread::sleep(Duration::from_millis(milliseconds.into())),
    }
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

extern "stdcall" fn reset_event(handle: u32) -> i32 {
    success(event(handle).map(|event| event.reset()))
}

/// As the names of events, the one of a mutex finds no other program.
extern "stdcall" fn create_mutex(_security: Address, is_owned: i32, _name: Address) -> u32 {
    let owner = if is_owned == 0 { 0 } else { get_current_thread_id() };
    add_named(Object::Lock(Arc::new(Lock::new(owner))))
}

extern "stdcall" fn release_mutex(handle: u32) -> i32 {
    let object = state::get().objects().get(handle);
    success(match object {
        Some(Object::Lock(lock)) => lock.release(get_current_thread_id()).then_some(()).ok_or(Error::NOT_OWNER),
        _ => Err(Error::INVALID_HANDLE),
    })
}

/// Linux shares the processors by itself, so the wish is only accepted.
extern "stdcall" fn set_thread_priority(handle: u32, _priority: i32) -> i32 {
    let object = state::get().objects().get(handle);
    success(if matches!(object, Some(Object::Thread(_))) { Ok(()) } else { Err(Error::INVALID_HANDLE) })
}

fn time_limit(milliseconds: u32) -> Option<Duration> {
    (milliseconds != INFINITE).then(|| Duration::from_millis(milliseconds.into()))
}

extern "stdcall" fn wait_for_multiple_objects(count: u32, handles: Address, all: i32, milliseconds: u32) -> u32 {
    thread::end_if_asked();
    value_or(
        WAIT_FAILED,
        read_signals(count, handles).map(|signals| {
            let signals: Vec<&Signal> = signals.iter().map(Waited::signal).collect();
            let found = Signal::wait_for(&signals, all != 0, time_limit(milliseconds));
            found.map_or(WAIT_TIMEOUT, |index| WAIT_OBJECT_0 + u32::try_from(index).unwrap_or(0))
        }),
    )
}

/// Keeps what a thread waits for alive meanwhile.
enum Waited {
    Event(Arc<Signal>),
    Thread(Arc<thread::Thread>),
}

impl Waited {
    fn signal(&self) -> &Signal {
        match self {
            Self::Event(event) => event,
            Self::Thread(thread) => &thread.ended,
        }
    }
}

fn read_signals(count: u32, handles: Address) -> Result<Vec<Waited>, Error> {
    const LIMIT: u32 = 64;
    if count == 0 || count > LIMIT {
        return Err(Error::INVALID_PARAMETER);
    }
    let read = |index: u32| {
        let handle = handles.after(index * 4)?.read_u32()?;
        let object = state::get().objects().get(handle);
        match object {
            Some(Object::Event(event)) => Ok(Waited::Event(event)),
            Some(Object::Thread(thread)) => Ok(Waited::Thread(thread)),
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
        Some(Object::Event(event)) => event.wait(limit),
        Some(Object::Lock(lock)) => lock.take(get_current_thread_id(), limit),
        Some(Object::Thread(thread)) => thread.ended.wait(limit),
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
