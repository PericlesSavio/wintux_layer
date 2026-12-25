//! Functions that the game wants to be called from time to time, in a thread that is not one of its own.

#![deny(unsafe_code)]

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::call::call_game;
use crate::modules::{self, Reason};
use crate::signal::Signal;
use crate::state;
use crate::thread::{self, Start};

pub struct Timers {
    /// By number.
    active: BTreeMap<u32, (Instant, Timer)>,
    last: u32,
    /// Functions to call as soon as possible, with their arguments, in order.
    calls: VecDeque<(u32, [u32; 5])>,
    has_thread: bool,
    /// Set when there is a new timer.
    changed: Arc<Signal>,
    /// The timer whose function is being called, and what is set when it returns.
    running: Option<(u32, Arc<Signal>)>,
}

#[derive(Clone, Copy)]
pub struct Timer {
    /// `None` to be called only once.
    pub period: Option<Duration>,
    pub function: u32,
    pub user: u32,
}

impl Default for Timers {
    fn default() -> Self {
        Self {
            active: BTreeMap::new(),
            last: 0,
            calls: VecDeque::new(),
            has_thread: false,
            changed: Arc::new(Signal::new(false, false)),
            running: None,
        }
    }
}

impl Timers {
    /// `false` when there is no such timer.
    fn remove(&mut self, number: u32) -> bool {
        self.active.remove(&number).is_some()
    }

    /// Takes a timer whose time has come, or says how long until the next one.
    fn due(&mut self, now: Instant) -> Result<(u32, Timer), Option<Duration>> {
        let first = self.active.iter().min_by_key(|(_, (at, _))| *at);
        let (&number, &(at, timer)) = first.ok_or(None)?;
        if at > now {
            return Err(Some(at - now));
        }
        match timer.period {
            // After a long pause, the calls that were lost are not made up for.
            Some(period) => self.active.insert(number, (now.max(at + period), timer)),
            None => self.active.remove(&number),
        };
        Ok((number, timer))
    }
}

/// Ends a timer. `false` when there is no such timer.
///
/// Its function may be running now. With the one processor of the time, whose timers came before all the rest, it would
/// have returned already, and games count on it: The Broken Land then frees the sound that the function fills. It is
/// not waited for longer, because it may be waiting for this same thread.
pub fn end(number: u32) -> bool {
    const LONGEST: Duration = Duration::from_millis(100);
    let mut timers = state::get().timers();
    let was_there = timers.remove(number);
    let running = timers.running.clone().filter(|&(running, _)| running == number);
    drop(timers);
    if let Some((_, returned)) = running
        && !IS_OF_TIMERS.get()
    {
        thread::waiting(|| returned.wait(Some(LONGEST)));
    }
    was_there
}

thread_local! {
    /// Whether this is the thread of the timers, which cannot wait for itself.
    static IS_OF_TIMERS: Cell<bool> = const { Cell::new(false) };
}

/// Starts the thread of the timers, if it is not there yet. `false` when it cannot start.
fn has_thread(timers: &mut Timers) -> bool {
    if !timers.has_thread {
        timers.has_thread = thread::spawn_ours(run).is_ok();
    }
    timers.has_thread
}

/// Returns the number of the new timer, or zero if there can be none.
pub fn add(delay: Duration, timer: Timer) -> u32 {
    let mut timers = state::get().timers();
    if !has_thread(&mut timers) {
        return 0;
    }
    timers.last += 1;
    let number = timers.last;
    timers.active.insert(number, (Instant::now() + delay, timer));
    timers.changed.set();
    number
}

/// Calls a function of the game from the thread of the timers, as soon as it can, after the calls asked before.
pub fn call_soon(function: u32, arguments: [u32; 5]) {
    let mut timers = state::get().timers();
    if has_thread(&mut timers) {
        timers.calls.push_back((function, arguments));
        timers.changed.set();
    }
}

/// The thread of all timers.
extern "stdcall" fn run(_: &Start) {
    IS_OF_TIMERS.set(true);
    modules::notify(Reason::ThreadStarts);
    loop {
        let call = state::get().timers().calls.pop_front();
        if let Some((function, arguments)) = call {
            call_game(function, arguments);
            continue;
        }
        let (due, changed) = {
            let mut timers = state::get().timers();
            let due = timers.due(Instant::now());
            if let Ok((number, _)) = due {
                timers.running = Some((number, Arc::new(Signal::new(false, true))));
            }
            (due, Arc::clone(&timers.changed))
        };
        match due {
            Ok((number, timer)) => {
                call_game(timer.function, [number, 0, timer.user, 0, 0]);
                let running = state::get().timers().running.take();
                if let Some((_, returned)) = running {
                    returned.set();
                }
            }
            Err(left) => {
                changed.wait(left);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timers_are_due_in_order_and_come_back() {
        let mut timers = Timers::default();
        let start = Instant::now();
        let after = |milliseconds| start + Duration::from_millis(milliseconds);
        let timer = |function, period| Timer { period, function, user: 0 };
        timers.active.insert(1, (after(20), timer(1, None)));
        timers.active.insert(2, (after(10), timer(2, Some(Duration::from_millis(15)))));
        let mut called = |now| timers.due(after(now)).map(|(number, timer)| (number, timer.function));
        assert_eq!(called(4), Err(Some(Duration::from_millis(6))));
        assert_eq!(called(10), Ok((2, 2)));
        assert_eq!(called(30), Ok((1, 1)));
        assert_eq!(called(30), Ok((2, 2)));
        assert_eq!(called(100), Ok((2, 2)));
        assert!(timers.remove(2) && !timers.remove(2) && !timers.remove(1));
        assert_eq!(timers.due(after(200)).map(|_| ()), Err(None));
    }
}
