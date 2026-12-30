//! What programs ask and change about their windows: order, visibility, menus, properties, the pointer and the keys.

use super::*;
use std::sync::atomic::Ordering;

// ---- relations ------------------------------------------------------------------------------

/// The brothers of a window, or the top-level windows if it is one, in the order GetWindow goes through them: the
/// front one first for those, and the one created first for children.
fn brothers(s: &State, hwnd: u32) -> Vec<u32> {
    let Some(w) = s.windows.get(&hwnd) else { return Vec::new() };
    if w.style & WS_CHILD != 0 { children(s, w.parent) } else { front_to_back(s) }
}

fn children(s: &State, parent: u32) -> Vec<u32> {
    let mut all: Vec<(u64, u32)> = s
        .windows
        .iter()
        .filter(|(_, w)| w.parent == parent && w.style & WS_CHILD != 0)
        .map(|(&h, w)| (w.z, h))
        .collect();
    all.sort();
    all.into_iter().map(|(_, h)| h).collect()
}

/// The windows that are not inside others, the front one first.
pub(super) fn front_to_back(s: &State) -> Vec<u32> {
    let mut all: Vec<(u64, u32)> =
        s.windows.iter().filter(|(_, w)| w.style & WS_CHILD == 0).map(|(&h, w)| (w.z, h)).collect();
    all.sort_by(|a, b| b.cmp(a));
    all.into_iter().map(|(_, h)| h).collect()
}

/// GetWindow: first, last, next and previous brother, owner, first child.
pub fn related(hwnd: u32, which: u32) -> u32 {
    let s = STATE.lock().unwrap();
    let all = brothers(&s, hwnd);
    let at = all.iter().position(|&h| h == hwnd);
    let found = match which {
        0 => all.first().copied(),
        1 => all.last().copied(),
        2 => at.and_then(|i| all.get(i + 1)).copied(),
        3 => at.and_then(|i| all.get(i.checked_sub(1)?)).copied(),
        4 => s.windows.get(&hwnd).filter(|w| w.style & WS_CHILD == 0).map(|w| w.parent),
        5 if hwnd == 1 => front_to_back(&s).first().copied(), // the desktop
        5 => children(&s, hwnd).first().copied(),
        _ => None,
    };
    found.unwrap_or(0)
}

/// AnyPopup: whether one of the WS_POPUP kind is on the screen.
pub fn any_popup() -> bool {
    let popups: Vec<u32> = {
        let s = STATE.lock().unwrap();
        s.windows.iter().filter(|(_, w)| w.style & (WS_POPUP | WS_CHILD) == WS_POPUP).map(|(&h, _)| h).collect()
    };
    popups.into_iter().any(is_shown)
}

/// IsWindowVisible: the window and everything it is in are shown.
pub fn is_shown(mut hwnd: u32) -> bool {
    let s = STATE.lock().unwrap();
    while let Some(w) = s.windows.get(&hwnd) {
        if !w.visible || w.style & WS_CHILD == 0 {
            return w.visible;
        }
        hwnd = w.parent;
    }
    false
}

/// GetLastActivePopup: the active window, when `hwnd` owns it, or `hwnd` itself.
pub fn last_popup(hwnd: u32) -> u32 {
    let s = STATE.lock().unwrap();
    if is_descendant(&s, s.active, hwnd) { s.active } else { hwnd }
}

/// BringWindowToTop: a child goes above its brothers; a top-level window also becomes active.
pub fn bring_to_top(hwnd: u32) -> bool {
    let s = &mut *STATE.lock().unwrap();
    let Some(w) = s.windows.get_mut(&hwnd) else { return false };
    if w.style & WS_CHILD != 0 {
        s.z_next += 1;
        w.z = s.z_next;
    } else {
        activate(s, hwnd);
    }
    touch();
    true
}

/// The next (or previous) control of a dialog box that Tab stops at, after `control`.
pub fn next_tab_item(dlg: u32, control: u32, back: bool) -> u32 {
    let s = STATE.lock().unwrap();
    let usable = |h: &u32| {
        let w = &s.windows[h];
        *h == control || w.style & WS_TABSTOP != 0 && w.enabled && w.visible
    };
    let stops: Vec<u32> = children(&s, dlg).into_iter().filter(usable).collect();
    let Some(n) = stops.len().checked_sub(1) else { return 0 };
    let at = stops.iter().position(|&h| h == control);
    let next = match (at, back) {
        (None, false) => 0,
        (None, true) => n,
        (Some(i), false) => (i + 1) % (n + 1),
        (Some(i), true) => (i + n) % (n + 1),
    };
    stops[next]
}

