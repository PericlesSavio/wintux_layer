//! New surfaces: the ones that games ask for, and the ones of Direct3D, OpenGL and films.

use crate::api::Interface;
use crate::api::com::{Failure, code, new_object, unsupported};
use crate::display::{Mode, Surface, new_version};
use crate::guest::Address;
use crate::state;
use crate::window;
use std::collections::BTreeMap;
use wintux_core::pixels::Format;

use super::descriptions::{
    BACK_BUFFER, BACK_BUFFER_COUNT, CAPABILITIES, COMPLEX, DEPTH_BUFFER, Description, FLAGS, FLIP, FOR_3D,
    FRONT_BUFFER, HAS_BACK_BUFFER_COUNT, HAS_CAPABILITIES, HAS_HEIGHT, HAS_PITCH, HAS_PIXEL_FORMAT, HAS_PIXELS,
    HAS_SOURCE_KEY, HAS_WIDTH, HEIGHT, KEY, OFF_SCREEN, PITCH, PIXEL_FORMAT, PIXELS, PRIMARY, SYSTEM_MEMORY, TEXTURE,
    VIDEO_MEMORY, VISIBLE, WIDTH, interface_of, read_description, read_format,
};
use super::draw::start_draw;
use super::modes::take_screen;
use super::surface::{SURFACE, SURFACE7, with_surface};

/// Largest side of a surface, and more than any screen of the time.
const MAX_SIDE: u32 = 4096;
const MAX_BACK_BUFFERS: u32 = 8;

pub(super) extern "stdcall" fn create_surface(_draw: u32, description: Address, to: Address, _outer: u32) -> u32 {
    code(read_description(description).and_then(|description| {
        let surface = new_surface(&description)?;
        if description[FLAGS] & HAS_SOURCE_KEY != 0 {
            with_surface(surface, |surface| {
                surface.key = Some(description[KEY]);
                Ok(())
            })?;
        }
        Ok(to.write_u32(surface)?)
    }))
}

fn new_surface(description: &Description) -> Result<u32, Failure> {
    let has = |flag| description[FLAGS] & flag != 0;
    let asked = if has(HAS_CAPABILITIES) { description[CAPABILITIES] } else { 0 };
    let interface = interface_of(description);
    if asked & DEPTH_BUFFER != 0 {
        return new_depth_surface(description, asked);
    }
    if std::mem::take(&mut state::get().display().is_screen_left) {
        state::get().display().surfaces.values_mut().for_each(|surface| surface.is_primary = false);
    }
    if asked & PRIMARY != 0 {
        take_screen();
    }
    let (mode, has_primary) = {
        let display = state::get().display();
        (display.mode, display.surfaces.values().any(|surface| surface.is_primary))
    };
    if asked & PRIMARY != 0 {
        if has_primary {
            return Err(Failure::PRIMARY_EXISTS);
        }
        let back_count = if has(HAS_BACK_BUFFER_COUNT) { description[BACK_BUFFER_COUNT] } else { 0 };
        if back_count > MAX_BACK_BUFFERS {
            return Err(Failure::INVALID_PARAMETERS);
        }
        let turns = if back_count > 0 { FLIP | COMPLEX } else { 0 };
        // All of them are for Direct3D when the game asks it for the first.
        let place = if asked & SYSTEM_MEMORY == 0 { VIDEO_MEMORY } else { SYSTEM_MEMORY };
        let capabilities = |own| own | turns | place | asked & FOR_3D;
        let back = (0..back_count)
            .map(|_| add_surface(interface, mode, capabilities(BACK_BUFFER), Vec::new()))
            .collect::<Result<Vec<_>, _>>()?;
        let front = if back_count > 0 { FRONT_BUFFER } else { 0 };
        let surface = add_surface(interface, mode, capabilities(PRIMARY | VISIBLE | front), back)?;
        window::open();
        return Ok(surface);
    }
    let format = if has(HAS_PIXEL_FORMAT) { read_format(description)? } else { mode.format };
    let (width, height) = (description[WIDTH], description[HEIGHT]);
    let is_side = |side| (1..=MAX_SIDE).contains(&side);
    if !has(HAS_WIDTH) || !has(HAS_HEIGHT) || !is_side(width) || !is_side(height) {
        return Err(Failure::INVALID_PARAMETERS);
    }
    // What the game asked for stays, as a texture; a surface that is not one is plain.
    let place = if asked & SYSTEM_MEMORY == 0 { VIDEO_MEMORY } else { SYSTEM_MEMORY };
    let kind = if asked & TEXTURE == 0 { OFF_SCREEN } else { 0 };
    let capabilities = asked & !(SYSTEM_MEMORY | VIDEO_MEMORY) | kind | place;
    let size = Mode { width, height, format };
    if !has(HAS_PIXELS) {
        return add_surface(interface, size, capabilities, Vec::new());
    }
    let (pixels, pitch) = (description[PIXELS], description[PITCH]);
    if !has(HAS_PITCH) || pixels == 0 || !(width * format.bytes()..=0x1_0000).contains(&pitch) {
        return Err(Failure::INVALID_PARAMETERS);
    }
    add_surface_on(interface, size, capabilities, Vec::new(), (Address(pixels), pitch, true))
}

