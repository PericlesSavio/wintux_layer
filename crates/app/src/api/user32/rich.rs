//! The `RICHEDIT` box of Windows, which shows a text with fonts and colors. Only to read: nothing is written in it.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::rich_text::{self, Piece, RichText};

use super::controls::{self, BAR, Bar, HAS_BAR, Look};
use super::queue::def_window_proc;
use super::{frames, system_color};
use crate::api::gdi32;
use crate::call::call_game;
use crate::guest::Address;
use crate::messages::{
    WM_ERASEBKGND, WM_GETDLGCODE, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT,
    WM_SETTEXT,
};
use crate::state;

const EM_SETBKGNDCOLOR: u32 = 0x443;
const EM_STREAMIN: u32 = 0x449;
/// The space around the text.
const EDGE: i32 = 2;
/// How much the text moves with an arrow.
const STEP: i32 = 16;

#[derive(Default)]
struct Rich {
    text: RichText,
    background: Option<u32>,
    /// A font for each style of the text.
    fonts: Vec<u32>,
    /// Where the letters go, for a width.
    placed: Option<(i32, Vec<Piece>, i32)>,
    /// How much of the text is above what is seen, in pixels.
    top: i32,
}

static BOXES: Mutex<BTreeMap<u32, Rich>> = Mutex::new(BTreeMap::new());

fn boxes() -> MutexGuard<'static, BTreeMap<u32, Rich>> {
    BOXES.lock().unwrap_or_else(PoisonError::into_inner)
}

fn change<T>(handle: u32, action: impl FnOnce(&mut Rich) -> T) -> T {
    action(boxes().entry(handle).or_default())
}

pub fn forget(handle: u32) {
    let fonts = boxes().remove(&handle).map(|old| old.fonts).unwrap_or_default();
    fonts.into_iter().for_each(gdi32::delete);
}

fn show(handle: u32, data: &[u8]) {
    const POINT: i32 = 72;
    const DOTS_PER_INCH: i32 = 96;
    let text = rich_text::read(data);
    let font = |style: &rich_text::Style| {
        let height = -(style.size * DOTS_PER_INCH / POINT / 2).max(1);
        gdi32::add_font(&style.font, height, 0, if style.is_bold { 700 } else { 400 })
    };
    let fonts = text.styles.iter().map(font).collect();
    let old = change(handle, |rich| {
        (rich.text, rich.placed, rich.top) = (text, None, 0);
        std::mem::replace(&mut rich.fonts, fonts)
    });
    old.into_iter().for_each(gdi32::delete);
    controls::repaint(handle);
}

/// The text of `EDITSTREAM`, which the program gives a part at a time.
fn read_stream(stream: Address) -> Vec<u8> {
    const PART: u32 = 0x1000;
    const LARGEST: usize = 0x100_0000;
    let mut data = Vec::new();
    let Ok([cookie, _, callback]) = stream.read_numbers() else { return data };
    let Ok(place) = state::get().heaps().take(PART + 4) else { return data };
    let part = Address(place + 4);
    while data.len() < LARGEST {
        if Address(place).write_u32(0).is_err() {
            break;
        }
        let error = call_game(callback, [cookie, part.0, PART, place]);
        let count = Address(place).read_u32().unwrap_or(0).min(PART);
        let mut bytes = vec![0; count as usize];
        if error != 0 || count == 0 || part.read(&mut bytes).is_err() {
            let _ = stream.after(4).and_then(|place| place.write_u32(error));
            break;
        }
        data.extend(bytes);
    }
    state::get().heaps().give_back(place);
    data
}

/// Places the letters, when they are not yet, and gives the bar.
fn bar_of(handle: u32, look: &Look) -> Option<Bar> {
    const DOTS_PER_INCH: i32 = 96;
    let bar_width = if look.style & HAS_BAR == 0 { 0 } else { BAR };
    let width = look.width - bar_width - EDGE * 2;
    let missing = change(handle, |rich| {
        let is_placed = rich.placed.as_ref().is_some_and(|(placed, ..)| *placed == width);
        (!is_placed).then(|| (rich.text.clone(), rich.fonts.clone()))
    });
    if let Some((text, fonts)) = missing {
        let size = |style: usize, letters: &[u8]| gdi32::text_size(fonts.get(style).copied().unwrap_or(0), letters);
        let (pieces, height) = rich_text::place(&text, width, DOTS_PER_INCH, size);
        change(handle, |rich| rich.placed = Some((width, pieces, height)));
    }
    let (height, top) = change(handle, |rich| (rich.placed.as_ref().map_or(0, |placed| placed.2), rich.top));
    if bar_width == 0 {
        return None;
    }
    Bar::new([look.width, look.height], [height + EDGE * 2, look.height, top])
}

