//! For `frames`, the buttons, texts, lists and boxes to write in of Windows, drawn as in Windows 98 or by the program.
//!
//! For the other games, the buttons, lists and texts of Windows, which programs change to make their own. While
//! hidden, or without a size, they only do what every window does: some programs have one just to receive the
//! keyboard. They are not drawn yet, so the program ends, telling which one it was, when one would be seen.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::queue::{def_window_proc, send};
use super::windows::is_window_visible;
use super::{edit, frames, lists, rich};
use crate::api::error::FALSE;
use crate::api::gdi32;
use crate::call::call_game;
use crate::guest::Address;
use crate::messages::{
    WM_CAPTURECHANGED, WM_CHAR, WM_COMMAND, WM_CTLCOLOREDIT, WM_ENABLE, WM_ERASEBKGND, WM_GETDLGCODE, WM_GETFONT,
    WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST,
    WM_PAINT, WM_SETFOCUS, WM_SETFONT, WM_SETTEXT, WS_DISABLED,
};
use crate::state;

const WM_DRAWITEM: u32 = 0x2B;
const WM_MEASUREITEM: u32 = 0x2C;
const WM_CTLCOLORLISTBOX: u32 = 0x134;
const WM_CTLCOLORBTN: u32 = 0x135;
const WM_CTLCOLORSTATIC: u32 = 0x138;
const SPACE: u32 = 0x20;

/// The brushes of the colors of Windows: each number is the one of the color plus one.
const WHITE: u32 = 15;
const GRAY: u32 = 16;
const SHADOW: u32 = 17;
const BLACK: u32 = 7;
const LIGHT: u32 = 21;
const CHOSEN: u32 = 14;

type Procedure = extern "stdcall" fn(u32, u32, u32, u32) -> u32;

/// The classes, each with its procedure and how many bytes its windows have.
pub fn classes() -> Vec<(&'static str, u32, usize)> {
    let class = |name, procedure: Procedure| (name, procedure as *const () as u32, 4);
    vec![
        class("Button", button),
        class("Static", static_text),
        class("Edit", edit_box),
        class("ListBox", list),
        class("ComboBox", choice),
        class("ScrollBar", default),
        class("RICHEDIT", rich::procedure),
    ]
}

/// What a control has besides its window.
#[derive(Clone, Copy, Default)]
struct Control {
    is_pushed: bool,
    mark: u32,
    /// The first line of a list that is seen.
    top: usize,
    /// The bitmap or the icon of a picture.
    picture: u32,
    /// The height of each line of a list, when the program says it.
    line: i32,
    /// The list that a box with choices opens, or the box of such a list.
    other: u32,
}

static CONTROLS: Mutex<BTreeMap<u32, Control>> = Mutex::new(BTreeMap::new());

fn controls() -> MutexGuard<'static, BTreeMap<u32, Control>> {
    CONTROLS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn control(handle: u32) -> Control {
    controls().get(&handle).copied().unwrap_or_default()
}

fn change<T>(handle: u32, action: impl FnOnce(&mut Control) -> T) -> T {
    action(controls().entry(handle).or_default())
}

pub fn forget(handle: u32) {
    rich::forget(handle);
    controls().remove(&handle);
}

/// What the drawings of a control need to know of its window.
pub struct Look {
    pub style: u32,
    parent: u32,
    id: u32,
    text: Vec<u8>,
    pub width: i32,
    pub height: i32,
    font: u32,
    has_focus: bool,
}

pub fn look(handle: u32) -> Option<Look> {
    let mut windows = state::get().windows();
    let [left, top, right, bottom] = windows.inner_place(handle)?;
    let has_focus = windows.focus == Some(handle);
    windows.get(handle).map(|window| Look {
        style: window.style,
        parent: window.parent,
        id: window.id,
        text: window.text.clone(),
        width: right - left,
        height: bottom - top,
        font: window.whole.font,
        has_focus,
    })
}

fn tell_parent(handle: u32, code: u32) {
    if let Some(look) = look(handle) {
        send(look.parent, WM_COMMAND, look.id & 0xFFFF | code << 16, handle);
    }
}

pub fn repaint(handle: u32) {
    frames::invalidate(handle, None, true);
}

/// The lines around a rectangle, with the same brush.
pub fn paint_border(context: u32, [left, top, right, bottom]: [i32; 4], brush: u32) {
    paint_sides(context, [left, top, right, bottom], brush, brush);
}

fn paint_sides(context: u32, [left, top, right, bottom]: [i32; 4], first: u32, second: u32) {
    for (side, brush) in [
        ([left, top, right, top + 1], first),
        ([left, top, left + 1, bottom], first),
        ([left, bottom - 1, right, bottom], second),
        ([right - 1, top, right, bottom], second),
    ] {
        let _ = gdi32::fill_rect(context, side, brush);
    }
}

