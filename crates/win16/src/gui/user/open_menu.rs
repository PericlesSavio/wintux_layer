//! The menus that are open: their places, what the mouse and the keys do in them, and the commands that they give.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

const ROW_H: i32 = 18;

const SEP_H: i32 = 9;

pub(super) struct Level {
    pub menu: u32,
    pub x: i32,
    pub y: i32,
    pub hover: Option<usize>,
}

pub(super) struct Popup {
    pub owner: u32,
    pub bar_menu: u32,
    /// Item of the menu bar it hangs from (`None` = the system menu).
    pub bar_index: Option<usize>,
    /// Its commands are WM_SYSCOMMAND.
    pub system: bool,
    pub levels: Vec<Level>,
}

pub(super) fn item_height(it: &menu::Item) -> i32 {
    if it.flags & menu::MF_SEPARATOR != 0 { SEP_H } else { ROW_H }
}

pub(super) fn level_size(menu_h: u32) -> (i32, i32) {
    let items = menu::items(menu_h);
    let (mut lw, mut rw) = (0, 0);
    for i in &items {
        let (a, b) = i.text.split_once('\t').unwrap_or((&i.text, ""));
        lw = lw.max(text::width(&text::strip_mnemonic(a)));
        rw = rw.max(text::width(&text::strip_mnemonic(b)));
    }
    let w = lw + if rw > 0 { rw + 20 } else { 0 } + 40;
    (w, items.iter().map(item_height).sum::<i32>() + 4)
}

/// Index of the item at `ry` pixels from the top of the menu.
fn level_item_at(menu_h: u32, ry: i32) -> Option<usize> {
    let mut y = 2;
    menu::items(menu_h).iter().position(|it| {
        y += item_height(it);
        ry >= 2 && ry < y
    })
}

/// Rectangles (x0, x1) of the window's menu bar items, on screen.
pub(super) fn bar_layout(w: &Window, cx: i32) -> Vec<(i32, i32, menu::Item)> {
    let mut x = cx + 8;
    menu::items(w.menu)
        .into_iter()
        .map(|it| {
            let tw = text::width(&text::strip_mnemonic(&it.text));
            let r = (x, x + tw + 14, it);
            x += tw + 14;
            r
        })
        .collect()
}

/// The last key pressed went to an open menu.
pub(super) static MENU_KEY: AtomicBool = AtomicBool::new(false);

/// lParam of the commands chosen in a menu while they are in the queue. The program gets 0.
pub(super) const FROM_MENU: u32 = 0xFFFF_FFFE;

pub(super) fn menu_command(s: &mut State, owner: u32, id: u32) {
    post(s, owner, WM_COMMAND, id & 0xFFFF, FROM_MENU);
}

/// Windows does not open the menu of a disabled window. Here the menu opens even while the program is busy, so a command
/// may be in the queue when the program disables the window to show a box: Civilization II asked whether to leave over the
/// box of its tutorial, and neither closed any more.
pub(super) fn drop_late_commands(s: &mut State) {
    let windows = &s.windows;
    s.queue.retain(|m| m.lparam != FROM_MENU || windows.get(&m.hwnd).is_some_and(|w| w.enabled));
}

pub(super) fn as_delivered(m: Msg) -> Msg {
    Msg { lparam: if m.lparam == FROM_MENU { 0 } else { m.lparam }, ..m }
}

/// Moves a menu that would leave the work area back into it. `flip`: where its bottom goes when it does not fit below.
pub(super) fn place_menu(menu: u32, x: i32, y: i32, flip: i32) -> (i32, i32) {
    let (w, h) = level_size(menu);
    let (ax, ay, aw, ah) = super::work_area();
    let y = if y + h > ay + ah && flip - h >= ay { flip - h } else { y.min(ay + ah - h).max(ay) };
    (x.min(ax + aw - w).max(ax), y)
}

/// Opens item `i` of the menu bar. Returns the messages to send once the lock is released (see `init_menu_msgs`).
pub(super) fn open_bar(s: &mut State, owner: u32, i: usize) -> Option<(u32, u32, u32, usize)> {
    if commands_held(s, owner) {
        return None;
    }
    let w = s.windows.get(&owner)?;
    let f = title_frame(w.style);
    let (x0, _, it) = bar_layout(w, w.x + f).into_iter().nth(i)?;
    let (bar, top) = (w.menu, w.y + f + CAPTION_H);
    if it.sub == 0 {
        s.popup = None;
        if it.flags & (menu::MF_GRAYED | menu::MF_DISABLED) == 0 {
            menu_command(s, owner, it.id);
        }
        return None;
    }
    let (x, y) = place_menu(it.sub, x0, top + MENU_H - 1, top);
    s.popup = Some(Popup {
        owner,
        bar_menu: bar,
        bar_index: Some(i),
        system: false,
        levels: vec![Level { menu: it.sub, x, y, hover: None }],
    });
    touch();
    Some((owner, bar, it.sub, i))
}

