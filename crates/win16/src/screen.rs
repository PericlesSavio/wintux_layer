//! What a program shows when its windows are inside another one, and what the user does there: for `Display::Inside`.
//! Everything may be called from any thread.

use crate::gui::cursor::{self, Shape};
use crate::gui::user;
use std::sync::atomic::{AtomicBool, Ordering};

/// The screen of the program: the one of the first computers with Windows 3.x in colors.
pub(crate) const SIZE: (usize, usize) = (640, 480);

static IS_INSIDE: AtomicBool = AtomicBool::new(false);
/// The user went to another program, and did nothing here since then.
static IS_AWAY: AtomicBool = AtomicBool::new(false);

pub(crate) fn start(size: Option<(usize, usize)>) {
    let (width, height) = size.unwrap_or(SIZE);
    user::set_screen(width, height);
    IS_INSIDE.store(true, Ordering::Relaxed);
}

/// Whether all the windows are inside another one. There, a minimized window could not be brought back.
pub(crate) fn is_inside() -> bool {
    IS_INSIDE.load(Ordering::Relaxed)
}

/// It changes when there may be something new in `picture`.
pub fn version() -> u64 {
    user::frame_version()
}

/// All the windows, over the color of the desktop: the width, the height and the colors, as `0xRRGGBB`. `None` before
/// the program starts.
pub fn picture() -> Option<(usize, usize, Vec<u32>)> {
    if !is_inside() {
        return None;
    }
    let (width, height, mut colors) = user::composite();
    colors.iter_mut().for_each(|color| *color &= 0xFF_FFFF);
    Some((width, height, colors))
}

/// What the user did, in the words of `Options::events`.
pub fn send(events: &str) {
    if IS_AWAY.swap(false, Ordering::Relaxed) {
        user::push_events(&format!("focus {}", user::active_window()));
    }
    user::push_events(events);
}

/// The mouse is there. Unlike `send`, it does not bring the user back to the program.
pub fn point(x: i32, y: i32) {
    user::push_events(&format!("m {x} {y}"));
}

/// The user went to another program.
pub fn leave() {
    if !IS_AWAY.swap(true, Ordering::Relaxed) {
        user::push_events("focus 0");
    }
}

/// Asks the window in use to close, as its own menu does. Returns whether there is one.
pub fn ask_to_close() -> bool {
    let window = user::active_window();
    if window != 0 {
        send(&format!("sys {window} {}", user::SC_CLOSE));
    }
    window != 0
}

/// Where the program put the pointer, if it did.
pub fn take_moved() -> Option<(i32, i32)> {
    user::take_warp()
}

/// From 0 to 100.
pub fn set_volume(percent: u8) {
    crate::host::pulse::set_volume(percent);
}

/// The pointer that the program wants.
pub enum Pointer {
    /// The usual one of the desktop.
    Arrow,
    /// Dots over the picture, from their corner. A program that hides the pointer has none.
    Dots { corner: (i32, i32), dots: Vec<(i32, i32, u32)> },
}

/// A number for each pointer.
pub fn pointer_kind() -> u32 {
    cursor::current()
}

pub fn pointer() -> Pointer {
    let (x, y) = user::pointer();
    match cursor::shape(cursor::current()) {
        Shape::Bitmap { w, hot, black, mask, .. } => {
            let place = |at: usize| ((at % w) as i32, (at / w) as i32);
            let color = |at: usize| if black[at] { BLACK } else { WHITE };
            let dots = (0..mask.len()).filter(|&at| mask[at]).map(|at| (place(at).0, place(at).1, color(at)));
            Pointer::Dots { corner: (x - hot.0 as i32, y - hot.1 as i32), dots: dots.collect() }
        }
        Shape::Font(glyph) => match lines(glyph) {
            Some(is_black) => Pointer::Dots { corner: (x, y), dots: outlined(is_black) },
            None => Pointer::Arrow,
        },
        Shape::Arrow => Pointer::Arrow,
    }
}

const BLACK: u32 = 0;
const WHITE: u32 = 0xFF_FFFF;
/// How far the drawn cursors go from their middle.
const REACH: i32 = 8;

/// The cursors that tell a direction, which the arrow of the desktop would not: their black dots, from the middle. By
/// the glyph of the X11 font.
fn lines(glyph: u16) -> Option<fn(i32, i32) -> bool> {
    /// A line from side to side, with a head of five dots at each end.
    fn across(x: i32, y: i32) -> bool {
        x.abs() <= REACH && (y == 0 || y.abs() <= (REACH - x.abs()).min(4) && x.abs() >= REACH - 4)
    }
    /// The same, from the top left corner to the bottom right one.
    fn diagonal(x: i32, y: i32) -> bool {
        const END: i32 = 6;
        x.abs() <= END && y.abs() <= END && (x == y || (x + y).abs() >= END + 2)
    }
    Some(match glyph {
        108 => across,
        116 => |x, y| across(y, x),
        14 => diagonal,
        12 => |x, y| diagonal(-x, y),
        34 => |x, y| (x == 0 || y == 0) && x.abs().max(y.abs()) <= REACH,
        _ => return None,
    })
}

/// The black dots, with white ones around them to be seen over any color.
fn outlined(is_black: fn(i32, i32) -> bool) -> Vec<(i32, i32, u32)> {
    let around = -REACH - 1..=REACH + 1;
    let near = |x: i32, y: i32| (-1..=1).any(|down| (-1..=1).any(|right| is_black(x + right, y + down)));
    let color = |(x, y)| is_black(x, y).then_some(BLACK).or(near(x, y).then_some(WHITE)).map(|color| (x, y, color));
    around.clone().flat_map(|y| around.clone().map(move |x| (x, y))).filter_map(color).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursors_of_direction_go_where_they_say() {
        let size = |glyph| {
            let dots = outlined(lines(glyph).unwrap());
            let most = |at: fn(&(i32, i32, u32)) -> i32| dots.iter().map(at).max().unwrap();
            (most(|dot| dot.0), most(|dot| dot.1))
        };
        assert_eq!((size(108), size(116)), ((9, 5), (5, 9)));
        assert_eq!((size(14), size(12), size(34)), ((7, 7), (7, 7), (9, 9)));
        let [down, up] = [14, 12].map(|glyph| lines(glyph).unwrap());
        assert!(down(5, 5) && !down(5, -5) && up(5, -5) && !up(5, 5));
        assert!(lines(152).is_none());
    }
}
