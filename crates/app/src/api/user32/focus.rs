//! The window that is active, the one that has the keyboard and the one that has the mouse.

use super::queue::send;
use super::{exists, frames};
use crate::api::error::{Error, TRUE, success, value_or};
use crate::api::{Export, export};
use crate::messages::{WM_CAPTURECHANGED, WM_KILLFOCUS, WM_SETFOCUS, WS_CHILD};
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("BringWindowToTop", 4, bring_window_to_top as extern "stdcall" fn(_) -> _),
        export("GetActiveWindow", 0, get_active_window as extern "stdcall" fn() -> _),
        export("GetFocus", 0, get_focus as extern "stdcall" fn() -> _),
        export("SetActiveWindow", 4, set_active_window as extern "stdcall" fn(_) -> _),
        export("GetForegroundWindow", 0, get_active_window as extern "stdcall" fn() -> _),
        export("ReleaseCapture", 0, release_capture as extern "stdcall" fn() -> _),
        export("SetCapture", 4, set_capture as extern "stdcall" fn(_) -> _),
        export("SetFocus", 4, set_focus as extern "stdcall" fn(_) -> _),
    ]
}

/// The game has its windows alone on the screen, so the order between them and the others does not change.
extern "stdcall" fn bring_window_to_top(window: u32) -> i32 {
    if frames::is_whole() {
        return frames::set_place(window, 0, [0; 4], 0x43);
    }
    success(exists(window))
}

/// The window that receives the keyboard.
pub(super) extern "stdcall" fn get_focus() -> u32 {
    let windows = state::get().windows();
    windows.focus.or(windows.active).unwrap_or(0)
}

/// When a window inside another one is hidden, and it or one inside it has the keyboard, that goes to the one that it
/// is in. The windows of Delphi then choose another one to receive it.
pub(super) fn give_focus_back(hidden: u32) {
    let holder = {
        let mut windows = state::get().windows();
        let has_focus = windows.focus.is_some_and(|focus| focus == hidden || windows.inside(hidden).contains(&focus));
        let holder = windows.get(hidden).filter(|window| window.style & WS_CHILD != 0).map(|window| window.parent);
        holder.filter(|_| has_focus)
    };
    if let Some(holder) = holder {
        set_focus(holder);
    }
}

extern "stdcall" fn get_active_window() -> u32 {
    state::get().windows().active.unwrap_or(0)
}

/// Returns the window that was active. One inside another cannot be.
pub(super) extern "stdcall" fn set_active_window(window: u32) -> u32 {
    if frames::is_whole() {
        let old = state::get().windows().active.unwrap_or(0);
        frames::activate(window);
        return old;
    }
    let old = {
        let mut windows = state::get().windows();
        match windows.get(window) {
            Some(found) if found.style & WS_CHILD == 0 => windows.active.unwrap_or(0),
            _ => return value_or(0, Err(Error::INVALID_WINDOW_HANDLE)),
        }
    };
    if old != window {
        set_focus(window);
    }
    old
}

/// The keyboard goes to the active window, or to a window inside it that has the focus. Returns the window that had
/// it.
extern "stdcall" fn set_focus(window: u32) -> u32 {
    if frames::is_whole() {
        return frames::focus(window);
    }
    let old = {
        let mut windows = state::get().windows();
        let is_inside = match windows.get(window) {
            Some(found) => found.style & WS_CHILD != 0,
            None if window == 0 => false,
            None => return value_or(0, Err(Error::INVALID_WINDOW_HANDLE)),
        };
        let old = windows.focus.take().or(windows.active).unwrap_or(0);
        if is_inside {
            windows.focus = Some(window);
        } else {
            windows.active = (window != 0).then_some(window);
        }
        old
    };
    if old != window {
        send(old, WM_KILLFOCUS, window, 0);
        send(window, WM_SETFOCUS, old, 0);
    }
    old
}

/// The mouse goes to this window until it gives it back. Returns the window that had it.
pub(super) extern "stdcall" fn set_capture(window: u32) -> u32 {
    value_or(0, exists(window).map(|()| capture(Some(window))))
}

pub(super) extern "stdcall" fn release_capture() -> i32 {
    capture(None);
    TRUE
}

fn capture(window: Option<u32>) -> u32 {
    let old = std::mem::replace(&mut state::get().windows().capture, window);
    if let Some(old) = old.filter(|_| old != window) {
        send(old, WM_CAPTURECHANGED, 0, window.unwrap_or(0));
    }
    old.unwrap_or(0)
}
