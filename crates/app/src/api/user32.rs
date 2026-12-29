//! Windows and messages.

mod application;
pub mod bars;
mod controls;
mod desktop;
mod dialogs;
mod edit;
mod leftovers;
mod lists;
mod menus;
mod modes;
mod rects;
mod resources;
mod system;
mod wide;

pub use system::system_color;
mod text;

pub use dialogs::{is_waiting, try_again};

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use wintux_core::cursor::Cursor;
use wintux_core::input::{self, Input, Key, Mapping};
use wintux_core::menu::Texts;
use wintux_core::question::{Part, Question};
use wintux_core::text::decode;

use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::{Export, export};
use crate::api::{advapi32, gdi32};
use crate::call::call_game;
use crate::clock;
use crate::fixes;
use crate::guest::{Address, BadAddress};
use crate::messages::{
    Class, ClassName, Filter, Message, WM_ACTIVATE, WM_ACTIVATEAPP, WM_CAPTURECHANGED, WM_CLOSE, WM_CREATE,
    WM_CTLCOLOREDIT, WM_DESTROY, WM_DISPLAYCHANGE, WM_ERASEBKGND, WM_GETTEXT, WM_GETTEXTLENGTH, WM_KILLFOCUS,
    WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOVE, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_QUIT, WM_SETCURSOR, WM_SETFOCUS,
    WM_SETTEXT, WM_SHOWWINDOW, WM_SIZE, WM_TIMER, WS_CHILD, WS_VISIBLE, Window, pair,
};
use crate::state;
use crate::teb;
use crate::thread;
use crate::window;

