//! Moving several windows at once, parts of windows that move, and messages for a thread.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

use super::painting::invalidate_rect;
use super::places::{screen_size, show_window};
use super::{dialogs, exists};
use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::{Export, export};
use crate::clock;
use crate::guest::Address;
use crate::messages::Message;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("BeginDeferWindowPos", 4, begin as extern "stdcall" fn(_) -> _),
        export("DeferWindowPos", 32, add as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
        export("EndDeferWindowPos", 4, end as extern "stdcall" fn(_) -> _),
        export("GetClipCursor", 4, get_clip_cursor as extern "stdcall" fn(_) -> _),
        export("PostThreadMessageA", 16, post_to_thread as extern "stdcall" fn(_, _, _, _) -> _),
        export("ScrollWindowEx", 32, scroll_window as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
        export("ShowWindowAsync", 8, show_window as extern "stdcall" fn(_, _) -> _),
    ]
}

/// What `SetWindowPos` receives.
type Place = (u32, u32, [i32; 4], u32);

/// The windows that will move together, by the handle of the list.
static LISTS: Mutex<BTreeMap<u32, Vec<Place>>> = Mutex::new(BTreeMap::new());

extern "stdcall" fn begin(_count: i32) -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(0x0400_0000);
    let handle = NEXT.fetch_add(4, Ordering::Relaxed);
    LISTS.lock().unwrap_or_else(PoisonError::into_inner).insert(handle, Vec::new());
    handle
}

extern "stdcall" fn add(
    list: u32,
    window: u32,
    after: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    flags: u32,
) -> u32 {
    let mut lists = LISTS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(places) = lists.get_mut(&list) else { return value_or(0, Err(Error::INVALID_HANDLE)) };
    places.push((window, after, [x, y, width, height], flags));
    list
}

extern "stdcall" fn end(list: u32) -> i32 {
    let places = LISTS.lock().unwrap_or_else(PoisonError::into_inner).remove(&list);
    let Some(places) = places else { return success(Err(Error::INVALID_HANDLE)) };
    let mut all = TRUE;
    for (window, after, [x, y, width, height], flags) in places {
        if dialogs::set_window_pos(window, after, x, y, width, height, flags) == FALSE {
            all = FALSE;
        }
    }
    all
}

/// The pointer may go to the whole screen.
extern "stdcall" fn get_clip_cursor(to: Address) -> i32 {
    let (width, height) = screen_size();
    success(to.write_numbers(&[0, 0, width.cast_unsigned(), height.cast_unsigned()]).map_err(Error::from))
}

extern "stdcall" fn post_to_thread(thread: u32, number: u32, first: u32, second: u32) -> i32 {
    let mut windows = state::get().windows();
    let pointer = windows.pointer;
    windows.post(thread, Message { window: 0, number, first, second, time: clock::milliseconds(), pointer });
    TRUE
}

/// The windows are painted whole: nothing is moved, and all of it is painted again.
extern "stdcall" fn scroll_window(
    window: u32,
    _x: i32,
    _y: i32,
    _area: Address,
    _clip: Address,
    _region: u32,
    changed: Address,
    _flags: u32,
) -> u32 {
    const ONE_RECTANGLE: u32 = 2;
    if exists(window).is_err() {
        return 0;
    }
    invalidate_rect(window, Address(0), TRUE);
    let size = state::get().windows().get(window).map(|window| [window.width, window.height].map(i32::cast_unsigned));
    if let Some([width, height]) = size.filter(|_| changed != Address(0)) {
        let _ = changed.write_numbers(&[0, 0, width, height]);
    }
    ONE_RECTANGLE
}
