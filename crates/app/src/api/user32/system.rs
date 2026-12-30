//! What the system is like for all programs: its colors and its settings.

use super::frames;
use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::kernel32::global_add_atom;
use crate::api::{Export, export, gdi32};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("GetSystemMetrics", 4, get_system_metrics as extern "stdcall" fn(_) -> _),
        export("RegisterHotKey", 16, register_hot_key as extern "stdcall" fn(_, _, _, _) -> _),
        export("UnregisterHotKey", 8, unregister_hot_key as extern "stdcall" fn(_, _) -> _),
        export("WindowFromDC", 4, window_from_dc as extern "stdcall" fn(_) -> _),
        export("GetClipboardData", 4, nothing_copied as extern "stdcall" fn(_) -> _),
        export("IsClipboardFormatAvailable", 4, nothing_copied as extern "stdcall" fn(_) -> _),
        export("EnumClipboardFormats", 4, nothing_copied as extern "stdcall" fn(_) -> _),
        export("SetSysColors", 12, set_sys_colors as extern "stdcall" fn(_, _, _) -> _),
        export("GetKeyboardType", 4, get_keyboard_type as extern "stdcall" fn(_) -> _),
        export("GetCaretBlinkTime", 0, caret_blink_time as extern "stdcall" fn() -> _),
        export("GetSysColorBrush", 4, get_sys_color_brush as extern "stdcall" fn(_) -> _),
        export("RegisterClipboardFormatA", 4, register_name as extern "stdcall" fn(_) -> _),
        export("RegisterWindowMessageA", 4, register_name as extern "stdcall" fn(_) -> _),
        export("GetSysColor", 4, get_sys_color as extern "stdcall" fn(_) -> _),
        export("OpenClipboard", 4, open_clipboard as extern "stdcall" fn(_) -> _),
        export("EmptyClipboard", 0, without_clipboard as extern "stdcall" fn() -> _),
        export("CloseClipboard", 0, without_clipboard as extern "stdcall" fn() -> _),
        export("SetClipboardData", 8, set_clipboard_data as extern "stdcall" fn(_, _) -> _),
        export("SystemParametersInfoA", 16, system_parameters_info as extern "stdcall" fn(_, _, _, _) -> _),
        export("SystemParametersInfoW", 16, system_parameters_info as extern "stdcall" fn(_, _, _, _) -> _),
    ]
}

/// Keys that a program hears even when another one is in front. Games take Alt+Tab this way, which here never comes.
extern "stdcall" fn register_hot_key(_window: u32, _number: i32, _with: u32, _key: u32) -> i32 {
    TRUE
}

extern "stdcall" fn unregister_hot_key(_window: u32, _number: i32) -> i32 {
    TRUE
}

/// The context of the screen belongs to the window that covers it.
extern "stdcall" fn window_from_dc(context: u32) -> u32 {
    gdi32::window_of(context).unwrap_or_else(|| state::get().display().window)
}

/// The colors of Windows 98 as it is installed, as `0x00bbggrr`, from `COLOR_SCROLLBAR` to `COLOR_GRADIENTINACTIVECAPTION`.
const COLORS: [u32; 29] = [
    0xC0C0C0, 0x808000, 0x800000, 0x808080, 0xC0C0C0, 0xFFFFFF, 0x000000, 0x000000, 0x000000, 0xFFFFFF, 0xC0C0C0,
    0xC0C0C0, 0x808080, 0x800000, 0xFFFFFF, 0xC0C0C0, 0x808080, 0x808080, 0x000000, 0xC0C0C0, 0xFFFFFF, 0x000000,
    0xDFDFDF, 0x000000, 0xE1FFFF, 0xC0C0C0, 0x800000, 0xD08410, 0xB5B5B5,
];

/// Black for a number that does not exist, as Windows answers.
pub fn system_color(index: u32) -> u32 {
    COLORS.get(index as usize).copied().unwrap_or(0)
}

extern "stdcall" fn get_sys_color(index: u32) -> u32 {
    system_color(index)
}

/// A color plus one is its brush.
extern "stdcall" fn get_sys_color_brush(index: u32) -> u32 {
    index + 1
}

/// A number for a kind of message or of data, the same for every program that knows its name.
extern "stdcall" fn register_name(name: Address) -> u32 {
    global_add_atom(name).into()
}

/// What the game copies does not go to the other programs: the clipboard is always in use by another one.
extern "stdcall" fn open_clipboard(_window: u32) -> i32 {
    success(Err(Error::ACCESS_DENIED))
}

extern "stdcall" fn without_clipboard() -> i32 {
    success(Err(Error::ACCESS_DENIED))
}

extern "stdcall" fn set_clipboard_data(_format: u32, _data: u32) -> u32 {
    value_or(0, Err(Error::ACCESS_DENIED))
}

/// Games turn the screen saver and the saving of energy off while they run, and back on at the end. Those of Linux are
/// not changed: they are said to be off, and the changes are accepted.
extern "stdcall" fn system_parameters_info(action: u32, _number: u32, data: u32, _change: u32) -> i32 {
    const GET_SCREEN_SAVER: u32 = 0x10;
    const SET_SCREEN_SAVER: u32 = 0x11;
    const GET_LOW_POWER: u32 = 0x53;
    const SET_LOW_POWER: u32 = 0x55;
    const GET_WORK_AREA: u32 = 0x30;
    match action {
        // The whole screen: there is no bar of Windows on it.
        GET_WORK_AREA => {
            let mode = state::get().display().mode;
            success(Address(data).write_numbers(&[0, 0, mode.width, mode.height]).map_err(Error::from))
        }
        GET_SCREEN_SAVER | GET_LOW_POWER => success(Address(data).write_numbers(&[0]).map_err(Error::from)),
        SET_SCREEN_SAVER | SET_LOW_POWER => TRUE,
        _ => {
            state::get().report.add_not_found(format!("user32.dll: SystemParametersInfoA {action:#x}"));
            FALSE
        }
    }
}

/// Nothing was copied from another program.
extern "stdcall" fn nothing_copied(_format: u32) -> u32 {
    0
}

/// The colors of the desktop are not of the game: it is told that they changed, as nothing on its screen has them.
extern "stdcall" fn set_sys_colors(_count: u32, _which: u32, _colors: u32) -> i32 {
    1
}

/// The usual keyboard: an enhanced one, with 101 or 102 keys, of which 12 are of functions.
extern "stdcall" fn get_keyboard_type(what: i32) -> i32 {
    const KIND: i32 = 0;
    const FUNCTION_KEYS: i32 = 2;
    match what {
        KIND => 4,
        FUNCTION_KEYS => 12,
        _ => 0,
    }
}

/// In milliseconds, as Windows comes.
extern "stdcall" fn caret_blink_time() -> u32 {
    530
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
        4 if frames::is_whole() => 19,
        5 | 6 if frames::is_whole() => 1,
        7 | 8 if frames::is_whole() => 3,
        32 | 33 if frames::is_whole() => 4,
        45 | 46 if frames::is_whole() => 2,
        13 | 14 => 32,
        49 | 50 => 16,
        30 | 31 | 51..=53 => 18,
        4..=8 | 15 | 22 | 32 | 33 => 0,
        _ => {
            state::get().report.add_not_found(format!("GetSystemMetrics {index}"));
            0
        }
    }
}