/// Of 16 bits: only memory where the game keeps the depth of each point, with two bytes each, as in 16-bit colors.
fn new_depth_surface(description: &Description, asked: u32) -> Result<u32, Failure> {
    const HAS_DEPTH_BITS: u32 = 0x40;
    const DEPTH_BITS: usize = 6;
    const DEPTH_FORMAT: u32 = 0x400;
    let has = |flag| description[FLAGS] & flag != 0;
    let bits = if has(HAS_DEPTH_BITS) {
        description[DEPTH_BITS]
    } else if has(HAS_PIXEL_FORMAT) && description[PIXEL_FORMAT + 1] & DEPTH_FORMAT != 0 {
        description[PIXEL_FORMAT + 3]
    } else {
        16
    };
    let (width, height) = (description[WIDTH], description[HEIGHT]);
    let is_side = |side| (1..=MAX_SIDE).contains(&side);
    if !has(HAS_WIDTH) || !has(HAS_HEIGHT) || !is_side(width) || !is_side(height) {
        return Err(Failure::INVALID_PARAMETERS);
    }
    if bits != 16 {
        return Err(unsupported(&format!("surface for depth with {bits} bits")));
    }
    let place = if asked & SYSTEM_MEMORY == 0 { VIDEO_MEMORY } else { SYSTEM_MEMORY };
    add_surface(
        interface_of(description),
        Mode { width, height, format: Format::Rgb565 },
        DEPTH_BUFFER | place,
        Vec::new(),
    )
}

fn add_surface(interface: &Interface, size: Mode, capabilities: u32, back: Vec<u32>) -> Result<u32, Failure> {
    let pitch = (size.width * size.format.bytes()).next_multiple_of(8);
    let bytes = pitch * size.height;
    let pixels = Address(state::get().heaps().take(bytes)?);
    pixels.clear(bytes)?;
    add_surface_on(interface, size, capabilities, back, (pixels, pitch, false))
}

/// With its pixels in this place, with this many bytes from one row to the next one, and whether the game lent it.
fn add_surface_on(
    interface: &Interface,
    size: Mode,
    capabilities: u32,
    back: Vec<u32>,
    (pixels, pitch, is_lent): (Address, u32, bool),
) -> Result<u32, Failure> {
    let surface = Surface {
        users: 1,
        width: size.width,
        height: size.height,
        format: size.format,
        pixels,
        pitch,
        is_lent,
        capabilities,
        key: None,
        palette: None,
        clipper: None,
        is_locked: false,
        back,
        depth: None,
        is_primary: capabilities & PRIMARY != 0,
        version: new_version(),
        notes: BTreeMap::new(),
    };
    let object = new_object(interface)?;
    state::get().display().surfaces.insert(object, surface);
    Ok(object)
}

/// The surface on the screen and the one that waits to be shown, for Direct3D 8. The first one has the other, which has
/// the one with the depths.
pub fn new_screen(interface: &Interface, mode: Mode, has_depth: bool) -> Result<(u32, u32), Failure> {
    let back = add_surface(interface, mode, BACK_BUFFER | FLIP | COMPLEX | VIDEO_MEMORY, Vec::new())?;
    if has_depth {
        // Depths have 16 bits, whatever the colors have.
        let depths = Mode { format: Format::Rgb565, ..mode };
        let depth = add_surface(interface, depths, DEPTH_BUFFER | VIDEO_MEMORY, Vec::new())?;
        with_surface(back, |back| {
            back.depth = Some(depth);
            Ok(())
        })?;
    }
    let capabilities = PRIMARY | VISIBLE | FRONT_BUFFER | FLIP | COMPLEX | VIDEO_MEMORY;
    Ok((add_surface(interface, mode, capabilities, vec![back])?, back))
}

/// The same for OpenGL, which has the screen from now on, as DirectDraw would.
pub fn new_own_screen(mode: Mode) -> Result<(u32, u32), Failure> {
    /// The number of the owner of the screen, unlike the address of any object.
    const OWNER: u32 = 1;
    start_draw();
    state::get().display().draws.insert(OWNER, 1);
    new_screen(&SURFACE, mode, true)
}

/// A picture of Direct3D 8: a level of a texture, or only memory.
pub fn new_picture(interface: &Interface, size: Mode, is_in_memory: bool) -> Result<u32, Failure> {
    if !(1..=MAX_SIDE).contains(&size.width) || !(1..=MAX_SIDE).contains(&size.height) {
        return Err(Failure::INVALID_PARAMETERS);
    }
    add_surface(interface, size, if is_in_memory { SYSTEM_MEMORY } else { TEXTURE }, Vec::new())
}

/// A surface of DirectX 6 with the colors of the screen, for the frames of a film.
pub fn new_plain_surface((width, height): (u32, u32)) -> Result<u32, Failure> {
    let format = state::get().display().mode.format;
    add_surface(&SURFACE7, Mode { width, height, format }, OFF_SCREEN | SYSTEM_MEMORY, Vec::new())
}
