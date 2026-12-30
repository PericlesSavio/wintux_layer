//! Frames, positions and sizes of windows.

use super::*;

pub const CAPTION_H: i32 = 19;
pub const BORDER: i32 = 4;

/// Upward offset (px) of the buttons of Win16 double-frame dialogs.
pub(super) const BUTTON_NUDGE: i32 = 6;

/// Width of the frame of a window with a title bar: wide when it can be resized and in dialog boxes, or just a line.
pub fn title_frame(style: u32) -> i32 {
    if style & (WS_THICKFRAME | DS_MODALFRAME) != 0 { BORDER } else { 1 }
}

/// Double frame of a dialog without caption (WS_DLGFRAME): 3 px on each side, outside the client area.
pub fn dlg_frame(style: u32) -> i32 {
    if style & WS_CHILD == 0 && style & WS_CAPTION == 0x40_0000 { 3 } else { 0 }
}

/// Width of the frame of a window without a title bar: double (dialog box), a line (WS_BORDER) or none.
pub fn plain_frame(style: u32) -> i32 {
    match (dlg_frame(style), style & (WS_CHILD | WS_BORDER)) {
        (0, WS_BORDER) => 1,
        (f, _) => f,
    }
}

/// Width of the frame of a child window with the one of a dialog box (WS_DLGFRAME). SimAnt makes room for it around its
/// title.
pub(super) const CHILD_DLG_FRAME: i32 = 4;

/// Width of the frame around a child window of a class of the program: a line (WS_BORDER) or the one of a dialog box. The
/// controls draw their own.
pub(super) fn child_frame(kind: &str, proc_: u32, style: u32) -> i32 {
    const WS_DLGFRAME: u32 = 0x40_0000;
    if !kind.is_empty() || proc_ == 0 || style & WS_CHILD == 0 {
        return 0;
    }
    match style & WS_CAPTION {
        WS_BORDER => 1,
        WS_DLGFRAME => CHILD_DLG_FRAME,
        _ => 0,
    }
}

/// A style whose title bar does not count when the window is a control of the system inside another window.
pub(super) fn style_of_frame(kind: &str, proc_: u32, style: u32) -> u32 {
    if style & WS_CHILD != 0 && !(kind.is_empty() && proc_ != 0) { style & !WS_CAPTION } else { style }
}

/// The style of a new window: one that is not inside another nor a popup always has a title bar, asked for or not.
pub fn style_with_title(style: u32) -> u32 {
    if style & (WS_CHILD | WS_POPUP) == 0 { style | WS_CAPTION } else { style }
}

/// The window of a screen saver, which covers the screen, as one with a title bar around the same picture, in the middle of
/// the free area: style, position and size.
pub(super) fn in_window(style: u32, x: i32, y: i32, w: i32, h: i32) -> (u32, i32, i32, i32, i32) {
    let screen = SCREEN.load(std::sync::atomic::Ordering::Relaxed);
    if style & WS_CHILD != 0 || w < (screen >> 16) as i32 || h < (screen & 0xFFFF) as i32 {
        return (style, x, y, w, h);
    }
    let style = style & !WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let (cw, ch) = client_size(style, false, w, h);
    let (w, h) = (2 * w - cw, 2 * h - ch);
    let area = work_area();
    let middle = |from: i32, to: i32, size: i32| from + ((to - from - size) / 2).max(0);
    (style, middle(area.0, area.2, w), middle(area.1, area.3, h), w, h)
}

/// Size of the client area of a window `w`x`h` on the outside.
pub(super) fn client_size(style: u32, has_menu: bool, w: i32, h: i32) -> (i32, i32) {
    let (cw, ch) = if style & WS_CAPTION == WS_CAPTION {
        (w - 2 * title_frame(style), h - CAPTION_H - 2 * title_frame(style) - if has_menu { MENU_H } else { 0 })
    } else {
        let f = plain_frame(style);
        (w - 2 * f, h - 2 * f)
    };
    (cw.max(0), ch.max(0))
}

