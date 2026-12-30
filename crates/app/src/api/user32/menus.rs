//! The menus of the program, from its resources or made by it. They are not shown at the top of the window, which has the
//! menu of WinTux. The program still keeps which of their entries are checked and which can be chosen, and those that
//! open over the game are a list of the desktop.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::dialog::label;
use wintux_core::resources::{self, Action, MenuItem};
use wintux_core::text::{decode, encode_known};

use super::exists;
use super::queue::{post_message, send};
use super::resources::find_named;
use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::messages::WM_COMMAND;
use crate::state;
use crate::window;

pub fn exports() -> Vec<Export> {
    vec![
        export("AppendMenuA", 16, append_menu as extern "stdcall" fn(_, _, _, _) -> _),
        export("CheckMenuItem", 12, check_menu_item as extern "stdcall" fn(_, _, _) -> _),
        export("CreateMenu", 0, create_popup_menu as extern "stdcall" fn() -> _),
        export("CreatePopupMenu", 0, create_popup_menu as extern "stdcall" fn() -> _),
        export("DrawMenuBar", 4, draw_menu_bar as extern "stdcall" fn(_) -> _),
        export("EnableMenuItem", 12, enable_menu_item as extern "stdcall" fn(_, _, _) -> _),
        export("DeleteMenu", 12, delete_menu as extern "stdcall" fn(_, _, _) -> _),
        export("DestroyMenu", 4, destroy_menu as extern "stdcall" fn(_) -> _),
        export("InsertMenuA", 20, insert_menu as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("RemoveMenu", 12, remove_menu as extern "stdcall" fn(_, _, _) -> _),
        export("GetMenu", 4, get_menu as extern "stdcall" fn(_) -> _),
        export("GetMenuItemCount", 4, get_menu_item_count as extern "stdcall" fn(_) -> _),
        export("GetMenuItemID", 8, get_menu_item_id as extern "stdcall" fn(_, _) -> _),
        export("GetMenuState", 12, get_menu_state as extern "stdcall" fn(_, _, _) -> _),
        export("GetMenuStringA", 20, get_menu_string as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("GetSystemMenu", 8, get_system_menu as extern "stdcall" fn(_, _) -> _),
        export("GetSubMenu", 8, get_sub_menu as extern "stdcall" fn(_, _) -> _),
        export("LoadMenuIndirectA", 4, load_menu_indirect as extern "stdcall" fn(_) -> _),
        export("LoadMenuA", 8, load_menu as extern "stdcall" fn(_, _) -> _),
        export("ModifyMenuA", 20, modify_menu as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("SetMenu", 8, set_menu as extern "stdcall" fn(_, _) -> _),
        export("TrackPopupMenu", 28, track_popup_menu as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
    ]
}

/// An entry of a menu, by the flags of Windows for its state.
#[derive(Clone, Default)]
struct Entry {
    text: String,
    state: u32,
    /// The number of its command or, when it opens a menu, the handle of that one.
    id: u32,
}

const NOT_CHOSEN: u32 = 0x01 | 0x02;
const CHECKED: u32 = 0x08;
const OPENS_MENU: u32 = 0x10;
const SEPARATOR: u32 = 0x800;
/// `MF_BYPOSITION`: the entry is known by its place in the menu, and not by its command.
const BY_POSITION: u32 = 0x400;

impl Entry {
    /// From the arguments of the functions that add or change one. An entry that is a picture, or that the program
    /// draws by itself, has another thing instead of a text, and keeps the one that it had.
    fn new(flags: u32, id: u32, text: Address, before: &str) -> Result<Self, Error> {
        const PICTURE: u32 = 0x04;
        const DRAWN_BY_PROGRAM: u32 = 0x100;
        const LONGEST: u32 = 4096;
        let text = if flags & (PICTURE | DRAWN_BY_PROGRAM) != 0 {
            before.to_owned()
        } else if flags & SEPARATOR != 0 || text == Address(0) {
            String::new()
        } else {
            decode(&text.read_text(LONGEST)?.ok_or(Error::INVALID_PARAMETER)?)
        };
        Ok(Self { text, state: flags & (NOT_CHOSEN | CHECKED | OPENS_MENU | SEPARATOR), id })
    }

    fn opens(&self) -> Option<u32> {
        (self.state & OPENS_MENU != 0).then_some(self.id)
    }
}

/// The entries of each menu, by its handle.
struct Menus {
    all: BTreeMap<u32, Vec<Entry>>,
    /// The ones of the frames of the windows, by window.
    of_frames: BTreeMap<u32, u32>,
    next: u32,
}

/// Unlike the other handles.
static MENUS: Mutex<Menus> = Mutex::new(Menus { all: BTreeMap::new(), of_frames: BTreeMap::new(), next: 0x7E00_0000 });

fn menus() -> MutexGuard<'static, Menus> {
    MENUS.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Menus {
    fn add(&mut self, entries: Vec<Entry>) -> u32 {
        self.next += 4;
        self.all.insert(self.next, entries);
        self.next
    }

    /// Adds a menu of the resources, with the ones that open from it.
    fn add_items(&mut self, items: Vec<MenuItem>) -> u32 {
        let entries = items.into_iter().map(|item| {
            let (kind, id) = match item.action {
                Action::Command(0) if item.text.is_empty() => (SEPARATOR, 0),
                Action::Command(command) => (0, command.into()),
                Action::Opens(items) => (OPENS_MENU, self.add_items(items)),
            };
            Entry { text: item.text, state: u32::from(item.state) | kind, id }
        });
        let entries = entries.collect();
        self.add(entries)
    }

    /// Removes a menu, with the ones that open from it.
    fn remove(&mut self, menu: u32) -> bool {
        let Some(entries) = self.all.remove(&menu) else { return false };
        for inside in entries.iter().filter_map(Entry::opens) {
            self.remove(inside);
        }
        true
    }

    /// The menu of an entry, and its place there. By its command, the ones inside are looked in too.
    fn find(&self, menu: u32, item: u32, flags: u32) -> Option<(u32, usize)> {
        let entries = self.all.get(&menu)?;
        if flags & BY_POSITION != 0 {
            return usize::try_from(item).ok().filter(|&place| place < entries.len()).map(|place| (menu, place));
        }
        let here = entries.iter().position(|entry| entry.opens().is_none() && entry.id == item);
        here.map(|place| (menu, place)).or_else(|| {
            // A menu put inside itself would never end.
            let inside = entries.iter().filter_map(Entry::opens).filter(|&inside| inside != menu);
            inside.into_iter().find_map(|inside| self.find(inside, item, flags))
        })
    }

    fn get(&mut self, menu: u32, item: u32, flags: u32) -> Option<&mut Entry> {
        let (menu, place) = self.find(menu, item, flags)?;
        self.all.get_mut(&menu)?.get_mut(place)
    }

    /// The commands that can be chosen, with the names of the menus that lead to each one.
    fn choices(&self, menu: u32, path: &str, to: &mut Vec<(u32, String)>) {
        for entry in self.all.get(&menu).into_iter().flatten() {
            // The key that does the same comes after a tab.
            let name = format!("{path}{}", label(&entry.text).replace('\t', "  "));
            if entry.state & (NOT_CHOSEN | SEPARATOR) != 0 {
                continue;
            }
            match entry.opens() {
                Some(inside) if inside != menu => self.choices(inside, &format!("{name} > "), to),
                Some(_) => {}
                None => {
                    let mark = if entry.state & CHECKED == 0 { "" } else { "\u{2713} " };
                    to.push((entry.id, format!("{mark}{name}")));
                }
            }
        }
    }
}

extern "stdcall" fn create_popup_menu() -> u32 {
    menus().add(Vec::new())
}

fn load(items: Option<Vec<MenuItem>>, function: &str) -> Result<u32, Error> {
    let Some(items) = items else {
        state::get().report.add_not_found(format!("user32.dll: {function}, a menu of the extended kind"));
        return Err(Error::RESOURCE_NAME_NOT_FOUND);
    };
    Ok(menus().add_items(items))
}

extern "stdcall" fn load_menu(module: u32, name: Address) -> u32 {
    value_or(
        0,
        find_named(module, resources::MENU, name).and_then(|(place, size)| {
            let mut data = vec![0; size as usize];
            place.read(&mut data)?;
            load(resources::menu_items(&data), "LoadMenuA")
        }),
    )
}

/// From a description in memory, whose size only its entries tell: it is read up to the end of the memory near it.
extern "stdcall" fn load_menu_indirect(description: Address) -> u32 {
    const LARGEST: usize = 0x4000;
    let mut data = vec![0; LARGEST];
    while description.read(&mut data).is_err() {
        data.truncate(data.len() / 2);
        if data.is_empty() {
            return value_or(0, Err(Error::NOACCESS));
        }
    }
    value_or(0, load(resources::menu_items(&data), "LoadMenuIndirectA"))
}

/// The windows have no menu of the program, which then does without it.
extern "stdcall" fn get_menu(_window: u32) -> u32 {
    0
}

/// The menu of the frame of a window, which is never seen, as the frame is of the desktop: a program takes from it the
/// commands that it does not want. It may ask for it to be as at first, and then it gets none.
extern "stdcall" fn get_system_menu(window: u32, is_reset: i32) -> u32 {
    // To restore, move, resize, make an icon of, make as large as the screen and close, with a line before the last.
    const COMMANDS: [(&str, u32); 7] = [
        ("&Restore", 0xF120),
        ("&Move", 0xF010),
        ("&Size", 0xF000),
        ("Mi&nimize", 0xF020),
        ("Ma&ximize", 0xF030),
        ("", 0),
        ("&Close\tAlt+F4", 0xF060),
    ];
    if let Err(error) = exists(window) {
        return value_or(0, Err(error));
    }
    let mut menus = menus();
    if is_reset != FALSE {
        if let Some(menu) = menus.of_frames.remove(&window) {
            menus.remove(menu);
        }
        return 0;
    }
    if let Some(&menu) = menus.of_frames.get(&window) {
        return menu;
    }
    let entry = |&(text, id): &(&str, u32)| Entry {
        text: text.to_owned(),
        state: if text.is_empty() { SEPARATOR } else { 0 },
        id,
    };
    let menu = menus.add(COMMANDS.iter().map(entry).collect());
    menus.of_frames.insert(window, menu);
    menu
}

extern "stdcall" fn get_menu_item_count(menu: u32) -> i32 {
    const FAILED: i32 = -1;
    menus().all.get(&menu).and_then(|entries| i32::try_from(entries.len()).ok()).unwrap_or(FAILED)
}

/// The command of an entry, or `u32::MAX` when it opens a menu or does not exist.
extern "stdcall" fn get_menu_item_id(menu: u32, position: u32) -> u32 {
    let mut menus = menus();
    menus.get(menu, position, BY_POSITION).filter(|entry| entry.opens().is_none()).map_or(u32::MAX, |entry| entry.id)
}

/// The flags of an entry, with the size of the menu that it opens, or `u32::MAX` when there is no such entry.
extern "stdcall" fn get_menu_state(menu: u32, item: u32, flags: u32) -> u32 {
    let mut menus = menus();
    let Some((state, opens)) = menus.get(menu, item, flags).map(|entry| (entry.state, entry.opens())) else {
        return u32::MAX;
    };
    let count = opens.and_then(|inside| menus.all.get(&inside)).map_or(0, Vec::len);
    if opens.is_some() { state & 0xFF | u32::try_from(count).unwrap_or(0) << 8 } else { state }
}

/// Copies the text of an entry, as much as fits, and returns its length. Without a place, only the length.
pub extern "stdcall" fn get_menu_string(menu: u32, item: u32, to: Address, size: i32, flags: u32) -> i32 {
    let Some(mut text) = menus().get(menu, item, flags).map(|entry| encode_known(&entry.text).0) else { return 0 };
    if to != Address(0) {
        let Some(room) = usize::try_from(size).ok().and_then(|size| size.checked_sub(1)) else { return 0 };
        text.truncate(room);
        text.push(0);
        if to.write(&text).is_err() {
            return 0;
        }
        text.pop();
    }
    i32::try_from(text.len()).unwrap_or(0)
}

extern "stdcall" fn get_sub_menu(menu: u32, position: u32) -> u32 {
    menus().get(menu, position, BY_POSITION).and_then(|entry| entry.opens()).unwrap_or(0)
}

extern "stdcall" fn destroy_menu(menu: u32) -> i32 {
    menus().remove(menu).into()
}

pub extern "stdcall" fn append_menu(menu: u32, flags: u32, id: u32, text: Address) -> i32 {
    let append = || {
        let entry = Entry::new(flags, id, text, "")?;
        menus().all.get_mut(&menu).ok_or(Error::INVALID_HANDLE)?.push(entry);
        Ok(())
    };
    success(append())
}

extern "stdcall" fn modify_menu(menu: u32, item: u32, flags: u32, id: u32, text: Address) -> i32 {
    let modify = || {
        let mut menus = menus();
        let entry = menus.get(menu, item, flags).ok_or(Error::INVALID_PARAMETER)?;
        *entry = Entry::new(flags, id, text, &entry.text)?;
        Ok(())
    };
    success(modify())
}

extern "stdcall" fn delete_menu(menu: u32, item: u32, flags: u32) -> i32 {
    let mut menus = menus();
    let Some((menu, place)) = menus.find(menu, item, flags) else { return FALSE };
    let removed = menus.all.get_mut(&menu).map(|entries| entries.remove(place));
    if let Some(inside) = removed.and_then(|entry| entry.opens()) {
        menus.remove(inside);
    }
    TRUE
}

/// Takes an entry out, without the menu that it opens, which the program still has.
extern "stdcall" fn remove_menu(menu: u32, item: u32, flags: u32) -> i32 {
    let mut menus = menus();
    let Some((menu, place)) = menus.find(menu, item, flags) else { return FALSE };
    menus.all.get_mut(&menu).map(|entries| entries.remove(place));
    TRUE
}

/// Adds an entry before another one or, when there is no such one, at the end.
pub extern "stdcall" fn insert_menu(menu: u32, item: u32, flags: u32, id: u32, text: Address) -> i32 {
    let insert = || {
        let entry = Entry::new(flags, id, text, "")?;
        let mut menus = menus();
        let place = menus.find(menu, item, flags);
        let menu = place.map_or(menu, |(menu, _)| menu);
        let entries = menus.all.get_mut(&menu).ok_or(Error::INVALID_HANDLE)?;
        entries.insert(place.map_or(entries.len(), |(_, place)| place), entry);
        Ok(())
    };
    success(insert())
}

/// Changes some flags of an entry, and returns how they were, or `u32::MAX` when there is no such entry.
fn change(menu: u32, item: u32, flags: u32, which: u32) -> u32 {
    let mut menus = menus();
    let Some(entry) = menus.get(menu, item, flags) else { return u32::MAX };
    let before = entry.state & which;
    entry.state = entry.state & !which | flags & which;
    before
}

extern "stdcall" fn check_menu_item(menu: u32, item: u32, flags: u32) -> u32 {
    change(menu, item, flags, CHECKED)
}

extern "stdcall" fn enable_menu_item(menu: u32, item: u32, flags: u32) -> u32 {
    change(menu, item, flags, NOT_CHOSEN)
}

/// Opens a menu over the game, which waits for the choice. It is a list of the desktop, with the entries of the menus
/// inside it too. Without a screen, nothing is chosen.
extern "stdcall" fn track_popup_menu(
    menu: u32,
    flags: u32,
    _x: i32,
    _y: i32,
    _reserved: u32,
    window: u32,
    _rect: Address,
) -> u32 {
    const RETURNS_COMMAND: u32 = 0x100;
    const WM_INITMENU: u32 = 0x116;
    const WM_INITMENUPOPUP: u32 = 0x117;
    // The program may change the entries before they are seen.
    send(window, WM_INITMENU, menu, 0);
    send(window, WM_INITMENUPOPUP, menu, 0);
    let mut choices = Vec::new();
    {
        let menus = menus();
        if !menus.all.contains_key(&menu) {
            return value_or(0, Err(Error::INVALID_HANDLE));
        }
        menus.choices(menu, "", &mut choices);
    }
    let names: Vec<String> = choices.iter().map(|(_, name)| name.clone()).collect();
    let is_seen = window::is_shown() && !names.is_empty();
    let chosen = if is_seen { window::ask_entry("Menu", &names) } else { None };
    let command = chosen.and_then(|place| choices.get(place)).map(|&(command, _)| command);
    if flags & RETURNS_COMMAND != 0 {
        return command.unwrap_or(0);
    }
    if let Some(command) = command {
        post_message(window, WM_COMMAND, command & 0xFFFF, 0);
    }
    1
}

/// The menu of WinTux stays in its place.
extern "stdcall" fn set_menu(window: u32, _menu: u32) -> i32 {
    success(exists(window))
}

extern "stdcall" fn draw_menu_bar(window: u32) -> i32 {
    success(exists(window))
}
