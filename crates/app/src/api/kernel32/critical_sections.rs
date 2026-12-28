//! Critical sections: locks in the memory of the game. They are used so often, at every memory allocation of many
//! games, that the common case makes no call to Linux.

use std::sync::atomic::Ordering;

use crate::api::error::TRUE;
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
        export("InitializeCriticalSectionAndSpinCount", 8, initialize_with_spin as extern "stdcall" fn(_, _) -> _),
        export("LeaveCriticalSection", 4, leave as extern "stdcall" fn(_) -> _),
    ]
}

/// `CRITICAL_SECTION`: debug information, lock count, recursion count, owner, semaphore and spin count.
const SIZE: usize = 24;
const LOCK_COUNT: u32 = 4;
const RECURSION: u32 = 8;
const OWNER: u32 = 12;
/// Where Windows keeps a semaphore and the spin count, we keep two numbers: the turn of who has the section, or of the
/// next one to have it, and the turn that the next thread to come takes. They are equal when it is free. So the threads
/// have it in the order in which they came, as in Windows NT: one that leaves it and enters again at once, as the
/// thread of Audiere does, goes behind the ones that wait.
const TURN: u32 = 16;
const NEXT_TURN: u32 = 20;

/// Windows has no way to answer that the address is wrong: the program would fail there.
fn must_work<T>(result: Result<T, BadAddress>) -> T {
    result.unwrap_or_else(|BadAddress| {
        report::fail("the program failed: it used a critical section at an invalid address");
        report::end(1)
    })
}

/// Some games pack their structures, and have sections at addresses that are not multiples of four, where Linux does not
/// wait. The fields are then up to three bytes earlier: they stay inside the section, as the first one is not used.
fn aligned(section: Address) -> Address {
    Address(section.0 & !3)
}

extern "stdcall" fn initialize(section: Address) {
    must_work(section.write(&[0; SIZE]));
    // Windows counts from minus one.
    must_work(aligned(section).after(LOCK_COUNT).and_then(|count| count.write_u32(u32::MAX)));
}

/// How many times to try before sleeping makes no difference.
extern "stdcall" fn initialize_with_spin(section: Address, _times: u32) -> i32 {
    initialize(section);
    TRUE
}

extern "stdcall" fn delete(section: Address) {
    must_work(section.write(&[0; SIZE]));
}

extern "stdcall" fn enter(section: Address) {
    must_work(try_enter(aligned(section)));
}

fn try_enter(section: Address) -> Result<(), BadAddress> {
    let current = teb::get(teb::THREAD_ID);
    let recursion = section.after(RECURSION)?;
    // Only this thread writes its own number there, so the answer cannot change meanwhile.
    if section.after(OWNER)?.with_shared(|owner| owner.load(Ordering::Relaxed))? == current {
        return recursion.write_u32(recursion.read_u32()?.wrapping_add(1));
    }
    let own = section.after(NEXT_TURN)?.with_shared(|next| next.fetch_add(1, Ordering::SeqCst))?;
    section.after(TURN)?.with_shared(|turn| {
        if turn.load(Ordering::SeqCst) != own {
            // A thread that waits here may be suspended by the one that has the section.
            thread::waiting(|| {
                loop {
                    let now = turn.load(Ordering::SeqCst);
                    if now == own {
                        break;
                    }
                    linux::wait_while_equal(turn, now);
                }
            });
        }
    })?;
    section.after(OWNER)?.with_shared(|owner| owner.store(current, Ordering::Relaxed))?;
    recursion.write_u32(1)
}

extern "stdcall" fn leave(section: Address) {
    must_work(try_leave(aligned(section)));
}

fn try_leave(section: Address) -> Result<(), BadAddress> {
    let recursion = section.after(RECURSION)?;
    let left = recursion.read_u32()?.wrapping_sub(1);
    recursion.write_u32(left)?;
    if left != 0 {
        return Ok(());
    }
    section.after(OWNER)?.with_shared(|owner| owner.store(0, Ordering::Relaxed))?;
    let now = section.after(TURN)?.with_shared(|turn| turn.fetch_add(1, Ordering::SeqCst))?.wrapping_add(1);
    // Who comes after this look sees that its turn has come, and does not sleep.
    if section.after(NEXT_TURN)?.with_shared(|next| next.load(Ordering::SeqCst))? != now {
        // Only one of them has this turn, and Linux does not know which.
        section.after(TURN)?.with_shared(linux::wake_all)?;
    }
    Ok(())
}
