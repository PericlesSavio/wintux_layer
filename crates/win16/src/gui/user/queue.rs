//! The queue of messages, and what is done while there are none.

use super::*;

pub(super) unsafe fn write_msg(out: *mut u32, m: Msg) {
    unsafe {
        *out = m.hwnd;
        *out.add(1) = m.message;
        *out.add(2) = m.wparam;
        *out.add(3) = m.lparam;
        *out.add(4) = now_ms();
        let (cx, cy) = input::cursor();
        *out.add(5) = cx as u32;
        *out.add(6) = cy as u32;
    }
}

/// Next message: WM_QUIT, then queue, then pending WM_PAINT.
pub(super) fn next_message(remove: bool) -> Option<Msg> {
    next_message_filtered(remove, 0, 0, 0)
}

pub(super) fn is_descendant(s: &State, mut h: u32, root: u32) -> bool {
    for _ in 0..16 {
        match s.windows.get(&h) {
            Some(w) if w.parent != 0 => h = w.parent,
            _ => return false,
        }
        if h == root {
            return true;
        }
    }
    false
}

/// Like `next_message`, honoring the window filter (`hwnd`, 0 = any) and the message range filter
/// (`min..=max`, both 0 = all), like `PeekMessage`/`GetMessage`.
pub(super) fn next_message_filtered(remove: bool, hwnd: u32, min: u32, max: u32) -> Option<Msg> {
    input::pump(); // pending input and expired timers become messages
    help::run();
    let in_range = |m: u32| (min == 0 && max == 0) || (m >= min && m <= max);
    let mut s = STATE.lock().unwrap();
    if is_saver() {
        if s.queue.iter().any(skip::is_asked) {
            skip::start();
        }
        s.queue.retain(|m| !mouse::is_hand(m.message)); // any of them would end it
    }
    open_menu::drop_late_commands(&mut s);
    // the window filter includes children, as in Windows
    let for_window = |s: &State, h: u32| hwnd == 0 || h == hwnd || is_descendant(s, h, hwnd);
    // Before the messages that are waiting, as in Windows 3.1: programs in Turbo Pascal have no main window any more to
    // give them to. It is delivered once: a program that keeps polling after it has seen it does not get it again.
    if in_range(WM_QUIT)
        && let Some(code) = if remove { s.quit.take() } else { s.quit }
    {
        return Some(Msg { hwnd: 0, message: WM_QUIT, wparam: code, lparam: 0 });
    }
    if let Some(i) = s.queue.iter().position(|m| in_range(m.message) && for_window(&s, m.hwnd)) {
        let m = open_menu::as_delivered(s.queue[i]);
        if remove {
            s.queue.remove(i);
            if m.message == WM_MOUSEMOVE && s.capture == 0 {
                drop(s);
                send(m.hwnd, WM_SETCURSOR, m.hwnd, 1 | (WM_MOUSEMOVE << 16)); // HTCLIENT
            }
        }
        return Some(m);
    }
    if in_range(WM_PAINT)
        && let Some((&h, _)) = s.windows.iter().find(|&(&h, w)| w.need_paint && w.visible && for_window(&s, h))
    {
        return Some(Msg { hwnd: h, message: WM_PAINT, wparam: 0, lparam: 0 });
    }
    if let Some(i) = s.timer_msgs.iter().position(|m| in_range(m.message) && for_window(&s, m.hwnd)) {
        let m = s.timer_msgs[i];
        if remove {
            s.timer_msgs.remove(i);
        }
        return Some(m);
    }
    None
}

/// Called when there is nothing to do. In capture mode (`--shot`) time is virtual: advances
/// frames (`wait` script, timers) and, once exhausted, saves the PNG and exits. With a viewer, sleeps.
pub(super) fn idle() {
    if skip::go_on() {
        return;
    }
    if shot_mode() {
        // Yields real time to the program threads (program time is virtual, theirs is not).
        std::thread::sleep(std::time::Duration::from_millis(5));
        if clock::take_wait() {
            clock::advance_virtual(50);
            return;
        }
        if input::has_pending() {
            return;
        }
        let max_frames: u32 = std::env::var("WIN16_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(30);
        {
            let mut s = STATE.lock().unwrap();
            if !s.timers.is_empty() && s.frames < max_frames {
                s.frames += 1;
                drop(s);
                clock::advance_virtual(50);
                return;
            }
        }
        if let Some(path) = capture_file() {
            dump_screenshot(&path);
        }
        crate::host::exit(0)
    }
    // a program that took the screen already rests while it waits for the retrace, in each picture
    let rest = if crate::vga::rest() { 1 } else { 8 };
    std::thread::sleep(std::time::Duration::from_millis(rest));
}

/// Empty looks at the queue that go without a rest.
pub(super) static BUSY_LOOKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The program read from a disk. Some look at the queue for each byte of what they have just read: resting in each look
/// would turn a moment into half a minute.
pub fn has_read() {
    BUSY_LOOKS.store(2048, std::sync::atomic::Ordering::Relaxed);
}

pub(super) fn still_reading() -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    BUSY_LOOKS.try_update(Relaxed, Relaxed, |n| n.checked_sub(1)).is_ok()
}

