//! The bars that move what a window shows. They are not drawn, but keep what the program tells them.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use super::exists;
use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::guest::Address;

pub fn exports() -> Vec<Export> {
    vec![
        export("GetScrollInfo", 12, get_scroll_info as extern "stdcall" fn(_, _, _) -> _),
        export("GetScrollPos", 8, get_scroll_position as extern "stdcall" fn(_, _) -> _),
        export("GetScrollRange", 16, get_scroll_range as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetScrollInfo", 16, set_scroll_info as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetScrollPos", 16, set_scroll_position as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetScrollRange", 20, set_scroll_range as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("ShowScrollBar", 12, show_scroll_bar as extern "stdcall" fn(_, _, _) -> _),
    ]
}

#[derive(Clone, Copy, Default)]
struct Bar {
    first: i32,
    last: i32,
    /// How much of the whole is seen at once.
    page: u32,
    position: i32,
}

impl Bar {
    /// The place nearest to one that the bar can have: the last page ends at the end.
    fn place(self, wanted: i32) -> i32 {
        let hidden = i32::try_from(self.page.saturating_sub(1)).unwrap_or(i32::MAX);
        wanted.min(self.last.saturating_sub(hidden)).max(self.first)
    }
}

/// By window and kind.
static BARS: Mutex<BTreeMap<(u32, u32), Bar>> = Mutex::new(BTreeMap::new());

/// Reads the bar of a window and maybe changes it.
fn with_bar<T>(window: u32, kind: u32, action: impl FnOnce(&mut Bar) -> T) -> Result<T, Error> {
    exists(window)?;
    Ok(action(BARS.lock().unwrap_or_else(PoisonError::into_inner).entry((window, kind)).or_default()))
}

/// `SCROLLINFO`: its size, which of the others are given, the first and the last places, the page, the position, and
/// where the user is dragging it to.
const INFO_SIZE: u32 = 28;
const HAS_RANGE: u32 = 1;
const HAS_PAGE: u32 = 2;
const HAS_POSITION: u32 = 4;
const HAS_DRAGGED: u32 = 16;

/// Returns the position.
pub extern "stdcall" fn set_scroll_info(window: u32, kind: u32, from: Address, _is_drawn: i32) -> i32 {
    let set = || {
        let [_, which, first, last, page, position] = from.read_numbers()?;
        with_bar(window, kind, |bar| {
            if which & HAS_RANGE != 0 {
                (bar.first, bar.last) = (first.cast_signed(), last.cast_signed());
            }
            if which & HAS_PAGE != 0 {
                bar.page = page;
            }
            let wanted = if which & HAS_POSITION != 0 { position.cast_signed() } else { bar.position };
            bar.position = bar.place(wanted);
            bar.position
        })
    };
    value_or(0, set())
}

pub extern "stdcall" fn get_scroll_info(window: u32, kind: u32, to: Address) -> i32 {
    let get = || {
        let [size, which] = to.read_numbers()?;
        let bar = with_bar(window, kind, |bar| *bar)?;
        let [first, last, position] = [bar.first, bar.last, bar.position].map(i32::cast_unsigned);
        let has_dragged = which & HAS_DRAGGED != 0 && size >= INFO_SIZE;
        for (is_wanted, place, numbers) in [
            (which & HAS_RANGE != 0, 8, &[first, last][..]),
            (which & HAS_PAGE != 0, 16, &[bar.page]),
            (which & HAS_POSITION != 0, 20, &[position]),
            (has_dragged, 24, &[position]),
        ] {
            if is_wanted {
                to.after(place)?.write_numbers(numbers)?;
            }
        }
        Ok(())
    };
    success(get())
}

pub extern "stdcall" fn get_scroll_position(window: u32, kind: u32) -> i32 {
    value_or(0, with_bar(window, kind, |bar| bar.position))
}

pub extern "stdcall" fn get_scroll_range(window: u32, kind: u32, first: Address, last: Address) -> i32 {
    let get = || {
        let bar = with_bar(window, kind, |bar| *bar)?;
        first.write_u32(bar.first.cast_unsigned())?;
        Ok(last.write_u32(bar.last.cast_unsigned())?)
    };
    success(get())
}

/// Returns where the bar was.
pub extern "stdcall" fn set_scroll_position(window: u32, kind: u32, position: i32, _is_drawn: i32) -> i32 {
    value_or(0, with_bar(window, kind, |bar| std::mem::replace(&mut bar.position, position)))
}

pub extern "stdcall" fn set_scroll_range(window: u32, kind: u32, first: i32, last: i32, _is_drawn: i32) -> i32 {
    success(with_bar(window, kind, |bar| (bar.first, bar.last) = (first, last)))
}

pub extern "stdcall" fn show_scroll_bar(window: u32, _kind: u32, _is_shown: i32) -> i32 {
    success(exists(window))
}
