//! The joysticks of the first Windows, which are the controllers of the user.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use wintux_core::pad::{COUNT, Joystick};

use crate::clock;
use crate::guest::Address;
use crate::messages::Message;
use crate::pads;
use crate::state;

const NO_ERROR: u32 = 0;
/// `MMSYSERR_BADDEVICEID`.
const NO_SUCH_JOYSTICK: u32 = 2;
/// `JOYERR_PARMS`.
const WRONG: u32 = 165;
/// `JOYERR_NOCANDO`.
const CANNOT: u32 = 166;
/// `JOYERR_UNPLUGGED`.
const UNPLUGGED: u32 = 167;

/// How far each axis goes.
const LAST: u32 = 0xFFFF;
/// Milliseconds between two readings of a joystick that is captured.
const SHORTEST_PERIOD: u32 = 10;
const LONGEST_PERIOD: u32 = 1000;

/// How many the driver has room for. Without a controller there is no driver: installers then leave out what is for
/// them.
pub extern "stdcall" fn joy_count() -> u32 {
    if pads::joystick(0, false).is_some() { pads::MOST } else { 0 }
}

fn find(number: u32, asks_cross: bool) -> Result<Joystick, u32> {
    if number >= pads::MOST {
        return Err(NO_SUCH_JOYSTICK);
    }
    pads::joystick(number, asks_cross).ok_or(UNPLUGGED)
}

fn answer(result: Result<(), u32>) -> u32 {
    result.err().unwrap_or(NO_ERROR)
}

/// `JOYCAPSA`.
pub extern "stdcall" fn joy_details(number: u32, to: Address, size: u32) -> u32 {
    const NAME: &[u8] = b"Controller";
    const MAKER_AND_MODEL: u32 = 0x0001_0001;
    const WHOLE: usize = 404;
    /// In the first versions, up to the longest period.
    const FIRST: usize = 72;
    const HAS_Z: u32 = 1;
    const HAS_R: u32 = 2;
    const HAS_CROSS: u32 = 0x10;
    const HAS_EIGHT_WAYS: u32 = 0x20;
    answer(find(number, true).and_then(|_| {
        let size = size as usize;
        if size < FIRST {
            return Err(WRONG);
        }
        let mut details = Vec::with_capacity(WHOLE);
        details.extend(MAKER_AND_MODEL.to_le_bytes());
        details.extend(NAME);
        details.resize(4 + 32, 0);
        let buttons = u32::try_from(COUNT).unwrap_or(0);
        let numbers = [
            // The first and the last positions of X, Y and Z.
            [0, LAST, 0, LAST, 0, LAST].as_slice(),
            &[buttons, SHORTEST_PERIOD, LONGEST_PERIOD],
            // Of R, U and V: the last two do not exist.
            &[0, LAST, 0, 0, 0, 0],
            // The axes that a joystick may have and that this one has, and the buttons that one may have.
            &[HAS_Z | HAS_R | HAS_CROSS | HAS_EIGHT_WAYS, 6, 4, 32],
        ];
        details.extend(numbers.concat().into_iter().flat_map(u32::to_le_bytes));
        // The names of its key in the registry and of its driver, which nobody looks for.
        details.resize(WHOLE, 0);
        to.write(&details[..size.min(WHOLE)]).map_err(|_| WRONG)
    }))
}

/// `JOYINFO`.
pub extern "stdcall" fn joy_position(number: u32, to: Address) -> u32 {
    answer(find(number, false).and_then(|joystick| {
        let [x, y, z, _] = joystick.axes;
        to.write_numbers(&[x, y, z, first_buttons(&joystick)]).map_err(|_| WRONG)
    }))
}

/// The four that the first functions tell.
fn first_buttons(joystick: &Joystick) -> u32 {
    joystick.buttons & 0xF
}

/// `JOYINFOEX`.
pub extern "stdcall" fn joy_position_and_more(number: u32, to: Address) -> u32 {
    const SIZE: u32 = 52;
    /// The cross, in one of its two forms.
    const ASKS_CROSS: u32 = 0x40 | 0x200;
    const CROSS_AT_REST: u32 = 0xFFFF;
    let Ok([size, asked]) = to.read_numbers() else { return WRONG };
    if size < SIZE {
        return WRONG;
    }
    answer(find(number, asked & ASKS_CROSS != 0).and_then(|joystick| {
        let [x, y, z, r] = joystick.axes;
        let count = joystick.buttons.count_ones();
        let cross = joystick.cross.unwrap_or(CROSS_AT_REST);
        to.write_numbers(&[size, asked, x, y, z, r, 0, 0, joystick.buttons, count, cross]).map_err(|_| WRONG)
    }))
}