/// The controls of the group of `control`, which starts at one with WS_GROUP.
pub(super) fn group_of(s: &State, dlg: u32, control: u32) -> Vec<u32> {
    const WS_GROUP: u32 = 0x0002_0000;
    let all = children(s, dlg);
    let Some(at) = all.iter().position(|&h| h == control) else { return Vec::new() };
    let starts = |h: &u32| s.windows[h].style & WS_GROUP != 0;
    let first = all[..=at].iter().rposition(starts).unwrap_or(0);
    let end = all[at + 1..].iter().position(starts).map_or(all.len(), |i| at + 1 + i);
    all[first..end].to_vec()
}

/// The next (or previous) control of the group of `control`.
pub fn next_group_item(dlg: u32, control: u32, back: bool) -> u32 {
    let s = STATE.lock().unwrap();
    let usable = |h: &&u32| **h == control || s.windows[*h].enabled && s.windows[*h].visible;
    let group: Vec<u32> = group_of(&s, dlg, control).iter().filter(usable).copied().collect();
    let Some(i) = group.iter().position(|&h| h == control) else { return 0 };
    group[(i + if back { group.len() - 1 } else { 1 }) % group.len()]
}

/// SetParent: returns the previous one.
pub fn set_parent(hwnd: u32, parent: u32) -> u32 {
    let old = STATE.lock().unwrap().windows.get_mut(&hwnd).map_or(0, |w| std::mem::replace(&mut w.parent, parent));
    touch();
    old
}

/// All the windows inside a window, the ones inside those too.
pub fn descendants(hwnd: u32) -> Vec<u32> {
    let s = STATE.lock().unwrap();
    let mut all = children(&s, hwnd);
    let mut i = 0;
    while i < all.len() {
        all.extend(children(&s, all[i]));
        i += 1;
    }
    all
}

/// Where the point 0, 0 of a DC is on the screen.
pub fn dc_origin(hdc: u32) -> (i32, i32) {
    let hwnd = gdi32::window_of(hdc);
    if is_window(hwnd) { client_position(hwnd) } else { (0, 0) }
}

/// WindowFromPoint, in screen coordinates.
pub fn window_at(x: i32, y: i32) -> u32 {
    let s = STATE.lock().unwrap();
    match hit(&s, x, y) {
        Hit::None => 0,
        Hit::Caption(h) | Hit::Button(h, _) | Hit::Frame(h) | Hit::MenuBar(h, _) => h,
        Hit::Client(h) | Hit::Scroll(h, _) => h,
    }
}

/// ChildWindowFromPoint, in client coordinates: also finds hidden and disabled children.
pub fn child_at(parent: u32, x: i32, y: i32) -> u32 {
    let s = STATE.lock().unwrap();
    if !s.windows.get(&parent).is_some_and(|p| x >= 0 && y >= 0 && x < p.cw && y < p.ch) {
        return 0;
    }
    let inside = |h: &u32| {
        let w = &s.windows[h];
        x >= w.x && y >= w.y && x < w.x + w.w && y < w.y + w.h
    };
    children(&s, parent).into_iter().rev().find(inside).unwrap_or(parent)
}

// ---- classes and properties -----------------------------------------------------------------

/// WNDCLASS of the class of a window.
pub fn class_of_window(hwnd: u32) -> Option<[u32; 10]> {
    let s = STATE.lock().unwrap();
    s.windows.get(&hwnd).and_then(|w| s.classes.get(&w.class)).map(|c| c.raw)
}

/// UnregisterClass, which refuses while there is a window of the class.
pub fn unregister_class(name: &str) -> bool {
    let mut s = STATE.lock().unwrap();
    !s.windows.values().any(|w| w.class == name) && s.classes.remove(name).is_some()
}

/// SetProp, GetProp and RemoveProp: values that programs attach to windows by name.
static PROPERTIES: Mutex<BTreeMap<(u32, String), u32>> = Mutex::new(BTreeMap::new());

pub fn set_property(hwnd: u32, name: String, value: u32) -> bool {
    let exists = is_window(hwnd);
    if exists {
        PROPERTIES.lock().unwrap().insert((hwnd, name), value);
    }
    exists
}

