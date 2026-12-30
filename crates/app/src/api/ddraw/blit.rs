//! Copies between surfaces, and filling them.

use crate::api::com::{Failure, code, unsupported};
use crate::display::{Area, Mirror, Surface, new_version};
use crate::guest::Address;
use crate::state;
use wintux_core::pixels::Format;

use super::surface::{read_area, with_surface};

// Flags of `Blt`.
const ASYNC: u32 = 0x0200;
const COLOR_FILL: u32 = 0x0400;
const WITH_EFFECTS: u32 = 0x0800;
const KEY_SOURCE: u32 = 0x8000;
const KEY_SOURCE_OVERRIDE: u32 = 0x1_0000;
const WAIT: u32 = 0x0100_0000;
const DEPTH_FILL: u32 = 0x0200_0000;
// Positions in `DDBLTFX`.
const EFFECTS: u32 = 4;
/// Or the depth, in the points of the surface.
const FILL_COLOR: u32 = 80;
const OVERRIDE_KEY: u32 = 92;

pub(super) extern "stdcall" fn blt(
    target: u32,
    to: Address,
    source: u32,
    from: Address,
    flags: u32,
    effects: Address,
) -> u32 {
    let mirror = match read_mirror(flags, effects) {
        Ok(mirror) => mirror,
        Err(failure) => return failure.0,
    };
    let copy = |target, source, plan: &dyn Fn(&Surface, &Surface) -> Plan| copy_mirrored(target, source, mirror, plan);
    code(match flags & !(ASYNC | WAIT | WITH_EFFECTS) {
        COLOR_FILL | DEPTH_FILL => {
            effects.after(FILL_COLOR).and_then(Address::read_u32).map_err(Failure::from).and_then(|color| {
                with_surface(target, |target| {
                    can_draw(target)?;
                    target.version = new_version();
                    Ok(target.fill(read_area(target, to)?, color)?)
                })
            })
        }
        0 => copy(target, source, &|target, source| Ok((read_area(target, to)?, read_area(source, from)?, None))),
        KEY_SOURCE => copy(target, source, &|target, source| {
            let key = source.key.ok_or(Failure::NO_COLOR_KEY)?;
            Ok((read_area(target, to)?, read_area(source, from)?, Some(key)))
        }),
        KEY_SOURCE_OVERRIDE => copy(target, source, &|target, source| {
            let key = effects.after(OVERRIDE_KEY)?.read_u32()?;
            Ok((read_area(target, to)?, read_area(source, from)?, Some(key)))
        }),
        other => Err(unsupported(&format!("Blt with the flags {other:#x}"))),
    })
}

/// The effects of `Blt` that we have: to change the sides, as Icewind Dale does with who walks to the other side.
fn read_mirror(flags: u32, effects: Address) -> Result<Mirror, Failure> {
    const LEFT_RIGHT: u32 = 0x02;
    const UP_DOWN: u32 = 0x04;
    if flags & WITH_EFFECTS == 0 {
        return Ok(Mirror::default());
    }
    let asked = effects.after(EFFECTS)?.read_u32()?;
    if asked & !(LEFT_RIGHT | UP_DOWN) != 0 {
        return Err(unsupported(&format!("Blt with the effects {asked:#x}")));
    }
    Ok(Mirror { left_right: asked & LEFT_RIGHT != 0, up_down: asked & UP_DOWN != 0 })
}

pub(super) extern "stdcall" fn blt_fast(target: u32, x: i32, y: i32, source: u32, from: Address, flags: u32) -> u32 {
    const WITH_SOURCE_KEY: u32 = 0x01;
    const WAIT: u32 = 0x10;
    code(match flags & !WAIT {
        kind @ (0 | WITH_SOURCE_KEY) => copy(target, source, |target, source| {
            let from = read_area(source, from)?;
            let end = |start: i32, size: u32| start.saturating_add_unsigned(size);
            let corners = [x, y, end(x, from.width), end(y, from.height)];
            let to = target.area(corners).ok_or(Failure::INVALID_RECT)?;
            let key = if kind == 0 { None } else { Some(source.key.ok_or(Failure::NO_COLOR_KEY)?) };
            Ok((to, from, key))
        }),
        other => Err(unsupported(&format!("BltFast with the flags {other:#x}"))),
    })
}

/// The picture of the surface, if there is such a surface, is not the one that was there.
pub(super) fn mark_changed(surface: u32) {
    if let Some(surface) = state::get().display().surfaces.get_mut(&surface) {
        surface.version = new_version();
    }
}

/// While the game writes to a surface by itself, the card cannot use it.
fn can_draw(surface: &Surface) -> Result<(), Failure> {
    if surface.is_locked { Err(Failure::SURFACE_BUSY) } else { Ok(()) }
}

/// Where to copy to, where from and the color that is not copied.
pub type Plan = Result<(Area, Area, Option<u32>), Failure>;

/// Copies between surfaces.
pub fn copy(target: u32, source: u32, plan: impl FnOnce(&Surface, &Surface) -> Plan) -> Result<(), Failure> {
    copy_mirrored(target, source, Mirror::default(), plan)
}

fn copy_mirrored(
    target: u32,
    source: u32,
    mirror: Mirror,
    plan: impl FnOnce(&Surface, &Surface) -> Plan,
) -> Result<(), Failure> {
    mark_changed(target);
    let display = state::get().display();
    let get = |handle| display.surfaces.get(&handle).ok_or(Failure::INVALID_OBJECT);
    let (target, source) = (get(target)?, get(source)?);
    can_draw(target)?;
    can_draw(source)?;
    if target.format != source.format {
        return Err(unsupported("copy between formats"));
    }
    let (to, from, key) = plan(target, source)?;
    Ok(target.copy(to, source, from, key, mirror)?)
}

/// Whether each point of a surface tells how opaque it is.
pub fn has_opacity(surface: u32) -> bool {
    let display = state::get().display();
    let format = display.surfaces.get(&surface).map(|surface| surface.format);
    matches!(format, Some(Format::Argb4444 | Format::Argb1555 | Format::Argb8888))
}

/// Copies all of a surface to another one, stretched if their sizes differ (`IDirect3DTexture2::Load`).
pub fn load(target: u32, source: u32) -> Result<(), Failure> {
    copy(target, source, |target, source| Ok((target.whole(), source.whole(), None)))
}
