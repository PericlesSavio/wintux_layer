//! The buttons, lists and texts of Windows, which programs change to make their own. While hidden, or without a size,
//! they only do what every window does: some programs have one just to receive the keyboard. They are not drawn yet,
//! so the program ends, telling which one it was, when one would be seen.

use super::{def_window_proc, is_window_visible, lists};
use crate::api::error::FALSE;
use crate::call::call_game;
use crate::messages::WM_PAINT;
use crate::state;

/// What the windows of these classes do with their messages, for `GetClassInfoA`.
pub fn procedure_address() -> u32 {
    procedure as *const () as u32
}

extern "stdcall" fn procedure(window: u32, number: u32, first: u32, second: u32) -> u32 {
    if number == WM_PAINT && is_seen(window) {
        let class = state::get().windows().get(window).map(|window| window.class.clone()).unwrap_or_default();
        let missing = state::get().modules().missing(format!("the window of the class {class}"));
        if let Ok(missing) = missing {
            return call_game(missing, [window, number, first, second]);
        }
    }
    lists::answer(window, number, first, second, false)
        .unwrap_or_else(|| def_window_proc(window, number, first, second))
}

fn is_seen(window: u32) -> bool {
    let has_size = state::get().windows().get(window).is_some_and(|window| window.width > 0 && window.height > 0);
    has_size && is_window_visible(window) != FALSE
}
