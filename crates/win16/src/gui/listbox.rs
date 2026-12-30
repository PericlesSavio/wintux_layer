//! List box (`listbox`): items, sorting, multiple columns, selection and drawing.
//! `LB_*` messages with Win32 numbering (0x180..); Win16 is translated in `user/message.rs`.

use super::draw::{self, Buf};
use super::text;
use std::collections::BTreeMap;
use std::sync::Mutex;

pub const LBS_NOTIFY: u32 = 0x1;
pub const LBS_SORT: u32 = 0x2;
pub const LBS_MULTICOLUMN: u32 = 0x200;
pub const WS_HSCROLL: u32 = 0x10_0000;
const SB: i32 = 16; // scroll bar thickness

#[derive(Default)]
struct List {
    items: Vec<(Vec<u8>, u32)>,
    sel: i32,
    /// First visible line (single column) or first visible column (multiple columns).
    top: i32,
    colw: i32,
    face: text::Face,
}

static LISTS: Mutex<BTreeMap<u32, List>> = Mutex::new(BTreeMap::new());

/// The font of the dialog box where the list is.
pub fn set_face(hwnd: u32, face: text::Face) {
    let mut all = LISTS.lock().unwrap();
    all.entry(hwnd).or_insert_with(|| List { sel: -1, ..Default::default() }).face = face;
}

/// Layout: (visible lines per column, usable width/height area, horizontal bar?, vertical?).
fn layout(l: &List, style: u32, w: i32, h: i32) -> (i32, i32, i32, bool, bool) {
    let multi = style & LBS_MULTICOLUMN != 0;
    let inner_w = w - 4;
    let mut inner_h = h - 4;
    let hbar = multi && style & WS_HSCROLL != 0;
    if hbar {
        inner_h -= SB;
    }
    let rows = (inner_h / l.face.line_h()).max(1);
    let vbar = !multi && l.items.len() as i32 > rows;
    (rows, inner_w - if vbar { SB } else { 0 }, inner_h, hbar, vbar)
}

fn cstr(p: u32) -> Vec<u8> {
    if p == 0 {
        return Vec::new();
    }
    unsafe { std::ffi::CStr::from_ptr(p as usize as *const i8) }.to_bytes().to_vec()
}

fn ci_cmp(a: &[u8], b: &[u8]) -> std::cmp::Ordering {
    a.iter().map(u8::to_ascii_lowercase).cmp(b.iter().map(u8::to_ascii_lowercase))
}

