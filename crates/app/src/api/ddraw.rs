//! DirectDraw, of DirectX 1, 5 and 6: the whole screen, and the surfaces that games draw on.
//!
//! The order of the functions, the structures and the constants are the ones of `ddraw.h`.

mod blit;
mod clipper;
mod create;
mod descriptions;
mod draw;
mod modes;
mod palette;
mod surface;

pub use blit::{copy, has_opacity, load};
pub use create::{new_own_screen, new_picture, new_plain_surface, new_screen};
pub use draw::{CLASS, CLASS7, DRAW7_ID, is_draw, new_draw};
pub use modes::{SIZES, change_mode};
pub use surface::{surface_add_ref, surface_release, with_surface};

use crate::api::com::Failure;
use crate::api::{Export, export};
use draw::{direct_draw_create, direct_draw_create_ex, direct_draw_enumerate, direct_draw_enumerate_ex};

/// The failures that only DirectDraw has.
impl Failure {
    const CANNOT_ATTACH: Self = Self::of_direct_draw(110);
    const INVALID_MODE: Self = Self::of_direct_draw(120);
    pub const INVALID_OBJECT: Self = Self::of_direct_draw(130);
    const INVALID_PIXEL_FORMAT: Self = Self::of_direct_draw(145);
    const INVALID_RECT: Self = Self::of_direct_draw(150);
    const NO_COLOR_KEY: Self = Self::of_direct_draw(215);
    pub const NOT_FOUND: Self = Self::of_direct_draw(255);
    const MORE_DATA: Self = Self::of_direct_draw(690);
    const SURFACE_BUSY: Self = Self::of_direct_draw(430);
    const PRIMARY_EXISTS: Self = Self::of_direct_draw(564);
    const NO_CLIPPER: Self = Self::of_direct_draw(568);
    const NO_PALETTE: Self = Self::of_direct_draw(572);
    const NOT_FLIPPABLE: Self = Self::of_direct_draw(582);
    const NOT_LOCKED: Self = Self::of_direct_draw(584);

    const fn of_direct_draw(code: u32) -> Self {
        Self(0x8876_0000 | code)
    }
}

pub fn exports() -> Vec<Export> {
    vec![
        export("DirectDrawCreate", 12, direct_draw_create as extern "stdcall" fn(_, _, _) -> _),
        export("DirectDrawCreateEx", 16, direct_draw_create_ex as extern "stdcall" fn(_, _, _, _) -> _),
        export("DirectDrawEnumerateExA", 12, direct_draw_enumerate_ex as extern "stdcall" fn(_, _, _) -> _),
        export("DirectDrawEnumerateA", 8, direct_draw_enumerate as extern "stdcall" fn(_, _) -> _),
    ]
}
