//! The functions of `user32.dll` for texts of 16 bits. The procedure of a window made by them receives its texts so.
//! The title of the window is kept in the code page, as the ones of the other windows.

use std::arch::naked_asm;
use std::time::Instant;

use wintux_core::format::{self, Values};
use wintux_core::text::decode;

use super::{
    MAX_TEXT, WM_GETTEXT, WM_SETTEXT, create, def_window_proc, get_message, message_box, peek_message, post_message,
    read_class_name, register_named, thread, unregister_class,
};
use crate::api::error::{Error, FALSE, TRUE, value_or};
use crate::api::kernel32::global_add_atom;
use crate::api::kernel32::threads::{WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT, read_signals, time_limit};
use crate::api::wide::{give, narrow, narrow_part, widen};
use crate::api::{Export, export, export_c};
use crate::clock;
use crate::guest::Address;
use crate::messages::{
    Filter, Message, WM_CHAR, WM_KEYDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SYSKEYUP, WM_TIMER,
};
use crate::signal::Signal;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("CreateWindowExW", 48, create_window as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _, _, _) -> _),
        export("DefWindowProcW", 16, default_procedure as extern "stdcall" fn(_, _, _, _) -> _),
        export("DispatchMessageW", 4, super::dispatch_message as extern "stdcall" fn(_) -> _),
        export("GetMessageW", 16, get_wide_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetQueueStatus", 4, get_queue_status as extern "stdcall" fn(_) -> _),
        export("GetWindowLongW", 8, super::get_window_long as extern "stdcall" fn(_, _) -> _),
        export("LoadCursorW", 8, super::load_shared as extern "stdcall" fn(_, _) -> _),
        export("LoadIconW", 8, super::load_shared as extern "stdcall" fn(_, _) -> _),
        export("MapVirtualKeyExW", 12, map_virtual_key as extern "stdcall" fn(_, _, _) -> _),
        export("MessageBoxW", 16, wide_message_box as extern "stdcall" fn(_, _, _, _) -> _),
        export("MsgWaitForMultipleObjects", 20, wait_for_objects as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("PeekMessageW", 20, peek_wide_message as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("PostMessageW", 16, post_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("PostThreadMessageW", 16, post_thread_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("RegisterClassExW", 4, register_class_ex as extern "stdcall" fn(_) -> _),
        export("RegisterClassW", 4, register_class as extern "stdcall" fn(_) -> _),
        export("RegisterWindowMessageW", 4, register_name as extern "stdcall" fn(_) -> _),
        export("SendMessageW", 16, super::send_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetWindowLongW", 12, super::set_window_long as extern "stdcall" fn(_, _, _) -> _),
        export("ToAsciiEx", 24, to_ascii as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("UnregisterClassW", 8, unregister_wide_class as extern "stdcall" fn(_, _) -> _),
        export_c("wsprintfW", wsprintf as extern "C" fn(_, _) -> _),
        export("wvsprintfW", 12, wvsprintf as extern "stdcall" fn(_, _, _) -> _),
    ]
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
    let text = narrow_part(title, -1).unwrap_or_default();
    let [x, y, width, height] = [x, y, width, height].map(i32::cast_unsigned);
    let details = [parameter, module, menu, parent, height, width, y, x, style, title.0, class.0, extended_style];
    create(read_class_name(narrow(class).at()), text, details)
}

extern "stdcall" fn register_class(class: Address) -> u16 {
    const NAME: u32 = 36;
    value_or(
        0,
        class
            .after(NAME)
            .and_then(Address::read_u32)
            .map_err(Error::from)
            .and_then(|name| register_named(class, read_class_name(narrow(Address(name)).at()))),
    )
}

/// As `RegisterClassExA`.
extern "stdcall" fn register_class_ex(class: Address) -> u16 {
    const SIZE: u32 = 48;
    match class.read_u32().and_then(|size| Ok((size, class.after(4)?))) {
        Ok((SIZE, class)) => register_class(class),
        _ => value_or(0, Err(Error::INVALID_PARAMETER)),
    }
}

extern "stdcall" fn unregister_wide_class(name: Address, module: u32) -> i32 {
    unregister_class(narrow(name).at(), module)
}

extern "stdcall" fn default_procedure(window: u32, number: u32, first: u32, second: u32) -> u32 {
    match number {
        WM_SETTEXT => def_window_proc(window, number, first, narrow(Address(second)).at().0),
        WM_GETTEXT => give(Address(second), first, |place, size| def_window_proc(window, number, size, place.0)),
        _ => def_window_proc(window, number, first, second),
    }
}

/// The character of a message is one of the code page, and the program expects the one of 16 bits.
fn widen_character(message: Address) {
    let Ok([_, WM_CHAR, character]) = message.read_numbers() else { return };
    let [byte, 0, 0, 0] = character.to_le_bytes() else { return };
    let wide = decode(&[byte]).chars().next().map_or(0, u32::from);
    // The message was just written there.
    let _ = message.after(8).and_then(|place| place.write_u32(wide));
}

extern "stdcall" fn get_wide_message(to: Address, window: u32, first: u32, last: u32) -> i32 {
    let result = get_message(to, window, first, last);
    widen_character(to);
    result
}

extern "stdcall" fn peek_wide_message(to: Address, window: u32, first: u32, last: u32, flags: u32) -> i32 {
    let result = peek_message(to, window, first, last, flags);
    if result != FALSE {
        widen_character(to);
    }
    result
}

extern "stdcall" fn post_thread_message(thread: u32, number: u32, first: u32, second: u32) -> i32 {
    let mut windows = state::get().windows();
    let pointer = windows.pointer;
    windows.post(thread, Message { window: 0, number, first, second, time: clock::milliseconds(), pointer });
    TRUE
}

/// The kinds of messages that wait, of the ones asked for, in both halves of the answer: the new ones, and all.
extern "stdcall" fn get_queue_status(wanted: u32) -> u32 {
    const KINDS: [(u32, u32, u32); 6] = [
        (0x01, WM_KEYDOWN, WM_SYSKEYUP + 1),
        (0x02, WM_MOUSEMOVE, WM_MOUSEMOVE),
        (0x04, WM_MOUSEMOVE + 1, WM_MBUTTONUP + 1),
        // Posted by the program.
        (0x08, 0x400, 0xFFFF),
        (0x10, WM_TIMER, WM_TIMER),
        (0x20, WM_PAINT, WM_PAINT),
    ];
    let mut windows = state::get().windows();
    let mut waits = |first, last| windows.next(thread(), Filter { window: 0, first, last }, false).is_some();
    let found = KINDS.iter().filter(|(flag, first, last)| wanted & flag != 0 && waits(*first, *last));
    let found = found.fold(0, |all, (flag, _, _)| all | flag);
    found << 16 | found
}

/// Waits for one of the objects or for a message, which counts as one more object after them.
extern "stdcall" fn wait_for_objects(count: u32, handles: Address, all: i32, milliseconds: u32, _kinds: u32) -> u32 {
    let any = Filter { window: 0, first: 0, last: 0 };
    let signals = if count == 0 { Ok(Vec::new()) } else { read_signals(count, handles) };
    let signals = match signals {
        Ok(signals) => signals,
        Err(error) => return value_or(WAIT_FAILED, Err(error)),
    };
    if all != 0 && count > 1 {
        state::get().report.add_not_found("user32.dll: MsgWaitForMultipleObjects for all of them".to_owned());
    }
    let end = time_limit(milliseconds).and_then(|limit| Instant::now().checked_add(limit));
    crate::thread::end_if_asked();
    loop {
        super::answer_sent();
        let (has_message, changed, until_timer) = {
            let mut windows = state::get().windows();
            let has_message = windows.next(thread(), any, false).is_some();
            (has_message, windows.changed(thread()), windows.until_timer(thread(), any))
        };
        let left = end.map(|end| end.saturating_duration_since(Instant::now()));
        let mut waited: Vec<&Signal> = signals.iter().map(|signal| signal.signal()).collect();
        waited.push(&changed);
        // With a message, only the objects that are already set come before it.
        let limit =
            if has_message { Some(std::time::Duration::ZERO) } else { left.into_iter().chain(until_timer).min() };
        let found = crate::thread::waiting(|| Signal::wait_for(&waited, false, limit));
        crate::thread::end_if_asked();
        match found.and_then(|found| u32::try_from(found).ok()).filter(|&found| found < count) {
            Some(found) => return WAIT_OBJECT_0 + found,
            None if has_message => return WAIT_OBJECT_0 + count,
            None if left.is_some_and(|left| left.is_zero()) => return WAIT_TIMEOUT,
            None => {}
        }
    }
}

extern "stdcall" fn map_virtual_key(number: u32, way: u32, _layout: u32) -> u32 {
    super::map_virtual_key(number, way)
}

extern "stdcall" fn to_ascii(code: u32, scan: u32, keys: Address, to: Address, flags: u32, _layout: u32) -> i32 {
    super::to_ascii(code, scan, keys, to, flags)
}

extern "stdcall" fn wide_message_box(window: u32, message: Address, title: Address, kind: u32) -> i32 {
    message_box(window, narrow(message).at(), narrow(title).at(), kind)
}

extern "stdcall" fn register_name(name: Address) -> u32 {
    global_add_atom(narrow(name).at()).into()
}

/// As `wsprintfA`.
#[unsafe(naked)]
extern "C" fn wsprintf(to: Address, model: Address) -> i32 {
    naked_asm!(
        "lea eax, [esp + 12]",
        "push eax",
        "push [esp + 12]",
        "push [esp + 12]",
        "call {write}",
        "add esp, 12",
        "ret",
        write = sym write,
    )
}

extern "stdcall" fn wvsprintf(to: Address, model: Address, values: Address) -> i32 {
    write(to, model, values)
}

/// The values, one after the other in the stack of the program, with texts of 16 bits.
struct Stack {
    next: Address,
}

impl Values for Stack {
    fn number(&mut self) -> Option<u32> {
        let number = self.next.read_u32().ok()?;
        self.next = self.next.after(4).ok()?;
        Some(number)
    }

    fn text(&mut self) -> Option<Vec<u8>> {
        narrow_part(Address(self.number()?), -1).ok()
    }

    fn short_text(&mut self) -> Option<Vec<u8>> {
        Address(self.number()?).read_text(MAX_TEXT).ok()?
    }
}

/// Returns the length of the text.
extern "C" fn write(to: Address, model: Address, values: Address) -> i32 {
    let Ok(model) = narrow_part(model, -1) else { return 0 };
    let mut text = format::fill(&model, &mut Stack { next: values }, format::MAX_SIZE - 1).unwrap_or_else(|field| {
        state::get().report.add_not_found(format!("wsprintfW: the field \"{field}\""));
        Vec::new()
    });
    let length = i32::try_from(text.len()).unwrap_or(0);
    text.push(0);
    if to.write(&widen(&text)).is_ok() { length } else { 0 }
}
