//! What programs ask about their windows and the others: names, properties, places and hooks.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::text::{decode, encode};

use super::focus::set_active_window;
use super::painting::uses_direct_draw;
use super::places::move_window;
use super::{exists, frames, thread};
use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::{Export, export};
use crate::call::call_game;
use crate::guest::Address;
use crate::messages::{
    Message, WM_KEYDOWN, WM_KEYUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SYSKEYDOWN, WM_SYSKEYUP, WS_DISABLED,
};
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("CallNextHookEx", 16, call_next_hook as extern "stdcall" fn(_, _, _, _) -> _),
        export("EnumChildWindows", 12, enum_child_windows as extern "stdcall" fn(_, _, _) -> _),
        export("EnumWindows", 8, enum_windows as extern "stdcall" fn(_, _) -> _),
        export("EnumThreadWindows", 12, enum_thread_windows as extern "stdcall" fn(_, _, _) -> _),
        export("GetCapture", 0, get_capture as extern "stdcall" fn() -> _),
        export("GetClassNameA", 12, get_class_name as extern "stdcall" fn(_, _, _) -> _),
        export("GetDesktopWindow", 0, get_desktop_window as extern "stdcall" fn() -> _),
        export("GetDlgCtrlID", 4, get_dlg_ctrl_id as extern "stdcall" fn(_) -> _),
        export("GetInputState", 0, get_input_state as extern "stdcall" fn() -> _),
        export("GetPropA", 8, get_prop as extern "stdcall" fn(_, _) -> _),
        export("GetUpdateRect", 12, get_update_rect as extern "stdcall" fn(_, _, _) -> _),
        export("GetWindowPlacement", 8, get_window_placement as extern "stdcall" fn(_, _) -> _),
        export("IsWindowEnabled", 4, is_window_enabled as extern "stdcall" fn(_) -> _),
        export("IsZoomed", 4, is_zoomed as extern "stdcall" fn(_) -> _),
        export("MapWindowPoints", 16, map_window_points as extern "stdcall" fn(_, _, _, _) -> _),
        export("RedrawWindow", 16, redraw_window as extern "stdcall" fn(_, _, _, _) -> _),
        export("RemovePropA", 8, remove_prop as extern "stdcall" fn(_, _) -> _),
        export("SetForegroundWindow", 4, set_foreground_window as extern "stdcall" fn(_) -> _),
        export("WindowFromPoint", 8, window_from_point as extern "stdcall" fn(_, _) -> _),
        export("ShowOwnedPopups", 8, show_owned_popups as extern "stdcall" fn(_, _) -> _),
        export("SetPropA", 12, set_prop as extern "stdcall" fn(_, _, _) -> _),
        export("SetWindowPlacement", 8, set_window_placement as extern "stdcall" fn(_, _) -> _),
        export("SetWindowsHookExA", 16, set_windows_hook as extern "stdcall" fn(_, _, _, _) -> _),
        export("UnhookWindowsHookEx", 4, unhook_windows_hook as extern "stdcall" fn(_) -> _),
    ]
}

/// The window behind all the others, which no program made. Unlike any other handle.
pub(super) const DESKTOP: u32 = 0x40;

extern "stdcall" fn get_desktop_window() -> u32 {
    DESKTOP
}

/// Copies the name of the class of a window, cut to `size` with its final zero, and returns its length.
extern "stdcall" fn get_class_name(window: u32, to: Address, size: u32) -> u32 {
    let name = state::get().windows().get(window).map(|window| window.class.clone());
    value_or(
        0,
        name.ok_or(Error::INVALID_WINDOW_HANDLE).and_then(|name| {
            let mut name = encode(&name).unwrap_or_default();
            name.truncate(size.saturating_sub(1) as usize);
            let length = u32::try_from(name.len()).unwrap_or(0);
            name.push(0);
            to.write(&name)?;
            Ok(length)
        }),
    )
}

/// The numbers that the program ties to its windows, by a name or an atom.
static PROPERTIES: Mutex<BTreeMap<(u32, String), u32>> = Mutex::new(BTreeMap::new());

fn properties() -> MutexGuard<'static, BTreeMap<(u32, String), u32>> {
    PROPERTIES.lock().unwrap_or_else(PoisonError::into_inner)
}

fn property_name(name: Address) -> String {
    const LONGEST: u32 = 255;
    if name.0 >> 16 == 0 {
        return format!("#{}", name.0);
    }
    name.read_text(LONGEST).ok().flatten().map(|name| decode(&name).to_uppercase()).unwrap_or_default()
}

pub extern "stdcall" fn set_prop(window: u32, name: Address, value: u32) -> i32 {
    success(exists(window).map(|()| {
        properties().insert((window, property_name(name)), value);
    }))
}

