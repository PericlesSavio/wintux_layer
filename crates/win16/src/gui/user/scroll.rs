//! Scroll bars: those of a window (WS_HSCROLL, WS_VSCROLL) and the control. They tell the program what the user asks for;
//! it is the program that moves the thumb, with SetScrollPos.

use super::*;

pub const WS_VSCROLL: u32 = 0x0020_0000;
pub const WS_HSCROLL: u32 = 0x0010_0000;
/// Which bar: the horizontal and the vertical one of a window, or the control itself.
pub const SB_HORZ: usize = 0;
pub const SB_VERT: usize = 1;
pub const SB_CTL: usize = 2;
/// Thickness of a bar, and length of its arrows and thumb.
pub const SIZE: i32 = 16;

const SB_THUMBPOSITION: u32 = 4;
const SB_THUMBTRACK: u32 = 5;
const SB_ENDSCROLL: u32 = 8;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Range {
    pub pos: i32,
    pub min: i32,
    pub max: i32,
}

impl Range {
    pub const NEW: Range = Range { pos: 0, min: 0, max: 100 };
}

/// What the mouse button holds.
#[derive(Clone, Copy)]
pub(in super::super) struct Held {
    pub hwnd: u32,
    bar: usize,
    part: u32,
    /// Distance from the start of the thumb to the pointer, and the last position told.
    grip: i32,
    told: i32,
    next: u32,
}

/// Bars (horizontal, vertical) in the frame of a window of the program.
pub(super) fn bars(w: &Window) -> (bool, bool) {
    let has = |style: u32, bar: usize| w.style & style != 0 && w.proc_ != 0 && w.scroll[bar].min != w.scroll[bar].max;
    (has(WS_HSCROLL, SB_HORZ), has(WS_VSCROLL, SB_VERT))
}

/// Rectangle of a bar relative to the client area (to the control itself for SB_CTL), and whether it is vertical.
pub(super) fn rect(w: &Window, bar: usize) -> ([i32; 4], bool) {
    match bar {
        SB_HORZ => ([0, w.ch, w.cw, w.ch + SIZE], false),
        SB_VERT => ([w.cw, 0, w.cw + SIZE, w.ch], true),
        _ => ([0, 0, w.cw, w.ch], w.style & 1 != 0),
    }
}

/// Bar at a point relative to the client area.
pub(super) fn at(w: &Window, x: i32, y: i32) -> Option<usize> {
    let inside = |bar| {
        let ([l, t, r, b], _) = rect(w, bar);
        x >= l && x < r && y >= t && y < b
    };
    if w.kind == "scrollbar" {
        return Some(SB_CTL);
    }
    let (h, v) = bars(w);
    if h && inside(SB_HORZ) { Some(SB_HORZ) } else { (v && inside(SB_VERT)).then_some(SB_VERT) }
}

/// Start of the thumb along a bar of length `len`.
fn thumb(r: &Range, len: i32) -> Option<i32> {
    let room = len - 3 * SIZE;
    if r.max <= r.min || room < 0 {
        return None;
    }
    Some(SIZE + ((r.pos - r.min) as i64 * room as i64 / (r.max - r.min) as i64) as i32)
}

fn position_at(r: &Range, len: i32, start: i32) -> i32 {
    let room = (len - 3 * SIZE).max(1);
    let at = (start - SIZE).clamp(0, room) as i64;
    r.min + ((at * (r.max - r.min) as i64 + room as i64 / 2) / room as i64) as i32
}

/// Part of the bar at `p`: 0 and 1 are the arrows, 2 and 3 the sides of the thumb and 5 the thumb.
fn part(r: &Range, len: i32, p: i32) -> u32 {
    let arrow = SIZE.min(len / 2);
    match thumb(r, len) {
        _ if p < arrow => 0,
        _ if p >= len - arrow => 1,
        Some(t) if p < t => 2,
        Some(t) if p < t + SIZE => SB_THUMBTRACK,
        _ => 3,
    }
}

