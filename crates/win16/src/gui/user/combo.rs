//! Combo boxes: a text with a list that opens under it (`CB_*` messages with the Win32 numbers, 0x140 and up). The list
//! is the one of `listbox`, kept under the handle of the combo box, which grows over its neighbors while it is open.

use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

const WM_KEYDOWN: u32 = 0x100;

const DROPDOWN: u32 = 2;
const DROPDOWNLIST: u32 = 3;
const OWNER_DRAWN: u32 = 0x30;
const CBS_SORT: u32 = 0x100;
const CBS_HASSTRINGS: u32 = 0x200;

const LB_ADDSTRING: u32 = 0x180;
const LB_INSERTSTRING: u32 = 0x181;
const LB_RESETCONTENT: u32 = 0x184;
const LB_SETCURSEL: u32 = 0x186;
const LB_GETTEXT: u32 = 0x189;
const LB_GETTEXTLEN: u32 = 0x18A;
const LB_GETCOUNT: u32 = 0x18B;
const LB_SELECTSTRING: u32 = 0x18C;
const LB_SETTOPINDEX: u32 = 0x197;
const LB_SETITEMDATA: u32 = 0x19A;

// what the program is told
const SELECTION_CHANGED: u32 = 1;
const EDITED: u32 = 5;
const OPENS: u32 = 7;
const CLOSES: u32 = 8;

const BUTTON: i32 = 17;

/// The height that the program gave to each one, which counts the list.
static HEIGHTS: Mutex<BTreeMap<u32, i32>> = Mutex::new(BTreeMap::new());
/// The one whose list is open (0 = none).
static OPEN: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy)]
struct Combo {
    hwnd: u32,
    style: u32,
    w: i32,
    h: i32,
}

pub fn remove(hwnd: u32) {
    HEIGHTS.lock().unwrap().remove(&hwnd);
    let _ = OPEN.compare_exchange(hwnd, 0, Ordering::Relaxed, Ordering::Relaxed);
}

fn find(hwnd: u32) -> Option<Combo> {
    let s = STATE.lock().unwrap();
    let w = s.windows.get(&hwnd).filter(|w| w.kind == "combobox")?;
    Some(Combo { hwnd, style: w.style, w: w.cw, h: w.ch })
}

/// Whether the items are texts, and not values that only the program understands.
pub fn has_texts(hwnd: u32) -> bool {
    find(hwnd).is_none_or(|c| c.has_texts())
}

/// The mouse was pressed on a window: an open list closes when it was another.
pub fn pressed(hwnd: u32) {
    if let Some(c) = find(OPEN.load(Ordering::Relaxed)).filter(|c| c.hwnd != hwnd) {
        c.show(false);
    }
}

/// A key pressed while a list is open. Whether it ends there, instead of going to the dialog box.
pub fn takes_key(vk: u32) -> bool {
    const TAB: u32 = 9;
    const RETURN: u32 = 13;
    const ESCAPE: u32 = 27;
    match (find(OPEN.load(Ordering::Relaxed)), vk) {
        (Some(c), TAB | RETURN | ESCAPE) => {
            c.show(false);
            vk != TAB
        }
        _ => false,
    }
}

/// `None` if the message is not for a combo box.
pub fn message(hwnd: u32, msg: u32, w: u32, l: u32) -> Option<u32> {
    let c = find(hwnd)?;
    Some(match msg {
        WM_SIZE => {
            if c.h != c.height() {
                HEIGHTS.lock().unwrap().insert(hwnd, c.h);
                c.resize();
            }
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            c.click(l as i16 as i32, (l >> 16) as i16 as i32);
            0
        }
        WM_KEYDOWN => {
            const UP: u32 = 0x26;
            const DOWN: u32 = 0x28;
            const F4: u32 = 0x73;
            let now = listbox::selection(hwnd);
            match w {
                UP if now > 0 => c.choose(now - 1),
                DOWN if now + 1 < c.list(LB_GETCOUNT, 0, 0) as i32 => c.choose(now + 1),
                F4 if c.kind() >= DROPDOWN => c.show(!c.is_open()),
                _ => {}
            }
            0
        }
        WM_CHAR if c.kind() == DROPDOWNLIST => {
            let (now, start) = (listbox::selection(hwnd), [w as u8, 0]);
            if w > 32 {
                c.list(LB_SELECTSTRING, now as u32, start.as_ptr() as u32);
            }
            if listbox::selection(hwnd) != now {
                c.take_text();
                c.tell(SELECTION_CHANGED);
            }
            0
        }
        WM_CHAR => {
            edit_char(hwnd, w);
            c.tell(EDITED);
            0
        }
        0x140..=0x158 => c.command(msg - 0x140, w, l),
        _ => return None,
    })
}

impl Combo {
    fn kind(self) -> u32 {
        self.style & 3
    }

    fn has_texts(self) -> bool {
        self.style & OWNER_DRAWN == 0 || self.style & CBS_HASSTRINGS != 0
    }

