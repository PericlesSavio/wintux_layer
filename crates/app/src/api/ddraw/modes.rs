//! The modes of the screen, whose it is, and when it shows the next picture.

use crate::api::com::{Failure, code, unsupported};
use crate::api::{gdi32, user32};
use crate::call::call_game;
use crate::clock;
use crate::display::Mode;
use crate::guest::Address;
use crate::state;
use wintux_core::pixels::Format;

use super::descriptions::{
    DESC_COUNT, DESC_SIZE, DESC2_SIZE, Description, FLAGS, HAS_HEIGHT, HAS_PITCH, HAS_PIXEL_FORMAT, HAS_WIDTH, HEIGHT,
    PITCH, PIXEL_FORMAT, WIDTH, describe_format, read_description, write_description,
};

/// The screen is of DirectDraw again, if it was left to the windows.
pub(super) fn take_screen() {
    if std::mem::take(&mut state::get().display().is_left_to_windows) {
        gdi32::close_screen();
    }
}

const FULL_SCREEN: u32 = 0x01;

pub(super) extern "stdcall" fn set_cooperative_level(_draw: u32, window: u32, flags: u32) -> u32 {
    let is_full = flags & FULL_SCREEN != 0;
    let is_left = {
        let mut display = state::get().display();
        display.window = if is_full { window } else { 0 };
        let has_screen = display.surfaces.values().any(|surface| surface.is_primary);
        !is_full && !has_screen && !display.is_left_to_windows
    };
    if is_full {
        take_screen();
    } else if is_left {
        state::get().display().is_left_to_windows = true;
        user32::paint_all();
    }
    0
}

/// What the screens of the time offered.
pub const SIZES: [(u32, u32); 6] = [(320, 200), (320, 240), (512, 384), (640, 480), (800, 600), (1024, 768)];

pub(super) extern "stdcall" fn set_display_mode(_draw: u32, width: u32, height: u32, bits: u32) -> u32 {
    // The modes of 32 bits are not in the list that games get: some would choose them only for being the last ones.
    let format = if bits == 32 { Some(Format::Rgb8888) } else { Format::from_bits(bits) };
    let format = format.filter(|_| SIZES.contains(&(width, height)));
    let Some(format) = format else {
        unsupported(&format!("mode {width}x{height} with {bits} bits"));
        return code(Err(Failure::INVALID_MODE));
    };
    change_mode(Mode { width, height, format });
    0
}

pub(super) extern "stdcall" fn restore_display_mode(_draw: u32) -> u32 {
    // The window keeps its size. "King's Quest: Mask of Eternity" opens the screen again when it hears of another one.
    if let Some(window) = set_mode(Mode::default()) {
        user32::tell_screen(window);
    }
    0
}

pub fn change_mode(mode: Mode) {
    if let Some(window) = set_mode(mode) {
        user32::cover_screen(window);
    }
}

/// Returns the window of the game, if the mode is another one now.
fn set_mode(mode: Mode) -> Option<u32> {
    let window = {
        let mut display = state::get().display();
        if display.mode == mode {
            return None;
        }
        display.mode = mode;
        display.window
    };
    gdi32::change_screen();
    Some(window)
}

/// The windows of GDI are always drawn on the surface that is on the screen.
pub(super) extern "stdcall" fn flip_to_gdi(_draw: u32) -> u32 {
    0
}

/// The surface where the windows of GDI are drawn: the one that is on the screen, if there is one.
pub(super) extern "stdcall" fn get_gdi_surface(_draw: u32, to: Address) -> u32 {
    let mut display = state::get().display();
    let primary = display.surfaces.iter_mut().find(|(_, surface)| surface.is_primary);
    let found = primary.map(|(&handle, surface)| {
        surface.users += 1;
        handle
    });
    drop(display);
    code(to.write_u32(found.unwrap_or(0)).map_err(Failure::from).and(found.map(|_| ()).ok_or(Failure::NOT_FOUND)))
}

pub(super) extern "stdcall" fn wait_for_vertical_blank(_draw: u32, _flags: u32, _event: u32) -> u32 {
    clock::wait_for_screen();
    0
}

/// How many pictures the screen shows in a second.
pub(super) extern "stdcall" fn get_monitor_frequency(_draw: u32, to: Address) -> u32 {
    code(to.write_u32(clock::REFRESH_RATE).map_err(Failure::from))
}

/// Whether the screen is between two pictures.
pub(super) extern "stdcall" fn get_vertical_blank_status(_draw: u32, to: Address) -> u32 {
    code(to.write_u32(clock::is_between_pictures().into()).map_err(Failure::from))
}

pub(super) extern "stdcall" fn get_display_mode(_draw: u32, to: Address) -> u32 {
    let mode = state::get().display().mode;
    code(read_description(to).and_then(|asked| write_description(to, &describe_mode(mode, asked[0]))))
}

pub(super) extern "stdcall" fn enum_display_modes(
    _draw: u32,
    _flags: u32,
    like: Address,
    context: u32,
    callback: u32,
) -> u32 {
    enumerate_modes(DESC_SIZE, like, context, callback)
}

pub(super) extern "stdcall" fn enum_display_modes4(
    _draw: u32,
    _flags: u32,
    like: Address,
    context: u32,
    callback: u32,
) -> u32 {
    enumerate_modes(DESC2_SIZE, like, context, callback)
}

/// Tells the game about each mode that `SetDisplayMode` accepts, or only the ones like the description that it gives,
/// with descriptions of this size.
fn enumerate_modes(size: u32, like: Address, context: u32, callback: u32) -> u32 {
    const GO_ON: u32 = 1;
    let like = if like == Address(0) { None } else { Some(read_description(like)) };
    let like = match like.transpose() {
        Ok(like) => like.unwrap_or([0; DESC_COUNT]),
        Err(failure) => return code(Err(failure)),
    };
    let is_like = |mode: &Mode| {
        let has = |flag| like[FLAGS] & flag != 0;
        (!has(HAS_WIDTH) || like[WIDTH] == mode.width)
            && (!has(HAS_HEIGHT) || like[HEIGHT] == mode.height)
            && (!has(HAS_PIXEL_FORMAT) || like[PIXEL_FORMAT + 3] == mode.format.bytes() * 8)
    };
    let modes = [Format::Indexed, Format::Rgb565]
        .into_iter()
        .flat_map(|format| SIZES.map(|(width, height)| Mode { width, height, format }))
        .filter(is_like);
    let Ok(place) = state::get().heaps().take(size) else { return Failure::OUT_OF_MEMORY.0 };
    let place = Address(place);
    let mut result = Ok(());
    for mode in modes {
        result = write_description(place, &describe_mode(mode, size));
        if result.is_err() || call_game(callback, [place.0, context]) != GO_ON {
            break;
        }
    }
    state::get().heaps().give_back(place.0);
    code(result)
}

fn describe_mode(mode: Mode, size: u32) -> Description {
    let mut description = [0; DESC_COUNT];
    description[0] = size;
    description[FLAGS] = HAS_HEIGHT | HAS_WIDTH | HAS_PITCH | HAS_PIXEL_FORMAT;
    description[HEIGHT] = mode.height;
    description[WIDTH] = mode.width;
    description[PITCH] = mode.width * mode.format.bytes();
    description[PIXEL_FORMAT..PIXEL_FORMAT + 8].copy_from_slice(&describe_format(mode.format));
    description
}
