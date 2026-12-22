//! Something that threads wait for: an event, or the end of a thread.

#![deny(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub struct Signal {
    /// Only used with `CHANGES` locked.
    is_set: AtomicBool,
    /// Whether it stays set after a thread stops waiting for it.
    stays_set: bool,
}

/// One lock for every signal. It lets a thread wait for several of them at once, and old games have few threads.
static CHANGES: Mutex<()> = Mutex::new(());
static CHANGED: Condvar = Condvar::new();

fn lock() -> MutexGuard<'static, ()> {
    CHANGES.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Signal {
    pub fn new(is_set: bool, stays_set: bool) -> Self {
        Self { is_set: AtomicBool::new(is_set), stays_set }
    }

    pub fn set(&self) {
        let _changes = lock();
        self.is_set.store(true, Ordering::Relaxed);
        CHANGED.notify_all();
    }

    pub fn reset(&self) {
        let _changes = lock();
        self.is_set.store(false, Ordering::Relaxed);
    }

    /// Waits until it is set. `false` when the time ends first; `None` means no limit.
    pub fn wait(&self, limit: Option<Duration>) -> bool {
        Self::wait_for(&[self], false, limit).is_some()
    }

    /// Whether the wait is over, and which signal ended it: zero when it had to be all of them.
    fn find_set(signals: &[&Self], needs_all: bool) -> Option<usize> {
        let mut are_set = signals.iter().map(|signal| signal.is_set.load(Ordering::Relaxed));
        if needs_all { are_set.all(|is_set| is_set).then_some(0) } else { are_set.position(|is_set| is_set) }
    }

    /// Waits for one of several signals, or for all of them at the same time. Returns which one it was.
    pub fn wait_for(signals: &[&Self], needs_all: bool, limit: Option<Duration>) -> Option<usize> {
        let end = limit.and_then(|limit| Instant::now().checked_add(limit));
        let mut changes = lock();
        let found = loop {
            if let Some(found) = Self::find_set(signals, needs_all) {
                break found;
            }
            changes = match end {
                None => CHANGED.wait(changes).unwrap_or_else(PoisonError::into_inner),
                Some(end) => {
                    let left = end.checked_duration_since(Instant::now()).filter(|left| !left.is_zero())?;
                    CHANGED.wait_timeout(changes, left).unwrap_or_else(PoisonError::into_inner).0
                }
            };
        };
        let used = if needs_all { signals } else { &signals[found..=found] };
        for signal in used.iter().filter(|signal| !signal.stays_set) {
            signal.is_set.store(false, Ordering::Relaxed);
        }
        Some(found)
    }
}

/// A lock that a thread may take several times (`CreateMutex`).
pub struct Lock {
    is_free: Signal,
    /// Only the owner changes it: its number and how many times it took the lock.
    owner: Mutex<(u32, u32)>,
}

impl Lock {
    /// `owner` is zero for a lock that nobody has.
    pub fn new(owner: u32) -> Self {
        Self { is_free: Signal::new(owner == 0, false), owner: Mutex::new((owner, 1)) }
    }

    fn owner(&self) -> MutexGuard<'_, (u32, u32)> {
        self.owner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the lock for a thread. `false` when the time ends first.
    pub fn take(&self, thread: u32, limit: Option<Duration>) -> bool {
        {
            let mut owner = self.owner();
            if owner.0 == thread {
                owner.1 += 1;
                return true;
            }
        }
        let is_taken = self.is_free.wait(limit);
        if is_taken {
            *self.owner() = (thread, 1);
        }
        is_taken
    }

    /// `false` when the thread does not have the lock.
    pub fn release(&self, thread: u32) -> bool {
        let mut owner = self.owner();
        if owner.0 != thread {
            return false;
        }
        owner.1 -= 1;
        if owner.1 == 0 {
            owner.0 = 0;
            self.is_free.set();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_for_several_uses_only_what_it_waited_for() {
        let now = Some(Duration::ZERO);
        let [first, second] = [Signal::new(false, false), Signal::new(true, false)];
        assert_eq!(Signal::wait_for(&[&first, &second], true, now), None);
        // Nothing was used, because not all of them were set.
        assert_eq!(Signal::wait_for(&[&first, &second], false, now), Some(1));
        assert_eq!(Signal::wait_for(&[&first, &second], false, now), None);
        first.set();
        second.set();
        assert_eq!(Signal::wait_for(&[&first, &second], true, now), Some(0));
        assert!(!first.wait(now) && !second.wait(now));
    }
}