pub fn property(hwnd: u32, name: String) -> u32 {
    PROPERTIES.lock().unwrap().get(&(hwnd, name)).copied().unwrap_or(0)
}

/// EnumProps
pub fn properties(hwnd: u32) -> Vec<(String, u32)> {
    let all = PROPERTIES.lock().unwrap();
    all.iter().filter(|((h, _), _)| *h == hwnd).map(|((_, name), value)| (name.clone(), *value)).collect()
}

pub fn remove_property(hwnd: u32, name: String) -> u32 {
    PROPERTIES.lock().unwrap().remove(&(hwnd, name)).unwrap_or(0)
}

/// The window was destroyed, and its number will be used again.
pub(super) fn forget(hwnd: u32) {
    PROPERTIES.lock().unwrap().retain(|(h, _), _| *h != hwnd);
}

// ---- menus ----------------------------------------------------------------------------------

/// SetMenu: the client area changes when the bar appears or goes away. The previous menu is not destroyed.
pub fn set_menu(hwnd: u32, new: u32) -> bool {
    let (x, y, w, h) = {
        let mut s = STATE.lock().unwrap();
        let Some(win) = s.windows.get_mut(&hwnd).filter(|w| w.style & WS_CHILD == 0) else { return false };
        let old = std::mem::replace(&mut win.menu, new);
        touch();
        if (old != 0) == (new != 0) {
            return true;
        }
        (win.x, win.y, win.w, win.h)
    };
    let kind = if is_maximized(hwnd) { SIZE_MAXIMIZED } else { SIZE_RESTORED };
    move_window_kind(hwnd, x, y, w, h, kind) != 0
}

/// GetSystemMenu. `revert`: forgets what the program changed in it.
pub fn get_system_menu(hwnd: u32, revert: bool) -> u32 {
    let mut s = STATE.lock().unwrap();
    if revert {
        if let Some(w) = s.windows.get_mut(&hwnd) {
            menu::remove(std::mem::take(&mut w.system_menu));
        }
        return 0;
    }
    system_menu(&mut s, hwnd)
}

/// EndMenu: closes the menu that is open.
pub fn end_menu() {
    STATE.lock().unwrap().popup = None;
    touch();
}

/// TrackPopupMenu: shows a menu at a point of the screen until something is chosen, which the window gets as a
/// WM_COMMAND, or it is closed.
pub fn track_popup(hwnd: u32, menu: u32, flags: u32, x: i32, y: i32) -> bool {
    const TPM_CENTERALIGN: u32 = 4;
    const TPM_RIGHTALIGN: u32 = 8;
    if !menu::exists(menu) || !is_window(hwnd) {
        return false;
    }
    init_menu_msgs(hwnd, menu, menu, 0);
    {
        let mut s = STATE.lock().unwrap();
        let w = level_size(menu).0;
        let left = match flags & (TPM_CENTERALIGN | TPM_RIGHTALIGN) {
            TPM_CENTERALIGN => x - w / 2,
            TPM_RIGHTALIGN => x - w,
            _ => x,
        };
        let (x, y) = place_menu(menu, left, y, y);
        s.capture = 0;
        let owner = top_of(&s, hwnd);
        activate(&mut s, owner);
        let levels = vec![Level { menu, x, y, hover: None }];
        s.popup = Some(Popup { owner: hwnd, bar_menu: 0, bar_index: None, system: false, levels });
    }
    touch();
    let open =
        || STATE.lock().unwrap().popup.as_ref().is_some_and(|p| p.levels.first().is_some_and(|l| l.menu == menu));
    while open() {
        match next_message(true) {
            Some(m) if m.message == WM_QUIT => {
                let mut s = STATE.lock().unwrap();
                (s.popup, s.quit) = (None, Some(m.wparam));
            }
            Some(m) => deliver(m),
            None if !open() => {}
            None => idle(),
        }
    }
    true
}

// ---- painting -------------------------------------------------------------------------------

/// GetUpdateRect: this layer always repaints the whole client area.
pub fn update_rect(hwnd: u32) -> Option<[i32; 4]> {
    let s = STATE.lock().unwrap();
    s.windows.get(&hwnd).filter(|w| w.need_paint && w.visible).map(|w| [0, 0, w.cw, w.ch])
}

