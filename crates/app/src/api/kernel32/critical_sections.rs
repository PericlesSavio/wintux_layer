//! Critical sections: locks in the memory of the game. They are used so often, at every memory allocation of many
//! games, that the common case makes no call to Linux.

use std::sync::atomic::Ordering;

use crate::api::{Export, export};
use crate::guest::{Address, BadAddress};
use crate::linux;
use crate::report;
use crate::{teb, thread};

pub fn exports() -> Vec<Export> {
    vec![
        export("DeleteCriticalSection", 4, delete as extern "stdcall" fn(_) -> _),
        export("EnterCriticalSection", 4, enter as extern "stdcall" fn(_) -> _),
        export("InitializeCriticalSection", 4, initialize as extern "stdcall" fn(_) -> _),
        export("LeaveCriticalSection", 4, leave as extern "stdcall" fn(_) -> _),
    ]
}

/// `CRITICAL_SECTION`: debug information, lock count, recursion count, owner, semaphore and spin count.
const SIZE: usize = 24;
const LOCK_COUNT: usize = 4;
const RECURSION: u32 = 8;
const OWNER: u32 = 12;
/// Where Windows keeps a semaphore, we keep the state of the lock.
const LOCK: u32 = 16;

const FREE: u32 = 0;
const TAKEN: u32 = 1;
/// Taken, and another thread may be sleeping.
const WANTED: u32 = 2;

/// Windows has no way to answer that the address is wrong: the program would fail there.
fn must_work<T>(result: Result<T, BadAddress>) -> T {
    result.unwrap_or_else(|BadAddress| {
        report::fail("the program failed: it used a critical section at an invalid address");
        report::end(1)
    })
}

extern "stdcall" fn initialize(section: Address) {
    let mut fields = [0; SIZE];
    // Windows counts from minus one.
    fields[LOCK_COUNT..LOCK_COUNT + 4].fill(0xFF);
    must_work(section.write(&fields));
}

extern "stdcall" fn delete(section: Address) {
    must_work(section.write(&[0; SIZE]));
}

extern "stdcall" fn enter(section: Address) {
    must_work(try_enter(section));
}

fn try_enter(section: Address) -> Result<(), BadAddress> {
    let current = teb::get(teb::THREAD_ID);
    let recursion = section.after(RECURSION)?;
    // Only this thread writes its own number there, so the answer cannot change meanwhile.
    if section.after(OWNER)?.with_shared(|owner| owner.load(Ordering::Relaxed))? == current {
        return recursion.write_u32(recursion.read_u32()?.wrapping_add(1));
    }
    section.after(LOCK)?.with_shared(|lock| {
        if lock.compare_exchange(FREE, TAKEN, Ordering::Acquire, Ordering::Relaxed).is_err() {
            // A thread that waits here may be suspended by the one that has the section.
            thread::waiting(|| {
                while lock.swap(WANTED, Ordering::Acquire) != FREE {
                    linux::wait_while_equal(lock, WANTED);
                }
            });
        }
    })?;
    section.after(OWNER)?.with_shared(|owner| owner.store(current, Ordering::Relaxed))?;
    recursion.write_u32(1)
}

extern "stdcall" fn leave(section: Address) {
    must_work(try_leave(section));
}

fn try_leave(section: Address) -> Result<(), BadAddress> {
    let recursion = section.after(RECURSION)?;
    let left = recursion.read_u32()?.wrapping_sub(1);
    recursion.write_u32(left)?;
    if left != 0 {
        return Ok(());
    }
    section.after(OWNER)?.with_shared(|owner| owner.store(0, Ordering::Relaxed))?;
    section.after(LOCK)?.with_shared(|lock| {
        if lock.swap(FREE, Ordering::Release) == WANTED {
            linux::wake_one(lock);
        }
    })
}
