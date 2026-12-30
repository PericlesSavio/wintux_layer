//! The pointer of the mouse and its pictures.
use wintux_core::cursor::Cursor;
use wintux_core::input::Input;

use super::leftovers;
use super::queue::send;
use crate::api::error::{Error, TRUE, success, value_or};
use crate::api::kernel32::{locate_existing, read_path};
use crate::api::{Export, export, gdi32};
use crate::guest::Address;
use crate::messages::{Message, WM_MBUTTONUP, WM_MOUSEMOVE, WM_SETCURSOR};
use crate::{clock, state};

pub fn exports() -> Vec<Export> {
    vec![
        export("LoadCursorFromFileA", 4, load_cursor_from_file as extern "stdcall" fn(_) -> _),
        export("GetDoubleClickTime", 0, get_double_click_time as extern "stdcall" fn() -> _),
        export("ClipCursor", 4, clip_cursor as extern "stdcall" fn(_) -> _),
        export("DestroyCursor", 4, destroy_icon as extern "stdcall" fn(_) -> _),
        export("GetCursor", 0, get_cursor as extern "stdcall" fn() -> _),
        export("GetCursorPos", 4, get_cursor_pos as extern "stdcall" fn(_) -> _),
        export("LoadCursorA", 8, load_shared as extern "stdcall" fn(_, _) -> _),
        export("LoadImageA", 24, load_image as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("DestroyIcon", 4, destroy_icon as extern "stdcall" fn(_) -> _),
        export("LoadIconA", 8, load_shared as extern "stdcall" fn(_, _) -> _),
        export("CreateIconIndirect", 4, create_icon_indirect as extern "stdcall" fn(_) -> _),
        export("SetCursor", 4, set_cursor as extern "stdcall" fn(_) -> _),
        export("SetCursorPos", 8, set_cursor_pos as extern "stdcall" fn(_, _) -> _),
        export("ShowCursor", 4, show_cursor as extern "stdcall" fn(_) -> _),
    ]
}

/// Milliseconds between two clicks of a double click, as Windows comes.
extern "stdcall" fn get_double_click_time() -> u32 {
    500
}

/// Before a message of the mouse, the window chooses the cursor.
pub(super) fn choose_cursor(message: Message, part: u32) {
    const IN_FRAME: std::ops::RangeInclusive<u32> = 0xA0..=0xA8;
    if (WM_MOUSEMOVE..=WM_MBUTTONUP).contains(&message.number) || IN_FRAME.contains(&message.number) {
        send(message.window, WM_SETCURSOR, message.window, part & 0xFFFF | message.number << 16);
    }
}

/// Icons and cursors do not appear yet: each one is known by the number or the name that the program gave.
pub(super) extern "stdcall" fn load_shared(_module: u32, name: u32) -> u32 {
    name
}

/// The cursors and the icons, as above, and bitmaps.
extern "stdcall" fn load_image(module: u32, name: u32, kind: u32, _width: i32, _height: i32, flags: u32) -> u32 {
    const BITMAP: u32 = 0;
    if kind == BITMAP {
        return leftovers::load_bitmap_image(module, Address(name), flags);
    }
    load_shared(module, name)
}

extern "stdcall" fn destroy_icon(_icon: u32) -> i32 {
    TRUE
}

/// From an `ICONINFO`: whether it is an icon, the point of the cursor that points, and its mask and colors. Without
/// colors, the mask is twice as tall: its lower half is what changes on the screen. Only those are drawn.
extern "stdcall" fn create_icon_indirect(description: Address) -> u32 {
    let Ok([_, x, y, mask, colors]) = description.read_numbers() else {
        return value_or(0, Err(Error::NOACCESS));
    };
    let Some(mask) = gdi32::bitmap(mask) else { return value_or(0, Err(Error::INVALID_HANDLE)) };
    if colors != 0 && gdi32::bitmap(colors).is_none() {
        return value_or(0, Err(Error::INVALID_HANDLE));
    }
    let cursor = if colors == 0 && mask.bits == 1 {
        Cursor::from_mask(mask.width, mask.height, mask.row, &mask.data, (x, y))
    } else {
        state::get().report.add_not_found("user32.dll: CreateIconIndirect, a cursor with colors".to_owned());
        None
    };
    keep_cursor(cursor)
}

fn keep_cursor(cursor: Option<Cursor>) -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering};
    // Unlike the names that `load_shared` gives, which are small numbers or addresses in the program.
    static NEXT: AtomicU32 = AtomicU32::new(0xC000_0000);
    let handle = NEXT.fetch_add(4, Ordering::Relaxed);
    if let Some(cursor) = cursor {
        state::get().windows().cursors.insert(handle, cursor);
    }
    handle
}

extern "stdcall" fn set_cursor(cursor: u32) -> u32 {
    std::mem::replace(&mut state::get().windows().cursor, cursor)
}

extern "stdcall" fn get_cursor() -> u32 {
    state::get().windows().cursor
}

extern "stdcall" fn get_cursor_pos(to: Address) -> i32 {
    let (x, y) = state::get().windows().pointer;
    success(to.write_numbers(&[x, y].map(i32::cast_unsigned)).map_err(Error::from))
}

/// The window hears about it as if the user had moved the mouse.
extern "stdcall" fn set_cursor_pos(x: i32, y: i32) -> i32 {
    let mut windows = state::get().windows();
    windows.receive(Input::Pointer { x, y }, clock::milliseconds());
    windows.moved = Some((x, y));
    TRUE
}

/// Our window covers the screen, so the mouse never leaves the game.
extern "stdcall" fn clip_cursor(_area: Address) -> i32 {
    TRUE
}

extern "stdcall" fn show_cursor(is_visible: i32) -> i32 {
    let mut windows = state::get().windows();
    windows.cursor_count += if is_visible == 0 { -1 } else { 1 };
    windows.cursor_count
}

/// The arrow is shown in the place of the cursors with colors and of icons, and the ones that move stay still.
extern "stdcall" fn load_cursor_from_file(path: Address) -> u32 {
    const ARROW: u32 = 32_512;
    let read = || locate_existing(&read_path(path)?)?.read().map_err(|_| Error::FILE_NOT_FOUND);
    match read() {
        Ok(data) => match Cursor::from_file(&data) {
            Some(cursor) => keep_cursor(Some(cursor)),
            None => {
                state::get()
                    .report
                    .add_not_found("user32.dll: LoadCursorFromFileA, a cursor with colors or an icon".to_owned());
                ARROW
            }
        },
        Err(error) => value_or(0, Err(error)),
    }
}
