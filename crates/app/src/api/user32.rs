//! Windows and messages.

mod dialogs;
mod resources;
mod text;

pub use dialogs::{is_waiting, try_again};

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use wintux_core::input::{self, Input, Mapping};
use wintux_core::menu::Texts;
use wintux_core::text::decode;

use crate::api::advapi32;
use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::{Export, export};
use crate::call::call_game;
use crate::clock;
use crate::guest::{Address, BadAddress};
use crate::messages::{
    Class, ClassName, Filter, Message, WM_ACTIVATE, WM_ACTIVATEAPP, WM_CAPTURECHANGED, WM_CLOSE, WM_CREATE, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_KILLFOCUS, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOVE, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_QUIT,
    WM_SETCURSOR, WM_SETFOCUS, WM_SHOWWINDOW, WM_SIZE, WM_TIMER, WS_VISIBLE, Window, pair,
};
use crate::report;
use crate::state;
use crate::teb;
use crate::window;

pub fn exports() -> Vec<Export> {
    let mut all = vec![
        export("BeginPaint", 8, begin_paint as extern "stdcall" fn(_, _) -> _),
        export("ClipCursor", 4, clip_cursor as extern "stdcall" fn(_) -> _),
        export("CreateWindowExA", 48, create_window as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _, _, _) -> _),
        export("DefWindowProcA", 16, def_window_proc as extern "stdcall" fn(_, _, _, _) -> _),
        export("DestroyWindow", 4, destroy_window as extern "stdcall" fn(_) -> _),
        export("DispatchMessageA", 4, dispatch_message as extern "stdcall" fn(_) -> _),
        export("EndPaint", 8, end_paint as extern "stdcall" fn(_, _) -> _),
        export("GetActiveWindow", 0, get_active_window as extern "stdcall" fn() -> _),
        export("GetClassInfoA", 12, get_class_info as extern "stdcall" fn(_, _, _) -> _),
        export("GetClientRect", 8, get_client_rect as extern "stdcall" fn(_, _) -> _),
        export("GetCursorPos", 4, get_cursor_pos as extern "stdcall" fn(_) -> _),
        export("GetDC", 4, get_dc as extern "stdcall" fn(_) -> _),
        export("GetForegroundWindow", 0, get_active_window as extern "stdcall" fn() -> _),
        export("GetKeyState", 4, get_key_state as extern "stdcall" fn(_) -> _),
        export("GetMessageA", 16, get_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetMessageTime", 0, get_message_time as extern "stdcall" fn() -> _),
        export("GetSystemMetrics", 4, get_system_metrics as extern "stdcall" fn(_) -> _),
        export("GetTopWindow", 4, get_top_window as extern "stdcall" fn(_) -> _),
        export("GetWindow", 8, get_window as extern "stdcall" fn(_, _) -> _),
        export("GetWindowLongA", 8, get_window_long as extern "stdcall" fn(_, _) -> _),
        export("GetWindowThreadProcessId", 8, get_window_thread_process_id as extern "stdcall" fn(_, _) -> _),
        export("IsIconic", 4, is_iconic as extern "stdcall" fn(_) -> _),
        export("KillTimer", 8, kill_timer as extern "stdcall" fn(_, _) -> _),
        export("LoadCursorA", 8, load_shared as extern "stdcall" fn(_, _) -> _),
        export("LoadIconA", 8, load_shared as extern "stdcall" fn(_, _) -> _),
        export("MapVirtualKeyA", 8, map_virtual_key as extern "stdcall" fn(_, _) -> _),
        export("MessageBoxA", 16, message_box as extern "stdcall" fn(_, _, _, _) -> _),
        export("PeekMessageA", 20, peek_message as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("PostMessageA", 16, post_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("PostQuitMessage", 4, post_quit_message as extern "stdcall" fn(_) -> _),
        export("PtInRect", 12, is_in_rect as extern "stdcall" fn(_, _, _) -> _),
        export("RegisterClassA", 4, register_class as extern "stdcall" fn(_) -> _),
        export("RegisterClassExA", 4, register_class_ex as extern "stdcall" fn(_) -> _),
        export("ReleaseCapture", 0, release_capture as extern "stdcall" fn() -> _),
        export("ReleaseDC", 8, release_dc as extern "stdcall" fn(_, _) -> _),
        export("SendMessageA", 16, send_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetCapture", 4, set_capture as extern "stdcall" fn(_) -> _),
        export("SetCursor", 4, set_cursor as extern "stdcall" fn(_) -> _),
        export("SetCursorPos", 8, set_cursor_pos as extern "stdcall" fn(_, _) -> _),
        export("SetFocus", 4, set_focus as extern "stdcall" fn(_) -> _),
        export("SetRect", 20, set_rect as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("SetTimer", 16, set_timer as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetWindowLongA", 12, set_window_long as extern "stdcall" fn(_, _, _) -> _),
        export("ShowCursor", 4, show_cursor as extern "stdcall" fn(_) -> _),
        export("ShowWindow", 8, show_window as extern "stdcall" fn(_, _) -> _),
        export("TranslateMessage", 4, translate_message as extern "stdcall" fn(_) -> _),
        export("UnregisterClassA", 8, unregister_class as extern "stdcall" fn(_, _) -> _),
        export("UpdateWindow", 4, update_window as extern "stdcall" fn(_) -> _),
        export("WaitMessage", 0, wait_message as extern "stdcall" fn() -> _),
    ];
    all.extend(dialogs::exports());
    all.extend(resources::exports());
    all.extend(text::exports());
    all
}

/// Longest name of a class.
const MAX_NAME: u32 = 256;
/// Asks Windows to choose a position or a size.
const CW_USEDEFAULT: i32 = i32::MIN;

fn thread() -> u32 {
    teb::get(teb::THREAD_ID)
}

fn read_class_name(name: Address) -> Result<ClassName, Error> {
    // Small numbers are not addresses.
    if let Ok(atom) = u16::try_from(name.0) {
        return Ok(ClassName::Atom(atom));
    }
    Ok(ClassName::Text(decode(&name.read_text(MAX_NAME)?.ok_or(Error::INVALID_PARAMETER)?)))
}

extern "stdcall" fn register_class(class: Address) -> u16 {
    value_or(0, register(class))
}

/// `WNDCLASSEXA` is `WNDCLASSA` after its size, with a small icon at the end.
extern "stdcall" fn register_class_ex(class: Address) -> u16 {
    const SIZE: u32 = 48;
    let result = class.read_u32().map_err(Error::from).and_then(|size| {
        if size != SIZE {
            return Err(Error::INVALID_PARAMETER);
        }
        register(class.after(4)?)
    });
    value_or(0, result)
}

extern "stdcall" fn unregister_class(name: Address, _module: u32) -> i32 {
    success(
        read_class_name(name)
            .and_then(|name| state::get().windows().unregister(&name).then_some(()).ok_or(Error::CLASS_DOES_NOT_EXIST)),
    )
}

fn register(class: Address) -> Result<u16, Error> {
    // `WNDCLASSA`. The icon, the brush and the menu have no use without a desktop.
    const CS_DBLCLKS: u32 = 8;
    let [style, procedure, _, window_bytes, _, _, cursor, _, _, name] = class.read_numbers()?;
    let ClassName::Text(name) = read_class_name(Address(name))? else { return Err(Error::INVALID_PARAMETER) };
    // Windows 9x has the same limit for these bytes.
    let window_bytes = usize::try_from(window_bytes).ok().filter(|&size| size <= 0x1_0000);
    let window_bytes = window_bytes.ok_or(Error::INVALID_PARAMETER)?;
    let class = Class { name, procedure, cursor, window_bytes, has_double_clicks: style & CS_DBLCLKS != 0 };
    state::get().windows().register(class).ok_or(Error::CLASS_ALREADY_EXISTS)
}

extern "stdcall" fn create_window(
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
    let place = choose_place([x, y, width, height]);
    let created = read_class_name(class).and_then(|name| {
        let [x, y, width, height] = place;
        let handle = {
            let mut windows = state::get().windows();
            let class = windows.class(&name).ok_or(Error::CANNOT_FIND_WND_CLASS)?;
            windows.add(Window {
                thread: thread(),
                procedure: class.procedure,
                cursor: class.cursor,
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
            })
        };
        let [x, y, width, height] = place.map(i32::cast_unsigned);
        // `CREATESTRUCTA`.
        let details = [parameter, module, menu, parent, height, width, y, x, style, title.0, class.0, extended_style];
        tell_created(handle, &details)
    });
    let handle = value_or(0, created);
    if handle != 0 && style & WS_VISIBLE != 0 {
        show(handle, true);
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
    let is_accepted = send(handle, WM_NCCREATE, 0, place) != 0 && send(handle, WM_CREATE, 0, place) != u32::MAX;
    state::get().heaps().give_back(place);
    if is_accepted {
        return Ok(handle);
    }
    state::get().windows().remove(handle);
    // Windows also gives no reason.
    Err(Error(0))
}

/// Calls the program with a message and returns its answer. Zero when there is no such window.
fn send(window: u32, number: u32, first: u32, second: u32) -> u32 {
    let found = state::get().windows().get(window).map(|window| (window.procedure, window.thread));
    let Some((procedure, owner)) = found else { return 0 };
    if owner != thread() {
        report::fail(&format!("the program sent message {number:#x} to a window of another thread, not supported yet"));
        report::end(1);
    }
    call_game(procedure, [window, number, first, second])
}

extern "stdcall" fn send_message(window: u32, number: u32, first: u32, second: u32) -> u32 {
    value_or(0, exists(window).map(|()| send(window, number, first, second)))
}

fn exists(window: u32) -> Result<(), Error> {
    state::get().windows().get(window).map(|_| ()).ok_or(Error::INVALID_WINDOW_HANDLE)
}

extern "stdcall" fn post_message(window: u32, number: u32, first: u32, second: u32) -> i32 {
    let mut windows = state::get().windows();
    // Without a window, the message is for the thread itself.
    let owner = if window == 0 { Some(thread()) } else { windows.get(window).map(|window| window.thread) };
    let message = Message { window, number, first, second, time: clock::milliseconds(), pointer: windows.pointer };
    success(owner.map(|owner| windows.post(owner, message)).ok_or(Error::INVALID_WINDOW_HANDLE))
}

extern "stdcall" fn post_quit_message(code: i32) {
    state::get().windows().quit(thread(), code.cast_unsigned());
}

/// Writes a `MSG`.
fn write_message(to: Address, message: Message) -> Result<(), BadAddress> {
    let (x, y) = message.pointer;
    let [x, y] = [x, y].map(i32::cast_unsigned);
    to.write_numbers(&[message.window, message.number, message.first, message.second, message.time, x, y])
}

fn read_message(from: Address) -> Result<Message, BadAddress> {
    let [window, number, first, second, time, x, y] = from.read_numbers()?;
    Ok(Message { window, number, first, second, time, pointer: (x.cast_signed(), y.cast_signed()) })
}

extern "stdcall" fn get_message(to: Address, window: u32, first: u32, last: u32) -> i32 {
    let filter = Filter { window, first, last };
    loop {
        let (message, changed, limit) = {
            let mut windows = state::get().windows();
            let message = windows.next(thread(), filter, true);
            (message, windows.changed(thread()), windows.until_timer(thread(), filter))
        };
        let Some(message) = message else {
            changed.wait(limit);
            continue;
        };
        const FAILED: i32 = -1;
        choose_cursor(message);
        return value_or(
            FAILED,
            write_message(to, message).map_err(Error::from).map(|()| (message.number != WM_QUIT).into()),
        );
    }
}

extern "stdcall" fn peek_message(to: Address, window: u32, first: u32, last: u32, flags: u32) -> i32 {
    const PM_REMOVE: u32 = 1;
    let filter = Filter { window, first, last };
    let must_remove = flags & PM_REMOVE != 0;
    let message = state::get().windows().next(thread(), filter, must_remove);
    if let Some(message) = message.filter(|_| must_remove) {
        choose_cursor(message);
    }
    match message {
        Some(message) => success(write_message(to, message).map_err(Error::from)),
        None => FALSE,
    }
}

/// Before a message of the mouse, the window chooses the cursor.
fn choose_cursor(message: Message) {
    const INSIDE: u32 = 1;
    if (WM_MOUSEMOVE..=WM_MBUTTONUP).contains(&message.number) {
        send(message.window, WM_SETCURSOR, message.window, INSIDE | message.number << 16);
    }
}

/// Makes `WM_CHAR` from the message of a key.
extern "stdcall" fn translate_message(message: Address) -> i32 {
    read_message(message).is_ok_and(|message| state::get().windows().translate(thread(), message)).into()
}

/// Returns the number of the timer.
extern "stdcall" fn set_timer(window: u32, number: u32, milliseconds: u32, function: u32) -> u32 {
    /// What Windows gives to the ones that ask for less.
    const SHORTEST: u32 = 10;
    if window != 0
        && let Err(error) = exists(window)
    {
        return value_or(0, Err(error));
    }
    let period = Duration::from_millis(milliseconds.max(SHORTEST).into());
    state::get().windows().set_timer(thread(), window, number, period, function)
}

extern "stdcall" fn kill_timer(window: u32, number: u32) -> i32 {
    state::get().windows().remove_timer(window, number).into()
}

/// Describes a class of Windows itself, which programs change to make their own.
extern "stdcall" fn get_class_info(_module: u32, name: Address, to: Address) -> i32 {
    const CLASSES: [&str; 6] = ["button", "combobox", "edit", "listbox", "scrollbar", "static"];
    success(read_class_name(name).and_then(|class| {
        let found = match &class {
            ClassName::Text(text) => CLASSES.iter().find(|class| text.eq_ignore_ascii_case(class)),
            ClassName::Atom(_) => None,
        };
        let Some(found) = found else {
            state::get().report.add_not_found("GetClassInfoA of a class of the program".to_owned());
            return Err(Error::CLASS_DOES_NOT_EXIST);
        };
        // Our windows have no controls yet, so the program ends if it uses one.
        let missing = state::get().modules().missing(format!("the window of the class {found}"));
        let procedure = missing.map_err(|_| Error::NOT_ENOUGH_MEMORY)?;
        Ok(to.write_numbers(&[0, procedure, 0, 0, 0, 0, 0, 0, 0, name.0])?)
    }))
}

extern "stdcall" fn dispatch_message(message: Address) -> u32 {
    let Ok([window, number, first, second]) = message.read_numbers() else { return 0 };
    if number == WM_TIMER && second != 0 {
        return call_game(second, [window, number, first, clock::milliseconds()]);
    }
    send(window, number, first, second)
}

/// What Windows does with the messages that the program does not handle.
extern "stdcall" fn def_window_proc(window: u32, number: u32, _first: u32, _second: u32) -> u32 {
    match number {
        WM_NCCREATE => 1,
        WM_CLOSE => {
            destroy_window(window);
            0
        }
        WM_SETCURSOR => {
            let mut windows = state::get().windows();
            if let Some(cursor) = windows.get(window).map(|window| window.cursor) {
                windows.cursor = cursor;
            }
            0
        }
        WM_PAINT => {
            if let Some(window) = state::get().windows().get(window) {
                window.needs_paint = false;
            }
            0
        }
        _ => 0,
    }
}

extern "stdcall" fn destroy_window(window: u32) -> i32 {
    success(exists(window).map(|()| {
        show(window, false);
        send(window, WM_DESTROY, 0, 0);
        send(window, WM_NCDESTROY, 0, 0);
        state::get().windows().remove(window);
    }))
}

extern "stdcall" fn show_window(window: u32, command: u32) -> i32 {
    const SW_HIDE: u32 = 0;
    // The other commands choose sizes that only make sense on a desktop.
    match exists(window) {
        Ok(()) => show(window, command != SW_HIDE).into(),
        Err(error) => success(Err(error)),
    }
}

/// Shows or hides a window, and returns whether it was visible.
fn show(handle: u32, is_visible: bool) -> bool {
    let (was_visible, is_active) = {
        let mut windows = state::get().windows();
        let is_active = windows.active == Some(handle);
        let Some(window) = windows.get(handle) else { return false };
        let was_visible = window.style & WS_VISIBLE != 0;
        window.style = window.style & !WS_VISIBLE | if is_visible { WS_VISIBLE } else { 0 };
        window.needs_paint = is_visible;
        if is_visible {
            windows.active = Some(handle);
        } else if is_active {
            windows.active = None;
        }
        (was_visible, is_active)
    };
    if was_visible != is_visible {
        send(handle, WM_SHOWWINDOW, is_visible.into(), 0);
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

fn tell_place(handle: u32) {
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
    send(handle, WM_DISPLAYCHANGE, mode.format.bytes() * 8, pair(width, height));
    tell_place(handle);
}

/// Our windows have no border, so the inside is everything.
extern "stdcall" fn get_client_rect(window: u32, to: Address) -> i32 {
    let size = state::get().windows().get(window).map(|window| [window.width, window.height]);
    success(
        size.ok_or(Error::INVALID_WINDOW_HANDLE).and_then(|[width, height]| {
            Ok(to.write_numbers(&[0, 0, width.cast_unsigned(), height.cast_unsigned()])?)
        }),
    )
}

extern "stdcall" fn get_active_window() -> u32 {
    state::get().windows().active.unwrap_or(0)
}

/// The keyboard always goes to the active window. Returns the window that had it.
extern "stdcall" fn set_focus(window: u32) -> u32 {
    let old = {
        let mut windows = state::get().windows();
        if window != 0 && windows.get(window).is_none() {
            return value_or(0, Err(Error::INVALID_WINDOW_HANDLE));
        }
        std::mem::replace(&mut windows.active, (window != 0).then_some(window)).unwrap_or(0)
    };
    if old != window {
        send(old, WM_KILLFOCUS, window, 0);
        send(window, WM_SETFOCUS, old, 0);
    }
    old
}

/// The mouse goes to this window until it gives it back. Returns the window that had it.
extern "stdcall" fn set_capture(window: u32) -> u32 {
    value_or(0, exists(window).map(|()| capture(Some(window))))
}

extern "stdcall" fn release_capture() -> i32 {
    capture(None);
    TRUE
}

fn capture(window: Option<u32>) -> u32 {
    let old = std::mem::replace(&mut state::get().windows().capture, window);
    if let Some(old) = old.filter(|_| old != window) {
        send(old, WM_CAPTURECHANGED, 0, window.unwrap_or(0));
    }
    old.unwrap_or(0)
}

/// The highest bit says that a key is down, and the lowest one that it is turned on.
extern "stdcall" fn get_key_state(code: i32) -> i16 {
    const IS_DOWN: i16 = i16::MIN;
    let Ok(code) = u8::try_from(code) else { return 0 };
    let windows = state::get().windows();
    (if windows.is_down(code) { IS_DOWN } else { 0 }) | i16::from(windows.is_turned_on(code))
}

/// No window is ever reduced to an icon.
extern "stdcall" fn is_iconic(window: u32) -> i32 {
    success(exists(window));
    FALSE
}

/// The left and the top edges are inside; the other ones are not.
extern "stdcall" fn is_in_rect(rectangle: Address, x: i32, y: i32) -> i32 {
    rectangle
        .read_numbers()
        .is_ok_and(|edges| {
            let [left, top, right, bottom] = edges.map(u32::cast_signed);
            (left..right).contains(&x) && (top..bottom).contains(&y)
        })
        .into()
}

extern "stdcall" fn set_rect(to: Address, left: i32, top: i32, right: i32, bottom: i32) -> i32 {
    success(to.write_numbers(&[left, top, right, bottom].map(i32::cast_unsigned)).map_err(Error::from))
}

/// The first window of the screen, or of inside another one.
extern "stdcall" fn get_top_window(parent: u32) -> u32 {
    if parent == 0 { state::get().windows().below(None).unwrap_or(0) } else { 0 }
}

extern "stdcall" fn get_window(window: u32, relation: u32) -> u32 {
    const NEXT: u32 = 2;
    if relation != NEXT {
        state::get().report.add_not_found(format!("user32.dll: GetWindow with the relation {relation}"));
        return 0;
    }
    state::get().windows().below(Some(window)).unwrap_or(0)
}

/// Returns the thread, and writes the program, of who created a window.
extern "stdcall" fn get_window_thread_process_id(window: u32, process: Address) -> u32 {
    let owner = state::get().windows().get(window).map(|window| window.thread);
    value_or(
        0,
        owner.ok_or(Error::INVALID_WINDOW_HANDLE).and_then(|owner| {
            if process != Address(0) {
                process.write_u32(teb::get(teb::PROCESS_ID))?;
            }
            Ok(owner)
        }),
    )
}

extern "stdcall" fn update_window(window: u32) -> i32 {
    let needs_paint = state::get().windows().get(window).map(|window| window.needs_paint);
    if needs_paint == Some(true) {
        send(window, WM_PAINT, 0, 0);
    }
    success(needs_paint.map(|_| ()).ok_or(Error::INVALID_WINDOW_HANDLE))
}

extern "stdcall" fn get_window_long(window: u32, index: i32) -> u32 {
    value_or(0, window_long(window, index, None))
}

extern "stdcall" fn set_window_long(window: u32, index: i32, value: u32) -> u32 {
    value_or(0, window_long(window, index, Some(value)))
}

/// Reads one of the numbers of a window and maybe changes it.
fn window_long(handle: u32, index: i32, new: Option<u32>) -> Result<u32, Error> {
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

/// Our screen has no other drawing than the one of DirectDraw, so every context is the same one.
const CONTEXT: u32 = 0x0002_0001;

extern "stdcall" fn get_dc(_window: u32) -> u32 {
    CONTEXT
}

extern "stdcall" fn release_dc(_window: u32, _context: u32) -> i32 {
    TRUE
}

extern "stdcall" fn begin_paint(window: u32, to: Address) -> u32 {
    let size = state::get().windows().get(window).map(|window| {
        window.needs_paint = false;
        [window.width, window.height].map(i32::cast_unsigned)
    });
    value_or(
        0,
        size.ok_or(Error::INVALID_WINDOW_HANDLE).and_then(|[width, height]| {
            // `PAINTSTRUCT`: the context, whether to erase, the area to paint, and what only Windows uses.
            let mut numbers = [0; 16];
            numbers[0] = CONTEXT;
            numbers[4..6].copy_from_slice(&[width, height]);
            to.write_numbers(&numbers)?;
            Ok(CONTEXT)
        }),
    )
}

extern "stdcall" fn end_paint(_window: u32, _paint: Address) -> i32 {
    TRUE
}

/// Icons and cursors do not appear yet: each one is known by the number or the name that the program gave.
extern "stdcall" fn load_shared(_module: u32, name: u32) -> u32 {
    name
}

extern "stdcall" fn set_cursor(cursor: u32) -> u32 {
    std::mem::replace(&mut state::get().windows().cursor, cursor)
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

extern "stdcall" fn get_message_time() -> u32 {
    state::get().windows().time(thread())
}

extern "stdcall" fn show_cursor(is_visible: i32) -> i32 {
    let mut windows = state::get().windows();
    windows.cursor_count += if is_visible == 0 { -1 } else { 1 };
    windows.cursor_count
}

extern "stdcall" fn get_system_metrics(index: i32) -> i32 {
    let mode = state::get().display().mode;
    match index {
        0 => mode.width.cast_signed(),
        1 => mode.height.cast_signed(),
        _ => {
            state::get().report.add_not_found(format!("GetSystemMetrics {index}"));
            0
        }
    }
}

/// Tells the user in the terminal and chooses the first button, except for the ones that would ask again forever.
/// The third way tells the keys of the left side from the ones of the right, which we do not.
extern "stdcall" fn map_virtual_key(number: u32, way: u32) -> u32 {
    match way {
        0 => input::map_key(number, Mapping::Scan),
        1 | 3 => input::map_key(number, Mapping::Code),
        2 => input::map_key(number, Mapping::Character),
        _ => 0,
    }
}

/// The messages answered without a screen.
static ANSWERED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Shows the message with its buttons. Without a screen, the answer that lets the game go on, or end, without asking
/// again.
extern "stdcall" fn message_box(_window: u32, message: Address, title: Address, kind: u32) -> i32 {
    const LIMIT: u32 = 4096;
    const OK: u16 = 1;
    const CANCEL: u16 = 2;
    const ABORT: u16 = 3;
    const RETRY: u16 = 4;
    const IGNORE: u16 = 5;
    const YES: u16 = 6;
    const NO: u16 = 7;
    let read = |from: Address| from.read_text(LIMIT).ok().flatten().map(|text| decode(&text)).unwrap_or_default();
    let (title, message) = (read(title), read(message));
    state::get().report.add_message(&format!("{title}: {message}"));
    // The game asks for its disc, and gets it in the drive at once: the first button tries again.
    if advapi32::fix_missing_disc() {
        return i32::from(match kind & 0x0F {
            2 | 5 => RETRY,
            3 | 4 => YES,
            _ => OK,
        });
    }
    let buttons: &[u16] = match kind & 0x0F {
        1 => &[OK, CANCEL],
        2 => &[ABORT, RETRY, IGNORE],
        3 => &[YES, NO, CANCEL],
        4 => &[YES, NO],
        5 => &[RETRY, CANCEL],
        _ => &[OK],
    };
    if !window::is_shown() {
        // The same message again means that the answer did not help: then the one that gives up, as with boxes.
        let mut answered = ANSWERED.lock().unwrap_or_else(PoisonError::into_inner);
        let again = answered.contains(&message);
        if !again {
            answered.push(message);
        }
        let answer = match kind & 0x0F {
            2 => ABORT,
            3 | 4 if again => NO,
            3 | 4 => YES,
            1 | 5 if again => CANCEL,
            5 => RETRY,
            _ => OK,
        };
        return i32::from(answer);
    }
    let texts = Texts::of(&window::language());
    let label = |id| match id {
        CANCEL => texts.cancel,
        ABORT => texts.abort,
        RETRY => texts.retry,
        IGNORE => texts.ignore,
        YES => texts.yes,
        NO => texts.no,
        _ => texts.ok,
    };
    // `MB_DEFBUTTON2` and `MB_DEFBUTTON3` choose another default one.
    let default = (kind >> 8 & 0xF) as usize;
    let mut buttons: Vec<(u16, String, bool)> =
        buttons.iter().enumerate().map(|(index, &id)| (id, label(id).to_owned(), index == default)).collect();
    buttons.sort_by_key(|(_, _, is_default)| !is_default);
    i32::from(dialogs::ask_user(&title, &message, &buttons))
}

/// Waits until there is a message to take.
extern "stdcall" fn wait_message() -> i32 {
    let any = Filter { window: 0, first: 0, last: 0 };
    loop {
        let (message, changed, limit) = {
            let mut windows = state::get().windows();
            let message = windows.next(thread(), any, false);
            (message, windows.changed(thread()), windows.until_timer(thread(), any))
        };
        if message.is_some() {
            return TRUE;
        }
        changed.wait(limit);
    }
}