/// Whether this empty look goes without a rest because the program does nothing but look, again and again: it is busy with
/// a long calculation (Civilization II looks for each square of the world that it makes, tens of thousands of times). One
/// look of each 32 still rests, as a program that only waits does the same.
pub(super) fn still_working() -> bool {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static LAST: AtomicU32 = AtomicU32::new(0);
    static IN_A_ROW: AtomicU32 = AtomicU32::new(0);
    let calls = crate::api::CALLS.load(Relaxed);
    let alone = calls.wrapping_sub(LAST.swap(calls, Relaxed)) == 1;
    let row = if alone { IN_A_ROW.load(Relaxed).wrapping_add(1) } else { 0 };
    IN_A_ROW.store(row, Relaxed);
    goes_on(row)
}

pub(super) fn goes_on(row: u32) -> bool {
    row > 16 && !row.is_multiple_of(32)
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn PeekMessageA(out: *mut u32, hwnd: u32, min: u32, max: u32, remove: u32) -> i32 {
    unsafe {
        match next_message_filtered(remove & PM_REMOVE != 0, hwnd, min, max) {
            Some(m) => {
                write_msg(out, m);
                1
            }
            None => {
                title::wait();
                if shot_mode() || !still_reading() && !still_working() {
                    idle();
                }
                0
            }
        }
    }
}

/// Whether GetMessage already gave some message to the program.
static HAS_GIVEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What the first GetMessage of a program with a window gives instead of waiting: a message for no window, that does
/// nothing. On Windows, opening a window always leaves some message in the queue, such as the place of the mouse. Games
/// that take their first step after it, such as SkiFree, would stay empty until a key or the mouse.
pub(super) fn first_message() -> Option<Msg> {
    let has_window = STATE.lock().unwrap().windows.values().any(|w| w.visible);
    let is_first = has_window && !HAS_GIVEN.swap(true, std::sync::atomic::Ordering::Relaxed);
    is_first.then_some(Msg { hwnd: 0, message: WM_NULL, wparam: 0, lparam: 0 })
}

/// GetMessage: waits for the next message; 0 when it is WM_QUIT.
pub unsafe fn get_message(out: *mut u32, hwnd: u32, min: u32, max: u32) -> i32 {
    unsafe {
        let takes_any = (hwnd, min, max) == (0, 0, 0);
        loop {
            let next = next_message_filtered(true, hwnd, min, max);
            if let Some(m) = next.or_else(|| if takes_any { first_message() } else { None }) {
                HAS_GIVEN.store(true, std::sync::atomic::Ordering::Relaxed);
                write_msg(out, m);
                return (m.message != WM_QUIT) as i32;
            }
            idle();
        }
    }
}

pub fn post_message(hwnd: u32, message: u32, wparam: u32, lparam: u32) -> i32 {
    let mut s = STATE.lock().unwrap();
    if hwnd != 0 && !s.windows.contains_key(&hwnd) {
        return 0;
    }
    s.queue.push_back(Msg { hwnd, message, wparam, lparam });
    1
}

#[allow(non_snake_case)]
pub extern "stdcall" fn PostQuitMessage(code: u32) {
    STATE.lock().unwrap().quit = Some(code);
}

/// What DispatchMessage does, for the loops of this layer.
pub(super) fn deliver(m: Msg) {
    if m.message == WM_TIMER && m.lparam != 0 {
        call_proc(true, m.lparam, m.hwnd, WM_TIMER, m.wparam, now_ms()); // SetTimer with a procedure
    } else {
        send(m.hwnd, m.message, m.wparam, m.lparam);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_wait_of_a_program_with_a_window_ends_at_once() {
        let _alone = alone();
        HAS_GIVEN.store(false, std::sync::atomic::Ordering::Relaxed);
        // SAFETY: the window is destroyed here.
        let hwnd = unsafe { create_window("static".into(), String::new(), WS_VISIBLE, 0, 0, 9, 9, 0, 0, 0, 0, 0) };
        assert_eq!(first_message().map(|m| (m.hwnd, m.message)), Some((0, WM_NULL)));
        assert!(first_message().is_none());
        DestroyWindow(hwnd);
    }
}
