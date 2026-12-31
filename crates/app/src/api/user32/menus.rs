//! The menus of the program, from its resources or made by it. The one of its main window is shown below the menu of
//! WinTux, and the program waits while it is open, as in Windows. Those that open over the game are a list of the desktop.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::dialog::label;
use wintux_core::input::Key;
use wintux_core::program_menu;
use wintux_core::resources::{self, Action, MenuItem, Name};
use wintux_core::text::{decode, encode_known};

use super::painting::uses_direct_draw;
use super::queue::{answer_sent, post_message, send};
use super::resources::{find_known, find_named};
use super::windows::is_window_visible;
use super::{exists, thread};
use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::kernel32::read_name;
use crate::api::{Export, export};
use crate::call::call_game;
use crate::guest::Address;
use crate::messages::{
    Filter, WM_CHAR, WM_COMMAND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_QUIT, WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WM_TIMER, WS_DISABLED,
};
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
    /// The ones that the program gave to its windows, by window.
    of_windows: BTreeMap<u32, u32>,
    /// Where the menu of the windows of each class is: the module and its name there.
    of_classes: BTreeMap<String, (u32, Name)>,
    next: u32,
}

/// Unlike the other handles.
static MENUS: Mutex<Menus> = Mutex::new(Menus {
    all: BTreeMap::new(),
    of_frames: BTreeMap::new(),
    of_windows: BTreeMap::new(),
    of_classes: BTreeMap::new(),
    next: 0x7E00_0000,
});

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

    /// The entries as they are shown. A menu put inside itself would never end.
    fn shown(&self, menu: u32, depth: u32) -> Vec<program_menu::Entry> {
        const DEEPEST: u32 = 8;
        let entries = self.all.get(&menu).filter(|_| depth < DEEPEST);
        let entries = entries.into_iter().flatten().map(|entry| {
            let name = label(&entry.text);
            let marked = entry.text.split(['\t', '\u{8}']).next().unwrap_or("").replace("&&", "\0");
            // Some have it at the right after another mark.
            let (text, shortcut) = name.split_once(['\t', '\u{8}']).unwrap_or((&name, ""));
            let action = match entry.opens() {
                _ if entry.state & SEPARATOR != 0 => program_menu::Action::Separator,
                Some(inside) => program_menu::Action::Opens(inside, self.shown(inside, depth + 1)),
                None => program_menu::Action::Command(entry.id),
            };
            program_menu::Entry {
                text: text.to_owned(),
                letter: marked.find('&').map(|place| marked[..place].chars().count()),
                shortcut: shortcut.to_owned(),
                is_checked: entry.state & CHECKED != 0,
                is_enabled: entry.state & (NOT_CHOSEN | SEPARATOR) == 0,
                action,
            }
        });
        entries.collect()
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

/// Remembers the menu that the windows of a class start with.
pub(super) fn learn_class(class: &str, module: u32, name: Address) {
    let name = Some(name).filter(|&name| name != Address(0)).and_then(|name| read_name(name).ok());
    let class = class.to_ascii_lowercase();
    let mut menus = menus();
    match name {
        Some(name) => menus.of_classes.insert(class, (module, name)),
        None => menus.of_classes.remove(&class),
    };
}

/// Gives a new window the menu that the program chose for it or, without one, the one of its class. Returns it.
pub(super) fn start(window: u32, menu: u32, class: &str) -> u32 {
    let found = if menu == 0 { menus().of_classes.get(&class.to_ascii_lowercase()).cloned() } else { None };
    let loaded = found.and_then(|(module, name)| {
        let (place, size) = find_known(module, resources::MENU, &name).ok()?;
        read_menu(place, size, "CreateWindowExA").ok()
    });
    let menu = loaded.unwrap_or(menu);
    let mut menus = menus();
    if menus.all.contains_key(&menu) {
        menus.of_windows.insert(window, menu);
    }
    menu
}

/// The window whose menu is shown, and the menu: the active one, or the first one that has a menu. None while the screen
/// is of DirectDraw, which draws over everything.
fn on_screen() -> Option<(u32, u32)> {
    if uses_direct_draw() {
        return None;
    }
    let mut candidates: Vec<u32> = {
        let windows = state::get().windows();
        let active = windows.active.map(|window| windows.outermost(window));
        active.into_iter().chain(windows.of_screen()).collect()
    };
    candidates.retain(|&window| is_window_visible(window) != FALSE);
    let menus = menus();
    let has_entries = |menu: &u32| menus.all.get(menu).is_some_and(|entries| !entries.is_empty());
    candidates
        .into_iter()
        .find_map(|window| Some((window, *menus.of_windows.get(&window).filter(|&m| has_entries(m))?)))
}

/// Whether a window hears of its menu: not while a box in front of it waits for an answer.
pub fn takes_menu(window: u32) -> bool {
    state::get().windows().get(window).is_some_and(|window| window.style & WS_DISABLED == 0)
}

/// The entries of the menu that is shown, with its window. `None` without one.
pub fn shown_menu() -> Option<(u32, Vec<program_menu::Entry>)> {
    let (window, menu) = on_screen()?;
    Some((window, menus().shown(menu, 0)))
}

/// What the user does in the menu, while it is open.
struct Tracking {
    window: u32,
    /// The menus that are open, each with its number and its place in the one before.
    opened: Vec<(u32, usize)>,
    /// The program waits in `wait_for_choice`.
    is_waited: bool,
    /// The user closed the menu, maybe with a command.
    ended: Option<Option<u32>>,
}

static TRACKING: Mutex<Option<Tracking>> = Mutex::new(None);

fn tracking() -> MutexGuard<'static, Option<Tracking>> {
    TRACKING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `SC_MOUSEMENU`: the user opened the menu with the mouse. The four lowest bits are of Windows.
const OPEN_MENU: u32 = 0xF090;

/// `SC_KEYMENU`: the user asked for the menu with the keys, maybe for the one of a letter.
const MENU_BY_KEY: u32 = 0xF100;

/// The window whose menu was asked for with the keys, and the letter.
static ASKED: Mutex<Option<(u32, Option<char>)>> = Mutex::new(None);

/// Takes what was asked for with the keys: the window, and the letter that was pressed with Alt.
pub fn menu_asked() -> Option<(u32, Option<char>)> {
    ASKED.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// What Windows does with a message of the menu, if it is one. The keys come here only when the program does not want
/// them, as in the games that are played with Alt.
pub(super) fn answers(window: u32, number: u32, first: u32, second: u32) -> bool {
    const WM_SYSCHAR: u32 = 0x106;
    let ask = |letter: u32| {
        let outer = state::get().windows().outermost(window);
        let has_menu = on_screen().is_some_and(|(shown, _)| shown == outer);
        if has_menu {
            send(outer, WM_SYSCOMMAND, MENU_BY_KEY, letter);
        }
        has_menu
    };
    match number {
        WM_SYSCOMMAND if first & 0xFFF0 == OPEN_MENU => wait_for_choice(window),
        WM_SYSCOMMAND if first & 0xFFF0 == MENU_BY_KEY => {
            let letter = char::from_u32(second).filter(|letter| *letter != '\0');
            *ASKED.lock().unwrap_or_else(PoisonError::into_inner) = Some((window, letter));
        }
        WM_SYSKEYUP if first == Key::ALT.into() || first == Key::F10.into() => return ask(0),
        WM_SYSCHAR => return ask(first),
        _ => return false,
    }
    true
}

fn wake(window: u32) {
    let mut windows = state::get().windows();
    if let Some(owner) = windows.get(window).map(|window| window.thread) {
        windows.changed(owner).set();
    }
}

/// The user opened a menu, or another one after that. The first time, the program is asked to wait.
pub fn menu_opened(window: u32, opened: Vec<(u32, usize)>) {
    let is_first = {
        let mut tracking = tracking();
        match tracking.as_mut().filter(|tracking| tracking.window == window && tracking.ended.is_none()) {
            Some(tracking) => {
                tracking.opened = opened;
                false
            }
            None => {
                *tracking = Some(Tracking { window, opened, is_waited: false, ended: None });
                true
            }
        }
    };
    if is_first {
        post_message(window, WM_SYSCOMMAND, OPEN_MENU, 0);
    } else {
        wake(window);
    }
}

/// The user closed the menu of a window, maybe with a command.
pub fn menu_closed(window: u32, command: Option<u32>) {
    let is_waited = {
        let mut now = tracking();
        match now.as_mut().filter(|tracking| tracking.is_waited) {
            Some(tracking) => {
                // Only the first answer counts.
                tracking.ended.get_or_insert(command);
                true
            }
            None => {
                *now = None;
                false
            }
        }
    };
    if is_waited {
        wake(window);
    } else if let Some(command) = command {
        // The command may be in the bar itself, or the program did not let Windows see that its menu opened.
        post_message(window, WM_COMMAND, command & 0xFFFF, 0);
    }
}

/// Tells a window what happens to its menu, and waits until the user closes it. Meanwhile its timers and what it has to
/// paint go on, as in Windows, but the game does not.
fn wait_for_choice(window: u32) {
    const WM_INITMENU: u32 = 0x116;
    const WM_INITMENUPOPUP: u32 = 0x117;
    const WM_MENUSELECT: u32 = 0x11F;
    const WM_ENTERMENULOOP: u32 = 0x211;
    const WM_EXITMENULOOP: u32 = 0x212;
    /// `WM_MENUSELECT` for a menu, chosen with the mouse, and for the end of it all.
    const MENU_IS_CHOSEN: u32 = 0x8090;
    const NOTHING_IS_CHOSEN: u32 = 0xFFFF;
    let is_ours = |tracking: &&mut Tracking| tracking.window == window && !tracking.is_waited;
    match tracking().as_mut().filter(is_ours) {
        Some(tracking) => tracking.is_waited = true,
        // It was closed before the program looked.
        None => return,
    }
    let menu = menus().of_windows.get(&window).copied().unwrap_or(0);
    send(window, WM_ENTERMENULOOP, 0, 0);
    send(window, WM_INITMENU, menu, 0);
    let mut told: Vec<(u32, usize)> = Vec::new();
    let command = loop {
        let (opened, ended) = match tracking().as_ref() {
            Some(tracking) => (tracking.opened.clone(), tracking.ended),
            None => (Vec::new(), Some(None)),
        };
        // Those that open together with the choice are not seen.
        if let Some(command) = ended {
            break command;
        }
        for (level, &(inside, place)) in opened.iter().enumerate() {
            if told.get(level) == Some(&(inside, place)) {
                continue;
            }
            told.truncate(level);
            told.push((inside, place));
            let place = u32::try_from(place).unwrap_or(0);
            let before = level.checked_sub(1).map_or(menu, |before| opened[before].0);
            send(window, WM_MENUSELECT, place | MENU_IS_CHOSEN << 16, before);
            // The program may change the entries before they are chosen.
            send(window, WM_INITMENUPOPUP, inside, place);
        }
        told.truncate(opened.len());
        if exists(window).is_err() || !answer_one() {
            break None;
        }
    };
    *tracking() = None;
    send(window, WM_MENUSELECT, NOTHING_IS_CHOSEN << 16, 0);
    send(window, WM_EXITMENULOOP, 0, 0);
    if let Some(command) = command {
        post_message(window, WM_COMMAND, command & 0xFFFF, 0);
    }
}

/// Answers one message of the program, or waits a little for one. The keys and the mouse are for the menu. Returns
/// whether the program goes on.
fn answer_one() -> bool {
    let any = Filter { window: 0, first: 0, last: 0 };
    answer_sent();
    let (message, changed, limit) = {
        let mut windows = state::get().windows();
        let message = windows.next(thread(), any, true);
        (message, windows.changed(thread()), windows.until_timer(thread(), any))
    };
    let Some(message) = message else {
        crate::thread::waiting(|| changed.wait(limit));
        crate::thread::end_if_asked();
        return true;
    };
    match message.number {
        WM_QUIT => {
            // Who reads the messages of the program must still see it.
            state::get().windows().quit(thread(), message.first);
            return false;
        }
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR | WM_LBUTTONDOWN => {}
        WM_TIMER if message.second != 0 => {
            call_game(message.second, [message.window, message.number, message.first, message.time]);
        }
        _ => {
            send(message.window, message.number, message.first, message.second);
        }
    }
    true
}

fn load(items: Option<Vec<MenuItem>>, function: &str) -> Result<u32, Error> {
    let Some(items) = items else {
        state::get().report.add_not_found(format!("user32.dll: {function}, a menu of the extended kind"));
        return Err(Error::RESOURCE_NAME_NOT_FOUND);
    };
    Ok(menus().add_items(items))
}

extern "stdcall" fn load_menu(module: u32, name: Address) -> u32 {
    value_or(0, find_named(module, resources::MENU, name).and_then(|(place, size)| read_menu(place, size, "LoadMenuA")))
}

fn read_menu(place: Address, size: u32, function: &str) -> Result<u32, Error> {
    let mut data = vec![0; size as usize];
    place.read(&mut data)?;
    load(resources::menu_items(&data), function)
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

/// The menu of a window, or zero without one.
extern "stdcall" fn get_menu(window: u32) -> u32 {
    menus().of_windows.get(&window).copied().unwrap_or(0)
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

/// Changes the menu of a window, or takes it out. The one of before still exists.
extern "stdcall" fn set_menu(window: u32, menu: u32) -> i32 {
    let set = || {
        exists(window)?;
        let mut menus = menus();
        if menu == 0 {
            menus.of_windows.remove(&window);
            return Ok(());
        }
        if !menus.all.contains_key(&menu) {
            return Err(Error::INVALID_HANDLE);
        }
        menus.of_windows.insert(window, menu);
        Ok(())
    };
    success(set())
}

/// The bar always shows how the menu is now.
extern "stdcall" fn draw_menu_bar(window: u32) -> i32 {
    success(exists(window))
}
