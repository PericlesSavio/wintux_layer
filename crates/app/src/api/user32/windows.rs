//! Windows, from their creation to their end, with their titles and their numbers.

use super::classes::{CW_USEDEFAULT, read_class_name};
use super::places::show;
use super::queue::{send, send_message};
use super::{desktop, dialogs, edit, exists, frames, menus, thread};
use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::messages::{
    ClassName, WM_CREATE, WM_DESTROY, WM_GETTEXT, WM_GETTEXTLENGTH, WM_NCCREATE, WM_NCDESTROY, WM_SETTEXT, WS_CHILD,
    WS_VISIBLE, Whole, Window,
};
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("CreateWindowExA", 48, create_window as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _, _, _) -> _),
        export("DestroyWindow", 4, destroy_window as extern "stdcall" fn(_) -> _),
        export("FindWindowA", 8, find_window as extern "stdcall" fn(_, _) -> _),
        export("GetWindowTextLengthA", 4, get_window_text_length as extern "stdcall" fn(_) -> _),
        export("GetWindowTextA", 12, get_window_text as extern "stdcall" fn(_, _, _) -> _),
        export("SetWindowTextA", 8, set_window_text as extern "stdcall" fn(_, _) -> _),
        export("GetWindowLongA", 8, get_window_long as extern "stdcall" fn(_, _) -> _),
        export("CloseWindow", 4, close_window as extern "stdcall" fn(_) -> _),
        export("OpenIcon", 4, open_icon as extern "stdcall" fn(_) -> _),
        export("IsIconic", 4, is_iconic as extern "stdcall" fn(_) -> _),
        export("IsWindow", 4, is_window as extern "stdcall" fn(_) -> _),
        export("IsWindowVisible", 4, is_window_visible as extern "stdcall" fn(_) -> _),
        export("SetWindowLongA", 12, set_window_long as extern "stdcall" fn(_, _, _) -> _),
    ]
}

pub(super) extern "stdcall" fn create_window(
    extended_style: u32,
    class: Address,
    title: Address,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: u32,
    menu: u32,
    module: u32,
    parameter: u32,
) -> u32 {
    let text = title.read_text(MAX_TEXT).ok().flatten().unwrap_or_default();
    let [x, y, width, height] = [x, y, width, height].map(i32::cast_unsigned);
    let details = [parameter, module, menu, parent, height, width, y, x, style, title.0, class.0, extended_style];
    create(read_class_name(class), text, details)
}

/// Creates a window from the numbers of its `CREATESTRUCT`, whose texts are read already.
pub(super) fn create(name: Result<ClassName, Error>, text: Vec<u8>, mut details: [u32; 12]) -> u32 {
    let [_, module, menu, parent, height, width, y, x, style, _, _, extended_style] = details;
    let place = choose_place([x, y, width, height].map(u32::cast_signed));
    let created = name.and_then(|name| {
        let [x, y, width, height] = place;
        let mut class_name = String::new();
        let handle = {
            let mut windows = state::get().windows();
            let class = windows.class(&name).or_else(|| edit::class(&name)).ok_or(Error::CANNOT_FIND_WND_CLASS)?;
            class_name.clone_from(&class.name);
            windows.add(Window {
                thread: thread(),
                procedure: class.procedure,
                cursor: class.cursor,
                background: class.background,
                has_double_clicks: class.has_double_clicks,
                module,
                // It appears after it is ready.
                style: style & !WS_VISIBLE,
                extended_style,
                id: menu,
                user_data: 0,
                extra: vec![0; class.window_bytes],
                x,
                y,
                width,
                height,
                needs_paint: false,
                text,
                parent: if style & WS_CHILD == 0 { 0 } else { parent },
                class: class.name,
                is_closing: false,
                whole: Whole::default(),
            })
        };
        if frames::is_whole() {
            let mut windows = state::get().windows();
            // The ones inside another one start behind those that are there.
            windows.put(handle, style & WS_CHILD == 0);
            let owner = if style & WS_CHILD == 0 && parent != 0 { windows.outermost(parent) } else { 0 };
            if let Some(window) = windows.get(handle) {
                window.whole.owner = owner;
            }
        }
        if style & WS_CHILD == 0 {
            details[2] = menus::start(handle, menu, &class_name);
        }
        let [x, y, width, height] = place.map(i32::cast_unsigned);
        details[4..8].copy_from_slice(&[height, width, y, x]);
        tell_created(handle, &details)
    });
    let handle = value_or(0, created);
    if handle != 0 && style & WS_VISIBLE != 0 {
        if frames::is_whole() {
            const WS_MAXIMIZE: u32 = 0x0100_0000;
            frames::show(handle, if style & WS_MAXIMIZE != 0 { 3 } else { 1 });
        } else {
            show(handle, true);
        }
    }
    handle
}

fn choose_place([x, y, width, height]: [i32; 4]) -> [i32; 4] {
    let mode = state::get().display().mode;
    let or = |value, usual| if value == CW_USEDEFAULT { usual } else { value };
    [or(x, 0), or(y, 0), or(width, mode.width.cast_signed()), or(height, mode.height.cast_signed())]
}

