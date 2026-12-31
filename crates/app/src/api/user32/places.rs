//! Where the windows are, their sizes, and whether they are shown.

use super::focus::give_focus_back;
use super::painting::follow_windows;
use super::queue::send;
use super::{exists, frames};
use crate::api::error::{Error, TRUE, success};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::messages::{
    WM_ACTIVATE, WM_ACTIVATEAPP, WM_DISPLAYCHANGE, WM_MOVE, WM_SETFOCUS, WM_SHOWWINDOW, WM_SIZE, WS_CHILD, WS_VISIBLE,
    pair,
};
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("ClientToScreen", 8, client_to_screen as extern "stdcall" fn(_, _) -> _),
        export("MoveWindow", 24, move_window as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("AdjustWindowRect", 12, adjust_window_rect as extern "stdcall" fn(_, _, _) -> _),
        export("AdjustWindowRectEx", 16, adjust_window_rect_ex as extern "stdcall" fn(_, _, _, _) -> _),
        export("ScreenToClient", 8, screen_to_client as extern "stdcall" fn(_, _) -> _),
        export("ShowWindow", 8, show_window as extern "stdcall" fn(_, _) -> _),
    ]
}

pub(super) extern "stdcall" fn show_window(window: u32, command: u32) -> i32 {
    if frames::is_whole() {
        return frames::show(window, command).into();
    }
    const SW_HIDE: u32 = 0;
    if let Some(was_visible) = super::dialogs::show_item(window, command != SW_HIDE) {
        return was_visible.into();
    }
    // The other commands choose sizes that only make sense on a desktop.
    match exists(window) {
        Ok(()) => show(window, command != SW_HIDE).into(),
        Err(error) => success(Err(error)),
    }
}

/// Shows or hides a window, and returns whether it was visible. A window inside another one is never the active one.
pub(super) fn show(handle: u32, is_visible: bool) -> bool {
    let (was_visible, is_active) = {
        let mut windows = state::get().windows();
        let Some(window) = windows.get(handle) else { return false };
        let was_visible = window.style & WS_VISIBLE != 0;
        window.style = window.style & !WS_VISIBLE | if is_visible { WS_VISIBLE } else { 0 };
        window.needs_paint = is_visible;
        let is_inside = window.style & WS_CHILD != 0;
        // As if it were already active, so that nothing activates it.
        let is_active = is_inside || windows.active == Some(handle);
        if !is_inside && is_visible {
            windows.active = Some(handle);
        } else if !is_inside && is_active {
            windows.active = None;
        }
        (was_visible, is_active)
    };
    if was_visible != is_visible {
        follow_windows();
        send(handle, WM_SHOWWINDOW, is_visible.into(), 0);
        if !is_visible {
            give_focus_back(handle);
        }
    }
    if is_visible && !is_active {
        // Games with DirectDraw only draw after these.
        send(handle, WM_ACTIVATEAPP, 1, 0);
        send(handle, WM_ACTIVATE, 1, 0);
        send(handle, WM_SETFOCUS, 0, 0);
    }
    if is_visible && !was_visible {
        tell_place(handle);
    }
    was_visible
}

pub(super) extern "stdcall" fn move_window(window: u32, x: i32, y: i32, width: i32, height: i32, _repaint: i32) -> i32 {
    if frames::is_whole() {
        const QUIET: u32 = 0x14;
        return frames::set_place(window, 0, [x, y, width, height], QUIET);
    }
    let screen = screen_size();
    let moved = state::get().windows().get(window).map(|found| {
        (found.x, found.y) = (x, y);
        (found.width, found.height) = limited(found.style, (width, height), screen);
    });
    if moved.is_none() {
        return success(Err(Error::INVALID_WINDOW_HANDLE));
    }
    tell_place(window);
    TRUE
}

pub(super) fn screen_size() -> (i32, i32) {
    let mode = state::get().display().mode;
    (mode.width.cast_signed(), mode.height.cast_signed())
}

/// The size that a window may have. Windows does not let one with a frame be larger than the screen and the frame, and
/// ours are only the inside of the frame. "King's Quest: Mask of Eternity" asks for room for the frame, and would use
/// surfaces that it already released if it were told of another size.
fn limited(style: u32, (width, height): (i32, i32), screen: (i32, i32)) -> (i32, i32) {
    const FRAMES: u32 = 0x00C4_0000;
    let (width, height) = (width.max(0), height.max(0));
    let is_limited = style & WS_CHILD == 0 && style & FRAMES != 0;
    if is_limited { (width.min(screen.0), height.min(screen.1)) } else { (width, height) }
}

