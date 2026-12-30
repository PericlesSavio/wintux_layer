//! Boxes of text with many lines (ES_MULTILINE). The first line shown is the position of the vertical bar, which is kept
//! even when the box has no bar. What the user types goes to the end of the text.

use super::*;
use crate::gui::draw::Buf;

const ES_MULTILINE: u32 = 4;
const ES_CENTER: u32 = 1;
const ES_RIGHT: u32 = 2;
const ES_AUTOHSCROLL: u32 = 0x80;
const ES_READONLY: u32 = 0x800;
const WS_BORDER: u32 = 0x0080_0000;
const BAR: usize = 1;

pub(super) fn has_lines(style: u32) -> bool {
    style & ES_MULTILINE != 0
}

pub(super) fn is_read_only(style: u32) -> bool {
    style & ES_READONLY != 0
}

/// Where each line starts and ends in a text. `max` is the width where they break, at a space when there is one.
fn lines(text: &[u8], max: Option<i32>, width: impl Fn(&[u8]) -> i32) -> Vec<(usize, usize)> {
    let mut all = Vec::new();
    let mut start = 0;
    loop {
        let found = text[start..].iter().position(|c| *c == b'\n').map(|n| start + n);
        let end = found.unwrap_or(text.len());
        let end = if found.is_some() && end > start && text[end - 1] == b'\r' { end - 1 } else { end };
        while let Some(max) = max.filter(|max| width(&text[start..end]) > *max) {
            let fits = (start + 1..end).take_while(|&n| width(&text[start..n]) <= max).last().unwrap_or(start + 1);
            // the space where it breaks stays at the end of the line
            let next = match text[start..(fits + 1).min(end)].iter().rposition(|c| *c == b' ') {
                Some(space) => start + space + 1,
                None => fits,
            };
            all.push((start, next));
            start = next;
            while text.get(start) == Some(&b' ') && start < end {
                start += 1;
            }
        }
        // nothing is left when the last piece took it all
        if start < end || all.last().is_none_or(|x| x.1 != end) {
            all.push((start, end));
        }
        match found {
            Some(at) => start = at + 1,
            None => return all,
        }
    }
}

/// A box as it is now.
struct View {
    text: Vec<u8>,
    lines: Vec<(usize, usize)>,
    face: text::Face,
    style: u32,
    /// Around the text.
    margin: i32,
    /// How many lines can be seen.
    room: i32,
    top: i32,
}

fn view(hwnd: u32) -> Option<View> {
    let face = face_of(hwnd);
    let s = STATE.lock().unwrap();
    let w = s.windows.get(&hwnd)?;
    let margin = if w.style & WS_BORDER != 0 { 4 } else { 0 };
    let text = text::to_ansi(&w.title);
    let max = (w.style & (ES_AUTOHSCROLL | scroll::WS_HSCROLL) == 0).then_some((w.cw - margin * 2).max(1));
    let lines = lines(&text, max, |s| face.width(s));
    let room = ((w.ch - margin) / face.line_h()).max(1);
    let top = w.scroll[BAR].pos.clamp(0, lines.len() as i32 - 1);
    Some(View { text, lines, face, style: w.style, margin, room, top })
}

/// Puts a line at the top, as far as the text goes. Without a bar the last line may go up to the top, as in Windows.
fn show_from(hwnd: u32, line: i32) {
    let Some(v) = view(hwnd) else { return };
    let count = v.lines.len() as i32;
    let has_bar = v.style & scroll::WS_VSCROLL != 0;
    let most = if has_bar { (count - v.room).max(0) } else { count - 1 };
    let now = scroll::range(hwnd, BAR);
    if now.is_none_or(|r| (r.min, r.max) != (0, most)) {
        scroll::set_range(hwnd, BAR, 0, most);
    }
    scroll::set_pos(hwnd, BAR, line);
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        w.need_paint = true;
    }
    touch();
}

/// After the text or the size changed.
pub(super) fn settle(hwnd: u32) {
    if let Some(v) = view(hwnd) {
        show_from(hwnd, v.top);
    }
}

/// The end of the text comes into view, for what is being typed.
pub(super) fn follow(hwnd: u32) {
    if let Some(v) = view(hwnd) {
        show_from(hwnd, v.top.max(v.lines.len() as i32 - v.room));
    }
}