/// The edge of something higher than what is around it, or lower.
pub fn paint_edge(context: u32, rect: [i32; 4], is_raised: bool) {
    let [left, top, right, bottom] = rect;
    let inner = [left + 1, top + 1, right - 1, bottom - 1];
    if is_raised {
        paint_sides(context, rect, LIGHT, BLACK);
        paint_sides(context, inner, WHITE, SHADOW);
    } else {
        paint_sides(context, rect, SHADOW, LIGHT);
        paint_sides(context, inner, BLACK, GRAY);
    }
}

/// `DRAWITEMSTRUCT`: the program draws a control, or a line of a list.
#[expect(clippy::too_many_arguments, reason = "they are the fields of the structure")]
fn ask_to_draw(handle: u32, look: &Look, kind: u32, line: u32, state: u32, context: u32, rect: [i32; 4], data: u32) {
    const WHOLE: u32 = 1;
    let Ok(place) = state::get().heaps().take(48) else { return };
    let rect = rect.map(i32::cast_unsigned);
    let numbers = [&[kind, look.id, line, WHOLE, state, handle, context], &rect[..], &[data]].concat();
    if Address(place).write_numbers(&numbers).is_ok() {
        send(look.parent, WM_DRAWITEM, look.id, place);
    }
    state::get().heaps().give_back(place);
}

const IS_CHOSEN: u32 = 1;
const IS_DISABLED: u32 = 4;
const HAS_FOCUS: u32 = 16;

pub fn with_paint(handle: u32, first: u32, action: impl FnOnce(u32, &Look)) {
    let Some(look) = look(handle) else { return };
    // A program may give the context where it wants the control drawn.
    let given = (first != 0).then_some(first);
    let begun = if given.is_none() { frames::begin_paint(handle) } else { None };
    if let Some(context) = given.or(begun.map(|(context, ..)| context)) {
        action(context, &look);
    }
    if let Some((context, ..)) = begun {
        gdi32::release_context(context);
    }
}

extern "stdcall" fn default(handle: u32, number: u32, first: u32, second: u32) -> u32 {
    def_window_proc(handle, number, first, second)
}

/// What all the controls do with their font and their state.
pub fn common(handle: u32, number: u32, first: u32, second: u32) -> Option<u32> {
    match number {
        WM_SETFONT => {
            if let Some(window) = state::get().windows().get(handle) {
                window.whole.font = first;
            }
            if second != 0 {
                repaint(handle);
            }
            Some(0)
        }
        WM_GETFONT => Some(state::get().windows().get(handle).map_or(0, |window| window.whole.font)),
        WM_SETTEXT => {
            let answer = def_window_proc(handle, number, first, second);
            repaint(handle);
            Some(answer)
        }
        WM_ENABLE => {
            repaint(handle);
            Some(0)
        }
        _ => None,
    }
}

const fn is_push(kind: u32) -> bool {
    matches!(kind, 0 | 1 | 0xB)
}

extern "stdcall" fn button(handle: u32, number: u32, first: u32, second: u32) -> u32 {
    const BN_CLICKED: u32 = 0;
    const BN_DOUBLE: u32 = 5;
    const BM_GETSTATE: u32 = 0xF2;
    const PUSHED: u32 = 4;
    let Some(look) = look(handle) else { return 0 };
    let kind = look.style & 0xF;
    let push = |is_pushed: bool| {
        let was = change(handle, |control| std::mem::replace(&mut control.is_pushed, is_pushed));
        if was != is_pushed {
            repaint(handle);
            frames::update(handle);
        }
        was
    };
    let click = || {
        match kind {
            // A box to mark, and one with three states, that change by themselves.
            3 => change(handle, |control| control.mark = u32::from(control.mark == 0)),
            6 => change(handle, |control| control.mark = (control.mark + 1) % 3),
            9 => choose_one(handle),
            _ => {}
        }
        repaint(handle);
        tell_parent(handle, BN_CLICKED);
    };
    match number {
        WM_GETDLGCODE => match kind {
            1 => 0x2010,
            0 | 0xB => 0x2020,
            4 | 9 => 0x2040,
            7 => 0x100,
            _ => 0x2000,
        },
        WM_NCHITTEST if kind == 7 => u32::MAX,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            with_paint(handle, first, |context, look| paint_button(handle, context, look));
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            frames::focus(handle);
            super::focus::set_capture(handle);
            push(true);
            if number == WM_LBUTTONDBLCLK && matches!(kind, 4 | 0xB) {
                tell_parent(handle, BN_DOUBLE);
            }
            0
        }
        WM_MOUSEMOVE if state::get().windows().capture == Some(handle) => {
            let (x, y) = frames::point(second);
            push((0..look.width).contains(&x) && (0..look.height).contains(&y));
            0
        }
        WM_LBUTTONUP if state::get().windows().capture == Some(handle) => {
            let was_pushed = push(false);
            super::focus::release_capture();
            if was_pushed {
                click();
            }
            0
        }
        WM_CAPTURECHANGED => {
            push(false);
            0
        }
        WM_KEYDOWN if first == SPACE => {
            push(true);
            0
        }
        WM_KEYUP if first == SPACE => {
            if push(false) {
                click();
            }
            0
        }
        super::boxes::BM_CLICK => {
            click();
            0
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            const TELLS_FOCUS: u32 = 0x4000;
            const BN_SETFOCUS: u32 = 6;
            if number == WM_KILLFOCUS {
                push(false);
            }
            repaint(handle);
            if look.style & TELLS_FOCUS != 0 {
                tell_parent(handle, BN_SETFOCUS + u32::from(number == WM_KILLFOCUS));
            }
            0
        }
        0xF0 => control(handle).mark,
        0xF1 => {
            if change(handle, |control| std::mem::replace(&mut control.mark, first)) != first {
                repaint(handle);
            }
            0
        }
        BM_GETSTATE => {
            let control = control(handle);
            control.mark | if control.is_pushed { PUSHED } else { 0 } | if look.has_focus { 8 } else { 0 }
        }
        0xF3 => {
            push(first != 0);
            0
        }
        super::boxes::BM_SETSTYLE => {
            if let Some(window) = state::get().windows().get(handle) {
                window.style = window.style & !0xF | first & 0xF;
            }
            if second != 0 {
                repaint(handle);
            }
            0
        }
        // `BM_SETIMAGE`: the picture that it had.
        0xF7 => change(handle, |control| std::mem::replace(&mut control.picture, second)),
        0xF6 => control(handle).picture,
        _ => common(handle, number, first, second).unwrap_or_else(|| def_window_proc(handle, number, first, second)),
    }
}