/// A menu opened with the keyboard starts with its first item selected.
pub(super) fn hover_first(s: &mut State) {
    if let Some(level) = s.popup.as_mut().and_then(|p| p.levels.first_mut()) {
        level.hover = Some(0);
    }
}

/// The system menu of a window, with the commands that it accepts now enabled. The program may have added others.
pub(super) fn system_menu(s: &mut State, owner: u32) -> u32 {
    let Some(w) = s.windows.get_mut(&owner) else { return 0 };
    let commands = [
        ("&Restore", SC_RESTORE, w.restore.is_some()),
        ("Mi&nimize", SC_MINIMIZE, w.style & WS_MINIMIZEBOX != 0),
        ("Ma&ximize", SC_MAXIMIZE, w.style & WS_MAXIMIZEBOX != 0 && w.restore.is_none()),
        ("", 0, true),
        ("&Close\tAlt+F4", SC_CLOSE, true),
    ];
    if !menu::exists(w.system_menu) {
        let item = |(text, id, _): (&str, u32, bool)| {
            let flags = if id == 0 { menu::MF_SEPARATOR } else { 0 };
            menu::Item { id, text: text.into(), flags, sub: 0 }
        };
        w.system_menu = menu::add(commands.into_iter().map(item).collect());
    }
    for (_, id, on) in commands.into_iter().filter(|c| c.1 != 0 && c.1 != SC_CLOSE) {
        menu::with_item(w.system_menu, id, false, |it| {
            it.flags = it.flags & !menu::MF_GRAYED | if on { 0 } else { menu::MF_GRAYED };
        });
    }
    w.system_menu
}

/// Opens the system menu (the box at the left of the title bar).
pub(super) fn open_system(s: &mut State, owner: u32) {
    let Some(w) = s.windows.get(&owner) else { return };
    let f = title_frame(w.style);
    let (px, top) = (w.x + f - 1, w.y + f);
    let menu = system_menu(s, owner);
    let (x, y) = place_menu(menu, px, top + CAPTION_H - 1, top);
    let levels = vec![Level { menu, x, y, hover: None }];
    s.popup = Some(Popup { owner, bar_menu: 0, bar_index: None, system: true, levels });
    touch();
}

/// Messages the menu owner receives when opening it (so the program can enable/check items).
pub(super) fn init_menu_msgs(owner: u32, bar: u32, popup: u32, idx: usize) {
    send(owner, WM_INITMENU, bar, 0);
    send(owner, WM_INITMENUPOPUP, popup, idx as u32);
}

/// The program runs a command while a screen opened by another is still up, although it cannot handle it.
static ONE_SCREEN_AT_A_TIME: AtomicBool = AtomicBool::new(false);

/// Changes for programs whose own errors would stop them.
pub fn set_quirks(module: &str) {
    // Civilization: every report keeps its picture in the same variable. A second report opened over the first with the
    // menu or a shortcut leaves there the one it has just deleted, and the game stops when the first is closed.
    let civ = module.eq_ignore_ascii_case("CIV");
    ONE_SCREEN_AT_A_TIME.store(civ, Ordering::Relaxed);
    // It also passes the pixels of a 2x2 mark of the World Map with 8 bits, saying that they have those of the screen.
    gdi32::IGNORE_COLOR_BITS.store(civ, Ordering::Relaxed);
}

/// Whether the menu and the shortcuts of `hwnd` have to wait for a screen without title bar to be closed.
fn commands_held(s: &State, hwnd: u32) -> bool {
    ONE_SCREEN_AT_A_TIME.load(Ordering::Relaxed)
        && s.windows
            .iter()
            .any(|(&h, w)| h != hwnd && w.visible && w.style & WS_CHILD == 0 && w.style & WS_CAPTION != WS_CAPTION)
}

