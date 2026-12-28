//! `comctl32.dll`: the common controls of Windows. Games only ask for them to be ready.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::api::user32::bars;
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("FlatSB_GetScrollInfo", 12, bars::get_scroll_info as extern "stdcall" fn(_, _, _) -> _),
        export("FlatSB_GetScrollPos", 8, bars::get_scroll_position as extern "stdcall" fn(_, _) -> _),
        export("FlatSB_SetScrollInfo", 16, bars::set_scroll_info as extern "stdcall" fn(_, _, _, _) -> _),
        export("FlatSB_SetScrollPos", 16, bars::set_scroll_position as extern "stdcall" fn(_, _, _, _) -> _),
        export("FlatSB_SetScrollProp", 16, set_flat_look as extern "stdcall" fn(_, _, _, _) -> _),
        export("FlatSB_SetScrollRange", 20, bars::set_scroll_range as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("FlatSB_ShowScrollBar", 12, bars::show_scroll_bar as extern "stdcall" fn(_, _, _) -> _),
        export("_TrackMouseEvent", 4, track_mouse as extern "stdcall" fn(_) -> _),
        export("ImageList_Add", 12, list_add as extern "stdcall" fn(_, _, _) -> _),
        export("ImageList_Create", 20, list_create as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("ImageList_Destroy", 4, list_destroy as extern "stdcall" fn(_) -> _),
        export("ImageList_GetBkColor", 4, list_color as extern "stdcall" fn(_) -> _),
        export("ImageList_GetIconSize", 12, list_size as extern "stdcall" fn(_, _, _) -> _),
        export("ImageList_GetImageCount", 4, list_count as extern "stdcall" fn(_) -> _),
        export("ImageList_SetBkColor", 8, list_set_color as extern "stdcall" fn(_, _) -> _),
        export("ImageList_SetImageCount", 8, list_set_count as extern "stdcall" fn(_, _) -> _),
        export("InitCommonControlsEx", 4, init_some_controls as extern "stdcall" fn(_) -> _),
        export("InitializeFlatSB", 4, init_flat_bars as extern "stdcall" fn(_) -> _),
        export("CreateStatusWindowA", 16, status_window as extern "stdcall" fn(_, _, _, _) -> _),
        export("DrawStatusTextA", 16, status_text as extern "stdcall" fn(_, _, _, _)),
        export("InitCommonControls", 0, init_common_controls as extern "stdcall" fn()),
    ]
}

/// Nothing to prepare: no control of Windows is drawn.
extern "stdcall" fn init_common_controls() {}

/// The bar with a text below a window is not made.
extern "stdcall" fn status_window(_style: u32, _text: u32, _parent: u32, _number: u32) -> u32 {
    state::get().report.add_not_found("comctl32.dll: CreateStatusWindowA, a bar of a window".to_owned());
    0
}

extern "stdcall" fn status_text(_context: u32, _place: u32, _text: u32, _flags: u32) {}

extern "stdcall" fn init_some_controls(_which: u32) -> i32 {
    1
}

/// There are only the usual bars.
extern "stdcall" fn init_flat_bars(_window: u32) -> i32 {
    0
}

/// A list of small pictures of the same size. They are not kept, as nothing here draws them.
struct Pictures {
    width: u32,
    height: u32,
    count: u32,
    color: u32,
}

/// By the handle, which is of nothing else.
static LISTS: Mutex<BTreeMap<u32, Pictures>> = Mutex::new(BTreeMap::new());

fn lists() -> MutexGuard<'static, BTreeMap<u32, Pictures>> {
    LISTS.lock().unwrap_or_else(PoisonError::into_inner)
}

extern "stdcall" fn list_create(width: u32, height: u32, _flags: u32, _room: u32, _more: u32) -> u32 {
    const FIRST: u32 = 0x00EE_0000;
    const NO_COLOR: u32 = u32::MAX;
    let mut lists = lists();
    let handle = lists.last_key_value().map_or(FIRST, |(last, _)| last + 8);
    lists.insert(handle, Pictures { width, height, count: 0, color: NO_COLOR });
    handle
}

extern "stdcall" fn list_destroy(list: u32) -> i32 {
    lists().remove(&list).is_some().into()
}

/// Returns the number of the new picture, or -1.
extern "stdcall" fn list_add(list: u32, _picture: u32, _mask: u32) -> i32 {
    lists().get_mut(&list).map_or(-1, |list| {
        list.count += 1;
        (list.count - 1).cast_signed()
    })
}

extern "stdcall" fn list_count(list: u32) -> u32 {
    lists().get(&list).map_or(0, |list| list.count)
}

extern "stdcall" fn list_set_count(list: u32, count: u32) -> i32 {
    lists().get_mut(&list).map(|list| list.count = count).is_some().into()
}

extern "stdcall" fn list_color(list: u32) -> u32 {
    lists().get(&list).map_or(u32::MAX, |list| list.color)
}

/// Returns the one before.
extern "stdcall" fn list_set_color(list: u32, color: u32) -> u32 {
    lists().get_mut(&list).map_or(u32::MAX, |list| std::mem::replace(&mut list.color, color))
}

extern "stdcall" fn list_size(list: u32, width: Address, height: Address) -> i32 {
    let size = lists().get(&list).map(|list| (list.width, list.height));
    size.is_some_and(|size| width.write_u32(size.0).and_then(|()| height.write_u32(size.1)).is_ok()).into()
}

extern "stdcall" fn set_flat_look(_window: u32, _what: u32, _value: u32, _is_drawn: i32) -> i32 {
    0
}

/// The messages of the pointer that leaves a window are not sent.
extern "stdcall" fn track_mouse(_event: Address) -> i32 {
    1
}
