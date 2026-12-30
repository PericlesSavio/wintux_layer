//! The box where a line of text is written, of the class `edit` that Windows has for every program. It draws itself
//! on the screen, over what the game draws.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use wintux_core::edit::Edit;
use wintux_core::text::same_name;

use super::queue::{def_window_proc, send};
use crate::api::gdi32;
use crate::guest::Address;
use crate::messages::{
    Class, ClassName, WM_CHAR, WM_COMMAND, WM_CTLCOLOREDIT, WM_ERASEBKGND, WM_GETFONT, WM_KILLFOCUS, WM_NCDESTROY,
    WM_PAINT, WM_SETFOCUS, WM_SETFONT, pair,
};
use crate::state;

const EM_GETSEL: u32 = 0xB0;
const EM_SETSEL: u32 = 0xB1;
const EM_GETLINECOUNT: u32 = 0xBA;
const EM_LINELENGTH: u32 = 0xC1;
const EM_GETLINE: u32 = 0xC4;
const EM_LIMITTEXT: u32 = 0xC5;

/// How a box is, besides its text, which is the one of its window.
#[derive(Clone, Copy, Default)]
struct Box {
    edit: Edit,
    font: u32,
    /// How many times the program hid the caret without showing it again.
    hidden: u32,
}

static BOXES: Mutex<BTreeMap<u32, Box>> = Mutex::new(BTreeMap::new());

/// The class, when it is the one asked for.
pub fn class(name: &ClassName) -> Option<Class> {
    let ClassName::Text(name) = name else { return None };
    same_name(name, "edit").then(|| Class {
        name: "edit".to_owned(),
        procedure: procedure_address(),
        cursor: 0,
        background: 0,
        window_bytes: 0,
        has_double_clicks: false,
    })
}

pub fn procedure_address() -> u32 {
    procedure as *const () as u32
}

/// What a box does with a message, for `controls`.
pub fn call([window, number, first, second]: [u32; 4]) -> u32 {
    procedure(window, number, first, second)
}

fn with_box<T>(window: u32, action: impl FnOnce(&mut Box) -> T) -> T {
    let mut boxes = BOXES.lock().unwrap_or_else(PoisonError::into_inner);
    action(boxes.entry(window).or_default())
}

/// Hides the caret of a box, or shows it after as many times. In other windows there is none.
pub fn change_caret(window: u32, is_hidden: bool) {
    {
        let mut boxes = BOXES.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(found) = boxes.get_mut(&window) else { return };
        found.hidden = if is_hidden { found.hidden.saturating_add(1) } else { found.hidden.saturating_sub(1) };
    }
    needs_paint(window);
}

fn text_length(window: u32) -> usize {
    state::get().windows().get(window).map_or(0, |window| window.text.len())
}

/// Copies the line without an end. The size of the place for it is in its first two bytes.
fn copy_line(window: u32, place: Address) -> u32 {
    let Ok(room) = place.read_u32().map(|start| start as usize & 0xFFFF) else { return 0 };
    let text = state::get().windows().get(window).map(|window| window.text.clone()).unwrap_or_default();
    let line = &text[..text.len().min(room)];
    if place.write(line).is_err() {
        return 0;
    }
    u32::try_from(line.len()).unwrap_or(0)
}

extern "stdcall" fn procedure(window: u32, number: u32, first: u32, second: u32) -> u32 {
    match number {
        WM_CHAR => {
            write(window, u8::try_from(first).unwrap_or(b'?'));
            0
        }
        WM_PAINT => {
            paint(window);
            def_window_proc(window, number, first, second)
        }
        // The caret comes and goes.
        WM_SETFOCUS | WM_KILLFOCUS => {
            needs_paint(window);
            0
        }
        WM_SETFONT => {
            with_box(window, |found| found.font = first);
            if second != 0 {
                needs_paint(window);
            }
            0
        }
        // There is only one line, whatever the character it is asked about.
        EM_GETLINECOUNT => 1,
        EM_LINELENGTH => u32::try_from(text_length(window)).unwrap_or(u32::MAX),
        EM_GETLINE => copy_line(window, Address(second)),
        WM_GETFONT => with_box(window, |found| found.font),
        EM_LIMITTEXT => {
            let usual = Edit::default().limit;
            with_box(window, |found| found.edit.limit = if first == 0 { usual } else { first as usize });
            0
        }
        // Where the selection starts and ends. Writing is always at the end.
        EM_GETSEL => {
            let length = text_length(window);
            let start = if with_box(window, |found| found.edit.is_all_selected) { 0 } else { length };
            let [start, end] = [start, length].map(|place| u32::try_from(place).unwrap_or(u32::MAX));
            for (place, value) in [(first, start), (second, end)] {
                if place != 0 {
                    let _ = Address(place).write_u32(value);
                }
            }
            if end > 0xFFFF { u32::MAX } else { start | end << 16 }
        }
        // From the first character to the end, or to -1, is all of it.
        EM_SETSEL => {
            let is_all = first == 0 && (second == u32::MAX || second as usize >= text_length(window));
            with_box(window, |found| found.edit.is_all_selected = is_all);
            needs_paint(window);
            1
        }
        WM_NCDESTROY => {
            BOXES.lock().unwrap_or_else(PoisonError::into_inner).remove(&window);
            def_window_proc(window, number, first, second)
        }
        _ => def_window_proc(window, number, first, second),
    }
}

fn needs_paint(window: u32) {
    if let Some(window) = state::get().windows().get(window) {
        window.needs_paint = true;
    }
}

/// Writes a character, and the window that the box is in learns of it.
fn write(window: u32, character: u8) {
    const EN_CHANGE: i32 = 0x300;
    let mut edit = with_box(window, |found| found.edit);
    let changed = state::get().windows().get(window).and_then(|found| {
        let is_changed = edit.write(&mut found.text, character);
        found.needs_paint |= is_changed;
        is_changed.then_some((found.parent, found.id))
    });
    with_box(window, |found| found.edit = edit);
    if let Some((parent, id)) = changed {
        send(parent, WM_COMMAND, pair(id.cast_signed(), EN_CHANGE), window);
    }
}

/// Paints the background, which the program may do, and then the text, with the colors that the window that the box
/// is in chooses.
fn paint(window: u32) {
    let found = {
        let mut windows = state::get().windows();
        let has_focus = windows.focus == Some(window);
        let found = windows
            .get(window)
            .map(|found| (found.x, found.y, found.width, found.height, found.parent, found.text.clone()));
        found.map(|(x, y, width, height, parent, text)| {
            let corner = windows.get(parent).map_or((0, 0), |parent| (parent.x, parent.y));
            ([corner.0 + x, corner.1 + y, width, height], parent, text, has_focus)
        })
    };
    let Some(([x, y, width, height], parent, text, has_focus)) = found else { return };
    let context = gdi32::window_context(0, [x, y, x + width, y + height]);
    let brush = send(parent, WM_CTLCOLOREDIT, context, window);
    if send(window, WM_ERASEBKGND, context, 0) == 0 && brush != 0 {
        let _ = gdi32::fill_rect(context, [0, 0, width, height], brush);
    }
    let (font, is_hidden) = with_box(window, |found| (found.font, found.hidden > 0));
    let _ = gdi32::draw_box(context, font, [width, height], &text, has_focus && !is_hidden);
    gdi32::release_context(context);
}