    fn is_open(self) -> bool {
        self.kind() < DROPDOWN || OPEN.load(Ordering::Relaxed) == self.hwnd
    }

    /// The height of the text.
    fn top(self) -> i32 {
        face_of(self.hwnd).line_h() + 6
    }

    /// The height that it should have now.
    fn height(self) -> i32 {
        let full = HEIGHTS.lock().unwrap().get(&self.hwnd).copied().unwrap_or(self.h);
        if self.kind() < DROPDOWN {
            return full;
        }
        if !self.is_open() {
            return self.top();
        }
        let line = face_of(self.hwnd).line_h();
        let lines = (self.list(LB_GETCOUNT, 0, 0) as i32).clamp(1, 3);
        let least = self.top() + 4 + line * lines;
        let s = STATE.lock().unwrap();
        // what passes the edge of the window would not be seen
        let room = s.windows.get(&self.hwnd).and_then(|w| Some(s.windows.get(&w.parent)?.ch - w.y)).unwrap_or(full);
        full.min(room).max(least)
    }

    fn resize(self) {
        let place = STATE.lock().unwrap().windows.get(&self.hwnd).map(|w| (w.x, w.y, w.w));
        if let Some((x, y, w)) = place {
            MoveWindow(self.hwnd, x, y, w, self.height(), 1);
        }
    }

    fn show(self, open: bool) {
        if self.kind() < DROPDOWN || open == self.is_open() {
            return;
        }
        if open {
            pressed(self.hwnd);
            self.tell(OPENS); // some programs only fill it now
            windows::bring_to_top(self.hwnd);
        }
        OPEN.store(if open { self.hwnd } else { 0 }, Ordering::Relaxed);
        self.resize();
        if let Some(resized) = find(self.hwnd) {
            resized.list(LB_SETTOPINDEX, 0, 0);
            resized.list(LB_SETCURSEL, listbox::selection(self.hwnd) as u32, 0); // in sight
        }
        if !open {
            self.tell(CLOSES);
        }
    }

    fn tell(self, what: u32) {
        let to = STATE.lock().unwrap().windows.get(&self.hwnd).map(|w| (w.parent, w.id));
        if let Some((parent, id)) = to {
            send(parent, WM_COMMAND, what << 16 | id & 0xFFFF, self.hwnd);
        }
    }

    fn list(self, msg: u32, w: u32, l: u32) -> u32 {
        let style = if self.style & CBS_SORT != 0 { listbox::LBS_SORT } else { 0 };
        listbox::message(self.hwnd, style, self.w, self.h - self.top(), msg, w, l).unwrap_or(0)
    }

    /// The selected item becomes the text.
    fn take_text(self) {
        let item = listbox::selection(self.hwnd) as u32;
        let size = self.list(LB_GETTEXTLEN, item, 0);
        let mut text = vec![0u8; if size == u32::MAX { 1 } else { size as usize + 1 }];
        self.list(LB_GETTEXT, item, text.as_mut_ptr() as u32);
        set_text(self.hwnd, unsafe { cstr(text.as_ptr() as u32) });
    }

    fn choose(self, item: i32) {
        let changed = listbox::selection(self.hwnd) != item;
        self.list(LB_SETCURSEL, item as u32, 0);
        self.take_text();
        if changed {
            self.tell(SELECTION_CHANGED);
        }
    }

    fn click(self, x: i32, y: i32) {
        let top = self.top();
        if y < top {
            if self.kind() == DROPDOWNLIST || x >= self.w - BUTTON {
                self.show(!self.is_open());
            } else {
                set_state_bit(self.hwnd, EDIT_ALL_SELECTED, false);
            }
            return;
        }
        let (now, height) = (listbox::selection(self.hwnd), self.h - top);
        let is_bar = listbox::is_bar(self.hwnd, self.w, height, x);
        let Some(changed) = listbox::click(self.hwnd, 0, self.w, height, x, y - top) else { return };
        set_state_bit(self.hwnd, 0, false); // only requests a repaint
        if is_bar {
            return;
        }
        debug_assert_eq!(changed, now != listbox::selection(self.hwnd));
        self.take_text();
        self.show(false);
        if changed {
            self.tell(SELECTION_CHANGED);
        }
    }