/// Marks this button, and no other one of its group.
fn choose_one(handle: u32) {
    const WS_GROUP: u32 = 0x2_0000;
    let group: Vec<u32> = {
        let mut windows = state::get().windows();
        let parent = windows.get(handle).map_or(0, |window| window.parent);
        let all: Vec<u32> = windows.children(parent).into_iter().rev().collect();
        let Some(at) = all.iter().position(|&other| other == handle) else { return };
        let mut starts = |place: usize| windows.get(all[place]).is_some_and(|window| window.style & WS_GROUP != 0);
        let start = (0..=at).rev().find(|&place| starts(place)).unwrap_or(0);
        let end = (at + 1..all.len()).find(|&place| starts(place)).unwrap_or(all.len());
        let mut is_choice = |other: u32| {
            windows
                .get(other)
                .is_some_and(|window| window.class.eq_ignore_ascii_case("button") && window.style & 0xF == 9)
        };
        all[start..end].iter().copied().filter(|&other| is_choice(other)).collect()
    };
    for other in group {
        send(other, 0xF1, u32::from(other == handle), 0);
    }
}

fn paint_button(handle: u32, context: u32, look: &Look) {
    const IN_MIDDLE: u32 = 0x25;
    const ONE_LINE: u32 = 0x24;
    const OF_BUTTON: u32 = 4;
    let (kind, control) = (look.style & 0xF, control(handle));
    let whole = [0, 0, look.width, look.height];
    let is_disabled = look.style & WS_DISABLED != 0;
    gdi32::choose_letters(context, look.font, super::system_color(if is_disabled { 16 } else { 18 }));
    let message = if is_push(kind) { WM_CTLCOLORBTN } else { WM_CTLCOLORSTATIC };
    let brush = send(look.parent, message, context, handle);
    if kind == 0xB {
        let mut state = if control.is_pushed { IS_CHOSEN } else { 0 };
        state |= if is_disabled { IS_DISABLED } else { 0 } | if look.has_focus { HAS_FOCUS } else { 0 };
        ask_to_draw(handle, look, OF_BUTTON, 0, state, context, whole, 0);
        return;
    }
    let label = &look.text;
    if kind == 7 {
        let [_, height] = gdi32::letter_size(look.font);
        let border = [0, height / 2, look.width, look.height];
        paint_border(context, [border[0] + 1, border[1] + 1, border[2], border[3]], WHITE);
        paint_border(context, [border[0], border[1], border[2] - 1, border[3] - 1], SHADOW);
        let place = [8, 0, look.width - 8, height];
        let taken = gdi32::draw_text(context, label, place, ONE_LINE | 0x400).map_or(place, |(taken, _)| taken);
        if !label.is_empty() {
            let _ = gdi32::fill_rect(context, [6, 0, taken[2] + 2, height], brush);
            let _ = gdi32::draw_text(context, label, place, ONE_LINE);
        }
        return;
    }
    if is_push(kind) || look.style & 0x1000 != 0 {
        let is_low = control.is_pushed || control.mark != 0;
        let _ = gdi32::fill_rect(context, whole, GRAY);
        let mut edge = whole;
        if kind == 1 {
            paint_border(context, whole, BLACK);
            edge = [1, 1, look.width - 1, look.height - 1];
        }
        paint_edge(context, edge, !is_low);
        let by = i32::from(is_low);
        let _ =
            gdi32::draw_text(context, label, [2 + by, 2 + by, look.width - 2 + by, look.height - 2 + by], IN_MIDDLE);
        return;
    }
    let _ = gdi32::fill_rect(context, whole, brush);
    let top = (look.height - 13) / 2;
    let mark = [0, top, 13, top + 13];
    let _ = gdi32::fill_rect(context, mark, WHITE);
    paint_edge(context, mark, false);
    if control.mark != 0 {
        let is_choice = matches!(kind, 4 | 9);
        let rows: &[[i32; 4]] = if is_choice {
            &[[4, 4, 9, 9]]
        } else {
            &[[3, 5, 5, 9], [5, 7, 6, 11], [6, 6, 7, 10], [7, 5, 8, 9], [8, 4, 10, 8]]
        };
        for [left, up, right, down] in rows {
            let _ = gdi32::fill_rect(
                context,
                [*left, top + up, *right, top + down],
                if is_disabled { SHADOW } else { BLACK },
            );
        }
    }
    let _ = gdi32::draw_text(context, label, [17, 0, look.width, look.height], ONE_LINE);
}