pub(super) fn draw(b: &mut Buf, x: i32, y: i32, w: &Window, bar: usize) {
    let ([l, t, r, bot], vertical) = rect(w, bar);
    let (l, t, r, bot) = (l + x, t + y, r + x, bot + y);
    let len = if vertical { bot - t } else { r - l };
    b.fill(l, t, r, bot, 0xFFE0_E0E0);
    b.frame(l, t, r, bot, draw::BLACK, draw::BLACK);
    let mut button = |from: i32, arrow: Option<bool>| {
        let [bl, bt, br, bb] =
            if vertical { [l, t + from, r, t + from + SIZE] } else { [l + from, t, l + from + SIZE, bot] };
        b.fill(bl, bt, br, bb, draw::GRAY);
        b.frame(bl, bt, br, bb, draw::BLACK, draw::BLACK);
        b.frame(bl + 1, bt + 1, br - 1, bb - 1, draw::WHITE, draw::DARK);
        let Some(back) = arrow else { return };
        let (cx, cy) = ((bl + br) / 2, (bt + bb) / 2);
        for i in 0..4 {
            let half = if back { i } else { 3 - i };
            if vertical {
                b.fill(cx - 1 - half, cy - 2 + i, cx + half, cy - 1 + i, draw::BLACK);
            } else {
                b.fill(cx - 2 + i, cy - 1 - half, cx - 1 + i, cy + half, draw::BLACK);
            }
        }
    };
    button(0, Some(true));
    button(len - SIZE, Some(false));
    if let Some(at) = thumb(&w.scroll[bar], len) {
        button(at, None);
    }
}

/// Bars of a window whose client area starts at (x, y).
pub(super) fn draw_all(b: &mut Buf, x: i32, y: i32, w: &Window) {
    let (h, v) = bars(w);
    if h {
        draw(b, x, y, w, SB_HORZ);
    }
    if v {
        draw(b, x, y, w, SB_VERT);
    }
    if h && v {
        b.fill(x + w.cw, y + w.ch, x + w.cw + SIZE, y + w.ch + SIZE, draw::GRAY);
    }
}

fn notify(s: &mut State, hwnd: u32, bar: usize, code: u32, pos: i32) {
    let Some(w) = s.windows.get(&hwnd) else { return };
    let vertical = rect(w, bar).1;
    let (to, control) = if bar == SB_CTL { (w.parent, hwnd) } else { (hwnd, 0) };
    let message = if vertical { 0x115 } else { 0x114 }; // WM_VSCROLL, WM_HSCROLL
    s.queue.push_back(Msg { hwnd: to, message, wparam: code | (pos as u32 & 0xFFFF) << 16, lparam: control });
}

/// Position of the pointer along the bar, and the length of the bar.
fn along(s: &State, hwnd: u32, bar: usize, x: i32, y: i32) -> (i32, i32) {
    let Some(w) = s.windows.get(&hwnd) else { return (0, 0) };
    let ((ox, oy), ([l, t, r, b], vertical)) = (client_origin(s, hwnd), rect(w, bar));
    if vertical { (y - oy - t, b - t) } else { (x - ox - l, r - l) }
}

pub(super) fn press(s: &mut State, hwnd: u32, bar: usize, x: i32, y: i32) {
    let (p, len) = along(s, hwnd, bar, x, y);
    let Some(w) = s.windows.get(&hwnd).filter(|w| w.enabled) else { return };
    let range = w.scroll[bar];
    let part = part(&range, len, p);
    let grip = p - thumb(&range, len).unwrap_or(0);
    s.scrolling = Some(Held { hwnd, bar, part, grip, told: range.pos, next: now_ms() + 300 });
    if part != SB_THUMBTRACK {
        notify(s, hwnd, bar, part, 0);
    }
}

/// The thumb follows the pointer. Returns whether a bar is held.
pub(super) fn drag(s: &mut State, x: i32, y: i32) -> bool {
    let Some(mut held) = s.scrolling else { return false };
    if held.part == SB_THUMBTRACK {
        let (p, len) = along(s, held.hwnd, held.bar, x, y);
        if let Some(w) = s.windows.get_mut(&held.hwnd) {
            let pos = position_at(&w.scroll[held.bar], len, p - held.grip);
            if pos != held.told {
                held.told = pos;
                s.scrolling = Some(held);
                notify(s, held.hwnd, held.bar, SB_THUMBTRACK, pos);
            }
        }
    }
    true
}