/// Who receives the messages of each joystick that is captured, and how many times that changed.
static CAPTURED: Mutex<[(Option<u32>, u32); 2]> = Mutex::new([(None, 0); 2]);

fn capture(number: u32, window: Option<u32>) -> Option<u32> {
    let mut captured = CAPTURED.lock().unwrap_or_else(PoisonError::into_inner);
    let (owner, changes) = captured.get_mut(number as usize)?;
    if owner.is_some() && window.is_some() {
        return None;
    }
    *owner = window;
    *changes += 1;
    Some(*changes)
}

/// The window receives a message each time that the joystick is read or, if asked, each time that it changes.
pub extern "stdcall" fn joy_set_capture(window: u32, number: u32, period: u32, only_changes: u32) -> u32 {
    if let Err(error) = find(number, false) {
        return error;
    }
    if state::get().windows().get(window).is_none() {
        return WRONG;
    }
    let Some(turn) = capture(number, Some(window)) else { return CANNOT };
    let period = Duration::from_millis(period.clamp(SHORTEST_PERIOD, LONGEST_PERIOD).into());
    let read = move || {
        let mut before = None;
        loop {
            std::thread::sleep(period);
            let captured = CAPTURED.lock().unwrap_or_else(PoisonError::into_inner)[number as usize];
            if captured != (Some(window), turn) {
                return;
            }
            // One that was disconnected may return.
            let Some(joystick) = pads::joystick(number, false) else { continue };
            let messages = messages(before.as_ref(), &joystick, number, only_changes != 0);
            before = Some(joystick);
            let mut windows = state::get().windows();
            let Some(thread) = windows.get(window).map(|window| window.thread) else {
                drop(windows);
                capture(number, None);
                return;
            };
            for (number, first, second) in messages {
                let message =
                    Message { window, number, first, second, time: clock::milliseconds(), pointer: windows.pointer };
                windows.post(thread, message);
            }
        }
    };
    if std::thread::Builder::new().stack_size(0x4_0000).spawn(read).is_err() {
        capture(number, None);
        return CANNOT;
    }
    NO_ERROR
}

/// Nothing captured is not an error.
pub extern "stdcall" fn joy_release_capture(number: u32) -> u32 {
    if number >= pads::MOST {
        return NO_SUCH_JOYSTICK;
    }
    capture(number, None);
    NO_ERROR
}

/// What a window is told of a joystick: each message with its two values.
fn messages(before: Option<&Joystick>, now: &Joystick, number: u32, only_changes: bool) -> Vec<(u32, u32, u32)> {
    const MOVED: u32 = 0x3A0;
    const MOVED_Z: u32 = 0x3A2;
    const BUTTON_DOWN: u32 = 0x3B5;
    const BUTTON_UP: u32 = 0x3B7;
    let buttons = first_buttons(now);
    let old_buttons = before.map_or(0, first_buttons);
    let [x, y, z, _] = now.axes;
    let place = x | y << 16;
    let has_moved = |axes: std::ops::Range<usize>| {
        !only_changes || before.is_none_or(|before| before.axes[axes.clone()] != now.axes[axes])
    };
    let mut messages = Vec::new();
    if has_moved(0..2) {
        messages.push((MOVED + number, buttons, place));
    }
    if has_moved(2..3) {
        messages.push((MOVED_Z + number, buttons, z));
    }
    // With the ones that changed, eight bits above.
    for (kind, changed) in [(BUTTON_DOWN, buttons & !old_buttons), (BUTTON_UP, old_buttons & !buttons)] {
        if changed != 0 {
            messages.push((kind + number, buttons | changed << 8, place));
        }
    }
    messages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_is_told_of_what_changed() {
        let rest = Joystick { axes: [0x7FFF; 4], buttons: 0, cross: None };
        let pressed = Joystick { axes: [0, 0x7FFF, 0x7FFF, 0x7FFF], buttons: 0b10_0010, ..rest };
        assert_eq!(messages(Some(&rest), &rest, 0, true), []);
        assert_eq!(messages(Some(&rest), &rest, 1, false), [(0x3A1, 0, 0x7FFF_7FFF), (0x3A3, 0, 0x7FFF)]);
        assert_eq!(messages(Some(&rest), &pressed, 0, true), [(0x3A0, 2, 0x7FFF_0000), (0x3B5, 0x202, 0x7FFF_0000)]);
        assert_eq!(messages(Some(&pressed), &rest, 0, true), [(0x3A0, 0, 0x7FFF_7FFF), (0x3B7, 0x200, 0x7FFF_7FFF)]);
    }
}