pub const EM_GETSEL: u32 = 0xB0;
pub const EM_REPLACESEL: u32 = 0xC2;

/// EM_SETSEL(start, end): an end of -1 is the end of the text.
pub(super) fn select(hwnd: u32, start: u32, end: u32) {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        let len = w.title.chars().count();
        let place = |at: u32| (at as usize).min(len) as u16;
        let (a, b) = (place(start), place(end));
        w.selection = Some((a.min(b), a.max(b)));
    }
}

/// EM_GETSEL: the start in the low word, the end in the high one. Without a selection, the cursor is at the end.
pub(super) fn selection(hwnd: u32) -> u32 {
    STATE.lock().unwrap().windows.get(&hwnd).map_or(0, |w| {
        let len = w.title.chars().count() as u16;
        let (start, end) = w.selection.unwrap_or(if w.state & EDIT_ALL_SELECTED != 0 { (0, len) } else { (len, len) });
        start as u32 | (end as u32) << 16
    })
}

/// EM_REPLACESEL: the cursor stays after the new text. Programs made with Delphi fill their boxes line by line this way,
/// and check where the cursor stopped.
pub(super) fn replace(hwnd: u32, new: &str) {
    let now = selection(hwnd);
    let (start, end) = ((now & 0xFFFF) as usize, (now >> 16) as usize);
    let has_lines = {
        let mut s = STATE.lock().unwrap();
        let Some(w) = s.windows.get_mut(&hwnd) else { return };
        let old: Vec<char> = w.title.chars().collect();
        w.title = old[..start].iter().copied().chain(new.chars()).chain(old[end..].iter().copied()).collect();
        let cursor = (start + new.chars().count()) as u16;
        w.selection = Some((cursor, cursor));
        w.state &= !EDIT_ALL_SELECTED;
        w.need_paint = true;
        has_lines(w.style)
    };
    if has_lines {
        settle(hwnd);
    }
    touch();
}

/// The messages of these boxes; `None` for the ones that are the same in a box with a single line.
pub(super) fn message(hwnd: u32, msg: u32, w: u32, l: u32) -> Option<u32> {
    const NOT_FOUND: u32 = u32::MAX;
    match msg {
        WM_SETTEXT | WM_SIZE => {
            let answer = DefWindowProcA(hwnd, msg, w, l);
            if msg == WM_SETTEXT {
                show_from(hwnd, 0)
            } else {
                settle(hwnd)
            }
            return Some(answer);
        }
        // EM_SCROLL uses the same codes as the bar
        0xB5 | WM_VSCROLL => {
            let v = view(hwnd)?;
            let line = match w & 0xFFFF {
                0 => v.top - 1,
                1 => v.top + 1,
                2 => v.top - v.room,
                3 => v.top + v.room,
                4 | 5 => (w >> 16) as i32,
                _ => return Some(0),
            };
            show_from(hwnd, line);
            return Some(1);
        }
        _ => {}
    }
    let v = view(hwnd)?;
    let line_of = |at: u32| match at as i16 {
        -1 => v.lines.len() - 1,
        _ => v.lines.iter().rposition(|x| x.0 <= at as usize).unwrap_or(0),
    };
    Some(match msg {
        // EM_LINESCROLL(columns, lines)
        0xB6 => {
            show_from(hwnd, v.top + l as i32);
            1
        }
        0xBA => v.lines.len() as u32, // EM_GETLINECOUNT
        // EM_LINEINDEX(line, or -1 for the one of the cursor)
        0xBB if w as i16 == -1 => v.lines.last()?.0 as u32,
        0xBB => v.lines.get(w as usize).map_or(NOT_FOUND, |x| x.0 as u32),
        // EM_LINELENGTH(any of its letters)
        0xC1 => {
            let (from, to) = v.lines[line_of(w)];
            (to - from) as u32
        }
        // EM_GETLINE(line, buffer that starts with its size)
        0xC4 => {
            let &(from, to) = v.lines.get(w as usize).filter(|_| l != 0)?;
            // SAFETY: the program gives the size in the first word of its buffer.
            unsafe {
                let size = (l as usize as *const u16).read_unaligned() as usize;
                let n = (to - from).min(size);
                std::ptr::copy_nonoverlapping(v.text[from..].as_ptr(), l as usize as *mut u8, n);
                n as u32
            }
        }
        0xC9 => line_of(w) as u32, // EM_LINEFROMCHAR
        0xCE => v.top as u32,      // EM_GETFIRSTVISIBLELINE
        _ => return None,
    })
}

