//! Time: the clock of the program, which stops while a picture is made, and the timers.

use super::*;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

pub(super) static WAITS: AtomicU32 = AtomicU32::new(0);

static VNOW: AtomicU32 = AtomicU32::new(0);

static START: Mutex<Option<Instant>> = Mutex::new(None);

/// Process clock in ms. In capture mode it is virtual (advances on each idle frame).
pub fn now_ms() -> u32 {
    let now = if shot_mode() { VNOW.load(Ordering::Relaxed) } else { real_ms() };
    now.wrapping_add(skip::skipped_ms())
}

/// Real clock in ms since first use (also in capture mode, for busy waits).
pub fn real_ms() -> u32 {
    START.lock().unwrap().get_or_insert_with(Instant::now).elapsed().as_millis() as u32
}

/// Advances the virtual clock (capture mode). No effect in normal mode.
pub fn tick_virtual(ms: u32) {
    if shot_mode() {
        VNOW.fetch_add(ms, Ordering::Relaxed);
    }
}

/// The clock, as a program reads it. In capture mode a program that does nothing but read it is waiting for time to
/// pass, so after some equal answers it does: 1 ms, or `WIN16_BUSY_MS` for those that draw while they wait.
pub fn read_clock() -> u32 {
    skip::look();
    static STEP: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    static LAST: AtomicU32 = AtomicU32::new(0);
    static EQUAL: AtomicU32 = AtomicU32::new(0);
    let now = now_ms();
    if LAST.swap(now, Ordering::Relaxed) != now {
        EQUAL.store(0, Ordering::Relaxed);
    } else if EQUAL.fetch_add(1, Ordering::Relaxed) >= 100 {
        let given = || std::env::var("WIN16_BUSY_MS").ok()?.parse().ok();
        tick_virtual(*STEP.get_or_init(|| given().unwrap_or(1)));
        skip::go_on();
    }
    now
}

pub(super) fn advance_virtual(ms: u32) {
    VNOW.fetch_add(ms, Ordering::Relaxed);
}

/// Remaining wait frames of the script; consumes one and returns true if there was one.
pub(super) fn take_wait() -> bool {
    let w = WAITS.load(Ordering::Relaxed);
    if w > 0 {
        WAITS.store(w - 1, Ordering::Relaxed);
        true
    } else {
        false
    }
}

/// The waits of the script also pass for a program that never rests, such as one with a timer of 1 ms.
pub(super) fn wait_without_rest() {
    static SINCE: AtomicU32 = AtomicU32::new(0);
    const LONG: u32 = 100;
    static LEFT: AtomicU32 = AtomicU32::new(0);
    let (now, left) = (now_ms(), WAITS.load(Ordering::Relaxed));
    if LEFT.swap(left, Ordering::Relaxed) != left {
        SINCE.store(now, Ordering::Relaxed);
    } else if left > 0 && now.wrapping_sub(SINCE.load(Ordering::Relaxed)) >= LONG {
        take_wait();
    }
}

pub(super) struct Timer {
    pub hwnd: u32,
    pub id: u32,
    pub interval: u32,
    pub due: u32,
    pub proc_: u32,
}

pub(super) fn fire_timers() {
    let now = now_ms();
    let mut s = STATE.lock().unwrap();
    let mut fire = Vec::new();
    for t in s.timers.iter_mut() {
        if now.wrapping_sub(t.due) < 0x8000_0000 {
            t.due = now + t.interval;
            fire.push(Msg { hwnd: t.hwnd, message: WM_TIMER, wparam: t.id, lparam: t.proc_ });
        }
    }
    for m in fire {
        // at most one pending WM_TIMER per timer
        if !s.timer_msgs.iter().any(|q| q.hwnd == m.hwnd && q.wparam == m.wparam) {
            s.timer_msgs.push_back(m);
        }
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn SetTimer(hwnd: u32, id: u32, ms: u32, proc_: u32) -> u32 {
    let mut s = STATE.lock().unwrap();
    let id = if hwnd == 0 && id == 0 {
        (0x1000..0xFFFF).find(|id| !s.timers.iter().any(|t| t.hwnd == 0 && t.id == *id)).unwrap_or(0)
    } else {
        id
    };
    s.timers.retain(|t| !(t.hwnd == hwnd && t.id == id));
    let interval = ms.max(10);
    let due = now_ms() + interval;
    s.timers.push(Timer { hwnd, id, interval, due, proc_ });
    id
}

#[allow(non_snake_case)]
pub extern "stdcall" fn KillTimer(hwnd: u32, id: u32) -> i32 {
    let mut s = STATE.lock().unwrap();
    let n = s.timers.len();
    s.timers.retain(|t| !(t.hwnd == hwnd && t.id == id));
    s.timer_msgs.retain(|m| !(m.hwnd == hwnd && m.wparam == id));
    (s.timers.len() != n) as i32
}
