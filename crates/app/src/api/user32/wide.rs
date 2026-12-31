//! The functions of `user32.dll` for texts of 16 bits. The procedure of a window made by them receives its texts so.
//! The title of the window is kept in the code page, as the ones of the other windows.

use std::arch::naked_asm;
use std::time::Instant;

use wintux_core::format::{self, Values};
use wintux_core::text::decode;

use super::classes::{read_class_name, register_named, unregister_class};
use super::message_box::message_box;
use super::queue::{def_window_proc, get_message, peek_message, post_message};
use super::resources::load_string as load_string_bytes;
use super::thread;
use super::windows::{MAX_TEXT, create};
use super::{controls, desktop, dialogs, edit, leftovers, lists, menus, text};
use crate::api::error::{Error, FALSE, TRUE, value_or};
use crate::api::kernel32::global_add_atom;
use crate::api::kernel32::threads::{WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT, read_signals, time_limit};
use crate::api::wide::{address_of, give, narrow, narrow_part, widen};
use crate::api::{Export, export, export_c};
use crate::clock;
use crate::guest::Address;
use crate::messages::{
    Filter, Message, WM_CHAR, WM_GETTEXT, WM_KEYDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SETTEXT, WM_SYSKEYUP,
    WM_TIMER,
};
use crate::signal::Signal;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("CallWindowProcW", 20, call_window_proc as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("AppendMenuW", 16, append_menu as extern "stdcall" fn(_, _, _, _) -> _),
        export("InsertMenuW", 20, insert_menu as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("GetMenuStringW", 20, get_menu_string as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("CharLowerBuffW", 8, char_lower_buffer as extern "stdcall" fn(_, _) -> _),
        export("CharLowerW", 4, char_lower as extern "stdcall" fn(_) -> _),
        export("DrawTextW", 20, draw_text as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("DrawTextExW", 24, draw_text_ex as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("DefFrameProcW", 20, default_frame_procedure as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("DefMDIChildProcW", 16, default_procedure as extern "stdcall" fn(_, _, _, _) -> _),
        export("FindWindowW", 8, find_window as extern "stdcall" fn(_, _) -> _),
        export("GetClassInfoW", 12, get_class_info as extern "stdcall" fn(_, _, _) -> _),
        export("GetClassLongW", 8, super::classes::get_class_long as extern "stdcall" fn(_, _) -> _),
        export("SetClassLongW", 12, super::classes::set_class_long as extern "stdcall" fn(_, _, _) -> _),
        export("GetKeyNameTextW", 12, get_key_name as extern "stdcall" fn(_, _, _) -> _),
        export("GetWindowTextW", 12, get_window_text as extern "stdcall" fn(_, _, _) -> _),
        export("SetWindowTextW", 8, set_window_text as extern "stdcall" fn(_, _) -> _),
        export("MapVirtualKeyW", 8, super::keyboard::map_virtual_key as extern "stdcall" fn(_, _) -> _),
        export("GetPropW", 8, get_prop as extern "stdcall" fn(_, _) -> _),
        export("RemovePropW", 8, remove_prop as extern "stdcall" fn(_, _) -> _),
        export("SetPropW", 12, set_prop as extern "stdcall" fn(_, _, _) -> _),
        export("SetWindowsHookExW", 16, desktop::set_windows_hook as extern "stdcall" fn(_, _, _, _) -> _),
        export("IsDialogMessageW", 8, dialogs::is_dialog_message as extern "stdcall" fn(_, _) -> _),
        export("LoadBitmapW", 8, load_bitmap as extern "stdcall" fn(_, _) -> _),
        export("RegisterClipboardFormatW", 4, register_name as extern "stdcall" fn(_) -> _),
        export("IsWindowUnicode", 4, is_unicode as extern "stdcall" fn(_) -> _),
        export("CharNextW", 4, char_next as extern "stdcall" fn(_) -> _),
        export("CharUpperBuffW", 8, char_upper_buffer as extern "stdcall" fn(_, _) -> _),
        export("ExitWindowsEx", 8, exit_windows as extern "stdcall" fn(_, _) -> _),
        export("LoadStringW", 16, load_string as extern "stdcall" fn(_, _, _, _) -> _),
        export("CreateWindowExW", 48, create_window as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _, _, _) -> _),
        export("DefWindowProcW", 16, default_procedure as extern "stdcall" fn(_, _, _, _) -> _),
        export("DispatchMessageW", 4, super::queue::dispatch_message as extern "stdcall" fn(_) -> _),
        export("GetMessageW", 16, get_wide_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetQueueStatus", 4, get_queue_status as extern "stdcall" fn(_) -> _),
        export("GetWindowLongW", 8, super::windows::get_window_long as extern "stdcall" fn(_, _) -> _),
        export("LoadCursorW", 8, super::pointer::load_shared as extern "stdcall" fn(_, _) -> _),
        export("LoadIconW", 8, super::pointer::load_shared as extern "stdcall" fn(_, _) -> _),
        export("MapVirtualKeyExW", 12, map_virtual_key as extern "stdcall" fn(_, _, _) -> _),
        export("MessageBoxW", 16, wide_message_box as extern "stdcall" fn(_, _, _, _) -> _),
        export("MsgWaitForMultipleObjects", 20, wait_for_objects as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("PeekMessageW", 20, peek_wide_message as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("PostMessageW", 16, post_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("PostThreadMessageW", 16, post_thread_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("RegisterClassExW", 4, register_class_ex as extern "stdcall" fn(_) -> _),
        export("RegisterClassW", 4, register_class as extern "stdcall" fn(_) -> _),
        export("RegisterWindowMessageW", 4, register_name as extern "stdcall" fn(_) -> _),
        export("SendMessageW", 16, super::queue::send_message as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetWindowLongW", 12, super::windows::set_window_long as extern "stdcall" fn(_, _, _) -> _),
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
    const MENU_AND_NAME: u32 = 32;
    let register = || {
        let [menu, name] = class.after(MENU_AND_NAME)?.read_numbers()?.map(|place| narrow(Address(place)));
        register_named(class, read_class_name(name.at()), menu.at())
    };
    value_or(0, register())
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
pub extern "stdcall" fn wait_for_objects(
    count: u32,
    handles: Address,
    all: i32,
    milliseconds: u32,
    _kinds: u32,
) -> u32 {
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
        super::queue::answer_sent();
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
    super::keyboard::map_virtual_key(number, way)
}

extern "stdcall" fn to_ascii(code: u32, scan: u32, keys: Address, to: Address, flags: u32, _layout: u32) -> i32 {
    super::keyboard::to_ascii(code, scan, keys, to, flags)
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

extern "stdcall" fn char_next(text: Address) -> Address {
    let mut unit = [0; 2];
    match text.read(&mut unit) {
        Ok(()) if unit != [0; 2] => Address(text.0.wrapping_add(2)),
        _ => text,
    }
}

/// Only letters that stay as one character of 16 bits change.
fn change_buffer<T: Iterator<Item = char>>(text: Address, size: u32, change: fn(char) -> T) -> u32 {
    let mut bytes = vec![0; size.min(MAX_TEXT) as usize * 2];
    if text.read(&mut bytes).is_err() {
        return 0;
    }
    for unit in bytes.as_chunks_mut::<2>().0 {
        let mut changed = char::from_u32(u16::from_le_bytes(*unit).into()).into_iter().flat_map(change);
        if let (Some(new), None) = (changed.next(), changed.next())
            && let Ok(new) = u16::try_from(u32::from(new))
        {
            *unit = new.to_le_bytes();
        }
    }
    // It was read from there.
    let _ = text.write(&bytes);
    size
}

extern "stdcall" fn char_upper_buffer(text: Address, size: u32) -> u32 {
    change_buffer(text, size, char::to_uppercase)
}

extern "stdcall" fn char_lower_buffer(text: Address, size: u32) -> u32 {
    change_buffer(text, size, char::to_lowercase)
}

/// A text, changed in its place, or a single character when the upper half is zero.
extern "stdcall" fn char_lower(text: u32) -> u32 {
    if text >> 16 == 0 {
        return char::from_u32(text).map_or(text, |letter| letter.to_lowercase().next().map_or(text, u32::from));
    }
    let length = Address(text).read_wide_text().map_or(0, |found| found.encode_utf16().count());
    char_lower_buffer(Address(text), u32::try_from(length).unwrap_or(0));
    text
}

/// No program turns the computer off.
extern "stdcall" fn exit_windows(_how: u32, _reason: u32) -> i32 {
    FALSE
}

/// Without room, it would give the address of the text inside the module, which is not done yet.
extern "stdcall" fn load_string(module: u32, number: u32, to: Address, size: i32) -> i32 {
    let size = u32::try_from(size).unwrap_or(0);
    give(to, size, |place, size| load_string_bytes(module, number, place, size.cast_signed()).cast_unsigned())
        .cast_signed()
}

/// The procedures of our own controls know texts of the code page.
extern "stdcall" fn call_window_proc(procedure: u32, window: u32, number: u32, first: u32, second: u32) -> u32 {
    let is_ours = procedure == controls::procedure_address() || procedure == edit::procedure_address();
    if procedure == controls::procedure_address()
        && let Some(answer) = lists::answer(window, number, first, second, true)
    {
        return answer;
    }
    match number {
        WM_SETTEXT if is_ours => {
            super::queue::call_window_proc(procedure, window, number, first, narrow(Address(second)).at().0)
        }
        WM_GETTEXT if is_ours => give(Address(second), first, |place, size| {
            super::queue::call_window_proc(procedure, window, number, size, place.0)
        }),
        _ => super::queue::call_window_proc(procedure, window, number, first, second),
    }
}

/// Whether the texts of a window are of 16 bits, which is so when its procedure is of a program that asks this.
extern "stdcall" fn is_unicode(_window: u32) -> i32 {
    TRUE
}

/// The window has its text as it receives it, so a window of 16 bits gets these characters.
extern "stdcall" fn set_window_text(window: u32, text: Address) -> i32 {
    if let Some(result) = dialogs::set_text(window, narrow(text).at()) {
        return result;
    }
    i32::from(super::queue::send_message(window, WM_SETTEXT, 0, text.0) != 0)
}

extern "stdcall" fn get_window_text(window: u32, to: Address, size: i32) -> i32 {
    super::windows::get_window_text(window, to, size)
}

extern "stdcall" fn default_frame_procedure(window: u32, _inside: u32, number: u32, first: u32, second: u32) -> u32 {
    default_procedure(window, number, first, second)
}

extern "stdcall" fn find_window(class: Address, title: Address) -> u32 {
    super::windows::find_window(narrow(class).at(), narrow(title).at())
}

extern "stdcall" fn get_class_info(module: u32, name: Address, to: Address) -> i32 {
    super::classes::get_class_info(module, narrow(name).at(), to)
}

extern "stdcall" fn get_key_name(message: u32, to: Address, size: u32) -> u32 {
    give(to, size, |place, size| super::keyboard::get_key_name(message, place, size))
}

extern "stdcall" fn get_prop(window: u32, name: Address) -> u32 {
    desktop::get_prop(window, narrow(name).at())
}

extern "stdcall" fn remove_prop(window: u32, name: Address) -> u32 {
    desktop::remove_prop(window, narrow(name).at())
}

extern "stdcall" fn set_prop(window: u32, name: Address, value: u32) -> i32 {
    desktop::set_prop(window, narrow(name).at(), value)
}

extern "stdcall" fn load_bitmap(module: u32, name: Address) -> u32 {
    leftovers::load_bitmap(module, narrow(name).at())
}

/// The kinds of an item whose text is not a text.
const MF_BITMAP: u32 = 0x4;
const MF_OWNERDRAW: u32 = 0x100;

extern "stdcall" fn append_menu(menu: u32, flags: u32, id: u32, text: Address) -> i32 {
    let is_text = flags & (MF_BITMAP | MF_OWNERDRAW) == 0;
    let narrowed = narrow(if is_text { text } else { Address(0) });
    menus::append_menu(menu, flags, id, if is_text { narrowed.at() } else { text })
}

extern "stdcall" fn insert_menu(menu: u32, item: u32, flags: u32, id: u32, text: Address) -> i32 {
    let is_text = flags & (MF_BITMAP | MF_OWNERDRAW) == 0;
    let narrowed = narrow(if is_text { text } else { Address(0) });
    menus::insert_menu(menu, item, flags, id, if is_text { narrowed.at() } else { text })
}

extern "stdcall" fn get_menu_string(menu: u32, item: u32, to: Address, size: i32, flags: u32) -> i32 {
    let room = u32::try_from(size).unwrap_or(0);
    let write = |place, size: u32| menus::get_menu_string(menu, item, place, size.cast_signed(), flags);
    if room == 0 {
        write(Address(0), 0)
    } else {
        give(to, room, |place, size| write(place, size).cast_unsigned()).cast_signed()
    }
}

/// The text ends with a zero, and its length is the same in both kinds.
extern "stdcall" fn draw_text(context: u32, text: Address, count: i32, rect: Address, flags: u32) -> i32 {
    draw_text_ex(context, text, count, rect, flags, Address(0))
}

extern "stdcall" fn draw_text_ex(
    context: u32,
    text: Address,
    count: i32,
    rect: Address,
    flags: u32,
    more: Address,
) -> i32 {
    let Ok(mut bytes) = narrow_part(text, count) else { return 0 };
    let length = i32::try_from(bytes.len()).unwrap_or(0);
    bytes.push(0);
    text::draw_text_ex(context, address_of(&bytes), length, rect, flags, more)
}