pub(super) fn paint(hwnd: u32, all_selected: bool, focused: bool, (back, ink): (u32, u32)) {
    let Some(v) = view(hwnd) else { return };
    let line_h = v.face.line_h();
    with_buf(hwnd, |px, w, h| {
        let mut b = Buf { px, w, h };
        b.fill(0, 0, w, h, back);
        let (mut end, mut y) = ((v.margin, v.margin / 2), v.margin / 2);
        for &(from, to) in v.lines.iter().skip(v.top as usize) {
            // a line that does not fit whole is not shown
            if y + line_h > h && y > v.margin {
                break;
            }
            let line = &v.text[from..to];
            let line_w = v.face.width(line);
            let x = match v.style & 3 {
                ES_CENTER => (w - line_w) / 2,
                ES_RIGHT => w - v.margin - line_w,
                _ => v.margin,
            };
            if all_selected {
                b.fill(x, y, x + line_w, y + line_h, 0xFF00_0080);
            }
            b.text_in(v.face, x, y, line, if all_selected { draw::WHITE } else { ink });
            end = (x + line_w, y);
            y += line_h;
        }
        if v.margin > 0 {
            b.sunken(0, 0, w, h);
        }
        if focused && !all_selected && !is_read_only(v.style) {
            b.fill(end.0, end.1, end.0 + 1, end.1 + line_h, draw::BLACK);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn broken(text: &str, max: Option<i32>) -> Vec<&str> {
        lines(text.as_bytes(), max, |s| s.len() as i32).into_iter().map(|(a, b)| &text[a..b]).collect()
    }

    #[test]
    fn a_text_breaks_in_lines() {
        assert_eq!(broken("one two three", Some(8)), ["one two ", "three"]);
        assert_eq!(broken("one\r\ntwo\n\nthree", Some(8)), ["one", "two", "", "three"]);
        assert_eq!(broken("abcdefgh ij", Some(4)), ["abcd", "efgh ", "ij"]);
        assert_eq!(broken("one two three", None), ["one two three"]);
        assert_eq!(broken("", Some(8)), [""]);
        assert_eq!(broken("one  two\r\n", Some(3)), ["one ", "two", ""]);
        assert_eq!(broken("ab", Some(0)), ["a", "b"]);
    }

    #[test]
    fn a_box_is_filled_line_by_line() {
        let _alone = alone();
        // SAFETY: the window is destroyed at the end.
        let hwnd = unsafe {
            create_window("edit".into(), String::new(), 0x4000_0000 | ES_MULTILINE, 0, 0, 100, 40, 0, 0, 0, 0, 0)
        };
        for (at, line) in [(0, "one\r\n"), (5, "two\r\n"), (0, "zero\r\n")] {
            select(hwnd, at, at);
            replace(hwnd, line);
            let cursor = at + line.len() as u32;
            assert_eq!(selection(hwnd), cursor | cursor << 16);
        }
        select(hwnd, 4, u32::MAX);
        replace(hwnd, "!");
        assert_eq!(STATE.lock().unwrap().windows[&hwnd].title, "zero!");
        DestroyWindow(hwnd);
    }

    #[test]
    fn a_box_scrolls_and_tells_its_lines() {
        let _alone = alone();
        // SAFETY: the window is destroyed at the end.
        let hwnd = unsafe {
            create_window("edit".into(), "a\nb\nc\nd".into(), 0x4000_0000 | ES_MULTILINE, 0, 0, 100, 40, 0, 0, 0, 0, 0)
        };
        let ask = |m, w, l| message(hwnd, m, w, l);
        assert_eq!(ask(0xBA, 0, 0), Some(4));
        ask(0xB6, 0, 2);
        assert_eq!((ask(0xCE, 0, 0), ask(0xBB, 2, 0), ask(0xC9, 5, 0)), (Some(2), Some(4), Some(2)));
        ask(0xB6, 0, -9i32 as u32);
        assert_eq!(ask(0xCE, 0, 0), Some(0));
        DestroyWindow(hwnd);
    }
}
