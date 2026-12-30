//! What the libraries of windows of whole applications, such as the installers, ask of the desktop. Nothing here
//! draws: what would be seen is noted in the report.

use super::painting::get_dc;
use super::queue::send_message;
use super::{exists, wide};
use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::{Export, export, gdi32};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("ActivateKeyboardLayout", 8, activate_layout as extern "stdcall" fn(_, _) -> _),
        export("DrawEdge", 16, draw_edge as extern "stdcall" fn(_, _, _, _) -> _),
        export("DrawFrameControl", 16, draw_control as extern "stdcall" fn(_, _, _, _) -> _),
        export("DrawIcon", 16, draw_icon as extern "stdcall" fn(_, _, _, _) -> _),
        export("DrawIconEx", 36, draw_sized_icon as extern "stdcall" fn(_, _, _, _, _, _, _, _, _) -> _),
        export("EnumDisplayDevicesA", 16, find_screen as extern "stdcall" fn(_, _, _, _) -> _),
        export("EnableScrollBar", 12, enable_bar as extern "stdcall" fn(_, _, _) -> _),
        export("GetAncestor", 8, get_ancestor as extern "stdcall" fn(_, _) -> _),
        export("GetDCEx", 12, get_dc_ex as extern "stdcall" fn(_, _, _) -> _),
        export("GetIconInfo", 8, get_icon_info as extern "stdcall" fn(_, _) -> _),
        export("GetKeyboardLayoutNameW", 4, get_layout_name as extern "stdcall" fn(_) -> _),
        export("GetMessagePos", 0, get_message_place as extern "stdcall" fn() -> _),
        export("LoadKeyboardLayoutW", 8, load_layout as extern "stdcall" fn(_, _) -> _),
        export("MsgWaitForMultipleObjectsEx", 20, wait_for_objects as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("ReplyMessage", 4, reply_message as extern "stdcall" fn(_) -> _),
        export("SendMessageTimeoutW", 28, send_with_limit as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
        export("SendNotifyMessageW", 16, send_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetParent", 8, set_parent as extern "stdcall" fn(_, _) -> _),
        export("WaitForInputIdle", 8, wait_for_input as extern "stdcall" fn(_, _) -> _),
    ]
}

fn note(what: &str) {
    state::get().report.add_not_found(format!("user32.dll: {what} is not drawn"));
}

/// The keyboard of the United States, the only one that programs see.
const LAYOUT: u32 = 0x0409_0409;

extern "stdcall" fn activate_layout(_layout: u32, _flags: u32) -> u32 {
    LAYOUT
}

extern "stdcall" fn load_layout(_name: Address, _flags: u32) -> u32 {
    LAYOUT
}

extern "stdcall" fn get_layout_name(to: Address) -> i32 {
    let name: Vec<u8> = "00000409\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    success(to.write(&name).map_err(Error::from))
}

extern "stdcall" fn draw_edge(_context: u32, _rect: Address, _edge: u32, _flags: u32) -> i32 {
    note("an edge");
    TRUE
}

extern "stdcall" fn draw_control(_context: u32, _rect: Address, _kind: u32, _state: u32) -> i32 {
    note("a control");
    TRUE
}

extern "stdcall" fn draw_icon(_context: u32, _x: i32, _y: i32, _icon: u32) -> i32 {
    note("an icon");
    TRUE
}

extern "stdcall" fn draw_sized_icon(
    _context: u32,
    _x: i32,
    _y: i32,
    _icon: u32,
    _width: i32,
    _height: i32,
    _step: u32,
    _brush: u32,
    _flags: u32,
) -> i32 {
    note("an icon");
    TRUE
}

extern "stdcall" fn enable_bar(_window: u32, _bars: u32, _arrows: u32) -> i32 {
    TRUE
}

extern "stdcall" fn get_dc_ex(window: u32, _region: u32, _flags: u32) -> u32 {
    get_dc(window)
}

/// `ICONINFO`: that it is an icon, its hot point, and two bitmaps that the program deletes. They are empty: only
/// their size is asked for.
extern "stdcall" fn get_icon_info(_icon: u32, to: Address) -> i32 {
    const SIDE: u32 = 32;
    let [mask, colors] = [1, 32].map(|bits| gdi32::create_bitmap(SIDE, SIDE, 1, bits, Address(0)));
    success(to.write_numbers(&[1, SIDE / 2, SIDE / 2, mask, colors]).map_err(Error::from))
}

/// Where the pointer is, in the two halves.
extern "stdcall" fn get_message_place() -> u32 {
    let (x, y) = state::get().windows().pointer;
    crate::messages::pair(x, y)
}

extern "stdcall" fn wait_for_objects(count: u32, handles: Address, milliseconds: u32, kinds: u32, flags: u32) -> u32 {
    const ALL: u32 = 1;
    wide::wait_for_objects(count, handles, (flags & ALL).cast_signed(), milliseconds, kinds)
}

/// No thread waits for the answer while this one goes on.
extern "stdcall" fn reply_message(_answer: u32) -> i32 {
    FALSE
}

/// The time does not end: only the windows of the program are here.
extern "stdcall" fn send_with_limit(
    window: u32,
    number: u32,
    first: u32,
    second: u32,
    _flags: u32,
    _milliseconds: u32,
    to: Address,
) -> u32 {
    const EVERYONE: u32 = 0xFFFF;
    let answer = if window == EVERYONE { 0 } else { send_message(window, number, first, second) };
    if to != Address(0) && to.write_u32(answer).is_err() {
        return value_or(0, Err(Error::NOACCESS));
    }
    1
}

/// Returns the window that it was in.
extern "stdcall" fn set_parent(window: u32, parent: u32) -> u32 {
    value_or(
        0,
        exists(window).map(|()| {
            let mut windows = state::get().windows();
            windows.get(window).map_or(0, |window| std::mem::replace(&mut window.parent, parent))
        }),
    )
}

/// The other program is never waited for.
extern "stdcall" fn wait_for_input(_process: u32, _milliseconds: u32) -> u32 {
    0
}

/// The window that this one is in, or the outermost one.
extern "stdcall" fn get_ancestor(window: u32, which: u32) -> u32 {
    const PARENT: u32 = 1;
    let mut windows = state::get().windows();
    let mut parent = |window| windows.get(window).map_or(0, |window| window.parent);
    if which == PARENT {
        return parent(window);
    }
    // No program has so many windows one inside the other: a circle would never end.
    const DEEPEST: usize = 100;
    std::iter::successors(Some(window), |&window| Some(parent(window)).filter(|&parent| parent != 0))
        .take(DEEPEST)
        .last()
        .unwrap_or(0)
}

/// `DISPLAY_DEVICEA`: its size, the name of the screen, the one of its card, and what it does. There is one.
extern "stdcall" fn find_screen(_name: Address, number: u32, to: Address, _flags: u32) -> i32 {
    const SIZE: u32 = 424;
    /// Part of the desktop, and the main one.
    const IN_USE: u32 = 5;
    if number != 0 {
        return FALSE;
    }
    let write = || {
        to.after(4)?.clear(SIZE - 4)?;
        to.after(4)?.write(b"\\\\.\\DISPLAY1")?;
        to.after(36)?.write(b"WinTux Layer")?;
        Ok(to.after(164)?.write_u32(IN_USE)?)
    };
    success(write())
}