/// Moves a window, changes its size, and shows or hides it, or only what the flags allow (`SetWindowPos`). The order
/// between windows does not change.
pub(super) fn change_place(handle: u32, [x, y, width, height]: [i32; 4], flags: u32) -> i32 {
    const SAME_SIZE: u32 = 0x1;
    const SAME_PLACE: u32 = 0x2;
    const SHOW: u32 = 0x40;
    const HIDE: u32 = 0x80;
    let screen = screen_size();
    let is_changed = state::get().windows().get(handle).map(|window| {
        let before = (window.x, window.y, window.width, window.height);
        if flags & SAME_PLACE == 0 {
            (window.x, window.y) = (x, y);
        }
        if flags & SAME_SIZE == 0 {
            (window.width, window.height) = limited(window.style, (width, height), screen);
        }
        before != (window.x, window.y, window.width, window.height)
    });
    let Some(is_changed) = is_changed else { return success(Err(Error::INVALID_WINDOW_HANDLE)) };
    if is_changed {
        tell_place(handle);
    }
    if flags & (SHOW | HIDE) != 0 {
        show(handle, flags & SHOW != 0);
    }
    TRUE
}

fn tell_place(handle: u32) {
    follow_windows();
    let place = state::get().windows().get(handle).map(|window| [window.x, window.y, window.width, window.height]);
    if let Some([x, y, width, height]) = place {
        send(handle, WM_SIZE, 0, pair(width, height));
        send(handle, WM_MOVE, 0, pair(x, y));
    }
}

/// The screen changed its size: its window covers it all.
pub fn cover_screen(handle: u32) {
    let mode = state::get().display().mode;
    let (width, height) = (mode.width.cast_signed(), mode.height.cast_signed());
    if let Some(window) = state::get().windows().get(handle) {
        (window.x, window.y, window.width, window.height) = (0, 0, width, height);
        window.needs_paint = window.style & WS_VISIBLE != 0;
    }
    tell_screen(handle);
    tell_place(handle);
}

/// Tells a window that the screen changed.
pub fn tell_screen(handle: u32) {
    let mode = state::get().display().mode;
    let size = pair(mode.width.cast_signed(), mode.height.cast_signed());
    send(handle, WM_DISPLAYCHANGE, mode.format.bytes() * 8, size);
}

/// Our windows have no border, so the inside is everything.
/// The windows of games start where the screen starts, as `GetWindowRect` says, and have no frame: a point in one is
/// the same point of the screen.
extern "stdcall" fn client_to_screen(window: u32, point: Address) -> i32 {
    if frames::is_whole() {
        return move_point(window, point, 1);
    }
    let exists = state::get().windows().get(window).is_some();
    success(if exists { Ok(()) } else { Err(Error::INVALID_WINDOW_HANDLE) })
}

extern "stdcall" fn screen_to_client(window: u32, point: Address) -> i32 {
    if frames::is_whole() { move_point(window, point, -1) } else { client_to_screen(window, point) }
}

/// Adds the corner of the inside of a window to a point, or takes it away.
fn move_point(window: u32, point: Address, sign: i32) -> i32 {
    let place = state::get().windows().inner_place(window).ok_or(Error::INVALID_WINDOW_HANDLE);
    success(place.and_then(|[left, top, ..]| {
        let [x, y] = point.read_numbers()?.map(u32::cast_signed);
        let moved = [x.wrapping_add(left * sign), y.wrapping_add(top * sign)];
        Ok(point.write_numbers(&moved.map(i32::cast_unsigned))?)
    }))
}

/// The windows of games have no frame, so the window is as large as the place inside it.
extern "stdcall" fn adjust_window_rect(rect: Address, style: u32, has_menu: i32) -> i32 {
    if frames::is_whole() {
        return adjust_window_rect_ex(rect, style, has_menu, 0);
    }
    success(rect.read_numbers::<4>().map(drop).map_err(Error::from))
}

extern "stdcall" fn adjust_window_rect_ex(rect: Address, style: u32, has_menu: i32, extended_style: u32) -> i32 {
    if frames::is_whole() {
        let [left, top, right, bottom] = frames::usual_frame(style, extended_style);
        let adjust = || {
            let old = rect.read_numbers::<4>()?.map(u32::cast_signed);
            let new = [old[0] - left, old[1] - top, old[2] + right, old[3] + bottom];
            rect.write_numbers(&new.map(i32::cast_unsigned))
        };
        return success(adjust().map_err(Error::from));
    }
    adjust_window_rect(rect, style, has_menu)
}