pub(super) const MENU_H: i32 = 19;

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn GetClientRect(hwnd: u32, rect: *mut i32) -> i32 {
    unsafe {
        if hwnd == 1 {
            *rect = 0;
            *rect.add(1) = 0;
            *rect.add(2) = desktop_w() as i32;
            *rect.add(3) = desktop_h() as i32;
            return 1;
        }
        match with_buf(hwnd, |_, w, h| (w, h)) {
            Some((w, h)) => {
                *rect = 0;
                *rect.add(1) = 0;
                *rect.add(2) = w;
                *rect.add(3) = h;
                1
            }
            None => 0,
        }
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn MoveWindow(hwnd: u32, x: i32, y: i32, w: i32, h: i32, _repaint: i32) -> i32 {
    move_window_kind(hwnd, x, y, w, h, 0)
}

pub(super) const SIZE_RESTORED: u32 = 0;
pub(super) const SIZE_MAXIMIZED: u32 = 2;

/// Maximizes a window (it fills the desktop) or puts it back where it was. The program gets WM_SIZE with
/// SIZE_MAXIMIZED or SIZE_RESTORED. Does nothing when the window is already in that state.
pub fn set_maximized(hwnd: u32, on: bool) {
    let inside = {
        let s = STATE.lock().unwrap();
        s.windows.get(&hwnd).filter(|w| surface::is_framed_child(w)).map(|w| mdi::full_size(&s, w))
    };
    let full = inside.unwrap_or_else(|| if on { limits(hwnd).maximized } else { (0, 0, 0, 0) });
    let target = {
        let mut s = STATE.lock().unwrap();
        let Some(w) = s.windows.get_mut(&hwnd) else { return };
        if on == w.restore.is_some() || (on && w.style & WS_CHILD != 0 && inside.is_none()) {
            return;
        }
        if on {
            w.restore = Some((w.x, w.y, w.w, w.h));
            full
        } else {
            w.restore.take().unwrap()
        }
    };
    move_window_kind(hwnd, target.0, target.1, target.2, target.3, if on { SIZE_MAXIMIZED } else { SIZE_RESTORED });
    // SimCity places its maximized map below its tool bars when it gets this one; those of an MDI client are placed there
    let is_plain = |s: &State| {
        let parent = s.windows.get(&hwnd).map_or(0, |w| w.parent);
        s.windows.get(&parent).is_some_and(|p| p.kind != "mdiclient")
    };
    if inside.is_some() && is_plain(&STATE.lock().unwrap()) {
        send(hwnd, WM_CHILDACTIVATE, 0, 0);
    }
    touch();
}

/// Sizes the program accepts for a window.
#[derive(Clone, Copy)]
pub(super) struct Limits {
    maximized: (i32, i32, i32, i32),
    pub(super) min: (i32, i32),
    pub(super) max: (i32, i32),
}

impl Limits {
    pub(super) const NONE: Limits =
        Limits { maximized: (0, 0, 0, 0), min: (mouse::MIN_W, mouse::MIN_H), max: (i32::MAX, i32::MAX) };

    pub(super) fn clamp(&self, w: i32, h: i32) -> (i32, i32) {
        (w.min(self.max.0).max(self.min.0), h.min(self.max.1).max(self.min.1))
    }
}

/// Asks the program with WM_GETMINMAXINFO, whose answer may be smaller than the screen: some programs only have room
/// for that much.
pub(super) fn limits(hwnd: u32) -> Limits {
    const FREE: i32 = 0x7FFF;
    let (x, y, w, h) = work_area();
    // reserved, maximized size, maximized position, smallest and largest size when resizing
    let mut m = [0, 0, w, h, x, y, mouse::MIN_W, mouse::MIN_H, FREE, FREE];
    send(hwnd, WM_GETMINMAXINFO, 0, m.as_mut_ptr() as usize as u32);
    let free = |v: i32| if v <= 0 || v == FREE { i32::MAX } else { v };
    let max = (free(m[8]), free(m[9]));
    Limits {
        maximized: (m[4], m[5], m[2].min(max.0), m[3].min(max.1)),
        min: (m[6].max(mouse::MIN_W), m[7].max(mouse::MIN_H)),
        max,
    }
}

/// Part of the screen free of panels, for maximized windows: (x, y, width, height).
pub(super) static WORK_AREA: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);

pub fn set_work_area(r: (i32, i32, i32, i32)) {
    *WORK_AREA.lock().unwrap() = Some(r);
}

pub fn work_area() -> (i32, i32, i32, i32) {
    WORK_AREA.lock().unwrap().unwrap_or((0, 0, desktop_w() as i32, desktop_h() as i32))
}

/// Minimizes a window or brings it back.
pub fn set_minimized(hwnd: u32, on: bool) {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        w.minimized = on;
    }
    touch();
}

pub fn toggle_maximized(hwnd: u32) {
    let state = STATE.lock().unwrap().windows.get(&hwnd).map(|w| (w.restore.is_none(), w.style & WS_MAXIMIZEBOX != 0));
    match state {
        Some((true, false)) | None => {} // no button for the user to maximize it
        Some((on, _)) => set_maximized(hwnd, on),
    }
}

