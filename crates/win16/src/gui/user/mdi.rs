//! Windows inside another (MDI): the class MDICLIENT, whose children have a title bar of their own and fill it when
//! maximized, and what frames and children leave to Windows.

use super::*;
use crate::api::far_to_linear;

const WM_MDICREATE: u32 = 0x220;
const WM_MDIDESTROY: u32 = 0x221;
const WM_MDIACTIVATE: u32 = 0x222;
const WM_MDIRESTORE: u32 = 0x223;
const WM_MDINEXT: u32 = 0x224;
const WM_MDIMAXIMIZE: u32 = 0x225;
const WM_MDITILE: u32 = 0x226;
const WM_MDICASCADE: u32 = 0x227;
const WM_MDIGETACTIVE: u32 = 0x229;
const WM_MDISETMENU: u32 = 0x230;
const WM_SETFOCUS: u32 = 0x07;
const WM_CHILDACTIVATE: u32 = 0x22;
/// Number, less one, of the color behind the windows.
const COLOR_APPWORKSPACE: u32 = 12;
/// The client area gives any style to its children, instead of the usual one.
const MDIS_ALLCHILDSTYLES: u32 = 1;
const USUAL: u32 = WS_VISIBLE | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
/// The most windows listed in the menu.
const LISTED: usize = 9;

struct Client {
    /// The menu that lists the windows, how many items it has at the end for that, and the number of the first one.
    menu: u32,
    items: usize,
    first_id: u32,
    active: u32,
    /// How many windows it has had, which gives the place of the next.
    count: i32,
}

static CLIENTS: Mutex<BTreeMap<u32, Client>> = Mutex::new(BTreeMap::new());

fn with<R>(client: u32, f: impl FnOnce(&mut Client) -> R) -> Option<R> {
    CLIENTS.lock().unwrap().get_mut(&client).map(f)
}

fn active(client: u32) -> u32 {
    with(client, |c| c.active).unwrap_or(0)
}

/// Whether a child window is the active one of its client area.
pub(super) fn is_active(child: u32) -> bool {
    CLIENTS.lock().unwrap().values().any(|c| c.active == child)
}

fn word(p: u32) -> u32 {
    // SAFETY: structures given by the program.
    unsafe { (p as usize as *const u16).read_unaligned() as u32 }
}

fn long(p: u32) -> u32 {
    word(p) | word(p + 2) << 16
}

/// The windows of a client area, the front one first.
fn windows(client: u32) -> Vec<u32> {
    let s = STATE.lock().unwrap();
    let mut all: Vec<(u64, u32)> = s
        .windows
        .iter()
        .filter(|(_, w)| w.parent == client && surface::is_framed_child(w))
        .map(|(&h, w)| (w.z, h))
        .collect();
    all.sort_by(|a, b| b.cmp(a));
    all.into_iter().map(|(_, h)| h).collect()
}

/// The messages of a client area; `None`: nothing special about it.
pub(super) fn message(client: u32, msg: u32, w: u32, l: u32) -> Option<u32> {
    match msg {
        WM_CREATE => {
            // CLIENTCREATESTRUCT: menu that lists the windows and number of the first
            // SAFETY: the CREATESTRUCT comes from `create_window`.
            let p = far_to_linear(unsafe { *(l as usize as *const u32) });
            let (menu, first_id) = if p != 0 { (word(p), word(p + 2)) } else { (0, 0) };
            let new = Client { menu, items: 0, first_id, active: 0, count: 0 };
            CLIENTS.lock().unwrap().insert(client, new);
            Some(0)
        }
        WM_NCDESTROY => {
            CLIENTS.lock().unwrap().remove(&client);
            Some(0)
        }
        WM_ERASEBKGND | WM_PAINT => {
            let color = gdi32::colorref_to_px(gdi32::sys_color(COLOR_APPWORKSPACE));
            with_buf(client, |px, _, _| px.fill(color));
            if let Some(w) = STATE.lock().unwrap().windows.get_mut(&client) {
                (w.need_paint, w.need_erase) = (false, false);
            }
            touch();
            Some(1)
        }
        WM_SIZE => {
            let front = active(client);
            if is_maximized(front) {
                fill(front);
            }
            Some(0)
        }
        WM_SETFOCUS => {
            let front = active(client);
            if front != 0 && !is_minimized(front) {
                input::SetFocus(front);
            }
            Some(0)
        }
        WM_MDICREATE => Some(create(client, l)),
        WM_MDIDESTROY => {
            close(client, w);
            Some(0)
        }
        WM_MDIACTIVATE => {
            activate(client, w);
            Some(0)
        }
        WM_MDINEXT => {
            let all = windows(client);
            // the one at the back comes to the front
            if let Some(&next) = all.iter().rev().find(|h| **h != w && is_shown(**h)) {
                activate(client, next);
            }
            Some(0)
        }
        WM_MDIMAXIMIZE => {
            activate(client, w);
            set_maximized(w, true);
            Some(0)
        }
        WM_MDIRESTORE => {
            set_minimized(w, false);
            set_maximized(w, false);
            // Visual Basic shows its windows with this message
            if !is_shown(w) {
                ShowWindow(w, 1);
            }
            Some(0)
        }
        WM_MDITILE | WM_MDICASCADE => {
            arrange(client, msg == WM_MDITILE);
            Some(0)
        }
        WM_MDIGETACTIVE => {
            let front = active(client);
            Some(front | (is_maximized(front) as u32) << 16)
        }
        WM_MDISETMENU => {
            let frame = GetParent(client);
            let old = GetMenu(frame);
            let (bar, list) = (l & 0xFFFF, l >> 16);
            unlist(client);
            if bar != 0 {
                set_menu(frame, bar);
            }
            if list != 0 {
                with(client, |c| c.menu = list);
            }
            list_windows(client);
            Some(old)
        }
        _ => None,
    }
}

