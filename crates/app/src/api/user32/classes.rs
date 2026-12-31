//! The classes of the windows.

use wintux_core::text::decode;

use super::{controls, menus};
use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::messages::{Class, ClassName};
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("GetClassLongA", 8, get_class_long as extern "stdcall" fn(_, _) -> _),
        export("GetClassInfoA", 12, get_class_info as extern "stdcall" fn(_, _, _) -> _),
        export("RegisterClassA", 4, register_class as extern "stdcall" fn(_) -> _),
        export("RegisterClassExA", 4, register_class_ex as extern "stdcall" fn(_) -> _),
        export("SetClassLongA", 12, set_class_long as extern "stdcall" fn(_, _, _) -> _),
        export("UnregisterClassA", 8, unregister_class as extern "stdcall" fn(_, _) -> _),
    ]
}

/// Longest name of a class.
const MAX_NAME: u32 = 256;
/// Asks Windows to choose a position or a size.
pub(super) const CW_USEDEFAULT: i32 = i32::MIN;

/// The style of a class whose windows hear about double clicks.
const CS_DBLCLKS: u32 = 8;

pub(super) fn read_class_name(name: Address) -> Result<ClassName, Error> {
    // Small numbers are not addresses.
    if let Ok(atom) = u16::try_from(name.0) {
        return Ok(ClassName::Atom(atom));
    }
    Ok(ClassName::Text(decode(&name.read_text(MAX_NAME)?.ok_or(Error::INVALID_PARAMETER)?)))
}

pub(super) extern "stdcall" fn register_class(class: Address) -> u16 {
    value_or(0, register(class))
}

/// `WNDCLASSEXA` is `WNDCLASSA` after its size, with a small icon at the end.
pub(super) extern "stdcall" fn register_class_ex(class: Address) -> u16 {
    const SIZE: u32 = 48;
    let result = class.read_u32().map_err(Error::from).and_then(|size| {
        if size != SIZE {
            return Err(Error::INVALID_PARAMETER);
        }
        register(class.after(4)?)
    });
    value_or(0, result)
}

pub(super) extern "stdcall" fn unregister_class(name: Address, _module: u32) -> i32 {
    success(
        read_class_name(name)
            .and_then(|name| state::get().windows().unregister(&name).then_some(()).ok_or(Error::CLASS_DOES_NOT_EXIST)),
    )
}

fn register(class: Address) -> Result<u16, Error> {
    const NAME: u32 = 36;
    const MENU: u32 = 32;
    let menu = Address(class.after(MENU)?.read_u32()?);
    register_named(class, read_class_name(Address(class.after(NAME)?.read_u32()?)), menu)
}

/// `menu` is the name of the one that its windows start with, or zero.
pub(super) fn register_named(class: Address, name: Result<ClassName, Error>, menu: Address) -> Result<u16, Error> {
    // `WNDCLASSA`. The icon has no use without a desktop.
    let [style, procedure, _, window_bytes, module, _, cursor, background] = class.read_numbers()?;
    let ClassName::Text(name) = name? else { return Err(Error::INVALID_PARAMETER) };
    // Windows 9x has the same limit for these bytes.
    let window_bytes = usize::try_from(window_bytes).ok().filter(|&size| size <= 0x1_0000);
    let window_bytes = window_bytes.ok_or(Error::INVALID_PARAMETER)?;
    let has_double_clicks = style & CS_DBLCLKS != 0;
    let menu_of = name.clone();
    let class = Class { name, procedure, cursor, background, window_bytes, has_double_clicks };
    let atom = state::get().windows().register(class).ok_or(Error::CLASS_ALREADY_EXISTS)?;
    menus::learn_class(&menu_of, module, menu);
    Ok(atom)
}

/// Describes, as `WNDCLASSA`, a class that the program registered or one of Windows itself, which programs change to
/// make their own.
pub(super) extern "stdcall" fn get_class_info(module: u32, name: Address, to: Address) -> i32 {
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

/// Only the cursor is kept: it is the one of the window, which is the only one of its class in the games. The icon and
/// the background have no use without a desktop.
pub(super) extern "stdcall" fn set_class_long(window: u32, index: i32, value: u32) -> u32 {
    const CURSOR: i32 = -12;
    const BACKGROUND: i32 = -10;
    const ICON: i32 = -14;
    const SMALL_ICON: i32 = -34;
    const PROCEDURE: i32 = -24;
    let mut windows = state::get().windows();
    let Some(window) = windows.get(window) else { return value_or(0, Err(Error::INVALID_WINDOW_HANDLE)) };
    match index {
        CURSOR => std::mem::replace(&mut window.cursor, value),
        BACKGROUND | ICON | SMALL_ICON => 0,
        // The windows made from now on have another procedure.
        PROCEDURE => {
            let class = window.class.clone();
            windows.change_procedure(&class, value)
        }
        _ => {
            drop(windows);
            state::get().report.add_not_found(format!("user32.dll: SetClassLongA {index}"));
            0
        }
    }
}

/// What the class of a window has: its procedure is the one that the window has now.
pub(super) extern "stdcall" fn get_class_long(window: u32, index: i32) -> u32 {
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
