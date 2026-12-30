//! Which window is in front, and which one is active.

use super::*;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub(super) fn top_of(s: &State, mut h: u32) -> u32 {
    while let Some(w) = s.windows.get(&h) {
        if w.style & WS_CHILD == 0 || w.parent == 0 {
            return h;
        }
        h = w.parent;
    }
    h
}

pub(super) fn activate(s: &mut State, window: u32) {
    let mut top = window;
    while let Some(w) = s.windows.get(&top).filter(|w| w.style & WS_CHILD != 0 && w.parent != 0) {
        let parent = w.parent;
        if surface::has_caption(w) {
            raise(s, top); // above its brothers
        }
        top = parent;
    }
    raise(s, top);
    lift_topmost(s, top);
    s.active = top;
}

/// The windows that stay above the others come to the front again after one of those is raised: on the desktop it is
/// the last one raised that shows.
fn lift_topmost(s: &mut State, raised: u32) {
    if s.windows.get(&raised).is_none_or(|w| w.z & TOPMOST != 0) {
        return;
    }
    let mut above: Vec<(u64, u32)> =
        s.windows.iter().filter(|(_, w)| w.z & TOPMOST != 0 && w.visible).map(|(&h, w)| (w.z, h)).collect();
    above.sort();
    for (_, h) in above {
        s.z_next += 1;
        let z = s.z_next;
        if let Some(w) = s.windows.get_mut(&h) {
            w.z = z | TOPMOST;
        }
    }
}

/// Bit of `z` of the windows that stay above the others (HWND_TOPMOST).
pub(super) const TOPMOST: u64 = 1 << 63;

fn raise(s: &mut State, top: u32) {
    s.z_next += 1;
    let z = s.z_next;
    if let Some(w) = s.windows.get_mut(&top) {
        w.z = z | w.z & TOPMOST;
    }
    // "Owned" windows (popups whose parent is `top`) always stay above the owner, in their existing order.
    let mut owned: Vec<(u64, u32)> =
        s.windows.iter().filter(|(_, w)| w.parent == top && w.style & WS_CHILD == 0).map(|(&h, w)| (w.z, h)).collect();
    owned.sort();
    for (_, h) in owned {
        raise(s, h);
    }
}

/// Order of SetWindowPos: puts a top-level window above all (0), below all (1), always above (-1), no longer so (-2) or
/// right below another one.
pub fn set_order(hwnd: u32, after: i32) {
    let s = &mut *STATE.lock().unwrap();
    if after == 0 && s.windows.get(&hwnd).is_some_and(|w| w.style & WS_CHILD != 0) {
        return raise(s, hwnd); // above its brothers
    }
    let Some(w) = s.windows.get_mut(&hwnd).filter(|w| w.style & WS_CHILD == 0) else { return };
    match after {
        -1 => w.z |= TOPMOST,
        -2 => w.z &= !TOPMOST,
        _ => {}
    }
    let mut order: Vec<(u64, u32)> =
        s.windows.iter().filter(|(_, w)| w.style & WS_CHILD == 0).map(|(&h, w)| (w.z, h)).collect();
    order.sort();
    let kind = s.windows[&hwnd].z & TOPMOST;
    let from = order.iter().position(|o| o.1 == hwnd).unwrap();
    if after <= 0 {
        // already the highest of its kind: nothing to do
        if order.get(from + 1).is_some_and(|o| o.0 & TOPMOST == kind) {
            raise(s, hwnd);
            lift_topmost(s, hwnd);
        }
        return;
    }
    let moved = order.remove(from);
    let at = if after == 1 { Some(0) } else { order.iter().position(|o| o.1 == after as u32) };
    let Some(at) = at.filter(|at| *at != from) else { return };
    order.insert(at, moved);
    for (_, h) in order {
        s.z_next += 1;
        let z = s.z_next;
        if let Some(w) = s.windows.get_mut(&h) {
            w.z = z | w.z & TOPMOST;
        }
    }
}

/// The keyboard is with another program.
pub(super) static AWAY: AtomicBool = AtomicBool::new(false);

/// Another program has the keyboard.
pub(super) fn away() -> bool {
    AWAY.load(Ordering::Relaxed)
}

/// Window that was last told it is the active one.
static ANNOUNCED: AtomicU32 = AtomicU32::new(0);

/// The windows of the program heard that it lost the keyboard.
static LOST: AtomicBool = AtomicBool::new(false);

/// Every top-level window hears that the program got or lost the keyboard, not only the active one: a game that pauses
/// with one message and continues with the other would stay paused if a message box got one of them.
fn tell_all(message: u32, on: u32) {
    let top: Vec<u32> = {
        let s = STATE.lock().unwrap();
        s.windows.iter().filter(|(_, w)| w.style & WS_CHILD == 0).map(|(&h, _)| h).collect()
    };
    for h in top {
        send(h, message, on, 0);
    }
}

/// Tells the windows of the program which one is active: games start, pause and continue with these messages.
pub(super) fn announce_active() {
    let now = {
        let s = STATE.lock().unwrap();
        // an icon is not active: it becomes so once restored, and programs look at which of the two it is when told
        let shown = s.windows.get(&s.active).is_some_and(|w| w.visible && !w.minimized);
        if shown && !AWAY.load(Ordering::Relaxed) { s.active } else { 0 }
    };
    if super::is_saver() && ANNOUNCED.load(Ordering::Relaxed) != 0 {
        return; // it ends when it stops being the active one
    }
    let before = ANNOUNCED.swap(now, Ordering::Relaxed);
    if before == now {
        return;
    }
    if before != 0 {
        send(before, WM_ACTIVATE, 0, now);
        if now == 0 {
            LOST.store(true, Ordering::Relaxed);
            tell_all(WM_ACTIVATEAPP, 0);
        }
    }
    if now != 0 {
        if before == 0 && LOST.swap(false, Ordering::Relaxed) {
            tell_all(WM_ACTIVATEAPP, 1);
        } else if before == 0 {
            // The first time only the active window hears it. Windows tells all of them, but while the window is being
            // created; here it is later, and SimTower would bring its main window above its opening picture.
            send(now, WM_ACTIVATEAPP, 1, 0);
        }
        send(now, WM_ACTIVATE, 1, before);
    }
}
