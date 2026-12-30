//! The mouse: what is under it, its buttons, and the windows that it moves and resizes.

use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

pub(super) const MK_LBUTTON: u32 = 0x01;

pub(super) const MK_RBUTTON: u32 = 0x02;

const MK_SHIFT: u32 = 0x04;

const MK_CONTROL: u32 = 0x08;

pub(super) const MK_MBUTTON: u32 = 0x10;

const CS_DBLCLKS: u32 = 0x08;

#[derive(Clone, Copy, Debug)]
pub(super) enum Hit {
    None,
    Caption(u32),
    Button(u32, surface::Button),
    Frame(u32),
    MenuBar(u32, usize),
    Client(u32),
    Scroll(u32, usize),
}

/// Top-level window the host says is under the pointer (0 = unknown: the stacking order decides, as in scripts).
pub(super) static OVER: AtomicU32 = AtomicU32::new(0);

pub(super) fn deepest(s: &State, parent: u32, x: i32, y: i32) -> u32 {
    let mut kids: Vec<u32> = s
        .windows
        .iter()
        .filter(|(_, w)| w.parent == parent && w.style & WS_CHILD != 0 && w.visible)
        .filter(|(_, w)| w.kind != "button" || w.style & 0xF != GROUP_BOX)
        .map(|(&h, _)| h)
        .collect();
    kids.sort_by_key(|h| std::cmp::Reverse(s.windows[h].z)); // created later stay on top
    for k in kids {
        let c = &s.windows[&k];
        let (ox, oy) = client_origin(s, k);
        if surface::has_caption(c) {
            if frame_part(s, k, c, x, y).is_some() {
                return k;
            }
            if x >= ox && y >= oy && x < ox + c.cw && y < oy + c.ch {
                return deepest(s, k, x, y);
            }
            continue;
        }
        if x >= ox && y >= oy && x < ox + c.w && y < oy + c.h {
            return deepest(s, k, x, y);
        }
    }
    parent
}

/// The part of the frame of a window with a title bar inside another that is at a point of the screen.
fn frame_part(s: &State, h: u32, w: &Window, x: i32, y: i32) -> Option<Hit> {
    let (px, py) = client_origin(s, w.parent);
    let (wx, wy, width, height) = surface::child_rect(s, h, w);
    let (rx, ry) = (x - px - wx, y - py - wy);
    if rx < 0 || ry < 0 || rx >= width || ry >= height {
        return None;
    }
    let f = title_frame(w.style);
    if rx >= f && rx < width - f && ry >= f && ry < f + CAPTION_H {
        let button = surface::buttons(w.style, width).into_iter().find(|(l, r, _)| rx >= *l && rx < *r);
        return Some(button.map_or(Hit::Caption(h), |(_, _, b)| Hit::Button(h, b)));
    }
    let edge = rx < f || ry < f || rx >= width - f || ry >= height - f;
    edge.then_some(Hit::Frame(h))
}

