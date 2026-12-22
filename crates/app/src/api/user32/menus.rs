//! The menus of the program, from its resources. They are not shown: the window has the menu of WinTux. The program
//! still keeps which of its entries are checked and which can be chosen.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::resources::{self, MenuItem};

use super::exists;
use super::resources::find_named;
use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("CheckMenuItem", 12, check_menu_item as extern "stdcall" fn(_, _, _) -> _),
        export("DrawMenuBar", 4, draw_menu_bar as extern "stdcall" fn(_) -> _),
        export("EnableMenuItem", 12, enable_menu_item as extern "stdcall" fn(_, _, _) -> _),
        export("LoadMenuA", 8, load_menu as extern "stdcall" fn(_, _) -> _),
        export("SetMenu", 8, set_menu as extern "stdcall" fn(_, _) -> _),
    ]
}

/// The entries of each menu, by the address of its description, which is part of the program and its handle.
static MENUS: Mutex<BTreeMap<u32, Vec<MenuItem>>> = Mutex::new(BTreeMap::new());

fn menus() -> MutexGuard<'static, BTreeMap<u32, Vec<MenuItem>>> {
    MENUS.lock().unwrap_or_else(PoisonError::into_inner)
}

extern "stdcall" fn load_menu(module: u32, name: Address) -> u32 {
    value_or(
        0,
        find_named(module, resources::MENU, name).and_then(|(place, size)| {
            let mut data = vec![0; size as usize];
            place.read(&mut data)?;
            let Some(items) = resources::menu_items(&data) else {
                state::get().report.add_not_found("user32.dll: LoadMenuA, a menu of the extended kind".to_owned());
                return Err(Error::RESOURCE_NAME_NOT_FOUND);
            };
            menus().insert(place.0, items);
            Ok(place.0)
        }),
    )
}

/// `MF_BYPOSITION`: the entry is known by its place in the menu, and not by its command.
const BY_POSITION: u32 = 0x400;
const CHECKED: u16 = 0x08;
const NOT_CHOSEN: u16 = 0x01 | 0x02;

/// Changes some flags of an entry, and returns how they were, or `u32::MAX` when there is no such entry.
fn change(menu: u32, item: u32, flags: u32, which: u16) -> u32 {
    let mut menus = menus();
    let Some(items) = menus.get_mut(&menu) else { return u32::MAX };
    let found = items.iter_mut().find(|entry| {
        if flags & BY_POSITION == 0 {
            entry.command.map(u32::from) == Some(item)
        } else {
            entry.position == usize::try_from(item).ok()
        }
    });
    let Some(entry) = found else { return u32::MAX };
    let before = entry.state & which;
    entry.state = entry.state & !which | u16::try_from(flags).unwrap_or(0) & which;
    before.into()
}

extern "stdcall" fn check_menu_item(menu: u32, item: u32, flags: u32) -> u32 {
    change(menu, item, flags, CHECKED)
}

extern "stdcall" fn enable_menu_item(menu: u32, item: u32, flags: u32) -> u32 {
    change(menu, item, flags, NOT_CHOSEN)
}

/// The menu of WinTux stays in its place.
extern "stdcall" fn set_menu(window: u32, _menu: u32) -> i32 {
    success(exists(window))
}

extern "stdcall" fn draw_menu_bar(window: u32) -> i32 {
    success(exists(window))
}