pub fn exports() -> Vec<Export> {
    let mut all = vec![
        export("GetClassLongA", 8, get_class_long as extern "stdcall" fn(_, _) -> _),
        export("GetKeyNameTextA", 12, get_key_name as extern "stdcall" fn(_, _, _) -> _),
        export("GetLastActivePopup", 4, last_active_popup as extern "stdcall" fn(_) -> _),
        export("LoadCursorFromFileA", 4, load_cursor_from_file as extern "stdcall" fn(_) -> _),
        export("BringWindowToTop", 4, bring_window_to_top as extern "stdcall" fn(_) -> _),
        export("GetDoubleClickTime", 0, get_double_click_time as extern "stdcall" fn() -> _),
        export("BeginPaint", 8, begin_paint as extern "stdcall" fn(_, _) -> _),
        export("ClipCursor", 4, clip_cursor as extern "stdcall" fn(_) -> _),
        export("CallWindowProcA", 20, call_window_proc as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("CreateWindowExA", 48, create_window as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _, _, _) -> _),
        export("DefWindowProcA", 16, default_procedure as extern "stdcall" fn(_, _, _, _) -> _),
        export("DefMDIChildProcA", 16, default_procedure as extern "stdcall" fn(_, _, _, _) -> _),
        export("DefFrameProcA", 20, default_frame_procedure as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("DestroyWindow", 4, destroy_window as extern "stdcall" fn(_) -> _),
        export("DispatchMessageA", 4, dispatch_message as extern "stdcall" fn(_) -> _),
        export("EndPaint", 8, end_paint as extern "stdcall" fn(_, _) -> _),
        export("FillRect", 12, fill_rect as extern "stdcall" fn(_, _, _) -> _),
        export("GetActiveWindow", 0, get_active_window as extern "stdcall" fn() -> _),
        export("GetClassInfoA", 12, get_class_info as extern "stdcall" fn(_, _, _) -> _),
        export("FindWindowA", 8, find_window as extern "stdcall" fn(_, _) -> _),
        export("GetFocus", 0, get_focus as extern "stdcall" fn() -> _),
        export("GetWindowTextLengthA", 4, get_window_text_length as extern "stdcall" fn(_) -> _),
        export("GetWindowTextA", 12, get_window_text as extern "stdcall" fn(_, _, _) -> _),
        export("SetWindowTextA", 8, set_window_text as extern "stdcall" fn(_, _) -> _),
        export("ClientToScreen", 8, client_to_screen as extern "stdcall" fn(_, _) -> _),
        export("DestroyCursor", 4, destroy_icon as extern "stdcall" fn(_) -> _),
        export("GetCursor", 0, get_cursor as extern "stdcall" fn() -> _),
        export("GetCursorPos", 4, get_cursor_pos as extern "stdcall" fn(_) -> _),
        export("SetActiveWindow", 4, set_active_window as extern "stdcall" fn(_) -> _),
        export("GetDC", 4, get_dc as extern "stdcall" fn(_) -> _),
        // The windows of games have no frame: the whole window is the same as its inside.
        export("GetWindowDC", 4, get_dc as extern "stdcall" fn(_) -> _),
        export("GetForegroundWindow", 0, get_active_window as extern "stdcall" fn() -> _),
        export("GetAsyncKeyState", 4, get_async_key_state as extern "stdcall" fn(_) -> _),
        export("FrameRect", 12, frame_rect as extern "stdcall" fn(_, _, _) -> _),
        export("InvertRect", 8, invert_rect as extern "stdcall" fn(_, _) -> _),
        export("SendInput", 12, send_input as extern "stdcall" fn(_, _, _) -> _),
        export("SetKeyboardState", 4, set_keyboard_state as extern "stdcall" fn(_) -> _),
        export("GetKeyboardLayout", 4, get_keyboard_layout as extern "stdcall" fn(_) -> _),
        export("GetKeyboardLayoutList", 8, get_keyboard_layout_list as extern "stdcall" fn(_, _) -> _),
        export("GetKeyboardState", 4, get_keyboard_state as extern "stdcall" fn(_) -> _),
        export("keybd_event", 16, keyboard_event as extern "stdcall" fn(_, _, _, _)),
        export("GetKeyState", 4, get_key_state as extern "stdcall" fn(_) -> _),
        export("GetMessageA", 16, get_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetMessageTime", 0, get_message_time as extern "stdcall" fn() -> _),
        export("GetSystemMetrics", 4, get_system_metrics as extern "stdcall" fn(_) -> _),
        export("GetTopWindow", 4, get_top_window as extern "stdcall" fn(_) -> _),
        export("GetWindow", 8, get_window as extern "stdcall" fn(_, _) -> _),
        export("GetWindowLongA", 8, get_window_long as extern "stdcall" fn(_, _) -> _),
        export("GetWindowThreadProcessId", 8, get_window_thread_process_id as extern "stdcall" fn(_, _) -> _),
        export("InvalidateRect", 12, invalidate_rect as extern "stdcall" fn(_, _, _) -> _),
        export("CloseWindow", 4, close_window as extern "stdcall" fn(_) -> _),
        export("OpenIcon", 4, open_icon as extern "stdcall" fn(_) -> _),
        export("IsIconic", 4, is_iconic as extern "stdcall" fn(_) -> _),
        export("KillTimer", 8, kill_timer as extern "stdcall" fn(_, _) -> _),
        export("LoadCursorA", 8, load_shared as extern "stdcall" fn(_, _) -> _),
        export("LoadImageA", 24, load_image as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("DestroyIcon", 4, destroy_icon as extern "stdcall" fn(_) -> _),
        export("LoadIconA", 8, load_shared as extern "stdcall" fn(_, _) -> _),
        export("MessageBeep", 4, message_beep as extern "stdcall" fn(_) -> _),
        export("ToAscii", 20, to_ascii as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("CreateIconIndirect", 4, create_icon_indirect as extern "stdcall" fn(_) -> _),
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
        export("SetClassLongA", 12, set_class_long as extern "stdcall" fn(_, _, _) -> _),
        export("SetCursor", 4, set_cursor as extern "stdcall" fn(_) -> _),
        export("SetCursorPos", 8, set_cursor_pos as extern "stdcall" fn(_, _) -> _),
        export("MoveWindow", 24, move_window as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("SetFocus", 4, set_focus as extern "stdcall" fn(_) -> _),
        export("SetRect", 20, set_rect as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("OffsetRect", 12, offset_rect as extern "stdcall" fn(_, _, _) -> _),
        export("AdjustWindowRect", 12, adjust_window_rect as extern "stdcall" fn(_, _, _) -> _),
        export("AdjustWindowRectEx", 16, adjust_window_rect_ex as extern "stdcall" fn(_, _, _, _) -> _),
        export("ScreenToClient", 8, client_to_screen as extern "stdcall" fn(_, _) -> _),
        export("IsWindow", 4, is_window as extern "stdcall" fn(_) -> _),
        export("IsWindowVisible", 4, is_window_visible as extern "stdcall" fn(_) -> _),
        export("GetParent", 4, get_parent as extern "stdcall" fn(_) -> _),
        export("IsChild", 8, is_child as extern "stdcall" fn(_, _) -> _),
        export("SetTimer", 16, set_timer as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetWindowLongA", 12, set_window_long as extern "stdcall" fn(_, _, _) -> _),
        export("ShowCursor", 4, show_cursor as extern "stdcall" fn(_) -> _),
        export("ShowWindow", 8, show_window as extern "stdcall" fn(_, _) -> _),
        export("TranslateMessage", 4, translate_message as extern "stdcall" fn(_) -> _),
        export("UnregisterClassA", 8, unregister_class as extern "stdcall" fn(_, _) -> _),
        export("UpdateWindow", 4, update_window as extern "stdcall" fn(_) -> _),
        export("ValidateRect", 8, validate_rect as extern "stdcall" fn(_, _) -> _),
        export("WaitMessage", 0, wait_message as extern "stdcall" fn() -> _),
    ];
    all.extend(bars::exports());
    all.extend(desktop::exports());
    all.extend(dialogs::exports());
    all.extend(leftovers::exports());
    all.extend(system::exports());
    all.extend(resources::exports());
    all.extend(menus::exports());
    all.extend(modes::exports());
    all.extend(rects::exports());
    all.extend(text::exports());
    all.extend(application::exports());
    all.extend(wide::exports());
    all
}

/// Longest name of a class.
const MAX_NAME: u32 = 256;
/// Asks Windows to choose a position or a size.
const CW_USEDEFAULT: i32 = i32::MIN;

fn thread() -> u32 {
    teb::get(teb::THREAD_ID)
}

/// The style of a class whose windows hear about double clicks.
const CS_DBLCLKS: u32 = 8;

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
    const NAME: u32 = 36;
    register_named(class, read_class_name(Address(class.after(NAME)?.read_u32()?)))
}

fn register_named(class: Address, name: Result<ClassName, Error>) -> Result<u16, Error> {
    // `WNDCLASSA`. The icon and the menu have no use without a desktop.
    let [style, procedure, _, window_bytes, _, _, cursor, background] = class.read_numbers()?;
    let ClassName::Text(name) = name? else { return Err(Error::INVALID_PARAMETER) };
    // Windows 9x has the same limit for these bytes.
    let window_bytes = usize::try_from(window_bytes).ok().filter(|&size| size <= 0x1_0000);
    let window_bytes = window_bytes.ok_or(Error::INVALID_PARAMETER)?;
    let has_double_clicks = style & CS_DBLCLKS != 0;
    let class = Class { name, procedure, cursor, background, window_bytes, has_double_clicks };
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
    let text = title.read_text(MAX_TEXT).ok().flatten().unwrap_or_default();
    let [x, y, width, height] = [x, y, width, height].map(i32::cast_unsigned);
    let details = [parameter, module, menu, parent, height, width, y, x, style, title.0, class.0, extended_style];
    create(read_class_name(class), text, details)
}

/// Creates a window from the numbers of its `CREATESTRUCT`, whose texts are read already.
fn create(name: Result<ClassName, Error>, text: Vec<u8>, mut details: [u32; 12]) -> u32 {
    let [_, module, menu, parent, height, width, y, x, style, _, _, extended_style] = details;
    let place = choose_place([x, y, width, height].map(u32::cast_signed));
    let created = name.and_then(|name| {
        let [x, y, width, height] = place;
        let handle = {
            let mut windows = state::get().windows();
            let class = windows.class(&name).or_else(|| edit::class(&name)).ok_or(Error::CANNOT_FIND_WND_CLASS)?;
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
            })
        };
        let [x, y, width, height] = place.map(i32::cast_unsigned);
        details[4..8].copy_from_slice(&[height, width, y, x]);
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
    let is_accepted = desktop::tell_hook_of_new(handle, place)?
        && send(handle, WM_NCCREATE, 0, place) != 0
        && send(handle, WM_CREATE, 0, place) != u32::MAX;
    state::get().heaps().give_back(place);
    if is_accepted {
        return Ok(handle);
    }
    state::get().windows().remove(handle);
    // Windows also gives no reason.
    Err(Error(0))
}

/// Calls the procedure of a window. When it was in a library that is gone, as the ones of some installers when they
/// end, the message has the usual answer: Windows of 64 bits also hides that failure.
fn call_procedure(procedure: u32, message: [u32; 4]) -> u32 {
    if Address(procedure).read(&mut [0]).is_err() {
        state::get().report.add_not_found(format!("user32.dll: the procedure {procedure:#x} of a window is gone"));
        let [window, number, first, second] = message;
        return def_window_proc(window, number, first, second);
    }
    call_game(procedure, message)
}

/// Calls the program with a message and returns its answer. Zero when there is no such window.
fn send(window: u32, number: u32, first: u32, second: u32) -> u32 {
    let found = state::get().windows().get(window).map(|window| (window.procedure, window.thread));
    let Some((procedure, owner)) = found else { return 0 };
    if owner != thread() {
        return send_to_other(owner, Message { window, number, first, second, ..Message::default() });
    }
    call_procedure(procedure, [window, number, first, second])
}

/// Waits until the thread of the window answers. Meanwhile, this one answers what others send to it, which may be
/// what the other thread waits for.
fn send_to_other(owner: u32, message: Message) -> u32 {
    let answer = state::get().windows().send(owner, thread(), message);
    loop {
        answer_sent();
        let changed = state::get().windows().changed(thread());
        if let Some(&answer) = answer.get() {
            // It may have been set for a message too.
            changed.set();
            return answer;
        }
        crate::thread::waiting(|| changed.wait(None));
        crate::thread::end_if_asked();
    }
}

/// Answers the messages that other threads sent to this one. Called where it looks for messages, without any lock.
fn answer_sent() {
    loop {
        // The lock must not be held while the game runs.
        let sent = state::get().windows().next_sent(thread());
        let Some(sent) = sent else { return };
        let Message { window, number, first, second, .. } = sent.message;
        let value = send(window, number, first, second);
        state::get().windows().answer(&sent, value);
    }
}

extern "stdcall" fn send_message(window: u32, number: u32, first: u32, second: u32) -> u32 {
    /// `MCIWNDM_GETMODEA`, to the window of a film, which `MCIWndCreateA` does not make.
    const GET_FILM_MODE: u32 = 0x46A;
    const STOPPED: u32 = 525;
    if window == 0 && number == GET_FILM_MODE {
        return STOPPED;
    }
    if let Some(answer) = dialogs::send_to_item(window, number, first, second) {
        return answer;
    }
    if dialogs::is_box(window) {
        return dialogs::tell(window, number, first, second);
    }
    value_or(0, exists(window).map(|()| send(window, number, first, second)))
}

/// The game has its windows alone on the screen, so the order between them and the others does not change.
extern "stdcall" fn bring_window_to_top(window: u32) -> i32 {
    success(exists(window))
}

/// Milliseconds between two clicks of a double click, as Windows comes.
extern "stdcall" fn get_double_click_time() -> u32 {
    500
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
        answer_sent();
        let (message, changed, limit) = {
            let mut windows = state::get().windows();
            let message = windows.next(thread(), filter, true);
            (message, windows.changed(thread()), windows.until_timer(thread(), filter))
        };
        let Some(message) = message else {
            crate::thread::waiting(|| changed.wait(limit));
            continue;
        };
        const FAILED: i32 = -1;
        if !desktop::tell_hook_of_input(message, true).unwrap_or(true) {
            continue;
        }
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
    answer_sent();
    let message = loop {
        let message = state::get().windows().next(thread(), filter, must_remove);
        let Some(found) = message else { break None };
        if desktop::tell_hook_of_input(found, must_remove).unwrap_or(true) {
            break message;
        }
        // The hook does not let the program receive it.
        if !must_remove {
            state::get().windows().next(thread(), filter, true);
        }
    };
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

/// Describes, as `WNDCLASSA`, a class that the program registered or one of Windows itself, which programs change to
/// make their own.
extern "stdcall" fn get_class_info(module: u32, name: Address, to: Address) -> i32 {
    const CLASSES: [&str; 6] = ["button", "combobox", "edit", "listbox", "scrollbar", "static"];
    success(read_class_name(name).and_then(|class| {
        let registered = state::get().windows().class(&class);
        if let Some(class) = registered {
            let style = if class.has_double_clicks { CS_DBLCLKS } else { 0 };
            let window_bytes = u32::try_from(class.window_bytes).unwrap_or(0);
            let (cursor, background) = (class.cursor, class.background);
            let numbers = [style, class.procedure, 0, window_bytes, module, 0, cursor, background, 0, name.0];
            return Ok(to.write_numbers(&numbers)?);
        }
        let is_of_windows =
            matches!(&class, ClassName::Text(text) if CLASSES.iter().any(|class| text.eq_ignore_ascii_case(class)));
        if !is_of_windows {
            return Err(Error::CLASS_DOES_NOT_EXIST);
        }
        Ok(to.write_numbers(&[0, controls::procedure_address(), 0, 0, 0, 0, 0, 0, 0, name.0])?)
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
fn def_window_proc(window: u32, number: u32, first: u32, second: u32) -> u32 {
    match number {
        WM_SETTEXT => {
            let text = if second == 0 { Ok(Some(Vec::new())) } else { Address(second).read_text(MAX_TEXT) };
            let Ok(Some(text)) = text else { return 0 };
            state::get().windows().get(window).map_or(0, |window| {
                window.text = text;
                1
            })
        }
        // Copies as much as fits, with its zero, and returns how much without it.
        WM_GETTEXT => {
            let text = state::get().windows().get(window).map(|window| window.text.clone()).unwrap_or_default();
            let Some(room) = (first as usize).checked_sub(1) else { return 0 };
            let mut text = text[..text.len().min(room)].to_vec();
            let length = u32::try_from(text.len()).unwrap_or(0);
            text.push(0);
            if Address(second).write(&text).is_ok() { length } else { 0 }
        }
        WM_CTLCOLOREDIT => gdi32::box_colors(first),
        // Returns whether it was painted.
        WM_ERASEBKGND if !uses_direct_draw() => {
            let found =
                state::get().windows().get(window).map(|window| (window.background, window.width, window.height));
            let painted = found.filter(|(brush, _, _)| *brush != 0);
            painted
                .is_some_and(|(brush, width, height)| gdi32::fill_rect(first, [0, 0, width, height], brush).is_ok())
                .into()
        }
        WM_GETTEXTLENGTH => {
            state::get().windows().get(window).map_or(0, |window| u32::try_from(window.text.len()).unwrap_or(0))
        }
        WM_NCCREATE => 1,
        WM_CLOSE => {
            destroy_window(window);
            0
        }
        // Without a cursor in its class, the window keeps the one that the program chose.
        WM_SETCURSOR => {
            let mut windows = state::get().windows();
            if let Some(cursor) = windows.get(window).map(|window| window.cursor).filter(|&cursor| cursor != 0) {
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

extern "stdcall" fn default_procedure(window: u32, number: u32, first: u32, second: u32) -> u32 {
    def_window_proc(window, number, first, second)
}

/// The frame of the windows inside another one has nothing of its own here.
extern "stdcall" fn default_frame_procedure(window: u32, _inside: u32, number: u32, first: u32, second: u32) -> u32 {
    def_window_proc(window, number, first, second)
}

/// Calls the procedure of a window that a program replaced with its own, which then gives it what it does not handle.
extern "stdcall" fn call_window_proc(procedure: u32, window: u32, number: u32, first: u32, second: u32) -> u32 {
    call_game(procedure, [window, number, first, second])
}

/// Longest text of a window.
const MAX_TEXT: u32 = 0x1_0000;

extern "stdcall" fn get_window_text(window: u32, to: Address, size: i32) -> i32 {
    if size <= 0 {
        return 0;
    }
    send_message(window, WM_GETTEXT, size.cast_unsigned(), to.0).cast_signed()
}

extern "stdcall" fn get_window_text_length(window: u32) -> u32 {
    send_message(window, WM_GETTEXTLENGTH, 0, 0)
}

extern "stdcall" fn set_window_text(window: u32, text: Address) -> i32 {
    if let Some(result) = dialogs::set_text(window, text) {
        return result;
    }
    if let Err(error) = exists(window) {
        return success(Err(error));
    }
    i32::from(send(window, WM_SETTEXT, 0, text.0) != 0)
}

/// A window of the screen by the name of its class, its title, or both. No other program has windows here.
extern "stdcall" fn find_window(class: Address, title: Address) -> u32 {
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

/// The window that receives the keyboard.
extern "stdcall" fn get_focus() -> u32 {
    let windows = state::get().windows();
    windows.focus.or(windows.active).unwrap_or(0)
}

extern "stdcall" fn destroy_window(window: u32) -> i32 {
    if dialogs::close(window) {
        return TRUE;
    }
    let is_closing =
        state::get().windows().get(window).is_some_and(|window| std::mem::replace(&mut window.is_closing, true));
    if is_closing {
        return TRUE;
    }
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

/// Shows or hides a window, and returns whether it was visible. A window inside another one is never the active one.
fn show(handle: u32, is_visible: bool) -> bool {
    let (was_visible, is_active) = {
        let mut windows = state::get().windows();
        let Some(window) = windows.get(handle) else { return false };
        let was_visible = window.style & WS_VISIBLE != 0;
        window.style = window.style & !WS_VISIBLE | if is_visible { WS_VISIBLE } else { 0 };
        window.needs_paint = is_visible;
        let is_inside = window.style & WS_CHILD != 0;
        // As if it were already active, so that nothing activates it.
        let is_active = is_inside || windows.active == Some(handle);
        if !is_inside && is_visible {
            windows.active = Some(handle);
        } else if !is_inside && is_active {
            windows.active = None;
        }
        (was_visible, is_active)
    };
    if was_visible != is_visible {
        follow_windows();
        send(handle, WM_SHOWWINDOW, is_visible.into(), 0);
        if !is_visible {
            give_focus_back(handle);
        }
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

/// When a window inside another one is hidden, and it or one inside it has the keyboard, that goes to the one that it
/// is in. The windows of Delphi then choose another one to receive it.
fn give_focus_back(hidden: u32) {
    let holder = {
        let mut windows = state::get().windows();
        let has_focus = windows.focus.is_some_and(|focus| focus == hidden || windows.inside(hidden).contains(&focus));
        let holder = windows.get(hidden).filter(|window| window.style & WS_CHILD != 0).map(|window| window.parent);
        holder.filter(|_| has_focus)
    };
    if let Some(holder) = holder {
        set_focus(holder);
    }
}

extern "stdcall" fn move_window(window: u32, x: i32, y: i32, width: i32, height: i32, _repaint: i32) -> i32 {
    let screen = screen_size();
    let moved = state::get().windows().get(window).map(|found| {
        (found.x, found.y) = (x, y);
        (found.width, found.height) = limited(found.style, (width, height), screen);
    });
    if moved.is_none() {
        return success(Err(Error::INVALID_WINDOW_HANDLE));
    }
    tell_place(window);
    TRUE
}

fn screen_size() -> (i32, i32) {
    let mode = state::get().display().mode;
    (mode.width.cast_signed(), mode.height.cast_signed())
}

/// The size that a window may have. Windows does not let one with a frame be larger than the screen and the frame, and
/// ours are only the inside of the frame. "King's Quest: Mask of Eternity" asks for room for the frame, and would use
/// surfaces that it already released if it were told of another size.
fn limited(style: u32, (width, height): (i32, i32), screen: (i32, i32)) -> (i32, i32) {
    const FRAMES: u32 = 0x00C4_0000;
    let (width, height) = (width.max(0), height.max(0));
    let is_limited = style & WS_CHILD == 0 && style & FRAMES != 0;
    if is_limited { (width.min(screen.0), height.min(screen.1)) } else { (width, height) }
}

/// Moves a window, changes its size, and shows or hides it, or only what the flags allow (`SetWindowPos`). The order
/// between windows does not change.
fn change_place(handle: u32, [x, y, width, height]: [i32; 4], flags: u32) -> i32 {
    const SAME_SIZE: u32 = 0x1;
    const SAME_PLACE: u32 = 0x2;
    const SHOW: u32 = 0x40;
    const HIDE: u32 = 0x80;
    let screen = screen_size();
    let is_changed = state::get().windows().get(handle).map(|window| {
        let before = (window.x, window.y, window.width, window.height);
        if flags & SAME_PLACE == 0 {
            (window.x, window.y) = (x, y);
        }
        if flags & SAME_SIZE == 0 {
            (window.width, window.height) = limited(window.style, (width, height), screen);
        }
        before != (window.x, window.y, window.width, window.height)
    });
    let Some(is_changed) = is_changed else { return success(Err(Error::INVALID_WINDOW_HANDLE)) };
    if is_changed {
        tell_place(handle);
    }
    if flags & (SHOW | HIDE) != 0 {
        show(handle, flags & SHOW != 0);
    }
    TRUE
}

fn tell_place(handle: u32) {
    follow_windows();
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
    tell_screen(handle);
    tell_place(handle);
}

/// Tells a window that the screen changed.
pub fn tell_screen(handle: u32) {
    let mode = state::get().display().mode;
    let size = pair(mode.width.cast_signed(), mode.height.cast_signed());
    send(handle, WM_DISPLAYCHANGE, mode.format.bytes() * 8, size);
}

/// Our windows have no border, so the inside is everything.
/// The windows of games start where the screen starts, as `GetWindowRect` says, and have no frame: a point in one is
/// the same point of the screen.
extern "stdcall" fn client_to_screen(window: u32, _point: Address) -> i32 {
    let exists = state::get().windows().get(window).is_some();
    success(if exists { Ok(()) } else { Err(Error::INVALID_WINDOW_HANDLE) })
}

extern "stdcall" fn get_active_window() -> u32 {
    state::get().windows().active.unwrap_or(0)
}

/// Returns the window that was active. One inside another cannot be.
extern "stdcall" fn set_active_window(window: u32) -> u32 {
    let old = {
        let mut windows = state::get().windows();
        match windows.get(window) {
            Some(found) if found.style & WS_CHILD == 0 => windows.active.unwrap_or(0),
            _ => return value_or(0, Err(Error::INVALID_WINDOW_HANDLE)),
        }
    };
    if old != window {
        set_focus(window);
    }
    old
}

/// The keyboard goes to the active window, or to a window inside it that has the focus. Returns the window that had
/// it.
extern "stdcall" fn set_focus(window: u32) -> u32 {
    let old = {
        let mut windows = state::get().windows();
        let is_inside = match windows.get(window) {
            Some(found) => found.style & WS_CHILD != 0,
            None if window == 0 => false,
            None => return value_or(0, Err(Error::INVALID_WINDOW_HANDLE)),
        };
        let old = windows.focus.take().or(windows.active).unwrap_or(0);
        if is_inside {
            windows.focus = Some(window);
        } else {
            windows.active = (window != 0).then_some(window);
        }
        old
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

/// Every key as `GetKeyState` tells it: 0x80 when it is down, 1 when it is turned on.
/// The sounds of the system are not played.
extern "stdcall" fn message_beep(_sound: u32) -> i32 {
    TRUE
}

/// The character that a key writes with the keys of the state given, as `GetKeyboardState` gives them. Returns how
/// many characters were written: 0 or 1. Only the keys that were pressed are known, as what they write depends on
/// the keyboard of the user.
extern "stdcall" fn to_ascii(code: u32, _scan: u32, keys: Address, to: Address, _flags: u32) -> i32 {
    const IS_DOWN: u8 = 0x80;
    let mut states = [0; 256];
    if keys.read(&mut states).is_err() {
        return 0;
    }
    let key = u8::try_from(code).ok().and_then(|code| state::get().windows().pressed(code));
    let has = |code: u8| states[usize::from(code)] & IS_DOWN != 0;
    let character = key.and_then(|key| {
        key.character(has(Key::SHIFT), states[usize::from(Key::CAPS_LOCK)] & 1 != 0, has(Key::CONTROL))
    });
    match character {
        Some(character) if to.write(&u16::from(character).to_le_bytes()).is_ok() => 1,
        _ => 0,
    }
}

extern "stdcall" fn get_keyboard_state(to: Address) -> i32 {
    let states: Vec<u8> = {
        let windows = state::get().windows();
        (0..=u8::MAX).map(|code| u8::from(windows.is_down(code)) << 7 | u8::from(windows.is_turned_on(code))).collect()
    };
    success(to.write(&states).map_err(Error::from))
}

extern "stdcall" fn set_keyboard_state(from: Address) -> i32 {
    let mut states = [0; 256];
    success(from.read(&mut states).map_err(Error::from).map(|()| state::get().windows().set_keys(&states)))
}

/// The program presses or releases a key as if it were the user.
extern "stdcall" fn keyboard_event(code: u8, scan: u8, flags: u32, _own: u32) {
    press_key(code, scan, flags);
}

fn press_key(code: u8, scan: u8, flags: u32) {
    const IS_EXTENDED: u32 = 1;
    const IS_UP: u32 = 2;
    let key = Key { code, scan, is_extended: flags & IS_EXTENDED != 0, written: [None; 2] };
    state::get().windows().receive(Input::Key { key, is_down: flags & IS_UP == 0 }, clock::milliseconds());
}

/// The program presses keys as if it were the user. Returns how many of the actions were done.
extern "stdcall" fn send_input(count: u32, from: Address, size: u32) -> u32 {
    const KEYBOARD: u32 = 1;
    let mut done = 0;
    for index in 0..count {
        let Some(place) = index.checked_mul(size).and_then(|distance| from.after(distance).ok()) else { break };
        let Ok([kind, key, flags]) = place.read_numbers() else { break };
        if kind != KEYBOARD {
            state::get().report.add_not_found("user32.dll: SendInput of the mouse".to_owned());
            continue;
        }
        let [code, _, scan, _] = key.to_le_bytes();
        press_key(code, scan, flags);
        done += 1;
    }
    done
}

/// Whether a key is down at this moment. The other half, whether it was pressed since the last call, is not
/// reliable even in Windows, and is not given.
extern "stdcall" fn get_async_key_state(code: i32) -> i16 {
    const IS_DOWN: i16 = i16::MIN;
    let Ok(code) = u8::try_from(code) else { return 0 };
    if state::get().windows().is_down_now(code) { IS_DOWN } else { 0 }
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

extern "stdcall" fn offset_rect(rect: Address, x: i32, y: i32) -> i32 {
    let moved = rect.read_numbers().map(|[left, top, right, bottom]| {
        let by = [x, y, x, y];
        [left, top, right, bottom]
            .map(u32::cast_signed)
            .iter()
            .zip(by)
            .map(|(side, by)| side.wrapping_add(by))
            .collect::<Vec<_>>()
    });
    success(
        moved
            .and_then(|sides| rect.write_numbers(&sides.into_iter().map(i32::cast_unsigned).collect::<Vec<_>>()))
            .map_err(Error::from),
    )
}

/// The windows of games have no frame, so the window is as large as the place inside it.
extern "stdcall" fn adjust_window_rect(rect: Address, _style: u32, _has_menu: i32) -> i32 {
    success(rect.read_numbers::<4>().map(drop).map_err(Error::from))
}

extern "stdcall" fn adjust_window_rect_ex(rect: Address, style: u32, has_menu: i32, _extended_style: u32) -> i32 {
    adjust_window_rect(rect, style, has_menu)
}

extern "stdcall" fn is_window(window: u32) -> i32 {
    (exists(window).is_ok() || dialogs::is_box(window)).into()
}

/// Visible only when the windows that it is inside of are too.
extern "stdcall" fn is_window_visible(window: u32) -> i32 {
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

/// The window that it is inside of, or the one that owns it.
extern "stdcall" fn get_parent(window: u32) -> u32 {
    let parent = state::get().windows().get(window).map(|found| found.parent);
    value_or(0, parent.ok_or(Error::INVALID_WINDOW_HANDLE))
}

/// Whether the window is inside the other one, directly or not.
extern "stdcall" fn is_child(parent: u32, window: u32) -> i32 {
    let mut windows = state::get().windows();
    let mut current = window;
    while let Some(found) = windows.get(current) {
        if found.style & WS_CHILD == 0 || found.parent == 0 {
            return FALSE;
        }
        if found.parent == parent {
            return TRUE;
        }
        current = found.parent;
    }
    FALSE
}

/// The first window of the screen, or of inside another one.
extern "stdcall" fn get_top_window(parent: u32) -> u32 {
    let windows = state::get().windows();
    let found = if parent == 0 { windows.below(None) } else { windows.children(parent).last().copied() };
    found.unwrap_or(0)
}

extern "stdcall" fn get_window(window: u32, relation: u32) -> u32 {
    const NEXT: u32 = 2;
    const INSIDE: u32 = 5;
    if relation == INSIDE {
        // The one in front, which is the newest.
        return state::get().windows().children(window).last().copied().unwrap_or(0);
    }
    if relation == NEXT
        && let Some(next) = state::get().windows().next_inside(window)
    {
        return next.unwrap_or(0);
    }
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

/// The whole window has to be painted again, or not: our windows are painted as a whole, so a part counts as all.
fn set_needs_paint(window: u32, needs_paint: bool) -> i32 {
    let mut windows = state::get().windows();
    let window = windows.get(window).ok_or(Error::INVALID_WINDOW_HANDLE);
    success(window.map(|window| window.needs_paint = needs_paint))
}

extern "stdcall" fn invalidate_rect(window: u32, _rect: Address, _erase: i32) -> i32 {
    set_needs_paint(window, true)
}

extern "stdcall" fn validate_rect(window: u32, _rect: Address) -> i32 {
    set_needs_paint(window, false)
}

extern "stdcall" fn get_window_long(window: u32, index: i32) -> u32 {
    value_or(0, window_long(window, index, None))
}

extern "stdcall" fn set_window_long(window: u32, index: i32, value: u32) -> u32 {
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

extern "stdcall" fn fill_rect(context: u32, rect: Address, brush: u32) -> i32 {
    let fill = || {
        let rect = rect.read_numbers::<4>()?.map(u32::cast_signed);
        gdi32::fill_rect(context, rect, brush)
    };
    success(fill())
}

/// The edge of a rectangle, one dot wide.
extern "stdcall" fn frame_rect(context: u32, rect: Address, brush: u32) -> i32 {
    let frame = || {
        let [left, top, right, bottom] = rect.read_numbers::<4>()?.map(u32::cast_signed);
        for side in [
            [left, top, right, top + 1],
            [left, bottom - 1, right, bottom],
            [left, top, left + 1, bottom],
            [right - 1, top, right, bottom],
        ] {
            gdi32::fill_rect(context, side, brush)?;
        }
        Ok(())
    };
    success(frame())
}

extern "stdcall" fn invert_rect(context: u32, rect: Address) -> i32 {
    let invert = || {
        let rect = rect.read_numbers::<4>()?.map(u32::cast_signed);
        gdi32::invert_rect(context, rect)
    };
    success(invert())
}

/// Only the cursor is kept: it is the one of the window, which is the only one of its class in the games. The icon and
/// the background have no use without a desktop.
extern "stdcall" fn set_class_long(window: u32, index: i32, value: u32) -> u32 {
    const CURSOR: i32 = -12;
    const BACKGROUND: i32 = -10;
    const ICON: i32 = -14;
    const SMALL_ICON: i32 = -34;
    let mut windows = state::get().windows();
    let Some(window) = windows.get(window) else { return value_or(0, Err(Error::INVALID_WINDOW_HANDLE)) };
    match index {
        CURSOR => std::mem::replace(&mut window.cursor, value),
        BACKGROUND | ICON | SMALL_ICON => 0,
        _ => {
            drop(windows);
            state::get().report.add_not_found(format!("user32.dll: SetClassLongA {index}"));
            0
        }
    }
}

/// The screen of DirectDraw has no other drawing, so every context of a window is the same one. Without it, each
/// window is painted in its place.
/// The keyboard is said to be the one of the language of the user, which is in both halves of the number.
extern "stdcall" fn get_keyboard_layout(_thread: u32) -> u32 {
    let language = wintux_core::text::windows_language(&crate::window::language());
    language << 16 | language
}

/// Without a place for them, how many there are: one.
extern "stdcall" fn get_keyboard_layout_list(count: u32, to: Address) -> u32 {
    if count == 0 { 1 } else { value_or(0, to.write_u32(get_keyboard_layout(0)).map(|()| 1).map_err(Error::from)) }
}

extern "stdcall" fn get_dc(window: u32) -> u32 {
    if window == 0 || uses_direct_draw() {
        return gdi32::SCREEN;
    }
    match drawn_place(window) {
        Some(place) => gdi32::window_context(window, place),
        None => value_or(0, Err(Error::INVALID_WINDOW_HANDLE)),
    }
}

/// Where the drawings of a window go: nowhere when it is hidden.
fn drawn_place(window: u32) -> Option<[i32; 4]> {
    let is_shown = is_window_visible(window) != FALSE;
    let [left, top, right, bottom] = state::get().windows().place(window)?;
    Some(if is_shown { [left, top, right, bottom] } else { [left, top, left, top] })
}

/// A window moved, or was shown or hidden, and with it the ones inside: the contexts that programs kept go along.
fn follow_windows() {
    for window in gdi32::window_owners() {
        if let Some(place) = drawn_place(window) {
            gdi32::move_contexts(window, place);
        }
    }
}

fn uses_direct_draw() -> bool {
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

extern "stdcall" fn begin_paint(window: u32, to: Address) -> u32 {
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

/// Icons and cursors do not appear yet: each one is known by the number or the name that the program gave.
extern "stdcall" fn load_shared(_module: u32, name: u32) -> u32 {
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
    use std::sync::atomic::{AtomicU32, Ordering};
    // Unlike the names that `load_shared` gives, which are small numbers or addresses in the program.
    static NEXT: AtomicU32 = AtomicU32::new(0xC000_0000);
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
        // The screen, and the inside and the whole of a window that fills it.
        0 | 16 | 61 => mode.width.cast_signed(),
        1 | 17 | 62 => mode.height.cast_signed(),
        // The title, the menu and the frame of a window, which ours do not have; and whether Windows is the version for
        // finding defects.
        // The bars that move what a window shows, and an icon.
        2 | 3 => 16,
        11 | 12 => 32,
        4..=8 | 15 | 22 | 32 | 33 => 0,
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

/// Tells the user something of ours, in the window, while the game waits.
pub fn tell_user(title: &str, message: &str) {
    state::get().report.add_message(&format!("{title}: {message}"));
    if window::is_shown() {
        let label = Texts::of(&window::language()).ok.to_owned();
        let question = Question::new(title, vec![Part::Text(message.to_owned())], vec![label]);
        // The thread of the sound may stop this one meanwhile. There is only one answer.
        thread::waiting(|| window::ask_question(question, false));
        window::close_question();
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
    let is_key_refused = advapi32::forget_refused_key(&message);
    if fixes::is_known_message(&message) {
        return OK.into();
    }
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
    let answer = dialogs::ask_user(&title, &message, &buttons);
    if is_key_refused {
        advapi32::ask_another_key();
    }
    i32::from(answer)
}

/// Waits until there is a message to take.
extern "stdcall" fn wait_message() -> i32 {
    let any = Filter { window: 0, first: 0, last: 0 };
    loop {
        answer_sent();
        let (message, changed, limit) = {
            let mut windows = state::get().windows();
            let message = windows.next(thread(), any, false);
            (message, windows.changed(thread()), windows.until_timer(thread(), any))
        };
        if message.is_some() {
            return TRUE;
        }
        crate::thread::waiting(|| changed.wait(limit));
    }
}

/// What the class of a window has: its procedure is the one that the window has now.
extern "stdcall" fn get_class_long(window: u32, index: i32) -> u32 {
    const CURSOR: i32 = -12;
    const BACKGROUND: i32 = -10;
    const PROCEDURE: i32 = -24;
    const MODULE: i32 = -16;
    const STYLE: i32 = -26;
    let mut windows = state::get().windows();
    let Some(window) = windows.get(window) else { return value_or(0, Err(Error::INVALID_WINDOW_HANDLE)) };
    match index {
        CURSOR => window.cursor,
        BACKGROUND => window.background,
        PROCEDURE => window.procedure,
        MODULE => window.module,
        STYLE => u32::from(window.has_double_clicks) * CS_DBLCLKS,
        _ => {
            drop(windows);
            state::get().report.add_not_found(format!("user32.dll: GetClassLongA {index}"));
            0
        }
    }
}

/// The name of a key, from the number that comes with its message. Returns its length.
extern "stdcall" fn get_key_name(message: u32, to: Address, size: u32) -> u32 {
    const IS_EXTENDED: u32 = 1 << 24;
    let scan = message.to_le_bytes()[2];
    let Some(name) = input::key_name(scan, message & IS_EXTENDED != 0) else { return 0 };
    let Some(room) = (size as usize).checked_sub(1) else { return 0 };
    let name = &name.as_bytes()[..name.len().min(room)];
    if to.write(&[name, &[0]].concat()).is_ok() { u32::try_from(name.len()).unwrap_or(0) } else { 0 }
}

/// The windows of the game do not open others that stay over them.
extern "stdcall" fn last_active_popup(window: u32) -> u32 {
    window
}

/// The arrow is shown in the place of the cursors of files, which are not read.
extern "stdcall" fn load_cursor_from_file(_path: Address) -> u32 {
    const ARROW: u32 = 32_512;
    state::get().report.add_not_found("user32.dll: LoadCursorFromFileA: the arrow is shown".to_owned());
    ARROW
}