pub extern "stdcall" fn get_prop(window: u32, name: Address) -> u32 {
    properties().get(&(window, property_name(name))).copied().unwrap_or(0)
}

pub extern "stdcall" fn remove_prop(window: u32, name: Address) -> u32 {
    properties().remove(&(window, property_name(name))).unwrap_or(0)
}

extern "stdcall" fn get_capture() -> u32 {
    state::get().windows().capture.unwrap_or(0)
}

extern "stdcall" fn get_dlg_ctrl_id(window: u32) -> u32 {
    let id = state::get().windows().get(window).map(|window| window.id);
    value_or(0, id.ok_or(Error::INVALID_WINDOW_HANDLE))
}

/// Whether a key or the mouse waits in the queue: programs ask to stop a long work, which here is always short.
extern "stdcall" fn get_input_state() -> i32 {
    FALSE
}

/// No window fills the screen by a button of its frame, because there are no frames.
extern "stdcall" fn is_zoomed(window: u32) -> i32 {
    if frames::is_whole() {
        const MAXIMIZED: u32 = 3;
        return state::get().windows().get(window).is_some_and(|window| window.whole.shown_as == MAXIMIZED).into();
    }
    success(exists(window));
    FALSE
}

extern "stdcall" fn is_window_enabled(window: u32) -> i32 {
    if frames::is_whole() {
        return state::get().windows().get(window).is_some_and(|window| window.style & WS_DISABLED == 0).into();
    }
    success(exists(window))
}

/// The active window is the one in front.
extern "stdcall" fn set_foreground_window(window: u32) -> i32 {
    set_active_window(window);
    success(exists(window))
}

/// Tells a function of the program about each window, until it returns zero.
fn tell_each(windows: Vec<u32>, function: u32, user: u32) -> i32 {
    windows.into_iter().all(|window| call_game(function, [window, user]) != 0).into()
}

extern "stdcall" fn enum_child_windows(parent: u32, function: u32, user: u32) -> i32 {
    let inside = state::get().windows().inside(parent);
    tell_each(inside, function, user)
}

extern "stdcall" fn enum_thread_windows(owner: u32, function: u32, user: u32) -> i32 {
    let found = state::get().windows().of_thread(owner);
    tell_each(found, function, user)
}

/// The windows of the screen: only the program has them.
extern "stdcall" fn enum_windows(function: u32, user: u32) -> i32 {
    let found = state::get().windows().of_screen();
    tell_each(found, function, user)
}

/// `WINDOWPLACEMENT`: its size, flags, how it is shown, two points that only icons use and its rectangle.
extern "stdcall" fn get_window_placement(window: u32, to: Address) -> i32 {
    if frames::is_whole() {
        let found = state::get().windows().get(window).map(|window| {
            let place = [window.x, window.y, window.width, window.height];
            if window.whole.shown_as == 0 { (1, place) } else { (window.whole.shown_as, window.whole.restored) }
        });
        return success(found.ok_or(Error::INVALID_WINDOW_HANDLE).and_then(|(shown, [x, y, width, height])| {
            const NONE: u32 = u32::MAX;
            let [left, top, right, bottom] = [x, y, x + width, y + height].map(i32::cast_unsigned);
            Ok(to.write_numbers(&[44, 0, shown, NONE, NONE, NONE, NONE, left, top, right, bottom])?)
        }));
    }
    const SIZE: u32 = 44;
    const NORMAL: u32 = 1;
    const NONE: u32 = u32::MAX;
    let place = state::get().windows().get(window).map(|window| [window.x, window.y, window.width, window.height]);
    success(place.ok_or(Error::INVALID_WINDOW_HANDLE).and_then(|[x, y, width, height]| {
        let [left, top, right, bottom] = [x, y, x + width, y + height].map(i32::cast_unsigned);
        Ok(to.write_numbers(&[SIZE, 0, NORMAL, NONE, NONE, NONE, NONE, left, top, right, bottom])?)
    }))
}

extern "stdcall" fn set_window_placement(window: u32, from: Address) -> i32 {
    let Ok(numbers) = from.read_numbers::<11>() else { return success(Err(Error::NOACCESS)) };
    let [.., left, top, right, bottom] = numbers.map(u32::cast_signed);
    if frames::is_whole() {
        const QUIET: u32 = 0x14;
        const MAXIMIZED: u32 = 3;
        let place = [left, top, right.wrapping_sub(left), bottom.wrapping_sub(top)];
        frames::set_place(window, 0, place, QUIET);
        frames::show(window, numbers[2]);
        if let Some(window) = state::get().windows().get(window).filter(|window| window.whole.shown_as == MAXIMIZED) {
            window.whole.restored = place;
        }
        return TRUE;
    }
    move_window(window, left, top, right.wrapping_sub(left), bottom.wrapping_sub(top), TRUE)
}