fn paint(handle: u32, context: u32, look: &Look) {
    const WINDOW: u32 = 5;
    const LETTERS: u32 = 8;
    // As they are, in one line, without marks.
    const FLAGS: u32 = 0x920;
    let bar = bar_of(handle, look);
    let (background, fonts, colors, pieces, top) = change(handle, |rich| {
        let colors: Vec<Option<u32>> = rich.text.styles.iter().map(|style| style.color).collect();
        let pieces = rich.placed.as_ref().map(|(_, pieces, _)| pieces.clone()).unwrap_or_default();
        (rich.background, rich.fonts.clone(), colors, pieces, rich.top)
    });
    let color = background.unwrap_or_else(|| system_color(WINDOW));
    gdi32::fill_with_color(context, [0, 0, look.width, look.height], color);
    for Piece { x, y, style, text } in pieces {
        let y = y + EDGE - top;
        let font = fonts.get(style).copied().unwrap_or(0);
        if y < look.height && y + 200 > 0 {
            let color = colors.get(style).copied().flatten().unwrap_or_else(|| system_color(LETTERS));
            gdi32::choose_letters(context, font, color);
            let _ = gdi32::draw_text(context, &text, [x + EDGE, y, look.width, look.height], FLAGS);
        }
    }
    if let Some(bar) = bar {
        bar.paint(context);
    }
}

fn go(handle: u32, top: i32) {
    change(handle, |rich| rich.top = top);
    controls::repaint(handle);
}

pub extern "stdcall" fn procedure(handle: u32, number: u32, first: u32, second: u32) -> u32 {
    const LARGEST: u32 = 0x100_0000;
    let Some(look) = controls::look(handle) else { return 0 };
    match number {
        // It wants the arrows.
        WM_GETDLGCODE => 0x81,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            controls::with_paint(handle, first, |context, look| paint(handle, context, look));
            0
        }
        WM_SETTEXT => {
            let text = Address(second).read_text(LARGEST).ok().flatten().unwrap_or_default();
            show(handle, &text);
            1
        }
        EM_STREAMIN => {
            let data = read_stream(Address(second));
            show(handle, &data);
            u32::try_from(data.len()).unwrap_or(0)
        }
        EM_SETBKGNDCOLOR => {
            let color = (first == 0).then_some(second);
            let old = change(handle, |rich| std::mem::replace(&mut rich.background, color));
            controls::repaint(handle);
            old.unwrap_or_else(|| system_color(5))
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            frames::focus(handle);
            let (x, y) = frames::point(second);
            if let Some(bar) = bar_of(handle, &look).filter(|bar| bar.has(x)) {
                if (BAR..look.height - BAR).contains(&y) {
                    super::focus::set_capture(handle);
                }
                go(handle, bar.press(y, STEP, false));
            }
            0
        }
        WM_MOUSEMOVE | WM_LBUTTONUP => {
            let is_dragged = state::get().windows().capture == Some(handle);
            if is_dragged && number == WM_LBUTTONUP {
                super::focus::release_capture();
            } else if is_dragged && let Some(bar) = bar_of(handle, &look) {
                go(handle, bar.press(frames::point(second).1, STEP, true));
            }
            0
        }
        WM_KEYDOWN if matches!(first, 0x21..=0x28) => {
            if let Some(bar) = bar_of(handle, &look) {
                let last = bar.count - bar.seen;
                let top = match first {
                    0x21 => bar.top - bar.seen + STEP,
                    0x22 => bar.top + bar.seen - STEP,
                    0x23 => last,
                    0x24 => 0,
                    0x25 | 0x26 => bar.top - STEP,
                    _ => bar.top + STEP,
                };
                go(handle, top.clamp(0, last));
            }
            0
        }
        _ => controls::common(handle, number, first, second)
            .unwrap_or_else(|| def_window_proc(handle, number, first, second)),
    }
}