/// A text, a picture or a frame, by the lowest bits of its style.
extern "stdcall" fn static_text(handle: u32, number: u32, first: u32, second: u32) -> u32 {
    const TELLS: u32 = 0x100;
    const STM_SETIMAGE: u32 = 0x172;
    const STM_GETIMAGE: u32 = 0x173;
    let Some(look) = look(handle) else { return 0 };
    match number {
        WM_NCHITTEST if look.style & TELLS == 0 => u32::MAX,
        WM_GETDLGCODE => 0x100,
        WM_ERASEBKGND => 1,
        WM_LBUTTONDOWN if look.style & TELLS != 0 => {
            tell_parent(handle, 0);
            0
        }
        STM_SETIMAGE => {
            let old = change(handle, |control| std::mem::replace(&mut control.picture, second));
            repaint(handle);
            old
        }
        STM_GETIMAGE => control(handle).picture,
        WM_PAINT => {
            with_paint(handle, first, |context, look| paint_static(handle, context, look));
            0
        }
        _ => common(handle, number, first, second).unwrap_or_else(|| def_window_proc(handle, number, first, second)),
    }
}

fn paint_static(handle: u32, context: u32, look: &Look) {
    const BITMAP: u32 = 0xE;
    const ONE_LINE: u32 = 0x20;
    const LINES: u32 = 0x10;
    let kind = look.style & 0x1F;
    let whole = [0, 0, look.width, look.height];
    let is_disabled = look.style & WS_DISABLED != 0;
    gdi32::choose_letters(context, look.font, super::system_color(if is_disabled { 16 } else { 18 }));
    let brush = send(look.parent, WM_CTLCOLORSTATIC, context, handle);
    match kind {
        0..=2 | 0xB | 0xC => {
            let _ = gdi32::fill_rect(context, whole, brush);
            let flags = match kind {
                1 => 1 | LINES,
                2 => 2 | LINES,
                0xB | 0xC => ONE_LINE,
                _ => LINES,
            };
            let flags = if look.style & 0x200 != 0 { flags & !LINES | ONE_LINE | 4 } else { flags };
            let _ = gdi32::draw_text(context, &look.text, whole, flags);
        }
        4..=6 => {
            let _ = gdi32::fill_rect(context, whole, [BLACK, SHADOW, WHITE][kind as usize - 4]);
        }
        7..=9 => paint_border(context, whole, [BLACK, SHADOW, WHITE][kind as usize - 7]),
        BITMAP => {
            let picture = control(handle).picture;
            let _ = gdi32::fill_rect(context, whole, brush);
            if picture != 0 {
                gdi32::draw_bitmap(context, picture);
            }
        }
        0xD => {
            const OF_STATIC: u32 = 5;
            ask_to_draw(handle, look, OF_STATIC, 0, 0, context, whole, 0);
        }
        _ => {
            let _ = gdi32::fill_rect(context, whole, brush);
        }
    }
}

/// The box to write in: what `edit` does for all the games, and how it is drawn and chosen here.
extern "stdcall" fn edit_box(handle: u32, number: u32, first: u32, second: u32) -> u32 {
    const HAS_LINES: u32 = 4;
    const ONLY_READ: u32 = 0x800;
    const EM_SETREADONLY: u32 = 0xCF;
    let Some(look) = look(handle) else { return 0 };
    match number {
        WM_GETDLGCODE => 0x89 | if look.style & HAS_LINES != 0 { 4 } else { 0 },
        WM_ERASEBKGND => 1,
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            frames::focus(handle);
            0
        }
        WM_CHAR if look.style & ONLY_READ != 0 => 0,
        WM_SETFOCUS | WM_KILLFOCUS => {
            const EN_SETFOCUS: u32 = 0x100;
            repaint(handle);
            tell_parent(handle, EN_SETFOCUS << u32::from(number == WM_KILLFOCUS));
            0
        }
        EM_SETREADONLY => {
            if let Some(window) = state::get().windows().get(handle) {
                window.style = window.style & !ONLY_READ | if first != 0 { ONLY_READ } else { 0 };
            }
            1
        }
        WM_PAINT => {
            with_paint(handle, first, |context, look| {
                const LINES_AND_TABS: u32 = 0x850;
                gdi32::choose_letters(context, look.font, super::system_color(8));
                let is_out = look.style & (ONLY_READ | WS_DISABLED) != 0;
                let brush =
                    send(look.parent, if is_out { WM_CTLCOLORSTATIC } else { WM_CTLCOLOREDIT }, context, handle);
                let whole = [0, 0, look.width, look.height];
                let _ = gdi32::fill_rect(context, whole, brush);
                if look.style & HAS_LINES != 0 {
                    let _ = gdi32::draw_text(context, &look.text, [2, 1, look.width - 2, look.height], LINES_AND_TABS);
                } else {
                    let size = [look.width, look.height];
                    let _ = gdi32::draw_box(context, look.font, size, &look.text, look.has_focus);
                }
            });
            0
        }
        WM_SETFONT => {
            edit::call([handle, number, first, second]);
            common(handle, number, first, second).unwrap_or(0)
        }
        WM_SETTEXT | WM_ENABLE | WM_GETFONT => common(handle, number, first, second).unwrap_or(0),
        _ => edit::call([handle, number, first, second]),
    }
}