pub(super) fn release(s: &mut State) -> bool {
    let Some(held) = s.scrolling.take() else { return false };
    if held.part == SB_THUMBTRACK {
        notify(s, held.hwnd, held.bar, SB_THUMBPOSITION, held.told);
    }
    notify(s, held.hwnd, held.bar, SB_ENDSCROLL, 0);
    true
}

/// An arrow or a side of the thumb held down repeats, once the program has seen the previous message.
pub(super) fn repeat(s: &mut State, x: i32, y: i32) {
    let Some(mut held) = s.scrolling else { return };
    let now = now_ms();
    if held.part == SB_THUMBTRACK || now.wrapping_sub(held.next) >= 0x8000_0000 {
        return;
    }
    if s.queue.iter().any(|m| matches!(m.message, 0x114 | 0x115)) {
        return;
    }
    let (p, len) = along(s, held.hwnd, held.bar, x, y);
    let Some(range) = s.windows.get(&held.hwnd).map(|w| w.scroll[held.bar]) else { return };
    if part(&range, len, p) == held.part {
        held.next = now + 50;
        s.scrolling = Some(held);
        notify(s, held.hwnd, held.bar, held.part, 0);
    }
}

pub fn range(hwnd: u32, bar: usize) -> Option<Range> {
    STATE.lock().unwrap().windows.get(&hwnd).and_then(|w| w.scroll.get(bar).copied())
}

/// SetScrollPos: returns the previous position.
pub fn set_pos(hwnd: u32, bar: usize, pos: i32) -> i32 {
    let mut s = STATE.lock().unwrap();
    let Some(r) = s.windows.get_mut(&hwnd).and_then(|w| w.scroll.get_mut(bar)) else { return 0 };
    let old = std::mem::replace(&mut r.pos, pos.clamp(r.min, r.max.max(r.min)));
    drop(s);
    touch();
    old
}

/// SetScrollRange: a bar with an empty range disappears, and the client area takes its place.
pub fn set_range(hwnd: u32, bar: usize, min: i32, max: i32) {
    let resized = {
        let mut s = STATE.lock().unwrap();
        let Some(w) = s.windows.get_mut(&hwnd).filter(|_| bar <= SB_CTL) else { return };
        let before = bars(w);
        let pos = w.scroll[bar].pos.clamp(min, max.max(min));
        w.scroll[bar] = Range { pos, min, max };
        (bars(w) != before).then_some((w.x, w.y, w.w, w.h))
    };
    touch();
    if let Some((x, y, w, h)) = resized {
        MoveWindow(hwnd, x, y, w, h, 1);
    }
}

/// ShowScrollBar: the bars of a window appear or go away with their styles; a control is shown or hidden.
pub fn show(hwnd: u32, bar: usize, on: bool) {
    const SB_BOTH: usize = 3;
    if bar == SB_CTL {
        ShowWindow(hwnd, if on { 8 } else { 0 });
        return;
    }
    let style = match bar {
        SB_HORZ => WS_HSCROLL,
        SB_VERT => WS_VSCROLL,
        SB_BOTH => WS_HSCROLL | WS_VSCROLL,
        _ => return,
    };
    let resized = {
        let mut s = STATE.lock().unwrap();
        let Some(w) = s.windows.get_mut(&hwnd) else { return };
        let before = bars(w);
        w.style = if on { w.style | style } else { w.style & !style };
        (bars(w) != before).then_some((w.x, w.y, w.w, w.h))
    };
    touch();
    if let Some((x, y, w, h)) = resized {
        MoveWindow(hwnd, x, y, w, h, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_and_positions_of_a_bar() {
        let r = Range { pos: 50, min: 0, max: 100 };
        // 148 long: 100 for the thumb to move, which starts at 66
        assert_eq!(thumb(&r, 148), Some(66));
        let parts: Vec<u32> = [3, 30, 70, 100, 140].iter().map(|&p| part(&r, 148, p)).collect();
        assert_eq!(parts, [0, 2, SB_THUMBTRACK, 3, 1]);
        assert_eq!([0, 66, 500].map(|p| position_at(&r, 148, p)), [0, 50, 100]);
        assert_eq!(thumb(&Range { pos: 0, min: 0, max: 0 }, 148), None);
    }
}
