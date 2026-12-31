//! The screen for the games that only draw with GDI: a surface that no object of DirectDraw knows.

use wintux_core::pixels::Format;

use super::colors_for;
use crate::api::user32;
use crate::display::{GamePalette, Surface, new_version};
use crate::guest::Address;
use crate::{state, window};

/// The number of the surface, unlike the address of any object.
const SCREEN_SURFACE: u32 = 0;
/// The one of its palette, in a mode of 256 colors.
const SCREEN_PALETTE: u32 = 0;

/// Makes the screen, unless the game uses DirectDraw, which makes its own.
pub fn open_screen() {
    let mode = {
        let display = state::get().display();
        if display.is_of_direct_draw() || display.surfaces.contains_key(&SCREEN_SURFACE) {
            return;
        }
        display.mode
    };
    let pitch = (mode.width * mode.format.bytes()).next_multiple_of(4);
    let size = pitch * mode.height;
    let Ok(pixels) = state::get().heaps().take(size).map(Address) else { return };
    if pixels.clear(size).is_err() {
        return;
    }
    let surface = Surface {
        users: 1,
        width: mode.width,
        height: mode.height,
        format: mode.format,
        pixels,
        pitch,
        is_lent: false,
        capabilities: 0,
        key: None,
        palette: (mode.format == Format::Indexed).then_some(SCREEN_PALETTE),
        clipper: None,
        is_locked: false,
        back: Vec::new(),
        depth: None,
        is_primary: true,
        version: 0,
        notes: std::collections::BTreeMap::new(),
    };
    state::get().display().surfaces.insert(SCREEN_SURFACE, surface);
    show_palette();
    window::open();
}

/// Gives the screen the colors of the palette that the program chose, or colors of every kind without one. Only with 256
/// colors, and when the screen is not of DirectDraw, which has its own palettes.
pub fn show_palette() {
    let colors = Box::new(colors_for(8));
    let mut display = state::get().display();
    // Games choose the same one before each drawing.
    if display.palettes.get(&SCREEN_PALETTE).is_some_and(|now| now.colors == colors) {
        return;
    }
    let Some(screen) = display.surfaces.get_mut(&SCREEN_SURFACE).filter(|screen| screen.palette.is_some()) else {
        return;
    };
    screen.version = new_version();
    display.palettes.insert(SCREEN_PALETTE, GamePalette { users: 1, colors });
}

/// DirectDraw has the screen from now on. Returns whether there was one of GDI.
pub fn close_screen() -> bool {
    let closed = {
        let mut display = state::get().display();
        if display.surfaces.contains_key(&SCREEN_SURFACE) {
            display.keep_picture();
        }
        display.surfaces.remove(&SCREEN_SURFACE)
    };
    if let Some(surface) = &closed {
        state::get().heaps().give_back(surface.pixels.0);
    }
    closed.is_some()
}

/// The mode of the screen changed: it is made again, and all is painted again.
pub fn change_screen() {
    if close_screen() {
        open_screen();
        user32::paint_all();
    }
}