/// How tall the lines of a list are, and how many are seen.
fn lines(handle: u32, look: &Look) -> (i32, usize) {
    let height = match control(handle).line {
        0 => gdi32::letter_size(look.font)[1],
        line => line,
    }
    .max(1);
    (height, usize::try_from(look.height / height).unwrap_or(0).max(1))
}

/// The bar at the right of a list or of a text that is longer than what is seen, with a square button at each end.
/// `count`, `seen` and `top` are in lines or in pixels.
pub struct Bar {
    pub width: i32,
    pub height: i32,
    pub count: i32,
    pub seen: i32,
    pub top: i32,
}

pub const BAR: i32 = 16;
pub const HAS_BAR: u32 = 0x20_0000;

impl Bar {
    /// `None` when all is seen, or there is no room for it.
    pub fn new([width, height]: [i32; 2], [count, seen, top]: [i32; 3]) -> Option<Self> {
        (count > seen && height >= BAR * 3).then_some(Self { width, height, count, seen, top: top.min(count - seen) })
    }

    pub fn has(&self, x: i32) -> bool {
        x >= self.width - BAR
    }

    /// Where the piece that moves starts and ends.
    fn piece(&self) -> (i32, i32) {
        let room = self.height - BAR * 2;
        let part = |size: i32, of: i32, all: i32| {
            i32::try_from(i64::from(size) * i64::from(of) / i64::from(all.max(1))).unwrap_or(0)
        };
        let length = part(room, self.seen, self.count).clamp(BAR / 2, room);
        let start = BAR + part(room - length, self.top, self.count - self.seen);
        (start, start + length)
    }

    /// What is seen first after the bar is pressed, moving by `step` with the buttons. `is_dragged` when the button of
    /// the mouse was already down.
    pub fn press(&self, y: i32, step: i32, is_dragged: bool) -> i32 {
        let last = self.count - self.seen;
        let (start, end) = self.piece();
        let top = if is_dragged || (BAR..self.height - BAR).contains(&y) {
            let room = (self.height - BAR * 2 - (end - start)).max(1);
            let place = (y - BAR - (end - start) / 2).clamp(0, room);
            i32::try_from(i64::from(place) * i64::from(last) / i64::from(room)).unwrap_or(last)
        } else if y < BAR {
            self.top - step
        } else {
            self.top + step
        };
        top.clamp(0, last)
    }

    pub fn paint(&self, context: u32) {
        const BACK: u32 = 1;
        const LETTERS: u32 = 19;
        let (left, right) = (self.width - BAR, self.width);
        let (start, end) = self.piece();
        let _ = gdi32::fill_rect(context, [left, 0, right, self.height], BACK);
        for (top, bottom) in [(0, BAR), (start, end), (self.height - BAR, self.height)] {
            let _ = gdi32::fill_rect(context, [left, top, right, bottom], GRAY);
            paint_edge(context, [left, top, right, bottom], true);
        }
        // The arrows, a line at a time.
        for line in 0..4 {
            for y in [6 + line, self.height - 7 - line] {
                let _ = gdi32::fill_rect(context, [left + 7 - line, y, left + 9 + line, y + 1], LETTERS);
            }
        }
    }
}

fn bar_of(handle: u32, look: &Look) -> Option<Bar> {
    let (count, (_, seen)) = (lists::contents(handle).0.len(), lines(handle, look));
    let numbers = [count, seen, control(handle).top].map(|lines| i32::try_from(lines).unwrap_or(i32::MAX));
    if look.style & HAS_BAR == 0 { None } else { Bar::new([look.width, look.height], numbers) }
}

/// Moves what a list shows to where its bar was pressed.
fn press_bar(handle: u32, bar: &Bar, y: i32, is_dragged: bool) {
    let top = usize::try_from(bar.press(y, 1, is_dragged)).unwrap_or(0);
    change(handle, |control| control.top = top);
    repaint(handle);
}

/// Leaves the chosen line of a list where it is seen.
fn show_chosen(handle: u32, look: &Look) {
    let (_, chosen) = lists::contents(handle);
    let (_, seen) = lines(handle, look);
    if let Some(chosen) = chosen {
        change(handle, |control| control.top = control.top.clamp((chosen + 1).saturating_sub(seen), chosen));
    }
    repaint(handle);
}