/// All of the window or nothing, as our windows are painted as a whole. Returns whether it has to be painted.
extern "stdcall" fn get_update_rect(window: u32, to: Address, _erase: i32) -> i32 {
    if frames::is_whole() {
        let part = {
            let mut windows = state::get().windows();
            let whole =
                windows.inner_place(window).map(|[left, top, right, bottom]| [0, 0, right - left, bottom - top]);
            let window = windows.get(window).filter(|window| window.needs_paint);
            window.and_then(|window| window.whole.update).or(whole.filter(|_| false))
        };
        if to != Address(0) {
            let _ = to.write_numbers(&part.unwrap_or([0; 4]).map(i32::cast_unsigned));
        }
        return part.is_some().into();
    }
    let found = state::get()
        .windows()
        .get(window)
        .map(|window| (window.needs_paint, [window.width, window.height].map(i32::cast_unsigned)));
    let Some((needs_paint, [width, height])) = found else { return success(Err(Error::INVALID_WINDOW_HANDLE)) };
    let rect = if needs_paint { [0, 0, width, height] } else { [0; 4] };
    if to != Address(0) && to.write_numbers(&rect).is_err() {
        return FALSE;
    }
    needs_paint.into()
}

/// Asks to paint a window, and paints it at once when the flags say so.
extern "stdcall" fn redraw_window(window: u32, rect: Address, _region: u32, flags: u32) -> i32 {
    if frames::is_whole() && window != 0 && window != DESKTOP {
        const ERASE: u32 = 0x4;
        const NOW: u32 = 0x100;
        const FRAME: u32 = 0x400;
        if flags & 1 != 0 {
            let part = if rect == Address(0) { None } else { rect.read_numbers().ok() };
            frames::invalidate(window, part.map(|part| part.map(u32::cast_signed)), flags & ERASE != 0);
            if flags & FRAME != 0
                && let Some(window) = state::get().windows().get(window)
            {
                window.whole.needs_frame = true;
            }
        } else if flags & 8 != 0 {
            frames::validate(window);
        }
        if flags & NOW != 0 {
            frames::update(window);
        }
        return TRUE;
    }
    const INVALIDATE: u32 = 0x1;
    const VALIDATE: u32 = 0x8;
    const UPDATE_NOW: u32 = 0x100;
    if window == 0 || window == DESKTOP {
        super::painting::paint_all();
        return TRUE;
    }
    let needs_paint = {
        let mut windows = state::get().windows();
        let Some(window) = windows.get(window) else { return success(Err(Error::INVALID_WINDOW_HANDLE)) };
        if flags & INVALIDATE != 0 {
            window.needs_paint = true;
        } else if flags & VALIDATE != 0 {
            window.needs_paint = false;
        }
        window.needs_paint
    };
    if needs_paint && flags & UPDATE_NOW != 0 {
        super::queue::send(window, WM_PAINT, 0, 0);
    }
    TRUE
}

/// Points counted from the corner of a window, counted now from the one of another; zero is the screen. Returns how
/// far they went, across in the lower half and down in the higher one.
extern "stdcall" fn map_window_points(from: u32, to: u32, points: Address, count: u32) -> u32 {
    let corner = |window: u32| {
        let is_screen = window == 0 || window == DESKTOP || uses_direct_draw();
        let place = if is_screen { None } else { state::get().windows().inner_place(window) };
        place.map_or((0, 0), |[left, top, _, _]| (left, top))
    };
    let (from, to) = (corner(from), corner(to));
    let (x, y) = (from.0 - to.0, from.1 - to.1);
    let move_all = || {
        for index in 0..count {
            let place = points.after(index * 8)?;
            let [old_x, old_y] = place.read_numbers()?.map(u32::cast_signed);
            place.write_numbers(&[old_x.wrapping_add(x), old_y.wrapping_add(y)].map(i32::cast_unsigned))?;
        }
        Ok(crate::messages::pair(x, y))
    };
    value_or(0, move_all())
}

/// A function of the program that wants to know what happens to the windows of a thread.
struct Hook {
    handle: u32,
    kind: i32,
    function: u32,
    thread: u32,
}

static HOOKS: Mutex<Vec<Hook>> = Mutex::new(Vec::new());

fn hooks() -> MutexGuard<'static, Vec<Hook>> {
    HOOKS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `WH_CBT`: windows that are made, closed, moved... Only the first is told, which the library MFC needs.
