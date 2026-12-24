//! The sizes and the colors of the screen, without DirectDraw.

use wintux_core::pixels::Format;

use crate::api::ddraw::{SIZES, change_mode};
use crate::api::error::{Error, FALSE, success};
use crate::api::{Export, export};
use crate::display::Mode;
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("ChangeDisplaySettingsA", 8, change_display_settings as extern "stdcall" fn(_, _) -> _),
        export("EnumDisplaySettingsA", 12, enum_display_settings as extern "stdcall" fn(_, _, _) -> _),
        export("EnumDisplaySettingsW", 12, enum_wide_display_settings as extern "stdcall" fn(_, _, _) -> _),
    ]
}

// `DEVMODEA`: the places of the fields in use. The ones of printers are left out.
const SIZE: u32 = 36;
const FIELDS: u32 = 40;
const BITS: u32 = 104;
const BIT_COUNT: u32 = 1 << 18;
const WIDTH: u32 = 1 << 19;
const HEIGHT: u32 = 1 << 20;
const FREQUENCY: u32 = 1 << 22;

/// Describes a mode by its number, or the one in use. Fails after the last one, which ends the list.
extern "stdcall" fn enum_display_settings(_device: Address, number: u32, to: Address) -> i32 {
    const DEVICE_MODE_SIZE: u16 = 148;
    describe(number, to, [SIZE, FIELDS, BITS], DEVICE_MODE_SIZE)
}

/// `DEVMODEW` has two names of 32 characters, one before the size and the other after the fields.
extern "stdcall" fn enum_wide_display_settings(_device: Address, number: u32, to: Address) -> i32 {
    const NAME: u32 = 32;
    const DEVICE_MODE_SIZE: u16 = 220;
    describe(number, to, [SIZE + NAME, FIELDS + NAME, BITS + 2 * NAME], DEVICE_MODE_SIZE)
}

/// `places` are the ones of the size, the fields and the bits of a point.
fn describe(number: u32, to: Address, places: [u32; 3], whole_size: u16) -> i32 {
    const CURRENT: u32 = u32::MAX;
    const SAVED: u32 = u32::MAX - 1;
    let mode = match number {
        CURRENT => Some(state::get().display().mode),
        SAVED => Some(Mode::default()),
        _ => [Format::Indexed, Format::Rgb565]
            .into_iter()
            .flat_map(|format| SIZES.map(|(width, height)| Mode { width, height, format }))
            .nth(number as usize),
    };
    let Some(mode) = mode else { return FALSE };
    let write = || {
        let [size, fields, bits] = places;
        to.after(size)?.write(&whole_size.to_le_bytes())?;
        to.after(fields)?.write_u32(BIT_COUNT | WIDTH | HEIGHT | FREQUENCY)?;
        // The flags, which say that it is a normal mode, and how many times it is drawn in a second.
        to.after(bits)?.write_numbers(&[mode.format.bytes() * 8, mode.width, mode.height, 0, 60])?;
        Ok(())
    };
    success(write().map_err(|error: crate::guest::BadAddress| Error::from(error)))
}

/// Without a description, goes back to the usual mode. What the description does not have stays as it is.
extern "stdcall" fn change_display_settings(from: Address, flags: u32) -> i32 {
    const DONE: i32 = 0;
    const BAD_MODE: i32 = -2;
    const BAD_PARAMETER: i32 = -5;
    const ONLY_TEST: u32 = 2;
    let mode = if from == Address(0) {
        Mode::default()
    } else {
        let read =
            || Ok::<_, crate::guest::BadAddress>((from.after(FIELDS)?.read_u32()?, from.after(BITS)?.read_numbers()?));
        let Ok((fields, [bits, width, height])) = read() else { return BAD_PARAMETER };
        let now = state::get().display().mode;
        let format = if fields & BIT_COUNT != 0 { Format::from_bits(bits) } else { Some(now.format) };
        let width = if fields & WIDTH != 0 { width } else { now.width };
        let height = if fields & HEIGHT != 0 { height } else { now.height };
        let Some(format) = format.filter(|_| SIZES.contains(&(width, height))) else { return BAD_MODE };
        Mode { width, height, format }
    };
    if flags & ONLY_TEST == 0 {
        change_mode(mode);
    }
    DONE
}