pub(super) fn hit(s: &State, x: i32, y: i32) -> Hit {
    let over = OVER.load(Ordering::Relaxed);
    let mut tops: Vec<(&u32, &Window)> = s
        .windows
        .iter()
        .filter(|&(&h, w)| w.style & WS_CHILD == 0 && w.visible && !w.minimized && (over == 0 || h == over))
        .collect();
    tops.sort_by_key(|(_, w)| std::cmp::Reverse(w.z));
    for (&h, w) in tops {
        let (rx, ry) = (x - w.x, y - w.y);
        if rx < 0 || ry < -w.grip || rx >= w.w || ry >= w.h {
            continue;
        }
        if ry < 0 {
            return Hit::Caption(h);
        }
        let f = title_frame(w.style);
        if surface::has_caption(w) && rx >= f && rx < w.w - f && ry >= f {
            if ry < f + CAPTION_H {
                let button = surface::buttons(w.style, w.w).into_iter().find(|(l, r, _)| rx >= *l && rx < *r);
                return button.map_or(Hit::Caption(h), |(_, _, b)| Hit::Button(h, b));
            }
            if w.menu != 0 && ry < f + CAPTION_H + MENU_H {
                let item = bar_layout(w, f).iter().position(|(x0, x1, _)| rx >= *x0 && rx < *x1);
                return item.map_or(Hit::None, |i| Hit::MenuBar(h, i));
            }
        }
        let (ox, oy) = client_origin(s, h);
        if let Some(bar) = scroll::at(w, x - ox, y - oy) {
            return Hit::Scroll(h, bar);
        }
        if x >= ox && y >= oy && x < ox + w.cw && y < oy + w.ch {
            let child = deepest(s, h, x, y);
            if let Some(part) = s
                .windows
                .get(&child)
                .filter(|c| surface::is_framed_child(c))
                .and_then(|c| frame_part(s, child, c, x, y))
            {
                return part;
            }
            let (cx, cy) = client_origin(s, child);
            let bar = s.windows.get(&child).and_then(|c| scroll::at(c, x - cx, y - cy));
            return bar.map_or(Hit::Client(child), |bar| Hit::Scroll(child, bar));
        }
        return Hit::Frame(h);
    }
    Hit::None
}

pub(super) fn mk_flags(s: &State) -> u32 {
    let mut f = BUTTONS.load(Ordering::Relaxed);
    if s.keys[VK_SHIFT as usize] {
        f |= MK_SHIFT
    }
    if s.keys[VK_CONTROL as usize] {
        f |= MK_CONTROL
    }
    f
}

pub(super) fn mouse_lparam(s: &State, hwnd: u32, x: i32, y: i32) -> u32 {
    let (ox, oy) = client_origin(s, hwnd);
    (((y - oy) as u32 & 0xFFFF) << 16) | ((x - ox) as u32 & 0xFFFF)
}

/// Window that receives the mouse: the captured one, or the one under the point. A window that waits for a dialog box
/// receives nothing: Klotski keeps the board picked in the box and the pointer over its window in the same variables.
pub(super) fn mouse_target(s: &State, x: i32, y: i32) -> Option<u32> {
    if s.capture != 0 && s.windows.contains_key(&s.capture) {
        return Some(s.capture);
    }
    match hit(s, x, y) {
        Hit::Client(h) => s.windows[&top_of(s, h)].enabled.then_some(h),
        _ => None,
    }
}

/// Whether a message comes from the keyboard or the mouse.
pub(super) fn is_hand(message: u32) -> bool {
    matches!(message, 0x100..=0x109 | 0x200..=0x209)
}

/// The window being moved by its title bar, for a host that can leave it to the window manager.
pub fn dragged() -> Option<u32> {
    STATE.lock().unwrap().drag.map(|d| d.0)
}

/// Cursor over the frame of a window: the arrows of the sides that would move (0 = over a client area).
pub(super) fn frame_cursor(s: &State, x: i32, y: i32) -> u32 {
    if s.capture != 0 {
        return 0;
    }
    let h = match hit(s, x, y) {
        Hit::Client(_) => return 0,
        Hit::Frame(h) => h,
        _ => return cursor::ARROW,
    };
    match Resize::start(s, h, x, y) {
        Some(r) if (r.left && r.top) || (r.right && r.bottom) => cursor::SIZE_NWSE,
        Some(r) if (r.right && r.top) || (r.left && r.bottom) => cursor::SIZE_NESW,
        Some(r) if r.left || r.right => cursor::SIZE_WE,
        Some(_) => cursor::SIZE_NS,
        None => cursor::ARROW,
    }
}

fn button_msgs(b: u32) -> (u32, u32, u32, u32) {
    // (MK mask, DOWN, UP, DBLCLK)
    match b {
        0 => (MK_LBUTTON, 0x201, 0x202, 0x203),
        2 => (MK_RBUTTON, 0x204, 0x205, 0x206),
        _ => (MK_MBUTTON, 0x207, 0x208, 0x209),
    }
}

/// Within this distance of a corner, the drag moves both sides.
const CORNER: i32 = 16;

pub(super) const MIN_W: i32 = 120;