/// The command of an accelerator, which works like choosing it in the menu of `hwnd`: the program is told that the menu
/// opens, so that it can disable items, and the command of a disabled one is not sent. Neither is any while the window is
/// disabled. `false`: the mouse is captured, and the key goes to the program as any other (Nitemare-3D leaves the full
/// screen with the same Alt+Enter that is its shortcut to enter it).
pub fn accelerator_command(hwnd: u32, cmd: u32) -> bool {
    let bar = {
        let s = STATE.lock().unwrap();
        let Some(w) = s.windows.get(&hwnd) else { return true };
        if s.capture != 0 {
            return false;
        }
        if !w.enabled || commands_held(&s, hwnd) {
            return true;
        }
        w.menu
    };
    let shows = |menu: u32| menu::with_item(menu, cmd, false, |_| ()).is_some();
    if bar != 0 && shows(bar) {
        let items = menu::items(bar);
        if let Some((i, it)) = items.iter().enumerate().find(|(_, it)| it.sub != 0 && shows(it.sub)) {
            init_menu_msgs(hwnd, bar, it.sub, i);
            let bar_item = menu::items(bar).get(i).map_or(0, |it| it.flags);
            let item = menu::with_item(it.sub, cmd, false, |it| it.flags).unwrap_or(0);
            if (bar_item | item) & (menu::MF_GRAYED | menu::MF_DISABLED) != 0 {
                return true;
            }
        }
    }
    send(hwnd, WM_COMMAND, cmd | (1 << 16), 0);
    true
}

/// The window over all the others, for the scripts.
pub(super) fn front_window(s: &State) -> Option<u32> {
    let shown = s.windows.iter().filter(|(_, w)| w.visible && !w.minimized && w.style & WS_CHILD == 0);
    shown.max_by_key(|(_, w)| w.z).map(|(&h, _)| h)
}

/// The first command of a menu that seems to start a game.
pub(super) fn starting_command(menu: u32, depth: u32) -> Option<menu::Item> {
    const WORDS: [&str; 7] = ["new", "start", "begin", "play", "deal", "restart", "go"];
    let items = menu::items(menu);
    let usable = |it: &&menu::Item| it.flags & (menu::MF_GRAYED | menu::MF_DISABLED | menu::MF_SEPARATOR) == 0;
    let starts = |it: &&menu::Item| {
        let text = it.text.replace('&', "").to_ascii_lowercase();
        it.sub == 0 && text.split(|c: char| !c.is_alphanumeric()).next().is_some_and(|word| WORDS.contains(&word))
    };
    let here = items.iter().filter(usable).find(starts).cloned();
    let deeper =
        || items.iter().filter(usable).filter(|it| it.sub != 0).find_map(|it| starting_command(it.sub, depth + 1));
    here.or_else(|| if depth < 3 { deeper() } else { None })
}

/// Chooses item `i` of the innermost menu that shows it: a command, or its submenu.
pub(super) fn choose(s: &mut State, level: usize, i: usize) {
    let Some((owner, system, menu)) =
        s.popup.as_ref().and_then(|p| p.levels.get(level).map(|l| (p.owner, p.system, l.menu)))
    else {
        return;
    };
    let Some(it) = menu::items(menu).get(i).cloned() else { return };
    if it.flags & (menu::MF_GRAYED | menu::MF_DISABLED | menu::MF_SEPARATOR) != 0 {
        return;
    }
    if it.sub != 0 {
        open_sub(s, level, i, true);
        return;
    }
    s.popup = None;
    // a program may also open its system menu by itself; the numbers say nothing, those of SimAnt are as high as the ones there
    let system = system || s.windows.get(&owner).is_some_and(|w| w.system_menu == menu);
    let message = if system { WM_SYSCOMMAND } else { WM_COMMAND };
    post(s, owner, message, it.id & 0xFFFF, FROM_MENU);
}

/// Highlights item `i` of a level and shows its submenu, if it has one.
fn open_sub(s: &mut State, level: usize, i: usize, first: bool) {
    let Some(p) = s.popup.as_mut() else { return };
    p.levels.truncate(level + 1);
    let Some(lv) = p.levels.last_mut() else { return };
    lv.hover = Some(i);
    let items = menu::items(lv.menu);
    let Some(it) = items.get(i).filter(|it| it.sub != 0) else { return };
    let top: i32 = items[..i].iter().map(item_height).sum();
    let (x, y) = (lv.x + level_size(lv.menu).0 - 2, lv.y + top);
    let (x, y) = place_menu(it.sub, x, y, y + ROW_H + 4);
    p.levels.push(Level { menu: it.sub, x, y, hover: first.then_some(0) });
}