    /// The message `CB_GETEDITSEL` + `number`.
    fn command(self, number: u32, w: u32, l: u32) -> u32 {
        let list = match number {
            3 | 10 => {
                let msg = if number == 3 { LB_ADDSTRING } else { LB_INSERTSTRING };
                let at = self.list(msg, w, if self.has_texts() { l } else { 0 });
                if !self.has_texts() {
                    self.list(LB_SETITEMDATA, at, l);
                }
                at
            }
            2 => {
                // CB_SETEDITSEL: the two ends in one number, as EM_SETSEL
                set_state_bit(self.hwnd, EDIT_ALL_SELECTED, l & 0xFFFF == 0 && l >> 16 != 0);
                return 1;
            }
            15 => {
                self.show(w as u16 != 0);
                return 1;
            }
            20 => return face_of(self.hwnd).line_h() as u32,
            23 => return self.is_open() as u32,
            0 | 1 | 5 | 18 | 19 | 21 | 22 => return (number == 1) as u32,
            4 => self.list(0x182, w, l),
            6 => self.list(LB_GETCOUNT, w, l),
            7 => listbox::selection(self.hwnd) as u32,
            8 => self.list(LB_GETTEXT, w, l),
            9 => self.list(LB_GETTEXTLEN, w, l),
            11 => self.list(LB_RESETCONTENT, w, l),
            12 => self.list(0x18F, w, l),
            13 => self.list(LB_SELECTSTRING, w, l),
            14 => {
                self.list(LB_SETCURSEL, w, l);
                listbox::selection(self.hwnd) as u32
            }
            16 => self.list(0x199, w, l),
            17 => self.list(LB_SETITEMDATA, w, l),
            _ => self.list(0x1A2, w, l),
        };
        match number {
            11 => set_text(self.hwnd, String::new()),
            13 if list == u32::MAX => {}
            13 | 14 => self.take_text(),
            _ => set_state_bit(self.hwnd, 0, false),
        }
        list
    }
}

pub fn paint(hwnd: u32, label: &[u8], all_selected: bool, focused: bool) {
    let Some(c) = find(hwnd) else { return };
    let (face, top, is_open) = (face_of(hwnd), c.top(), c.is_open());
    with_buf(hwnd, |px, w, h| {
        let mut b = Buf { px, w, h };
        let right = if c.kind() < DROPDOWN { w } else { w - BUTTON };
        let selected = focused && (all_selected || c.kind() == DROPDOWNLIST) && !label.is_empty();
        b.fill(0, 0, w, top, draw::WHITE);
        b.sunken(0, 0, right, top);
        let mut label = label;
        while label.len() > 1 && face.width(label) > right - 8 {
            label = &label[..label.len() - 1];
        }
        if selected {
            b.fill(3, 3, 5 + face.width(label), top - 3, 0xFF00_0080);
        }
        let end = 4 + b.text_in(face, 4, 3, label, if selected { draw::WHITE } else { draw::BLACK });
        if focused && !selected && c.kind() != DROPDOWNLIST {
            b.fill(end, 3, end + 1, top - 3, draw::BLACK); // text cursor
        }
        if c.kind() >= DROPDOWN {
            b.fill(right, 0, w, top, draw::GRAY);
            b.raised(right, 0, w, top);
            let (x, y) = (right + BUTTON / 2, top / 2 - 2);
            for i in 0..4 {
                b.fill(x - 3 + i, y + i, x + 4 - i, y + i + 1, draw::BLACK);
            }
        }
        if is_open && h > top {
            let mut list = Buf { px: &mut b.px[(w * top) as usize..], w, h: h - top };
            listbox::paint(hwnd, 0, &mut list, false, (draw::WHITE, draw::BLACK));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_opens_and_gives_its_text() {
        let window = |class: &str, style: u32, h: i32, parent: u32| unsafe {
            create_window(class.into(), String::new(), style, 0, 0, 120, h, parent, 7, 0, 0, 0)
        };
        let height = |h: u32| STATE.lock().unwrap().windows[&h].ch;
        let text = |h: u32| STATE.lock().unwrap().windows[&h].title.clone();
        let top = window("static", 0x8000_0000, 300, 0);
        let combo = window("combobox", WS_CHILD | WS_VISIBLE | scroll::WS_VSCROLL | DROPDOWN | CBS_SORT, 100, top);
        let closed = height(combo);
        assert!(closed < 30, "{closed}");
        for name in [c"pear", c"apple", c"fig"] {
            send(combo, 0x143, 0, name.as_ptr() as u32);
        }
        assert_eq!(send(combo, 0x14E, 1, 0), 1);
        assert_eq!(text(combo), "fig");
        // the button opens it, and a click on the first line chooses that one
        send(combo, WM_LBUTTONDOWN, 1, 5 << 16 | 115);
        assert_eq!((height(combo), send(combo, 0x157, 0, 0)), (100, 1));
        send(combo, WM_LBUTTONDOWN, 1, (closed as u32 + 5) << 16 | 20);
        assert_eq!((height(combo), text(combo).as_str(), send(combo, 0x147, 0, 0)), (closed, "apple", 0));
        send(combo, WM_KEYDOWN, 0x28, 0);
        assert_eq!(text(combo), "fig");
        send(combo, WM_CHAR, u32::from(b's'), 0);
        assert_eq!(text(combo), "figs");
        // pressing anywhere else closes it
        send(combo, 0x14F, 1, 0);
        assert!(height(combo) > closed);
        pressed(top);
        assert_eq!(height(combo), closed);
        // a new size counts the list
        MoveWindow(combo, 0, 0, 120, 80, 1);
        assert_eq!(height(combo), closed);
        send(combo, 0x14F, 1, 0);
        assert_eq!(height(combo), 80);
        DestroyWindow(top);
        assert_eq!(OPEN.load(Ordering::Relaxed), 0);
    }
}