/// ScrollWindow: moves the picture and, when it is the whole client area, the children with it.
pub fn scroll_window(hwnd: u32, dx: i32, dy: i32, area: Option<[i32; 4]>, clip: Option<[i32; 4]>) {
    scroll_window_ex(hwnd, dx, dy, (area, clip), area.is_none(), true);
}

/// ScrollWindowEx: also says which part was left to be painted. The windows inside go along with `children`, and the
/// window is asked to paint that part with `repaint`.
pub fn scroll_window_ex(
    hwnd: u32,
    dx: i32,
    dy: i32,
    (area, clip): (Option<[i32; 4]>, Option<[i32; 4]>),
    with_children: bool,
    repaint: bool,
) -> [i32; 4] {
    if !is_window(hwnd) {
        return [0; 4];
    }
    let hdc = gdi32::dc_for_window(hwnd);
    let left = scroll_pixels(hdc, dx, dy, area, clip);
    gdi32::release_dc(hdc);
    if repaint {
        fill_background_in(hwnd, left);
    }
    let mut s = STATE.lock().unwrap();
    if with_children {
        for h in children(&s, hwnd) {
            if let Some(w) = s.windows.get_mut(&h) {
                (w.x, w.y) = (w.x + dx, w.y + dy);
            }
        }
    }
    if let Some(w) = s.windows.get_mut(&hwnd).filter(|_| repaint) {
        w.need_paint = true;
    }
    left
}

/// AdjustWindowRect: the outside of a window whose client area is `rect`. One inside another may have a title bar too.
pub fn outside_of([l, t, r, b]: [i32; 4], style: u32, has_menu: bool) -> [i32; 4] {
    let caption = style & WS_CAPTION == WS_CAPTION;
    let f = match (caption, style & WS_CHILD) {
        (true, _) => title_frame(style),
        (false, 0) => plain_frame(style),
        (false, _) => child_frame("", 1, style), // of a class of the program
    };
    let top = if caption { CAPTION_H + if has_menu { MENU_H } else { 0 } } else { 0 };
    [l - f, t - f - top, r + f, b + f]
}

// ---- pointer, keys and messages -------------------------------------------------------------

pub fn captured() -> u32 {
    STATE.lock().unwrap().capture
}

/// Where a program put the pointer, for the host to move the real one.
static WARP: Mutex<Option<(i32, i32)>> = Mutex::new(None);

pub fn set_cursor_pos(x: i32, y: i32) {
    input::CUR_X.store(x, Ordering::Relaxed);
    input::CUR_Y.store(y, Ordering::Relaxed);
    *WARP.lock().unwrap() = Some((x, y));
}

pub fn take_warp() -> Option<(i32, i32)> {
    WARP.lock().unwrap().take()
}

/// GetKeyboardState: the high bit of each key says that it is down.
pub fn keyboard_state() -> [u8; 256] {
    let mut keys = STATE.lock().unwrap().keys.map(|down| if down { 0x80 } else { 0 });
    for (vk, k) in keys.iter_mut().enumerate().take(5) {
        *k |= if input_key_down(vk as i32) { 0x80 } else { 0 }; // the mouse buttons
    }
    keys
}

pub fn set_keyboard_state(keys: &[u8; 256]) {
    STATE.lock().unwrap().keys = keys.map(|k| k & 0x80 != 0);
}

/// GetInputState: whether the mouse buttons or the keyboard have messages waiting.
pub fn input_waiting() -> bool {
    input::pump();
    let s = STATE.lock().unwrap();
    s.queue.iter().any(|m| matches!(m.message, 0x100..=0x109 | 0x201..=0x209))
}

/// Whether any message is waiting.
pub fn message_waiting() -> bool {
    next_message(false).is_some()
}

/// WaitMessage: returns when there is a message, which stays in the queue.
pub fn wait_message() {
    while next_message(false).is_none() {
        idle();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outside_of_a_window_gives_back_its_client_area() {
        for (style, menu) in [
            (WS_CAPTION | WS_THICKFRAME, true),
            (WS_CAPTION, false),
            (0x8080_0000, false),
            (WS_CHILD, false),
            (WS_CHILD | WS_CAPTION, false),
        ] {
            let [l, t, r, b] = outside_of([0, 0, 200, 100], style, menu);
            assert_eq!(client_size(style, menu, r - l, b - t), (200, 100), "{style:#x}");
        }
    }
}