fn starts_with_ci(s: &[u8], prefix: &[u8]) -> bool {
    s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn count_cols(l: &List, rows: i32) -> i32 {
    (l.items.len() as i32 + rows - 1) / rows.max(1)
}

/// Scrolls so that item `i` is visible.
fn show_item(l: &mut List, style: u32, rows: i32, view_w: i32, i: i32) {
    if style & LBS_MULTICOLUMN != 0 {
        let cw = l.colw.max(1);
        let vis = (view_w / cw).max(1);
        let col = i / rows;
        if col < l.top {
            l.top = col;
        } else if col >= l.top + vis {
            l.top = col - vis + 1;
        }
    } else if i < l.top {
        l.top = i;
    } else if i >= l.top + rows {
        l.top = i - rows + 1;
    }
}

/// Scrolls back when there is nothing more to show below the last item.
fn show_filled(l: &mut List, style: u32, w: i32, h: i32) {
    if style & LBS_MULTICOLUMN == 0 {
        let rows = layout(l, style, w, h).0;
        l.top = l.top.min(l.items.len() as i32 - rows).max(0);
    }
}

/// Handles an `LB_*` message. `None` if it is not a listbox message.
pub fn message(hwnd: u32, style: u32, w_: i32, h_: i32, msg: u32, wp: u32, lp: u32) -> Option<u32> {
    if !(0x180..=0x1A2).contains(&msg) {
        return None;
    }
    let mut all = LISTS.lock().unwrap();
    let l = all.entry(hwnd).or_insert_with(|| List { sel: -1, ..Default::default() });
    let idx = wp as u16 as i16 as i32; // Win16 passes -1 as 0xFFFF
    let r = match msg {
        0x180 | 0x181 => {
            let item = (cstr(lp), 0);
            let at = if msg == 0x180 {
                if style & LBS_SORT != 0 {
                    l.items
                        .iter()
                        .position(|(t, _)| ci_cmp(t, &item.0) == std::cmp::Ordering::Greater)
                        .unwrap_or(l.items.len())
                } else {
                    l.items.len()
                }
            } else if idx < 0 || idx as usize > l.items.len() {
                l.items.len()
            } else {
                idx as usize
            };
            l.items.insert(at, item);
            if l.sel >= at as i32 {
                l.sel += 1;
            }
            at as u32
        }
        0x182 => {
            if idx >= 0 && (idx as usize) < l.items.len() {
                l.items.remove(idx as usize);
                if l.sel == idx {
                    l.sel = -1;
                } else if l.sel > idx {
                    l.sel -= 1;
                }
            }
            show_filled(l, style, w_, h_);
            l.items.len() as u32
        }
        0x184 => {
            l.items.clear();
            l.sel = -1;
            l.top = 0;
            0
        }
        0x186 => {
            l.sel = if idx >= 0 && (idx as usize) < l.items.len() { idx } else { -1 };
            if l.sel >= 0 {
                let (rows, vw, _, _, _) = layout(l, style, w_, h_);
                show_item(l, style, rows, vw, l.sel);
            }
            if l.sel < 0 && idx >= 0 { u32::MAX } else { 0 }
        }
        0x187 => (l.sel == idx && idx >= 0) as u32,
        0x188 => l.sel as u32,
        0x189 => match l.items.get(idx as usize) {
            Some((t, _)) if lp != 0 => unsafe {
                std::ptr::copy_nonoverlapping(t.as_ptr(), lp as usize as *mut u8, t.len());
                *((lp as usize + t.len()) as *mut u8) = 0;
                t.len() as u32
            },
            _ => u32::MAX,
        },
        0x18A => l.items.get(idx as usize).map_or(u32::MAX, |(t, _)| t.len() as u32),
        0x18B => l.items.len() as u32,
        0x18C | 0x18F | 0x1A2 => {
            let pat = cstr(lp);
            let n = l.items.len();
            let start = if idx < 0 { 0 } else { (idx as usize + 1) % n.max(1) };
            let found = (0..n).map(|k| (start + k) % n).find(|&i| {
                if msg == 0x1A2 { l.items[i].0.eq_ignore_ascii_case(&pat) } else { starts_with_ci(&l.items[i].0, &pat) }
            });
            match found {
                Some(i) => {
                    if msg == 0x18C {
                        l.sel = i as i32;
                        let (rows, vw, _, _, _) = layout(l, style, w_, h_);
                        show_item(l, style, rows, vw, i as i32);
                    }
                    i as u32
                }
                None => u32::MAX,
            }
        }
        0x18E => l.top as u32,
        0x197 => {
            l.top = idx.max(0);
            show_filled(l, style, w_, h_);
            0
        }
        0x195 => {
            l.colw = wp as i32;
            0
        }
        0x199 => l.items.get(idx as usize).map_or(u32::MAX, |(_, d)| *d),
        0x19A => {
            if let Some(it) = l.items.get_mut(idx as usize) {
                it.1 = lp;
                0
            } else {
                u32::MAX
            }
        }
        0x1A0 | 0x193 | 0x194 | 0x192 => 1, // height/extent/tabs: no effect
        _ => 0,
    };
    Some(r)
}

pub fn remove(hwnd: u32) {
    LISTS.lock().unwrap().remove(&hwnd);
}

pub fn selection(hwnd: u32) -> i32 {
    LISTS.lock().unwrap().get(&hwnd).map_or(-1, |l| l.sel)
}

/// Whether the vertical scroll bar is at this place, in a list with one column.
pub fn is_bar(hwnd: u32, w: i32, h: i32, x: i32) -> bool {
    LISTS.lock().unwrap().get(&hwnd).is_some_and(|l| layout(l, 0, w, h).4 && x >= w - 2 - SB)
}

/// Click at client (x, y): selects the item (or scrolls via the bars). Returns whether the selection changed.
pub fn click(hwnd: u32, style: u32, w: i32, h: i32, x: i32, y: i32) -> Option<bool> {
    let mut all = LISTS.lock().unwrap();
    let l = all.entry(hwnd).or_insert_with(|| List { sel: -1, ..Default::default() });
    let multi = style & LBS_MULTICOLUMN != 0;
    let (rows, vw, vh, hbar, vbar) = layout(l, style, w, h);
    if hbar && y >= h - 2 - SB {
        // horizontal bar: arrows at the ends, track = page
        let cw = l.colw.max(1);
        let vis = (vw / cw).max(1);
        let ncols = count_cols(l, rows);
        l.top = if x < 2 + SB {
            l.top - 1
        } else if x >= w - 2 - SB {
            l.top + 1
        } else if x < w / 2 {
            l.top - vis
        } else {
            l.top + vis
        };
        l.top = l.top.clamp(0, (ncols - vis).max(0));
        return Some(false);
    }
    if vbar && x >= w - 2 - SB {
        l.top = if y < 2 + SB {
            l.top - 1
        } else if y >= h - 2 - SB {
            l.top + 1
        } else if y < h / 2 {
            l.top - rows
        } else {
            l.top + rows
        };
        l.top = l.top.clamp(0, (l.items.len() as i32 - rows).max(0));
        return Some(false);
    }
    if x < 2 || y < 2 || y >= 2 + vh || x >= 2 + vw {
        return None;
    }
    let row = (y - 2) / l.face.line_h();
    let i = if multi { (l.top + (x - 2) / l.colw.max(1)) * rows + row } else { l.top + row };
    if i < 0 || i as usize >= l.items.len() {
        return None;
    }
    let changed = l.sel != i;
    l.sel = i;
    Some(changed)
}

/// Draws the list in the control's buffer.
/// `back` and `ink`: the colors that the program chose for it.
pub fn paint(hwnd: u32, style: u32, b: &mut Buf, focused: bool, (back, ink): (u32, u32)) {
    let mut all = LISTS.lock().unwrap();
    let l = all.entry(hwnd).or_insert_with(|| List { sel: -1, ..Default::default() });
    let (w, h) = (b.w, b.h);
    b.fill(0, 0, w, h, back);
    b.sunken(0, 0, w, h);
    let multi = style & LBS_MULTICOLUMN != 0;
    let (rows, vw, vh, hbar, vbar) = layout(l, style, w, h);
    let cw = if multi { l.colw.max(1) } else { vw };
    let rh = l.face.line_h();
    let ncols = count_cols(l, rows);
    for (i, (t, _)) in l.items.iter().enumerate() {
        let i = i as i32;
        let (col, row) = if multi { (i / rows - l.top, i % rows) } else { (0, i - l.top) };
        if col < 0 || row < 0 || row >= rows || (multi && col * cw >= vw) || (!multi && row >= rows) {
            continue;
        }
        let (x, y) = (2 + col * cw, 2 + row * rh);
        let sel = i == l.sel;
        if sel {
            b.fill(x, y, (x + cw).min(2 + vw), y + rh, 0xFF00_0080);
            if focused {
                b.fill(x, y, (x + cw).min(2 + vw), y + 1, draw::DARK);
            }
        }
        // clips the text to the column
        let mut label = t.clone();
        while label.len() > 1 && l.face.width(&label) > cw - 4 {
            label.pop();
        }
        b.text_in(l.face, x + 2, y, &label, if sel { draw::WHITE } else { ink });
    }
    // scroll bars
    let arrow = |b: &mut Buf, l: i32, t: i32, r: i32, bt: i32| {
        b.fill(l, t, r, bt, draw::GRAY);
        b.raised(l, t, r, bt);
    };
    if hbar {
        let y = h - 2 - SB;
        b.fill(2, y, w - 2, y + SB, 0xFFE0_E0E0);
        arrow(b, 2, y, 2 + SB, y + SB);
        arrow(b, w - 2 - SB, y, w - 2, y + SB);
        let cwv = (vw / cw.max(1)).max(1);
        if ncols > cwv {
            let track = w - 4 - 3 * SB;
            let tx = 2 + SB + (track * l.top / ncols).max(0);
            arrow(b, tx, y, tx + (track * cwv / ncols).max(8), y + SB);
        }
    }
    if vbar {
        let x = w - 2 - SB;
        b.fill(x, 2, x + SB, 2 + vh, 0xFFE0_E0E0);
        arrow(b, x, 2, x + SB, 2 + SB);
        arrow(b, x, 2 + vh - SB, x + SB, 2 + vh);
        let n = l.items.len() as i32;
        let track = vh - 3 * SB;
        let ty = 2 + SB + (track * l.top / n).max(0);
        arrow(b, x, ty, x + SB, ty + (track * rows / n).max(8));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    const ADD: u32 = 0x180;
    const INSERT: u32 = 0x181;
    const DELETE: u32 = 0x182;
    const RESET: u32 = 0x184;
    const SETCURSEL: u32 = 0x186;
    const GETCURSEL: u32 = 0x188;
    const GETTEXT: u32 = 0x189;
    const GETCOUNT: u32 = 0x18B;
    const FINDSTRING: u32 = 0x18F;
    const GETITEMDATA: u32 = 0x199;
    const SETITEMDATA: u32 = 0x19A;

    // each test uses its own window handle: the lists live in a global table
    fn send(hwnd: u32, style: u32, msg: u32, wp: u32, text: &str) -> u32 {
        let c = CString::new(text).unwrap();
        message(hwnd, style, 100, 100, msg, wp, if text.is_empty() { 0 } else { c.as_ptr() as usize as u32 }).unwrap()
    }

    fn items(hwnd: u32, style: u32) -> Vec<String> {
        (0..send(hwnd, style, GETCOUNT, 0, ""))
            .map(|i| {
                let mut buf = [0u8; 64];
                let n = message(hwnd, style, 100, 100, GETTEXT, i, buf.as_mut_ptr() as usize as u32).unwrap();
                String::from_utf8_lossy(&buf[..n as usize]).into_owned()
            })
            .collect()
    }

    #[test]
    fn ignores_messages_that_are_not_for_list_boxes() {
        assert_eq!(message(9100, 0, 100, 100, 0x0F, 0, 0), None);
        assert_eq!(message(9100, 0, 100, 100, 0x1A3, 0, 0), None);
    }

    #[test]
    fn adds_in_order_and_inserts_at_a_position() {
        let h = 9101;
        for t in ["one", "two", "three"] {
            send(h, 0, ADD, 0, t);
        }
        assert_eq!(items(h, 0), ["one", "two", "three"]);
        assert_eq!(send(h, 0, INSERT, 1, "new"), 1);
        assert_eq!(items(h, 0), ["one", "new", "two", "three"]);
        // -1 (as Win16 sends it, 0xFFFF) appends
        assert_eq!(send(h, 0, INSERT, 0xFFFF, "last"), 4);
        assert_eq!(items(h, 0).last().map(String::as_str), Some("last"));
        remove(h);
    }

    #[test]
    fn sorted_list_boxes_ignore_case() {
        let h = 9102;
        for t in ["pear", "Apple", "banana", "cherry"] {
            send(h, LBS_SORT, ADD, 0, t);
        }
        assert_eq!(items(h, LBS_SORT), ["Apple", "banana", "cherry", "pear"]);
        remove(h);
    }

    #[test]
    fn selection_follows_inserts_and_deletes() {
        let h = 9103;
        for t in ["a", "b", "c"] {
            send(h, 0, ADD, 0, t);
        }
        assert_eq!(send(h, 0, GETCURSEL, 0, ""), u32::MAX); // nothing selected
        send(h, 0, SETCURSEL, 2, "");
        assert_eq!(selection(h), 2);
        send(h, 0, INSERT, 0, "z"); // pushes the selected item down
        assert_eq!(selection(h), 3);
        send(h, 0, DELETE, 0, ""); // and back up
        assert_eq!(selection(h), 2);
        send(h, 0, DELETE, 2, ""); // deleting the selected item clears the selection
        assert_eq!(selection(h), -1);
        assert_eq!(send(h, 0, SETCURSEL, 50, ""), u32::MAX); // out of range
        remove(h);
    }

    #[test]
    fn finds_by_prefix_and_keeps_item_data() {
        let h = 9104;
        for t in ["alpha", "beta", "betamax"] {
            send(h, 0, ADD, 0, t);
        }
        assert_eq!(send(h, 0, FINDSTRING, 0xFFFF, "BET"), 1);
        assert_eq!(send(h, 0, FINDSTRING, 1, "bet"), 2); // starts after item 1
        assert_eq!(send(h, 0, FINDSTRING, 0xFFFF, "zzz"), u32::MAX);
        send(h, 0, SETITEMDATA, 1, "");
        message(h, 0, 100, 100, SETITEMDATA, 1, 0xCAFE);
        assert_eq!(send(h, 0, GETITEMDATA, 1, ""), 0xCAFE);
        send(h, 0, RESET, 0, "");
        assert_eq!(send(h, 0, GETCOUNT, 0, ""), 0);
        remove(h);
    }

    #[test]
    fn click_selects_the_item_under_the_pointer() {
        let h = 9105;
        for t in ["a", "b", "c", "d"] {
            send(h, 0, ADD, 0, t);
        }
        let y = 2 + text::LINE_H * 2 + text::LINE_H / 2; // middle of the third row
        assert_eq!(click(h, 0, 100, 100, 10, y), Some(true));
        assert_eq!(selection(h), 2);
        assert_eq!(click(h, 0, 100, 100, 10, y), Some(false)); // same item: no change
        remove(h);
    }
}
