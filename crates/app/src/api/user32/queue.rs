//! The messages: sent, posted, taken and answered, with the ones of the timers.

use std::time::Duration;

use super::painting::uses_direct_draw;
use super::pointer::choose_cursor;
use super::windows::{MAX_TEXT, destroy_window};
use super::{desktop, dialogs, exists, frames, menus, thread};
use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::{Export, export, gdi32};
use crate::call::call_game;
use crate::guest::{Address, BadAddress};
use crate::messages::{
    Filter, Message, WM_CLOSE, WM_CTLCOLOREDIT, WM_ERASEBKGND, WM_GETTEXT, WM_GETTEXTLENGTH, WM_NCCREATE, WM_PAINT,
    WM_QUIT, WM_SETCURSOR, WM_SETTEXT, WM_TIMER,
};
use crate::{clock, state};

pub fn exports() -> Vec<Export> {
    vec![
        export("CallWindowProcA", 20, call_window_proc as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("DefWindowProcA", 16, default_procedure as extern "stdcall" fn(_, _, _, _) -> _),
        export("DefMDIChildProcA", 16, default_procedure as extern "stdcall" fn(_, _, _, _) -> _),
        export("DefFrameProcA", 20, default_frame_procedure as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("DispatchMessageA", 4, dispatch_message as extern "stdcall" fn(_) -> _),
        export("GetMessageA", 16, get_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetMessageTime", 0, get_message_time as extern "stdcall" fn() -> _),
        export("KillTimer", 8, kill_timer as extern "stdcall" fn(_, _) -> _),
        export("PeekMessageA", 20, peek_message as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("PostMessageA", 16, post_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("PostQuitMessage", 4, post_quit_message as extern "stdcall" fn(_) -> _),
        export("SendMessageA", 16, send_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetTimer", 16, set_timer as extern "stdcall" fn(_, _, _, _) -> _),
        export("TranslateMessage", 4, translate_message as extern "stdcall" fn(_) -> _),
        export("WaitMessage", 0, wait_message as extern "stdcall" fn() -> _),
    ]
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
pub(super) fn send(window: u32, number: u32, first: u32, second: u32) -> u32 {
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
pub(super) fn answer_sent() {
    loop {
        // The lock must not be held while the game runs.
        let sent = state::get().windows().next_sent(thread());
        let Some(sent) = sent else { return };
        let Message { window, number, first, second, .. } = sent.message;
        let value = send(window, number, first, second);
        state::get().windows().answer(&sent, value);
    }
}

pub(super) extern "stdcall" fn send_message(window: u32, number: u32, first: u32, second: u32) -> u32 {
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

pub(super) extern "stdcall" fn post_message(window: u32, number: u32, first: u32, second: u32) -> i32 {
    let mut windows = state::get().windows();
    // Without a window, the message is for the thread itself.
    let owner = if window == 0 { Some(thread()) } else { windows.get(window).map(|window| window.thread) };
    let message = Message { window, number, first, second, time: clock::milliseconds(), pointer: windows.pointer };
    success(owner.map(|owner| windows.post(owner, message)).ok_or(Error::INVALID_WINDOW_HANDLE))
}

pub(super) extern "stdcall" fn post_quit_message(code: i32) {
    state::get().windows().quit(thread(), code.cast_unsigned());
}

/// Writes a `MSG`.
pub(super) fn write_message(to: Address, message: Message) -> Result<(), BadAddress> {
    let (x, y) = message.pointer;
    let [x, y] = [x, y].map(i32::cast_unsigned);
    to.write_numbers(&[message.window, message.number, message.first, message.second, message.time, x, y])
}

pub(super) fn read_message(from: Address) -> Result<Message, BadAddress> {
    let [window, number, first, second, time, x, y] = from.read_numbers()?;
    Ok(Message { window, number, first, second, time, pointer: (x.cast_signed(), y.cast_signed()) })
}

pub(super) extern "stdcall" fn get_message(to: Address, window: u32, first: u32, last: u32) -> i32 {
    let filter = Filter { window, first, last };
    let is_whole = frames::is_whole();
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
        let (message, part) = if is_whole { frames::route(message, true) } else { (message, 1) };
        choose_cursor(message, part);
        return value_or(
            FAILED,
            write_message(to, message).map_err(Error::from).map(|()| (message.number != WM_QUIT).into()),
        );
    }
}

pub(super) extern "stdcall" fn peek_message(to: Address, window: u32, first: u32, last: u32, flags: u32) -> i32 {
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
    let is_whole = frames::is_whole();
    let routed = message.map(|message| if is_whole { frames::route(message, must_remove) } else { (message, 1) });
    if let Some((message, part)) = routed.filter(|_| must_remove) {
        choose_cursor(message, part);
    }
    match routed.map(|(message, _)| message) {
        Some(message) => success(write_message(to, message).map_err(Error::from)),
        None => FALSE,
    }
}

/// Makes `WM_CHAR` from the message of a key.
pub(super) extern "stdcall" fn translate_message(message: Address) -> i32 {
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

pub(super) extern "stdcall" fn dispatch_message(message: Address) -> u32 {
    let Ok([window, number, first, second]) = message.read_numbers() else { return 0 };
    if number == WM_TIMER && second != 0 {
        return call_game(second, [window, number, first, clock::milliseconds()]);
    }
    send(window, number, first, second)
}

/// What Windows does with the messages that the program does not handle.
pub(super) fn def_window_proc(window: u32, number: u32, first: u32, second: u32) -> u32 {
    if menus::answers(window, number, first, second) {
        return 0;
    }
    if frames::is_whole()
        && let Some(answer) = frames::answer(window, number, first, second)
    {
        return answer;
    }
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

pub(super) extern "stdcall" fn default_procedure(window: u32, number: u32, first: u32, second: u32) -> u32 {
    def_window_proc(window, number, first, second)
}

/// The frame of the windows inside another one has nothing of its own here.
pub(super) extern "stdcall" fn default_frame_procedure(
    window: u32,
    _inside: u32,
    number: u32,
    first: u32,
    second: u32,
) -> u32 {
    def_window_proc(window, number, first, second)
}

/// Calls the procedure of a window that a program replaced with its own, which then gives it what it does not handle.
pub(super) extern "stdcall" fn call_window_proc(
    procedure: u32,
    window: u32,
    number: u32,
    first: u32,
    second: u32,
) -> u32 {
    call_game(procedure, [window, number, first, second])
}

extern "stdcall" fn get_message_time() -> u32 {
    state::get().windows().time(thread())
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
