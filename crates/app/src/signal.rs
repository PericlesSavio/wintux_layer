//! Something that threads wait for: an event, a semaphore, or the end of a thread.

#![deny(unsafe_code)]

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub struct Signal {
    /// How many waits it ends: zero when it is not set, and one for an event that is. Only used with `CHANGES`
    /// locked.
    count: AtomicU32,
    /// Whether it stays set after a thread stops waiting for it.
    stays_set: bool,
    /// How many times it was set and reset at once, which ends the waits that were going on. Only used with
    /// `CHANGES` locked.
    pulses: AtomicU32,
}

/// One lock for every signal. It lets a thread wait for several of them at once, and old games have few threads.
static CHANGES: Mutex<()> = Mutex::new(());
static CHANGED: Condvar = Condvar::new();

fn lock() -> MutexGuard<'static, ()> {
    CHANGES.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Signal {
    pub fn new(is_set: bool, stays_set: bool) -> Self {
        Self { count: AtomicU32::new(is_set.into()), stays_set, pulses: AtomicU32::new(0) }
    }

    /// A semaphore, which ends this many waits before it has to be released.
    pub fn counted(count: u32) -> Self {
        Self { count: AtomicU32::new(count), stays_set: false, pulses: AtomicU32::new(0) }
    }

    /// Ends more waits, unless they would be more than the limit. Returns how many it ended before.
    pub fn release(&self, more: u32, limit: u32) -> Option<u32> {
        let _changes = lock();
        let old = self.count.load(Ordering::Relaxed);
        self.count.store(old.checked_add(more).filter(|&new| new <= limit)?, Ordering::Relaxed);
        CHANGED.notify_all();
        Some(old)
    }

    /// Ends the waits that are going on, and stays reset (`PulseEvent`). Every thread that waits is woken, also for a
    /// signal that does not stay set, where Windows would wake only one.
    pub fn pulse(&self) {
        let _changes = lock();
        self.count.store(0, Ordering::Relaxed);
        self.pulses.fetch_add(1, Ordering::Relaxed);
        CHANGED.notify_all();
    }

    pub fn set(&self) {
        let _changes = lock();
        self.count.store(1, Ordering::Relaxed);
        CHANGED.notify_all();
    }

    pub fn reset(&self) {
        let _changes = lock();
        self.count.store(0, Ordering::Relaxed);
    }

    /// Waits until it is set. `false` when the time ends first; `None` means no limit.
    pub fn wait(&self, limit: Option<Duration>) -> bool {
        Self::wait_for(&[self], false, limit).is_some()
    }

    /// Whether the wait is over, and which signal ended it: zero when it had to be all of them. A signal that was
    /// pulsed since the wait began counts as set.
    fn find_set(signals: &[&Self], pulses: &[u32], needs_all: bool) -> Option<usize> {
        let mut are_set = signals.iter().zip(pulses).map(|(signal, &pulses)| {
            signal.count.load(Ordering::Relaxed) != 0 || signal.pulses.load(Ordering::Relaxed) != pulses
        });
        if needs_all { are_set.all(|is_set| is_set).then_some(0) } else { are_set.position(|is_set| is_set) }
    }

    /// Waits for one of several signals, or for all of them at the same time. Returns which one it was.
    pub fn wait_for(signals: &[&Self], needs_all: bool, limit: Option<Duration>) -> Option<usize> {
        let end = limit.and_then(|limit| Instant::now().checked_add(limit));
        let mut changes = lock();
        let pulses: Vec<u32> = signals.iter().map(|signal| signal.pulses.load(Ordering::Relaxed)).collect();
        let found = loop {
            if let Some(found) = Self::find_set(signals, &pulses, needs_all) {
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
            // A pulse ends a wait without the count.
            let count = signal.count.load(Ordering::Relaxed);
            signal.count.store(count.saturating_sub(1), Ordering::Relaxed);
        }
        Some(found)
    }
}

/// A lock that a thread may take several times (`CreateMutex`). The threads that wait receive it in the order in which
/// they came: one that gives it back and takes it again at once goes behind them.
pub struct Lock {
    holder: Mutex<Holder>,
    changed: Condvar,
}

#[derive(Default)]
struct Holder {
    /// The number of the thread that has the lock, or zero, and how many times it took it.
    thread: u32,
    times: u32,
    /// The threads that wait.
    queue: VecDeque<u32>,
}

impl Lock {
    /// `owner` is zero for a lock that nobody has.
    pub fn new(owner: u32) -> Self {
        let holder = Holder { thread: owner, times: 1, ..Holder::default() };
        Self { holder: Mutex::new(holder), changed: Condvar::new() }
    }

    fn holder(&self) -> MutexGuard<'_, Holder> {
        self.holder.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the lock for a thread. `false` when the time ends first.
    pub fn take(&self, thread: u32, limit: Option<Duration>) -> bool {
        let end = limit.and_then(|limit| Instant::now().checked_add(limit));
        let mut holder = self.holder();
        if holder.thread == thread {
            holder.times += 1;
            return true;
        }
        holder.queue.push_back(thread);
        while holder.thread != 0 || holder.queue.front() != Some(&thread) {
            holder = match end {
                None => self.changed.wait(holder).unwrap_or_else(PoisonError::into_inner),
                Some(end) => {
                    let left = end.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        holder.queue.retain(|&other| other != thread);
                        // The next one may be the first now.
                        self.changed.notify_all();
                        return false;
                    }
                    self.changed.wait_timeout(holder, left).unwrap_or_else(PoisonError::into_inner).0
                }
            };
        }
        holder.queue.pop_front();
        (holder.thread, holder.times) = (thread, 1);
        true
    }

    /// `false` when the thread does not have the lock.
    pub fn release(&self, thread: u32) -> bool {
        let mut holder = self.holder();
        if holder.thread != thread {
            return false;
        }
        holder.times -= 1;
        if holder.times == 0 {
            holder.thread = 0;
            self.changed.notify_all();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_goes_to_the_one_that_waits_and_not_back_to_the_same() {
        let lock = std::sync::Arc::new(Lock::new(1));
        let other = std::sync::Arc::clone(&lock);
        let waiter = std::thread::spawn(move || other.take(2, Some(Duration::from_secs(10))));
        while lock.holder().queue.is_empty() {
            std::thread::yield_now();
        }
        assert!(lock.take(1, None) && lock.release(1) && lock.release(1) && !lock.release(1));
        // The other is first, even if it did not wake yet.
        assert!(!lock.take(1, Some(Duration::ZERO)));
        assert!(waiter.join().unwrap() && lock.release(2));
        assert!(lock.take(1, Some(Duration::ZERO)));
    }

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

    #[test]
    fn semaphore_ends_as_many_waits_as_its_count() {
        let now = Some(Duration::ZERO);
        let semaphore = Signal::counted(1);
        assert_eq!(semaphore.release(1, 2), Some(1));
        assert_eq!(semaphore.release(1, 2), None);
        assert!(semaphore.wait(now) && semaphore.wait(now) && !semaphore.wait(now));
    }

    #[test]
    fn pulse_wakes_the_waits_going_on_and_stays_reset() {
        let signal = std::sync::Arc::new(Signal::new(true, true));
        let waiting = std::sync::Arc::clone(&signal);
        signal.pulse();
        assert!(!signal.wait(Some(Duration::ZERO)));
        signal.reset();
        let waiter = std::thread::spawn(move || waiting.wait(Some(Duration::from_secs(10))));
        // The other thread waits before the pulse, or the pulse comes first and it waits for nothing.
        while !waiter.is_finished() {
            std::thread::sleep(Duration::from_millis(20));
            signal.pulse();
        }
        assert!(waiter.join().unwrap());
        assert!(!signal.wait(Some(Duration::ZERO)));
    }
}