pub(super) const MIN_H: i32 = 80;

/// Frame drag: which sides move and the geometry at the start.
#[derive(Clone, Copy)]
pub(super) struct Resize {
    pub(super) hwnd: u32,
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
    start: (i32, i32),
    rect: (i32, i32, i32, i32),
    limits: Limits,
}

impl Resize {
    /// `None` if the window is not resizable.
    fn start(s: &State, hwnd: u32, x: i32, y: i32) -> Option<Resize> {
        let w = s.windows.get(&hwnd)?;
        if w.style & WS_THICKFRAME == 0 {
            return None;
        }
        let (ox, oy) = if w.style & WS_CHILD != 0 { client_origin(s, w.parent) } else { (0, 0) };
        let (sx, sy) = (x, y);
        let (x, y) = (x - ox, y - oy);
        let (dl, dr, dt, db) = (x - w.x, w.x + w.w - x, y - w.y, w.y + w.h - y);
        let near_x = dl < CORNER || dr <= CORNER;
        let near_y = dt < CORNER || db <= CORNER;
        let (left, right) = (dl < BORDER || (near_y && dl < CORNER), dr <= BORDER || (near_y && dr <= CORNER));
        let (top, bottom) = (dt < BORDER || (near_x && dt < CORNER), db <= BORDER || (near_x && db <= CORNER));
        // The empty area of the menu bar also counts as frame, but it is not an edge.
        (left || right || top || bottom).then_some(Resize {
            hwnd,
            left,
            right,
            top,
            bottom,
            start: (sx, sy),
            rect: (w.x, w.y, w.w, w.h),
            limits: Limits::NONE,
        })
    }

    /// New geometry with the cursor at (x, y); the opposite side stays still even at minimum size.
    pub(super) fn geometry(&self, x: i32, y: i32) -> (i32, i32, i32, i32) {
        let (mut l, mut t, w, h) = self.rect;
        let (dx, dy) = (x - self.start.0, y - self.start.1);
        let (r, b) = (l + w, t + h);
        let (dw, dh) = (if self.left { -dx } else { dx }, if self.top { -dy } else { dy });
        let nw = if self.left || self.right { self.limits.clamp(w + dw, h).0 } else { w };
        let nh = if self.top || self.bottom { self.limits.clamp(w, h + dh).1 } else { h };
        if self.left {
            l = r - nw;
        }
        if self.top {
            t = b - nh;
        }
        (l, t, nw, nh)
    }
}

/// Moves a window by the title bar it draws by itself, the part inside its client area.
fn drag_by_own_title(x: i32, y: i32) -> bool {
    let window = {
        let s = STATE.lock().unwrap();
        match hit(&s, x, y) {
            Hit::Client(h) if s.popup.is_none() && s.capture == 0 => h,
            _ => return false,
        }
    };
    if !super::own_title_at(window, x, y) {
        return false;
    }
    let s = &mut *STATE.lock().unwrap();
    let Some((wx, wy)) = s.windows.get(&window).map(|w| (w.x, w.y)) else { return false };
    activate(s, window);
    s.drag = Some((window, x - wx, y - wy));
    true
}