extern "stdcall" fn list(handle: u32, number: u32, first: u32, second: u32) -> u32 {
    const LBN_SELCHANGE: u32 = 1;
    const LBN_DBLCLK: u32 = 2;
    const TELLS: u32 = 1;
    const LB_SETCURSEL: u32 = 0x186;
    const LB_GETTOPINDEX: u32 = 0x18E;
    const LB_SETTOPINDEX: u32 = 0x197;
    const LB_SETITEMHEIGHT: u32 = 0x1A0;
    const LB_GETITEMHEIGHT: u32 = 0x1A1;
    let Some(look) = look(handle) else { return 0 };
    let choose = |line: usize| {
        lists::answer(handle, LB_SETCURSEL, u32::try_from(line).unwrap_or(0), 0, false);
        show_chosen(handle, &look);
        if look.style & TELLS != 0 {
            tell_parent(handle, LBN_SELCHANGE);
        }
    };
    match number {
        WM_GETDLGCODE => 0x81,
        WM_ERASEBKGND => 1,
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            frames::focus(handle);
            let (x, y) = frames::point(second);
            if let Some(bar) = bar_of(handle, &look).filter(|bar| bar.has(x)) {
                if (BAR..look.height - BAR).contains(&y) {
                    super::focus::set_capture(handle);
                }
                press_bar(handle, &bar, y, false);
                return 0;
            }
            let (height, _) = lines(handle, &look);
            let line = control(handle).top + usize::try_from(frames::point(second).1 / height).unwrap_or(0);
            if line < lists::contents(handle).0.len() {
                choose(line);
                if number == WM_LBUTTONDBLCLK && look.style & TELLS != 0 {
                    tell_parent(handle, LBN_DBLCLK);
                }
            }
            0
        }
        WM_MOUSEMOVE if state::get().windows().capture == Some(handle) && control(handle).other == 0 => {
            if let Some(bar) = bar_of(handle, &look) {
                press_bar(handle, &bar, frames::point(second).1, true);
            }
            0
        }
        WM_LBUTTONUP => {
            let is_dragged = state::get().windows().capture == Some(handle) && control(handle).other == 0;
            if is_dragged {
                super::focus::release_capture();
            }
            let box_ = control(handle).other;
            if box_ != 0 {
                close_choices(box_, true);
            }
            0
        }
        WM_KEYDOWN if matches!(first, 0x21..=0x28) => {
            let (items, chosen) = lists::contents(handle);
            let (_, seen) = lines(handle, &look);
            let last = items.len().saturating_sub(1);
            let now = chosen.unwrap_or(0);
            let line = match first {
                0x21 => now.saturating_sub(seen),
                0x22 => now + seen,
                0x23 => last,
                0x24 => 0,
                0x25 | 0x26 => now.saturating_sub(1),
                _ => now + 1,
            };
            if !items.is_empty() {
                choose(line.min(last));
            }
            0
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            repaint(handle);
            0
        }
        LB_GETTOPINDEX => u32::try_from(control(handle).top).unwrap_or(0),
        LB_SETTOPINDEX => {
            change(handle, |control| control.top = first as usize);
            repaint(handle);
            0
        }
        LB_SETITEMHEIGHT => {
            change(handle, |control| control.line = second.cast_signed());
            0
        }
        LB_GETITEMHEIGHT => lines(handle, &look).0.cast_unsigned(),
        WM_PAINT => {
            with_paint(handle, first, |context, look| paint_list(handle, context, look));
            0
        }
        _ => {
            if let Some(answer) = common(handle, number, first, second) {
                return answer;
            }
            let Some(answer) = lists::answer(handle, number, first, second, false) else {
                return def_window_proc(handle, number, first, second);
            };
            if number == LB_SETCURSEL {
                show_chosen(handle, &look);
            } else if matches!(number, 0x180..=0x184) {
                if number == 0x184 {
                    change(handle, |control| control.top = 0);
                }
                repaint(handle);
            }
            answer
        }
    }
}

const DRAWN_BY_PROGRAM: u32 = 0x30;

fn paint_list(handle: u32, context: u32, look: &Look) {
    const OF_LIST: u32 = 2;
    const ONE_LINE: u32 = 0x24;
    if look.style & DRAWN_BY_PROGRAM != 0 && control(handle).line == 0 {
        ask_height(handle, look, OF_LIST);
    }
    gdi32::choose_letters(context, look.font, super::system_color(8));
    // The list of a box with choices has no parent to ask.
    let brush = match send(look.parent, WM_CTLCOLORLISTBOX, context, handle) {
        0 => gdi32::box_colors(context),
        brush => brush,
    };
    let color = gdi32::text_color(context);
    let _ = gdi32::fill_rect(context, [0, 0, look.width, look.height], brush);
    let ((items, chosen), (height, seen)) = (lists::contents(handle), lines(handle, look));
    let top = control(handle).top;
    let width = look.width - bar_of(handle, look).map_or(0, |_| BAR);
    for (line, (text, data)) in items.iter().enumerate().skip(top).take(seen + 1) {
        let y = i32::try_from(line - top).unwrap_or(0) * height;
        let place = [0, y, width, y + height];
        let is_chosen = chosen == Some(line);
        if look.style & DRAWN_BY_PROGRAM != 0 {
            let state = if is_chosen { IS_CHOSEN } else { 0 } | if look.has_focus && is_chosen { HAS_FOCUS } else { 0 };
            ask_to_draw(handle, look, OF_LIST, u32::try_from(line).unwrap_or(0), state, context, place, *data);
            continue;
        }
        if is_chosen {
            let _ = gdi32::fill_rect(context, place, CHOSEN);
        }
        gdi32::choose_letters(context, look.font, if is_chosen { super::system_color(14) } else { color });
        let _ = gdi32::draw_text(context, text, [2, y, width, y + height], ONE_LINE);
    }
    if let Some(bar) = bar_of(handle, look) {
        bar.paint(context);
    }
}