/// WM_MDICREATE. MDICREATESTRUCT: class, title, instance, x, y, width, height, style and a number of the program.
fn create(client: u32, l: u32) -> u32 {
    const DEFAULT: i32 = 0x8000;
    let p = far_to_linear(l);
    if p == 0 {
        return 0;
    }
    let class = crate::user::class_name(long(p));
    let title = unsafe { cstr(far_to_linear(long(p + 4))) };
    let Some((cw, ch)) = with_buf(client, |_, w, h| (w, h)) else { return 0 };
    let n = with(client, |c| {
        c.count += 1;
        c.count - 1
    })
    .unwrap_or(0)
        % 8;
    let step = CAPTION_H + BORDER;
    let place = |at: u32, usual: i32| match word(p + at) as i32 {
        DEFAULT => usual,
        v => v as i16 as i32,
    };
    let (x, y) = (place(10, n * step), place(12, n * step));
    let size = |at: u32, all: i32| match place(at, 0) {
        v if v <= 0 => all * 3 / 4,
        v => v,
    };
    let (w, h) = (size(14, cw), size(16, ch));
    let any = STATE.lock().unwrap().windows.get(&client).is_some_and(|w| w.style & MDIS_ALLCHILDSTYLES != 0);
    let asked = long(p + 18);
    const WS_MINIMIZE: u32 = 0x2000_0000;
    const WS_MAXIMIZE: u32 = 0x0100_0000;
    let style = WS_CHILD | if any { asked } else { asked & !WS_POPUP | USUAL };
    let before = active(client);
    let filled = is_maximized(before);
    let id = with(client, |c| c.first_id).unwrap_or(0) + windows(client).len() as u32;
    let child = unsafe { create_window(class, title, style, x, y, w, h, client, id, word(p + 8), l, 0) };
    if child == 0 {
        return 0;
    }
    if style & WS_MINIMIZE != 0 {
        set_minimized(child, true);
    }
    if style & WS_VISIBLE != 0 {
        activate(client, child);
        if style & WS_MAXIMIZE != 0 || filled {
            set_maximized(before, false);
            set_maximized(child, true);
        }
    }
    list_windows(client);
    child
}

/// Destroys a window, and the next one becomes active.
fn close(client: u32, child: u32) {
    let next = windows(client).into_iter().find(|h| *h != child && is_shown(*h)).unwrap_or(0);
    let (was_active, filled) = (active(client) == child, is_maximized(child));
    if was_active {
        activate(client, next);
        if filled && next != 0 {
            set_maximized(next, true);
        }
    }
    destroy(child);
    list_windows(client);
}

/// Tells the two windows, brings the new one to the front and gives it the keyboard.
fn activate(client: u32, child: u32) {
    let Some(old) = with(client, |c| std::mem::replace(&mut c.active, child)) else { return };
    if child != 0 {
        bring_to_top(child);
    }
    if old == child {
        return;
    }
    let both = child | old << 16;
    if old != 0 && is_window(old) {
        send(old, WM_MDIACTIVATE, 0, both);
    }
    if child != 0 {
        send(child, WM_MDIACTIVATE, 1, both);
        if !is_minimized(child) {
            input::SetFocus(child);
        }
    }
    list_windows(client);
    touch();
}

/// The window inside a client area that `hwnd` is or is in, and that client area.
fn owner_of(mut hwnd: u32) -> Option<(u32, u32)> {
    let s = STATE.lock().unwrap();
    while let Some(w) = s.windows.get(&hwnd).filter(|w| w.style & WS_CHILD != 0) {
        if s.windows.get(&w.parent).is_some_and(|p| p.kind == "mdiclient") {
            return Some((w.parent, hwnd));
        }
        hwnd = w.parent;
    }
    None
}

/// The mouse was pressed in a window: the one of the client area where it is becomes active.
pub(super) fn pressed(hwnd: u32) {
    if let Some((client, child)) = owner_of(hwnd).filter(|(client, child)| active(*client) != *child) {
        activate(client, child);
    }
}