/// The program may refuse the window, by its answer to either message.
fn tell_created(handle: u32, details: &[u32; 12]) -> Result<u32, Error> {
    let place = state::get().heaps().take(48)?;
    Address(place).write_numbers(details)?;
    let is_accepted = desktop::tell_hook_of_new(handle, place)?
        && send(handle, WM_NCCREATE, 0, place) != 0
        && {
            if frames::is_whole() {
                frames::measure_frame(handle);
            }
            true
        }
        && send(handle, WM_CREATE, 0, place) != u32::MAX;
    state::get().heaps().give_back(place);
    if is_accepted {
        return Ok(handle);
    }
    state::get().windows().remove(handle);
    // Windows also gives no reason.
    Err(Error(0))
}

/// Longest text of a window.
pub(super) const MAX_TEXT: u32 = 0x1_0000;

pub(super) extern "stdcall" fn get_window_text(window: u32, to: Address, size: i32) -> i32 {
    if size <= 0 {
        return 0;
    }
    send_message(window, WM_GETTEXT, size.cast_unsigned(), to.0).cast_signed()
}

extern "stdcall" fn get_window_text_length(window: u32) -> u32 {
    send_message(window, WM_GETTEXTLENGTH, 0, 0)
}

pub(super) extern "stdcall" fn set_window_text(window: u32, text: Address) -> i32 {
    if let Some(result) = dialogs::set_text(window, text) {
        return result;
    }
    if let Err(error) = exists(window) {
        return success(Err(error));
    }
    i32::from(send(window, WM_SETTEXT, 0, text.0) != 0)
}

/// A window of the screen by the name of its class, its title, or both. No other program has windows here.
pub(super) extern "stdcall" fn find_window(class: Address, title: Address) -> u32 {
    let class = if class == Address(0) { None } else { read_class_name(class).ok() };
    let class = match &class {
        Some(ClassName::Text(name)) => Some(name.as_str()),
        // A number of a class is only known by its registration.
        Some(ClassName::Atom(_)) => return 0,
        None => None,
    };
    let title = if title == Address(0) { None } else { title.read_text(MAX_TEXT).ok().flatten() };
    let found = state::get().windows().find(class, title.as_deref());
    if found.is_none() {
        state::set_last_error(0);
    }
    found.unwrap_or(0)
}

pub(super) extern "stdcall" fn destroy_window(window: u32) -> i32 {
    if dialogs::close(window) {
        return TRUE;
    }
    let is_closing =
        state::get().windows().get(window).is_some_and(|window| std::mem::replace(&mut window.is_closing, true));
    if is_closing {
        return TRUE;
    }
    if frames::is_whole() {
        return success(exists(window).map(|()| frames::destroy(window)));
    }
    success(exists(window).map(|()| {
        show(window, false);
        send(window, WM_DESTROY, 0, 0);
        send(window, WM_NCDESTROY, 0, 0);
        state::get().windows().remove(window);
    }))
}

/// Despite its name, it asks for the window to be reduced to an icon, which never happens here.
extern "stdcall" fn close_window(window: u32) -> i32 {
    success(exists(window))
}

/// Nothing to restore: no window is ever reduced to an icon.
extern "stdcall" fn open_icon(window: u32) -> i32 {
    success(exists(window))
}

/// No window is ever reduced to an icon.
extern "stdcall" fn is_iconic(window: u32) -> i32 {
    success(exists(window));
    FALSE
}

extern "stdcall" fn is_window(window: u32) -> i32 {
    (exists(window).is_ok() || dialogs::is_box(window)).into()
}

/// Visible only when the windows that it is inside of are too.
pub(super) extern "stdcall" fn is_window_visible(window: u32) -> i32 {
    let mut windows = state::get().windows();
    let mut current = window;
    loop {
        let Some(found) = windows.get(current) else { return FALSE };
        if found.style & WS_VISIBLE == 0 {
            return FALSE;
        }
        if found.style & WS_CHILD == 0 || found.parent == 0 {
            return TRUE;
        }
        current = found.parent;
    }
}

pub(super) extern "stdcall" fn get_window_long(window: u32, index: i32) -> u32 {
    value_or(0, window_long(window, index, None))
}

pub(super) extern "stdcall" fn set_window_long(window: u32, index: i32, value: u32) -> u32 {
    value_or(0, window_long(window, index, Some(value)))
}

/// Reads one of the numbers of a window and maybe changes it.
fn window_long(handle: u32, index: i32, new: Option<u32>) -> Result<u32, Error> {
    if let Some(answer) = dialogs::long(handle, index, new) {
        return answer;
    }
    let mut windows = state::get().windows();
    let window = windows.get(handle).ok_or(Error::INVALID_WINDOW_HANDLE)?;
    let field = match index {
        -4 => &mut window.procedure,
        -6 => &mut window.module,
        -12 => &mut window.id,
        -16 => &mut window.style,
        -20 => &mut window.extended_style,
        -21 => &mut window.user_data,
        _ => {
            let bytes = usize::try_from(index).ok().and_then(|index| window.extra.get_mut(index..));
            let bytes = bytes.and_then(|bytes| bytes.first_chunk_mut::<4>()).ok_or(Error::INVALID_INDEX)?;
            let old = u32::from_le_bytes(*bytes);
            if let Some(new) = new {
                *bytes = new.to_le_bytes();
            }
            return Ok(old);
        }
    };
    let old = *field;
    if let Some(new) = new {
        *field = new;
    }
    Ok(old)
}