/// A key while a menu is open: arrows, Enter, Esc or the underlined letter of an item.
pub(super) fn popup_key(s: &mut State, vk: u32) -> Option<(u32, u32, u32, usize)> {
    let p = s.popup.as_mut()?;
    let (owner, bar) = (p.owner, p.bar_index);
    let level = p.levels.len() - 1;
    let lv = &mut p.levels[level];
    let items = menu::items(lv.menu);
    let usable = |i: &usize| items[*i].flags & menu::MF_SEPARATOR == 0;
    touch();
    match vk {
        VK_ESCAPE => {
            p.levels.pop();
            if p.levels.is_empty() {
                s.popup = None;
            }
        }
        0x26 => {
            lv.hover = (0..lv.hover.unwrap_or(items.len()).min(items.len()))
                .rev()
                .find(usable)
                .or_else(|| (0..items.len()).rev().find(usable))
        }
        0x28 => {
            lv.hover =
                (lv.hover.map_or(0, |h| h + 1)..items.len()).find(usable).or_else(|| (0..items.len()).find(usable))
        }
        0x25 if level > 0 => {
            p.levels.pop();
        }
        0x25 | 0x27 => {
            if let (0x27, Some(i)) = (vk, lv.hover.filter(|&i| items.get(i).is_some_and(|it| it.sub != 0))) {
                open_sub(s, level, i, true);
                return None;
            }
            let n = s.windows.get(&owner).map_or(0, |w| menu::items(w.menu).len());
            if let (Some(i), true) = (bar, n > 0) {
                let opened = open_bar(s, owner, if vk == 0x27 { (i + 1) % n } else { (i + n - 1) % n });
                hover_first(s);
                return opened;
            }
        }
        VK_RETURN => {
            if let Some(i) = lv.hover {
                choose(s, level, i);
            }
        }
        _ => {
            if let Some(i) = items.iter().position(|it| surface::item_letter(&it.text).map(u32::from) == Some(vk)) {
                choose(s, level, i);
            }
        }
    }
    None
}

/// Menu level and item under a point; the item is `None` over the edges.
pub(super) fn popup_at(s: &State, x: i32, y: i32) -> Option<(usize, Option<usize>)> {
    let p = s.popup.as_ref()?;
    (0..p.levels.len()).rev().find_map(|i| {
        let lv = &p.levels[i];
        let (w, h) = level_size(lv.menu);
        let inside = x >= lv.x && x < lv.x + w && y >= lv.y && y < lv.y + h;
        inside.then(|| (i, level_item_at(lv.menu, y - lv.y)))
    })
}

/// The mouse moved with a menu open: highlights the item, or changes menu along the bar.
pub(super) fn popup_move(s: &mut State, x: i32, y: i32) -> Option<(u32, u32, u32, usize)> {
    if let Some((level, item)) = popup_at(s, x, y) {
        let same = s.popup.as_ref().is_some_and(|p| p.levels[level].hover == item);
        match item {
            Some(i) if !same => open_sub(s, level, i, false),
            _ => {}
        }
        return None;
    }
    let (owner, index) = s.popup.as_ref().map(|p| (p.owner, p.bar_index))?;
    match hit(s, x, y) {
        Hit::MenuBar(h, i) if h == owner && index.is_some_and(|k| k != i) => {
            let has_sub = s.windows.get(&h).and_then(|w| menu::items(w.menu).get(i).map(|it| it.sub != 0));
            if has_sub == Some(true) { open_bar(s, h, i) } else { None }
        }
        _ => None,
    }
}

#[cfg(test)]
mod menu_tests {
    use super::*;

    #[test]
    fn the_command_that_starts_a_game_is_found() {
        let item = |id, text: &str, flags, sub| menu::Item { id, text: text.into(), flags, sub };
        let game = menu::add(vec![
            item(1, "&News", 0, 0),
            item(2, "&New game", menu::MF_GRAYED, 0),
            item(3, "&Deal again\tF2", 0, 0),
        ]);
        let bar =
            menu::add(vec![item(0, "&File", 0, menu::add(vec![item(9, "E&xit", 0, 0)])), item(0, "&Game", 0, game)]);
        assert_eq!(starting_command(bar, 0).map(|it| it.id), Some(3));
    }

    #[test]
    fn a_high_number_is_a_command_of_the_program_outside_the_system_menu() {
        let _alone = alone();
        let item = menu::Item { id: 0xFD01, text: "Exit".into(), flags: 0, sub: 0 };
        let menu = menu::add(vec![item]);
        let mut s = STATE.lock().unwrap();
        let before = s.popup.take();
        let owner = 0xFFF1;
        for (system, message) in [(false, WM_COMMAND), (true, WM_SYSCOMMAND)] {
            let levels = vec![Level { menu, x: 0, y: 0, hover: None }];
            s.popup = Some(Popup { owner, bar_menu: 0, bar_index: None, system, levels });
            choose(&mut s, 0, 0);
            let sent = s.queue.pop_back().map(|m| (m.hwnd, m.message, m.wparam));
            assert_eq!(sent, Some((owner, message, 0xFD01)));
        }
        s.popup = before;
        drop(s);
        menu::remove(menu);
    }
}
