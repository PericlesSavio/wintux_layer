//! The keys, as the game asks for them and as it presses them.

use wintux_core::input;
use wintux_core::input::{Input, Key, Mapping};

use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::{clock, state};

pub fn exports() -> Vec<Export> {
    vec![
        export("GetKeyNameTextA", 12, get_key_name as extern "stdcall" fn(_, _, _) -> _),
        export("GetAsyncKeyState", 4, get_async_key_state as extern "stdcall" fn(_) -> _),
        export("SendInput", 12, send_input as extern "stdcall" fn(_, _, _) -> _),
        export("SetKeyboardState", 4, set_keyboard_state as extern "stdcall" fn(_) -> _),
        export("GetKeyboardLayout", 4, get_keyboard_layout as extern "stdcall" fn(_) -> _),
        export("GetKeyboardLayoutList", 8, get_keyboard_layout_list as extern "stdcall" fn(_, _) -> _),
        export("GetKeyboardState", 4, get_keyboard_state as extern "stdcall" fn(_) -> _),
        export("keybd_event", 16, keyboard_event as extern "stdcall" fn(_, _, _, _)),
        export("GetKeyState", 4, get_key_state as extern "stdcall" fn(_) -> _),
        export("ToAscii", 20, to_ascii as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("MapVirtualKeyA", 8, map_virtual_key as extern "stdcall" fn(_, _) -> _),
    ]
}

/// The highest bit says that a key is down, and the lowest one that it is turned on.
extern "stdcall" fn get_key_state(code: i32) -> i16 {
    const IS_DOWN: i16 = i16::MIN;
    let Ok(code) = u8::try_from(code) else { return 0 };
    let windows = state::get().windows();
    (if windows.is_down(code) { IS_DOWN } else { 0 }) | i16::from(windows.is_turned_on(code))
}

/// The character that a key writes with the keys of the state given, as `GetKeyboardState` gives them. Returns how
/// many characters were written: 0 or 1. Only the keys that were pressed are known, as what they write depends on
/// the keyboard of the user.
pub(super) extern "stdcall" fn to_ascii(code: u32, _scan: u32, keys: Address, to: Address, _flags: u32) -> i32 {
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

/// Tells the user in the terminal and chooses the first button, except for the ones that would ask again forever.
/// The third way tells the keys of the left side from the ones of the right, which we do not.
pub(super) extern "stdcall" fn map_virtual_key(number: u32, way: u32) -> u32 {
    match way {
        0 => input::map_key(number, Mapping::Scan),
        1 | 3 => input::map_key(number, Mapping::Code),
        2 => input::map_key(number, Mapping::Character),
        _ => 0,
    }
}

/// The name of a key, from the number that comes with its message. Returns its length.
pub(super) extern "stdcall" fn get_key_name(message: u32, to: Address, size: u32) -> u32 {
    const IS_EXTENDED: u32 = 1 << 24;
    let scan = message.to_le_bytes()[2];
    let Some(name) = input::key_name(scan, message & IS_EXTENDED != 0) else { return 0 };
    let Some(room) = (size as usize).checked_sub(1) else { return 0 };
    let name = &name.as_bytes()[..name.len().min(room)];
    if to.write(&[name, &[0]].concat()).is_ok() { u32::try_from(name.len()).unwrap_or(0) } else { 0 }
}