/// `MEASUREITEMSTRUCT`: the program says how tall its lines are.
fn ask_height(handle: u32, look: &Look, kind: u32) {
    let Ok(place) = state::get().heaps().take(24) else { return };
    let height = gdi32::letter_size(look.font)[1].cast_unsigned();
    if Address(place).write_numbers(&[kind, look.id, 0, look.width.cast_unsigned(), height, 0]).is_ok() {
        send(look.parent, WM_MEASUREITEM, look.id, place);
        let height = Address(place).after(16).and_then(Address::read_u32).unwrap_or(height);
        change(handle, |control| control.line = height.cast_signed().clamp(1, 200));
    }
    state::get().heaps().give_back(place);
}

/// A box with one of several choices, which opens a list with them.
extern "stdcall" fn choice(handle: u32, number: u32, first: u32, second: u32) -> u32 {
    const CB_SETCURSEL: u32 = 0x14E;
    const CBN_SELCHANGE: u32 = 1;
    let Some(look) = look(handle) else { return 0 };
    match number {
        WM_GETDLGCODE => 0x81,
        WM_ERASEBKGND => 1,
        // While the list is closed, the window is only the box, or it would be over what is below.
        frames::WM_WINDOWPOSCHANGING => {
            if let Ok(numbers) = Address(second).read_numbers::<7>() {
                let mut numbers = numbers;
                numbers[5] = numbers[5].min(closed_height(look.font).cast_unsigned());
                let _ = Address(second).write_numbers(&numbers);
            }
            0
        }
        WM_SETFONT => {
            common(handle, number, first, second);
            frames::measure_again(handle);
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            frames::focus(handle);
            if control(handle).other == 0 {
                open_choices(handle, &look)
            } else {
                close_choices(handle, false)
            }
            0
        }
        WM_KEYDOWN if matches!(first, 0x25..=0x28) => {
            let (items, chosen) = lists::contents(handle);
            let line = match (first, chosen) {
                (0x25 | 0x26, chosen) => chosen.unwrap_or(0).saturating_sub(1),
                (_, None) => 0,
                (_, Some(chosen)) => (chosen + 1).min(items.len().saturating_sub(1)),
            };
            if !items.is_empty() {
                lists::answer(handle, CB_SETCURSEL, u32::try_from(line).unwrap_or(0), 0, false);
                repaint(handle);
                tell_parent(handle, CBN_SELCHANGE);
            }
            0
        }
        WM_SETFOCUS => {
            repaint(handle);
            0
        }
        WM_KILLFOCUS => {
            if first != control(handle).other {
                close_choices(handle, false);
            }
            repaint(handle);
            0
        }
        WM_PAINT => {
            with_paint(handle, first, |context, look| paint_choice(handle, context, look));
            0
        }
        _ => {
            if number != WM_SETTEXT
                && let Some(answer) = common(handle, number, first, second)
            {
                return answer;
            }
            let Some(answer) = lists::answer(handle, number, first, second, false) else {
                return def_window_proc(handle, number, first, second);
            };
            repaint(handle);
            answer
        }
    }
}

fn paint_choice(handle: u32, context: u32, look: &Look) {
    const OF_CHOICE: u32 = 3;
    const ONE_LINE: u32 = 0x24;
    let height = choice_height(look);
    let whole = [0, 0, look.width, height];
    let is_disabled = look.style & WS_DISABLED != 0;
    gdi32::choose_letters(context, look.font, super::system_color(if is_disabled { 16 } else { 8 }));
    let brush = send(look.parent, WM_CTLCOLOREDIT, context, handle);
    let color = gdi32::text_color(context);
    let _ = gdi32::fill_rect(context, whole, brush);
    paint_edge(context, whole, false);
    let arrow = [look.width - 18, 2, look.width - 2, height - 2];
    let (items, chosen) = lists::contents(handle);
    if let Some((text, data)) = chosen.and_then(|chosen| items.get(chosen)) {
        let place = [2, 2, arrow[0], height - 2];
        if look.style & DRAWN_BY_PROGRAM == 0 {
            gdi32::choose_letters(context, look.font, color);
            let _ = gdi32::draw_text(context, text, [5, 2, arrow[0], height - 2], ONE_LINE);
        } else {
            let line = u32::try_from(chosen.unwrap_or(0)).unwrap_or(0);
            ask_to_draw(handle, look, OF_CHOICE, line, 0x1000, context, place, *data);
        }
    }
    let _ = gdi32::fill_rect(context, arrow, GRAY);
    paint_edge(context, arrow, control(handle).other == 0);
    for step in 0..4 {
        let (x, y) = (i32::midpoint(arrow[0], arrow[2]), height / 2 - 2 + step);
        let _ =
            gdi32::fill_rect(context, [x - 4 + step, y, x + 3 - step, y + 1], if is_disabled { SHADOW } else { BLACK });
    }
}