/// MoveWindow, telling the program how the size changed (`size_kind` is the WM_SIZE wParam).
pub(super) fn move_window_kind(hwnd: u32, x: i32, y: i32, w: i32, h: i32, size_kind: u32) -> i32 {
    let before = STATE.lock().unwrap().windows.get(&hwnd).filter(|w| w.proc_ != 0).map(|w| (w.x, w.y, w.w, w.h));
    // WINDOWPOS of 16 bits: the window, the one it goes after, place, size, and what does not change. Before the change, while the
    // window still has the old size, the program may choose other values.
    let mut pos = [hwnd as i16, 0, x as i16, y as i16, w as i16, h as i16, 0];
    let told = before.is_some_and(|b| b != (x, y, w, h));
    if let Some(b) = before.filter(|_| told) {
        const SWP_NOZORDER_NOACTIVATE: i16 = 0x14;
        pos[6] = SWP_NOZORDER_NOACTIVATE | ((b.2, b.3) == (w, h)) as i16 | (((b.0, b.1) == (x, y)) as i16) << 1;
        send(hwnd, WM_WINDOWPOSCHANGING, 0, pos.as_mut_ptr() as usize as u32);
    }
    let [_, _, x, y, w, h, _] = pos.map(i32::from);
    let changed = |mut pos: [i16; 7]| {
        if told {
            send(hwnd, WM_WINDOWPOSCHANGED, 0, pos.as_mut_ptr() as usize as u32);
        }
    };
    let (cw, ch);
    {
        let mut s = STATE.lock().unwrap();
        let nudge = {
            // buttons of Win16 double-frame dialogs (e.g. OK/Go Back in Civilization) move up
            // BUTTON_NUDGE px from what the program requests (adjustment requested by the user)
            let w0 = s.windows.get(&hwnd);
            let parent_framed = w0.is_some_and(|c| {
                c.kind == "button"
                    && c.style & WS_CHILD != 0
                    && s.windows.get(&c.parent).is_some_and(|p| p.is16 && dlg_frame(p.style) > 0)
            });
            if parent_framed { BUTTON_NUDGE } else { 0 }
        };
        let Some(win) = s.windows.get_mut(&hwnd) else { return 0 };
        win.x = x;
        win.y = y - nudge;
        win.w = w;
        win.h = h;
        let (inner_w, inner_h) = client_size(style_of_frame(win.kind, win.proc_, win.style), win.menu != 0, w, h);
        let (horizontal, vertical) = scroll::bars(win);
        let line = 2 * child_frame(win.kind, win.proc_, win.style);
        cw = (inner_w - line - if vertical { scroll::SIZE } else { 0 }).max(0);
        ch = (inner_h - line - if horizontal { scroll::SIZE } else { 0 }).max(0);
        if size_kind == SIZE_RESTORED && (cw, ch) == (win.cw, win.ch) {
            // programs that place a window when they are told its size would never end
            drop(s);
            touch();
            changed(pos);
            return 1;
        }
        win.cw = cw;
        win.ch = ch;
        win.size_untold = false;
        let empty = if win.style & WS_CHILD != 0 && !surface::has_caption(win) { TRANSPARENT } else { 0xFFFF_FFFF };
        win.buf = vec![empty; (cw * ch) as usize];
        win.need_paint = true;
        win.need_erase = true;
    }
    changed(pos);
    send(hwnd, WM_SIZE, size_kind, (cw as u32 & 0xFFFF) | ((ch as u32) << 16));
    1
}

/// Origin (in screen coordinates) of the client area of `hwnd`.
pub(super) fn client_origin(s: &State, hwnd: u32) -> (i32, i32) {
    let Some(w) = s.windows.get(&hwnd) else { return (0, 0) };
    if w.style & WS_CHILD != 0 {
        let (px, py) = client_origin(s, w.parent);
        if surface::has_caption(w) {
            let ((x, y, ..), (dx, dy)) = (surface::child_rect(s, hwnd, w), surface::client_offset(w));
            return (px + x + dx, py + y + dy);
        }
        let line = child_frame(w.kind, w.proc_, w.style);
        (px + w.x + line, py + w.y + line)
    } else {
        let (dx, dy) = surface::client_offset(w);
        (w.x + dx, w.y + dy)
    }
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn GetWindowRect(hwnd: u32, r: *mut i32) -> i32 {
    unsafe {
        if hwnd == 1 {
            // desktop
            *r = 0;
            *r.add(1) = 0;
            *r.add(2) = desktop_w() as i32;
            *r.add(3) = desktop_h() as i32;
            return 1;
        }
        let s = STATE.lock().unwrap();
        let Some(w) = s.windows.get(&hwnd) else { return 0 };
        let (x, y) = if w.style & WS_CHILD != 0 { client_origin(&s, w.parent) } else { (0, 0) };
        *r = x + w.x;
        *r.add(1) = y + w.y;
        *r.add(2) = x + w.x + w.w;
        *r.add(3) = y + w.y + w.h;
        1
    }
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn ScreenToClient(hwnd: u32, pt: *mut i32) -> i32 {
    unsafe {
        let (ox, oy) = client_origin(&STATE.lock().unwrap(), hwnd);
        *pt -= ox;
        *pt.add(1) -= oy;
        1
    }
}

pub fn is_minimized(hwnd: u32) -> bool {
    STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.minimized)
}

pub fn is_maximized(hwnd: u32) -> bool {
    STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.restore.is_some())
}

/// Screen coordinates of the client area's top left corner.
pub fn client_position(hwnd: u32) -> (i32, i32) {
    client_origin(&STATE.lock().unwrap(), hwnd)
}

/// Position (in the parent) and size of a window.
pub fn placement(hwnd: u32) -> Option<(i32, i32, i32, i32)> {
    STATE.lock().unwrap().windows.get(&hwnd).map(|w| (w.x, w.y, w.w, w.h))
}