const WINDOWS_HOOK: i32 = 5;
/// `WH_KEYBOARD` and `WH_MOUSE`: the keys and the mouse, when the program takes their messages.
const KEYBOARD_HOOK: i32 = 2;
const MOUSE_HOOK: i32 = 7;

pub extern "stdcall" fn set_windows_hook(kind: i32, function: u32, _module: u32, thread: u32) -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(0x0300_0000);
    if ![WINDOWS_HOOK, KEYBOARD_HOOK, MOUSE_HOOK, -1].contains(&kind) {
        state::get().report.add_not_found(format!("user32.dll: SetWindowsHookExA of the kind {kind}"));
    }
    let handle = NEXT.fetch_add(4, Ordering::Relaxed);
    hooks().push(Hook { handle, kind, function, thread });
    handle
}

extern "stdcall" fn unhook_windows_hook(handle: u32) -> i32 {
    let mut hooks = hooks();
    let count = hooks.len();
    hooks.retain(|hook| hook.handle != handle);
    (hooks.len() < count).into()
}

/// Calls the hook that was set before this one.
extern "stdcall" fn call_next_hook(handle: u32, code: i32, first: u32, second: u32) -> u32 {
    let next = {
        let hooks = hooks();
        let current = hooks.iter().find(|hook| hook.handle == handle);
        current.and_then(|current| {
            let is_next =
                |hook: &&Hook| hook.handle < handle && (hook.kind, hook.thread) == (current.kind, current.thread);
            hooks.iter().rev().find(is_next).map(|hook| hook.function)
        })
    };
    next.map_or(0, |function| call_game(function, [code.cast_unsigned(), first, second]))
}

/// The function of the last hook of a kind that this thread has.
fn last_hook(kind: i32) -> Option<u32> {
    let hooks = hooks();
    let is_it = |hook: &&Hook| hook.kind == kind && (hook.thread == 0 || hook.thread == thread());
    hooks.iter().rev().find(is_it).map(|hook| hook.function)
}

/// Tells the last hook of this thread about a message of the keyboard or of the mouse, before the program receives it.
/// Returns whether the program may receive it.
pub fn tell_hook_of_input(message: Message, is_removed: bool) -> Result<bool, Error> {
    const STAYS: u32 = 3;
    const INSIDE: u32 = 1;
    let code = if is_removed { 0 } else { STAYS };
    match message.number {
        WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
            let Some(function) = last_hook(KEYBOARD_HOOK) else { return Ok(true) };
            Ok(call_game(function, [code, message.first, message.second]) == 0)
        }
        WM_MOUSEMOVE..=WM_MBUTTONUP => {
            let Some(function) = last_hook(MOUSE_HOOK) else { return Ok(true) };
            // `MOUSEHOOKSTRUCT`: where the mouse is, the window, its part and a number of the program.
            let (x, y) = message.pointer;
            let place = state::get().heaps().take(20)?;
            Address(place).write_numbers(&[x.cast_unsigned(), y.cast_unsigned(), message.window, INSIDE, 0])?;
            let answer = call_game(function, [code, message.number, place]);
            state::get().heaps().give_back(place);
            Ok(answer == 0)
        }
        _ => Ok(true),
    }
}

/// Tells the last hook of this thread about a message that a dialog box is going to receive (`WH_MSGFILTER`). Returns
/// whether the hook took it.
pub fn tell_hook_of_box(message: Address) -> bool {
    const MESSAGE_HOOK: i32 = -1;
    last_hook(MESSAGE_HOOK).is_some_and(|function| call_game(function, [0, 0, message.0]) != 0)
}

/// Tells the last hook of this thread that a window is being made, before the window itself hears of it. `details` is
/// its `CREATESTRUCTA`. Returns whether the window may exist.
pub fn tell_hook_of_new(window: u32, details: u32) -> Result<bool, Error> {
    const CREATING: u32 = 3;
    let Some(function) = last_hook(WINDOWS_HOOK) else { return Ok(true) };
    // `CBT_CREATEWND`: the details and the window that it goes after.
    let place = state::get().heaps().take(8)?;
    Address(place).write_numbers(&[details, 0])?;
    let answer = call_game(function, [CREATING, window, place]);
    state::get().heaps().give_back(place);
    Ok(answer == 0)
}

/// Which windows belong to another one is not kept: they stay as they are.
extern "stdcall" fn show_owned_popups(window: u32, _is_shown: i32) -> i32 {
    success(exists(window))
}

extern "stdcall" fn window_from_point(x: i32, y: i32) -> u32 {
    state::get().windows().at((x, y)).unwrap_or(0)
}