pub(super) fn on_button(b: u32, down: bool) {
    let (mk, m_down, m_up, m_dbl) = button_msgs(b);
    let (x, y) = (CUR_X.load(Ordering::Relaxed), CUR_Y.load(Ordering::Relaxed));
    if down {
        BUTTONS.fetch_or(mk, Ordering::Relaxed);
    } else {
        BUTTONS.fetch_and(!mk, Ordering::Relaxed);
    }
    let mut pending_init: Option<(u32, u32, u32, usize)> = None;
    if down && b == 0 && drag_by_own_title(x, y) {
        return;
    }
    let mut inside = 0; // the window pressed, which may be inside another with a title bar
    let mut sizing: Option<u32> = None; // window being resized, to be asked for its limits
    let mut toggle: Option<u32> = None; // window to maximize or restore once the lock is released
    {
        let mut s = STATE.lock().unwrap();
        if !down {
            // As on Windows of the era, a single WM_SIZE on release: programs recreate bitmaps on each message,
            // and one per mouse move exhausts the memory of 16-bit games.
            if let Some(r) = s.resize.take() {
                drop(s);
                let (nx, ny, nw, nh) = r.geometry(x, y);
                super::MoveWindow(r.hwnd, nx, ny, nw, nh, 1);
                return;
            }
            if s.drag.take().is_some() || scroll::release(&mut s) {
                return;
            }
            if s.popup.is_some() {
                // press, drag to the item and release chooses it, as well as two separate clicks
                if let Some((level, Some(i))) = popup_at(&s, x, y) {
                    choose(&mut s, level, i);
                }
                return;
            }
            if let Some(t) = mouse_target(&s, x, y) {
                let lp = mouse_lparam(&s, t, x, y);
                let f = mk_flags(&s);
                post(&mut s, t, m_up, f, lp);
            }
            return;
        }
        let mut closed = None; // menu that this click closes
        if s.popup.is_some() {
            if popup_at(&s, x, y).is_some() {
                return; // the item is chosen on release
            }
            closed = s.popup.take().map(|p| (p.owner, p.bar_index));
        }
        // with capture active the click goes straight to the captured window
        if s.capture != 0 {
            if let Some(t) = mouse_target(&s, x, y) {
                let lp = mouse_lparam(&s, t, x, y);
                let f = mk_flags(&s);
                post(&mut s, t, m_down, f, lp);
            }
            return;
        }
        if super::trace() {
            eprintln!("[input] click at ({x},{y}) -> {:x?}; capture={:#x}", hit(&s, x, y), s.capture);
        }
        // a disabled window ignores the mouse: a dialog box of its program is open
        if let Hit::Caption(h) | Hit::Button(h, _) | Hit::Frame(h) | Hit::MenuBar(h, _) = hit(&s, x, y)
            && s.windows.get(&h).is_some_and(|w| !w.enabled)
        {
            return;
        }
        if let Hit::Caption(h) | Hit::Button(h, _) | Hit::Frame(h) | Hit::Client(h) | Hit::Scroll(h, _) = hit(&s, x, y)
        {
            inside = h;
        }
        match hit(&s, x, y) {
            Hit::None => {}
            Hit::Frame(h) => {
                activate(&mut s, h);
                if !s.windows[&h].minimized {
                    s.resize = Resize::start(&s, h, x, y);
                    sizing = s.resize.is_some().then_some(h);
                }
            }
            Hit::Caption(h) => {
                activate(&mut s, h);
                // a double click on the title bar maximizes or restores the window
                let now = now_ms();
                let double = s.last_click.0 == h
                    && s.last_click.1 == b
                    && now.wrapping_sub(s.last_click.2) < 500
                    && (s.last_click.3 - x).abs() < 4
                    && (s.last_click.4 - y).abs() < 4;
                s.last_click = (h, b, now, x, y);
                if s.windows[&h].minimized {
                    if double {
                        post(&mut s, h, WM_SYSCOMMAND, SC_RESTORE, 0);
                    }
                } else if double && s.windows[&h].style & WS_MAXIMIZEBOX != 0 {
                    s.last_click = (0, 0, 0, 0, 0);
                    toggle = Some(h);
                } else if s.windows[&h].restore.is_none() {
                    let w = &s.windows[&h];
                    s.drag = Some((h, x - w.x, y - w.y));
                }
            }
            Hit::Button(h, surface::Button::System) => {
                activate(&mut s, h);
                let now = now_ms();
                let double = s.last_click.0 == h && now.wrapping_sub(s.last_click.2) < 500;
                s.last_click = (h, b, now, x, y);
                if double {
                    post(&mut s, h, WM_SYSCOMMAND, SC_CLOSE, 0);
                } else if closed != Some((h, None)) {
                    open_system(&mut s, h);
                }
            }
            Hit::Button(h, kind) => {
                activate(&mut s, h);
                let zoomed = s.windows[&h].restore.is_some();
                let command = match kind {
                    surface::Button::Minimize => SC_MINIMIZE,
                    _ if zoomed => SC_RESTORE,
                    _ => SC_MAXIMIZE,
                };
                post(&mut s, h, WM_SYSCOMMAND, command, 0);
            }
            Hit::MenuBar(h, i) => {
                activate(&mut s, h);
                if closed != Some((h, Some(i))) {
                    pending_init = open_bar(&mut s, h, i);
                }
            }
            Hit::Scroll(t, bar) => {
                let top = top_of(&s, t);
                if s.windows[&top].enabled {
                    activate(&mut s, top);
                    if b == 0 {
                        scroll::press(&mut s, t, bar, x, y);
                    }
                }
            }
            Hit::Client(t) => {
                let top = top_of(&s, t);
                if !s.windows[&top].enabled {
                    return; // a dialog box is open: only it takes the mouse
                }
                activate(&mut s, top);
                let info = s.windows.get(&t).map(|w| {
                    (
                        w.kind,
                        w.enabled,
                        s.classes.get(&w.class).map_or(w.kind == "listbox", |c| c.raw[0] & CS_DBLCLKS != 0),
                    )
                });
                if let Some((kind, enabled, dbl_ok)) = info {
                    if matches!(kind, "edit" | "button" | "listbox" | "combobox") && enabled || s.focus == 0 {
                        move_focus(&mut s, t);
                    }
                    let now = now_ms();
                    let is_dbl = dbl_ok
                        && s.last_click.0 == t
                        && s.last_click.1 == b
                        && now.wrapping_sub(s.last_click.2) < 500
                        && (s.last_click.3 - x).abs() < 4
                        && (s.last_click.4 - y).abs() < 4;
                    s.last_click = (t, b, now, x, y);
                    if enabled {
                        let lp = mouse_lparam(&s, t, x, y);
                        let f = mk_flags(&s);
                        post(&mut s, t, if is_dbl { m_dbl } else { m_down }, f, lp);
                    }
                }
            }
        }
    }
    mdi::pressed(inside);
    combo::pressed(inside);
    if let Some((h, bar, sub, i)) = pending_init {
        init_menu_msgs(h, bar, sub, i);
    }
    if let Some(h) = toggle {
        super::toggle_maximized(h);
    }
    if let Some(h) = sizing {
        let limits = super::limits(h);
        if let Some(r) = &mut STATE.lock().unwrap().resize {
            r.limits = limits;
        }
    }
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn GetCursorPos(pt: *mut i32) -> i32 {
    unsafe {
        *pt = CUR_X.load(Ordering::Relaxed);
        *pt.add(1) = CUR_Y.load(Ordering::Relaxed);
        1
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn SetCapture(hwnd: u32) -> u32 {
    std::mem::replace(&mut STATE.lock().unwrap().capture, hwnd)
}

#[allow(non_snake_case)]
pub extern "stdcall" fn ReleaseCapture() -> i32 {
    STATE.lock().unwrap().capture = 0;
    1
}

#[cfg(test)]
mod resize_tests {
    use super::{Limits, Resize};

    fn r(left: bool, right: bool, top: bool, bottom: bool) -> Resize {
        Resize { hwnd: 1, left, right, top, bottom, start: (0, 0), rect: (100, 100, 300, 200), limits: Limits::NONE }
    }

    #[test]
    fn bottom_right_corner_only_changes_size() {
        assert_eq!(r(false, true, false, true).geometry(50, 20), (100, 100, 350, 220));
    }

    #[test]
    fn left_edge_moves_origin_and_respects_minimum() {
        assert_eq!(r(true, false, false, false).geometry(-40, 0), (60, 100, 340, 200));
        assert_eq!(r(true, false, false, false).geometry(1000, 0), (280, 100, 120, 200));
    }

    #[test]
    fn the_program_may_limit_the_size() {
        let mut r = r(true, false, false, true);
        r.limits.max = (350, 250);
        assert_eq!(r.geometry(-500, 500), (50, 100, 350, 250));
    }
}