/// Size of a maximized window: its client area and title bar take all the one of its parent.
pub(super) fn full_size(s: &State, w: &Window) -> (i32, i32, i32, i32) {
    let f = title_frame(w.style);
    let (cw, ch) = s.windows.get(&w.parent).map_or((0, 0), |p| (p.cw, p.ch));
    (-f, -f, cw + 2 * f, ch + 2 * f)
}

fn fill(child: u32) {
    let at = {
        let s = STATE.lock().unwrap();
        let Some(w) = s.windows.get(&child) else { return };
        full_size(&s, w)
    };
    MoveWindow(child, at.0, at.1, at.2, at.3, 1);
}

fn arrange(client: u32, tiled: bool) {
    let mut all = windows(client);
    all.retain(|h| is_shown(*h) && !is_minimized(*h));
    all.iter().for_each(|h| set_maximized(*h, false));
    let Some((cw, ch)) = with_buf(client, |_, w, h| (w, h)) else { return };
    let n = all.len() as i32;
    if n == 0 {
        return;
    }
    let columns = (1..=n).find(|c| c * c >= n).unwrap_or(1);
    let step = CAPTION_H + BORDER;
    for (i, h) in all.into_iter().rev().enumerate() {
        let i = i as i32;
        if tiled {
            let (column, row) = (i % columns, i / columns);
            let in_column = (n - column + columns - 1) / columns;
            let (w, height) = (cw / columns, ch / in_column);
            MoveWindow(h, column * w, row * height, w, height, 1);
        } else {
            MoveWindow(h, i % 8 * step, i % 8 * step, cw * 3 / 4, ch * 3 / 4, 1);
        }
    }
}

// ---- the list of windows in the menu --------------------------------------------------------

fn unlist(client: u32) {
    let Some((menu, items)) = with(client, |c| (c.menu, std::mem::take(&mut c.items))) else { return };
    for _ in 0..items {
        let last = menu::items(menu).len().saturating_sub(1);
        menu::delete(menu, last as u32, true);
    }
}

fn list_windows(client: u32) {
    const MF_CHECKED: u32 = 0x8;
    const MF_SEPARATOR: u32 = 0x800;
    unlist(client);
    let Some((menu, first, front)) = with(client, |c| (c.menu, c.first_id, c.active)) else { return };
    if menu == 0 || !menu::exists(menu) {
        return;
    }
    let mut all = windows(client);
    all.retain(|h| is_shown(*h));
    all.sort_by_key(|h| GetDlgCtrlID(*h));
    if all.is_empty() {
        return;
    }
    let end = u32::MAX;
    menu::insert(menu, end, true, menu::Item { id: 0, text: String::new(), flags: MF_SEPARATOR, sub: 0 });
    let shown = all.len().min(LISTED);
    for (i, &h) in all.iter().take(LISTED).enumerate() {
        // its number in the menu is the one of the window too
        let id = first + i as u32;
        let title = {
            let mut s = STATE.lock().unwrap();
            let Some(w) = s.windows.get_mut(&h) else { continue };
            w.id = id;
            w.title.clone()
        };
        let flags = if h == front { MF_CHECKED } else { 0 };
        menu::insert(menu, end, true, menu::Item { id, text: format!("&{} {title}", i + 1), flags, sub: 0 });
    }
    with(client, |c| c.items = shown + 1);
}

// ---- what programs leave to Windows ---------------------------------------------------------

/// DefFrameProc: the choice of a window in the menu, the size of the client area and the keyboard.
pub fn def_frame(frame: u32, client: u32, msg: u32, w: u32, l: u32) -> u32 {
    if is_window(client) {
        match msg {
            WM_COMMAND => {
                let first = with(client, |c| c.first_id).unwrap_or(u32::MAX);
                let id = w & 0xFFFF;
                let chosen = windows(client).into_iter().find(|h| id >= first && GetDlgCtrlID(*h) as u32 == id);
                if let Some(h) = chosen {
                    set_minimized(h, false);
                    activate(client, h);
                    return 0;
                }
            }
            WM_SIZE => {
                MoveWindow(client, 0, 0, (l & 0xFFFF) as i32, (l >> 16) as i32, 1);
                return 0;
            }
            WM_SETFOCUS => {
                input::SetFocus(client);
                return 0;
            }
            _ => {}
        }
    }
    DefWindowProcA(frame, msg, w, l)
}

/// DefMDIChildProc.
pub fn def_child(child: u32, msg: u32, w: u32, l: u32) -> u32 {
    let client = GetParent(child);
    match msg {
        WM_CLOSE => {
            send(client, WM_MDIDESTROY, child, 0);
            return 0;
        }
        WM_SETFOCUS | WM_CHILDACTIVATE => {
            activate(client, child);
            return 0;
        }
        _ => {}
    }
    let r = DefWindowProcA(child, msg, w, l);
    if msg == 0x0C {
        list_windows(client); // WM_SETTEXT
    }
    r
}
