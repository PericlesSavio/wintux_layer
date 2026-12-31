//! When a window is painted, and where.

use super::queue::send;
use super::windows::is_window_visible;
use super::{exists, frames};
use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::{Export, export, gdi32};
use crate::guest::Address;
use crate::messages::{WM_ERASEBKGND, WM_PAINT};
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("BeginPaint", 8, begin_paint as extern "stdcall" fn(_, _) -> _),
        export("EndPaint", 8, end_paint as extern "stdcall" fn(_, _) -> _),
        export("GetDC", 4, get_dc as extern "stdcall" fn(_) -> _),
        export("GetWindowDC", 4, get_whole_dc as extern "stdcall" fn(_) -> _),
        export("InvalidateRect", 12, invalidate_rect as extern "stdcall" fn(_, _, _) -> _),
        export("ReleaseDC", 8, release_dc as extern "stdcall" fn(_, _) -> _),
        export("UpdateWindow", 4, update_window as extern "stdcall" fn(_) -> _),
        export("ValidateRect", 8, validate_rect as extern "stdcall" fn(_, _) -> _),
    ]
}

extern "stdcall" fn update_window(window: u32) -> i32 {
    if frames::is_whole() {
        return success(exists(window).map(|()| frames::update(window)));
    }
    let needs_paint = state::get().windows().get(window).map(|window| window.needs_paint);
    if needs_paint == Some(true) {
        send(window, WM_PAINT, 0, 0);
    }
    success(needs_paint.map(|_| ()).ok_or(Error::INVALID_WINDOW_HANDLE))
}

/// The whole window has to be painted again, or not: our windows are painted as a whole, so a part counts as all.
fn set_needs_paint(window: u32, needs_paint: bool) -> i32 {
    let mut windows = state::get().windows();
    let window = windows.get(window).ok_or(Error::INVALID_WINDOW_HANDLE);
    success(window.map(|window| window.needs_paint = needs_paint))
}

pub(super) extern "stdcall" fn invalidate_rect(window: u32, rect: Address, erase: i32) -> i32 {
    if frames::is_whole() {
        if window == 0 {
            paint_all();
            return TRUE;
        }
        let part = if rect == Address(0) { None } else { rect.read_numbers().ok() };
        frames::invalidate(window, part.map(|part| part.map(u32::cast_signed)), erase != 0);
        return success(exists(window));
    }
    set_needs_paint(window, true)
}

extern "stdcall" fn validate_rect(window: u32, _rect: Address) -> i32 {
    if frames::is_whole() {
        frames::validate(window);
    }
    set_needs_paint(window, false)
}

pub(super) extern "stdcall" fn get_dc(window: u32) -> u32 {
    if window != 0 && frames::is_whole() && !uses_direct_draw() {
        return value_or(0, frames::context(window, false).ok_or(Error::INVALID_WINDOW_HANDLE));
    }
    if window == 0 || uses_direct_draw() {
        return gdi32::SCREEN;
    }
    match drawn_place(window) {
        Some(place) => gdi32::window_context(window, place),
        None => value_or(0, Err(Error::INVALID_WINDOW_HANDLE)),
    }
}

/// With its frame, when it has one.
extern "stdcall" fn get_whole_dc(window: u32) -> u32 {
    if window != 0 && frames::is_whole() && !uses_direct_draw() {
        return value_or(0, frames::context(window, true).ok_or(Error::INVALID_WINDOW_HANDLE));
    }
    get_dc(window)
}

/// Where the drawings of a window go: nowhere when it is hidden.
pub(super) fn drawn_place(window: u32) -> Option<[i32; 4]> {
    let is_shown = is_window_visible(window) != FALSE;
    let [left, top, right, bottom] = state::get().windows().place(window)?;
    Some(if is_shown { [left, top, right, bottom] } else { [left, top, left, top] })
}

/// A window moved, or was shown or hidden, and with it the ones inside: the contexts that programs kept go along.
pub(super) fn follow_windows() {
    for window in gdi32::window_owners() {
        if let Some(place) = drawn_place(window) {
            gdi32::move_contexts(window, place);
        }
    }
}

pub(super) fn uses_direct_draw() -> bool {
    state::get().display().is_of_direct_draw()
}

/// All that is on the screen is painted again.
pub fn paint_all() {
    let mut windows = state::get().windows();
    for handle in windows.visible() {
        if let Some(window) = windows.get(handle) {
            window.needs_paint = true;
        }
    }
}

extern "stdcall" fn release_dc(_window: u32, context: u32) -> i32 {
    gdi32::release_context(context);
    TRUE
}

pub(super) extern "stdcall" fn begin_paint(window: u32, to: Address) -> u32 {
    if frames::is_whole() && !uses_direct_draw() {
        let begun = frames::begin_paint(window).ok_or(Error::INVALID_WINDOW_HANDLE);
        return value_or(
            0,
            begun.and_then(|(context, is_left, part)| {
                let mut numbers = [0; 16];
                numbers[..2].copy_from_slice(&[context, is_left.into()]);
                numbers[2..6].copy_from_slice(&part.map(i32::cast_unsigned));
                to.write_numbers(&numbers)?;
                Ok(context)
            }),
        );
    }
    let size = state::get().windows().get(window).map(|window| {
        window.needs_paint = false;
        [window.width, window.height].map(i32::cast_unsigned)
    });
    value_or(
        0,
        size.ok_or(Error::INVALID_WINDOW_HANDLE).and_then(|[width, height]| {
            // `PAINTSTRUCT`: the context, whether to erase, the area to paint, and what only Windows uses.
            let context = get_dc(window);
            let is_erased = uses_direct_draw() || send(window, WM_ERASEBKGND, context, 0) != 0;
            let mut numbers = [0; 16];
            numbers[..2].copy_from_slice(&[context, (!is_erased).into()]);
            numbers[4..6].copy_from_slice(&[width, height]);
            to.write_numbers(&numbers)?;
            Ok(context)
        }),
    )
}

extern "stdcall" fn end_paint(window: u32, paint: Address) -> i32 {
    paint.read_u32().map_or(FALSE, |context| release_dc(window, context))
}
