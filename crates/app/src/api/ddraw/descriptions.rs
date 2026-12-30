//! `DDSURFACEDESC` and `DDPIXELFORMAT`: how a surface is described to the game, and by it.

use crate::api::Interface;
use crate::api::com::{Failure, unsupported};
use crate::display::Surface;
use crate::guest::Address;
use wintux_core::pixels::Format;

use super::surface::{SURFACE, SURFACE7};

// `DDSURFACEDESC`: 27 numbers, and `DDSURFACEDESC2` of DirectX 6: 31, with three more numbers of capabilities and
// the stage of a texture. Positions of the ones in use.
pub(super) const DESC_SIZE: u32 = 108;
pub(super) const DESC2_SIZE: u32 = 124;
pub(super) const DESC_COUNT: usize = 31;
pub(super) const FLAGS: usize = 1;
pub(super) const HEIGHT: usize = 2;
pub(super) const WIDTH: usize = 3;
pub(super) const PITCH: usize = 4;
pub(super) const BACK_BUFFER_COUNT: usize = 5;
pub(super) const PIXELS: usize = 9;
pub(super) const KEY: usize = 16;
/// `DDPIXELFORMAT`: size, flags, name, bits, and the masks of red, green, blue and alpha.
pub(super) const PIXEL_FORMAT: usize = 18;
pub(super) const CAPABILITIES: usize = 26;

pub(super) const HAS_CAPABILITIES: u32 = 0x01;
pub(super) const HAS_HEIGHT: u32 = 0x02;
pub(super) const HAS_WIDTH: u32 = 0x04;
pub(super) const HAS_PITCH: u32 = 0x08;
pub(super) const HAS_BACK_BUFFER_COUNT: u32 = 0x20;
pub(super) const HAS_PIXELS: u32 = 0x0800;
pub(super) const HAS_PIXEL_FORMAT: u32 = 0x1000;
pub(super) const HAS_SOURCE_KEY: u32 = 0x1_0000;

pub(super) const PALETTE_8_BITS: u32 = 0x20;
const RGB: u32 = 0x40;
/// The pixels have a part for how opaque they are.
const ALPHA_PIXELS: u32 = 0x01;

pub(super) const BACK_BUFFER: u32 = 0x04;
pub(super) const COMPLEX: u32 = 0x08;
/// `DDSCAPS_3DDEVICE`.
pub(super) const FOR_3D: u32 = 0x2000;
pub(super) const FLIP: u32 = 0x10;
pub(super) const FRONT_BUFFER: u32 = 0x20;
pub(super) const OFF_SCREEN: u32 = 0x40;
pub(super) const PRIMARY: u32 = 0x0200;
pub(super) const SYSTEM_MEMORY: u32 = 0x0800;
pub(super) const TEXTURE: u32 = 0x1000;
pub(super) const VIDEO_MEMORY: u32 = 0x4000;
pub(super) const VISIBLE: u32 = 0x8000;
pub(super) const DEPTH_BUFFER: u32 = 0x2_0000;

pub(super) type Description = [u32; DESC_COUNT];

/// Of either size: the rest of the shorter one is zero.
pub(super) fn read_description(from: Address) -> Result<Description, Failure> {
    let mut description = [0; DESC_COUNT];
    match from.read_u32()? {
        DESC_SIZE => description[..27].copy_from_slice(&from.read_numbers::<27>()?),
        DESC2_SIZE => description = from.read_numbers()?,
        _ => return Err(Failure::INVALID_PARAMETERS),
    }
    Ok(description)
}

/// With the size that is in it.
pub(super) fn write_description(to: Address, description: &Description) -> Result<(), Failure> {
    let count = if description[0] == DESC2_SIZE { DESC_COUNT } else { 27 };
    Ok(to.write_numbers(&description[..count])?)
}

/// The surfaces of a longer description are of DirectX 6 and 7.
pub(super) fn interface_of(description: &Description) -> &'static Interface {
    if description[0] == DESC2_SIZE { &SURFACE7 } else { &SURFACE }
}

pub(super) fn describe_format(format: Format) -> [u32; 8] {
    match format {
        Format::Indexed => [32, RGB | PALETTE_8_BITS, 0, 8, 0, 0, 0, 0],
        Format::Rgb565 => [32, RGB, 0, 16, 0xF800, 0x07E0, 0x001F, 0],
        // These are only of bitmaps in memory.
        Format::Rgb555 => [32, RGB, 0, 16, 0x7C00, 0x03E0, 0x001F, 0],
        Format::Rgb888 => [32, RGB, 0, 24, 0xFF_0000, 0xFF00, 0xFF, 0],
        Format::Rgb8888 => [32, RGB, 0, 32, 0xFF_0000, 0xFF00, 0xFF, 0],
        Format::Argb8888 => [32, RGB | ALPHA_PIXELS, 0, 32, 0xFF_0000, 0xFF00, 0xFF, 0xFF00_0000],
        Format::Argb1555 => [32, RGB | ALPHA_PIXELS, 0, 16, 0x7C00, 0x03E0, 0x001F, 0x8000],
        Format::Argb4444 => [32, RGB | ALPHA_PIXELS, 0, 16, 0x0F00, 0x00F0, 0x000F, 0xF000],
    }
}

pub(super) fn describe(surface: &Surface, size: u32) -> Description {
    let mut description = [0; DESC_COUNT];
    description[0] = size;
    description[FLAGS] = HAS_CAPABILITIES | HAS_HEIGHT | HAS_WIDTH | HAS_PITCH | HAS_PIXEL_FORMAT;
    description[HEIGHT] = surface.height;
    description[WIDTH] = surface.width;
    description[PITCH] = surface.pitch;
    if let Some(key) = surface.key {
        description[FLAGS] |= HAS_SOURCE_KEY;
        description[KEY..KEY + 2].fill(key);
    }
    description[PIXEL_FORMAT..PIXEL_FORMAT + 8].copy_from_slice(&describe_format(surface.format));
    description[CAPABILITIES] = surface.capabilities;
    description
}

pub(super) fn read_format(description: &Description) -> Result<Format, Failure> {
    let wanted = &description[PIXEL_FORMAT..PIXEL_FORMAT + 8];
    let is_it = |format: &Format| {
        let known = describe_format(*format);
        // The flags of the palette and of the opaque part, the bits and the masks. The masks have no meaning with a
        // palette.
        let flags = PALETTE_8_BITS | ALPHA_PIXELS;
        wanted[1] & flags == known[1] & flags
            && wanted[3] == known[3]
            && (*format == Format::Indexed || wanted[4..7] == known[4..7])
            && (wanted[1] & ALPHA_PIXELS == 0 || wanted[7] == known[7])
    };
    const FORMATS: [Format; 8] = [
        Format::Indexed,
        Format::Rgb565,
        Format::Rgb555,
        Format::Argb4444,
        Format::Argb1555,
        Format::Rgb888,
        Format::Rgb8888,
        Format::Argb8888,
    ];
    FORMATS.into_iter().find(is_it).ok_or_else(|| {
        unsupported(&format!("pixel format {wanted:x?}"));
        Failure::INVALID_PIXEL_FORMAT
    })
}