fn choice_height(look: &Look) -> i32 {
    closed_height(look.font).min(look.height.max(1))
}

/// The program gives the height of the box and its list together: this is the one of the box.
fn closed_height(font: u32) -> i32 {
    gdi32::letter_size(font)[1] + 8
}

fn open_choices(handle: u32, look: &Look) {
    const BORDER: u32 = 0x0080_0000;
    const MOST: i32 = 10;
    let (items, chosen) = lists::contents(handle);
    let Some([left, top, right, _]) = state::get().windows().place(handle) else { return };
    let line = gdi32::letter_size(look.font)[1];
    let height = i32::try_from(items.len()).unwrap_or(1).clamp(1, MOST) * line + 2;
    let below = top + choice_height(look);
    let (_, inside) = frames::inside_game([left, below, right - left, height]);
    // Without room below, it is above.
    let top = if inside < below { top - height } else { below };
    let place = [left, top, right - left, height].map(i32::cast_unsigned);
    let owner = state::get().windows().outermost(handle);
    let [x, y, width, height] = place;
    let class = crate::messages::ClassName::Text("listbox".to_owned());
    let bar = if items.len() > MOST as usize { HAS_BAR } else { 0 };
    let details = [0, 0, 0, owner, height, width, y, x, 0x8000_0000 | BORDER | bar, 0, 0, 0x88];
    let list = super::windows::create(Ok(class), Vec::new(), details);
    if list == 0 {
        return;
    }
    if let Some(window) = state::get().windows().get(list) {
        window.whole.font = look.font;
    }
    for (text, _) in &items {
        lists::add(list, text);
    }
    if let Some(chosen) = chosen {
        send(list, 0x186, u32::try_from(chosen).unwrap_or(0), 0);
    }
    change(handle, |control| control.other = list);
    change(list, |control| control.other = handle);
    const WITHOUT_ACTIVE: u32 = 4;
    frames::show(list, WITHOUT_ACTIVE);
    state::get().windows().put(list, true);
    frames::follow();
}

/// Closes the list, and maybe takes what was chosen in it.
fn close_choices(handle: u32, is_taken: bool) {
    const CB_SETCURSEL: u32 = 0x14E;
    const CBN_SELCHANGE: u32 = 1;
    let list = change(handle, |control| std::mem::take(&mut control.other));
    if list == 0 {
        return;
    }
    let chosen = lists::contents(list).1.filter(|_| is_taken);
    frames::destroy(list);
    if let Some(chosen) = chosen {
        lists::answer(handle, CB_SETCURSEL, u32::try_from(chosen).unwrap_or(0), 0, false);
        repaint(handle);
        tell_parent(handle, CBN_SELCHANGE);
    }
}

/// What the windows of these classes do with their messages, for `GetClassInfoA`.
pub fn procedure_address() -> u32 {
    procedure as *const () as u32
}

extern "stdcall" fn procedure(window: u32, number: u32, first: u32, second: u32) -> u32 {
    if number == WM_PAINT && is_seen(window) {
        let class = state::get().windows().get(window).map(|window| window.class.clone()).unwrap_or_default();
        let missing = state::get().modules().missing(format!("the window of the class {class}"));
        if let Ok(missing) = missing {
            return call_game(missing, [window, number, first, second]);
        }
    }
    lists::answer(window, number, first, second, false)
        .unwrap_or_else(|| def_window_proc(window, number, first, second))
}

fn is_seen(window: u32) -> bool {
    let has_size = state::get().windows().get(window).is_some_and(|window| window.width > 0 && window.height > 0);
    has_size && is_window_visible(window) != FALSE
}

#[cfg(test)]
mod tests {
    use super::Bar;

    #[test]
    fn bars_move_what_is_seen() {
        assert!(Bar::new([100, 100], [5, 5, 0]).is_none(), "all is seen");
        let bar = Bar::new([100, 132], [40, 10, 50]).expect("there is more");
        assert_eq!(bar.top, 30, "no further than the last ones");
        assert_eq!(bar.piece(), (16 + 75, 16 + 100));
        assert_eq!((bar.press(5, 1, false), bar.press(130, 1, false)), (29, 30));
        assert_eq!((bar.press(20, 1, false), bar.press(500, 1, true), bar.press(-9, 1, true)), (0, 30, 0));
        assert!(bar.has(84) && !bar.has(83));
    }
}
