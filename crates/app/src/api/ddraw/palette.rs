//! The palettes of the surfaces with 256 colors.

use crate::api::com::{Failure, code, count, free, new_object, query_interface, unsupported};
use crate::api::{Interface, export};
use crate::display::{Display, GamePalette};
use crate::guest::Address;
use crate::state;

pub(super) const PALETTE: Interface = Interface {
    name: "IDirectDrawPalette",
    order: &["QueryInterface", "AddRef", "Release", "GetCaps", "GetEntries", "Initialize", "SetEntries"],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, palette_add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, palette_release as extern "stdcall" fn(_) -> _),
            export("GetEntries", 20, get_entries as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("SetEntries", 20, set_entries as extern "stdcall" fn(_, _, _, _, _) -> _),
        ]
    },
};

/// The palette of a surface, which then has one more user.
pub(super) extern "stdcall" fn get_palette(surface: u32, to: Address) -> u32 {
    let mut display = state::get().display();
    let found = match display.surfaces.get(&surface) {
        Some(surface) => surface.palette.ok_or(Failure::NO_PALETTE),
        None => Err(Failure::INVALID_OBJECT),
    };
    code(found.and_then(|palette| {
        to.write_u32(palette)?;
        count(display.palettes.get_mut(&palette).map(|palette| &mut palette.users), true);
        Ok(())
    }))
}

const COLORS: u32 = 256;

pub(super) extern "stdcall" fn create_palette(
    _draw: u32,
    flags: u32,
    entries: Address,
    to: Address,
    _outer: u32,
) -> u32 {
    const EIGHT_BITS: u32 = 0x04;
    code(if flags & EIGHT_BITS == 0 {
        Err(unsupported(&format!("palette of kind {flags:#x}")))
    } else {
        new_object(&PALETTE).and_then(|object| {
            let mut palette = GamePalette { users: 1, colors: Box::new([0; 256]) };
            read_colors(&mut palette, 0, COLORS, entries)?;
            state::get().display().palettes.insert(object, palette);
            Ok(to.write_u32(object)?)
        })
    })
}

/// The colors `first..first + count`, if there are that many.
fn range(first: u32, count: u32) -> Result<std::ops::Range<usize>, Failure> {
    let end = first.checked_add(count).filter(|&end| end <= COLORS).ok_or(Failure::INVALID_PARAMETERS)?;
    Ok(first as usize..end as usize)
}

/// Each color of the game is red, green, blue and flags, in this order.
fn read_colors(palette: &mut GamePalette, first: u32, count: u32, from: Address) -> Result<(), Failure> {
    let range = range(first, count)?;
    let mut bytes = vec![0; range.len() * 4];
    from.read(&mut bytes)?;
    for (color, entry) in palette.colors[range].iter_mut().zip(bytes.as_chunks::<4>().0) {
        *color = u32::from_be_bytes([0, entry[0], entry[1], entry[2]]);
    }
    Ok(())
}

fn with_palette(palette: u32, action: impl FnOnce(&mut GamePalette) -> Result<(), Failure>) -> u32 {
    let mut display = state::get().display();
    code(display.palettes.get_mut(&palette).ok_or(Failure::INVALID_OBJECT).and_then(action))
}

extern "stdcall" fn set_entries(palette: u32, _flags: u32, first: u32, count: u32, from: Address) -> u32 {
    with_palette(palette, |palette| read_colors(palette, first, count, from))
}

extern "stdcall" fn get_entries(palette: u32, _flags: u32, first: u32, count: u32, to: Address) -> u32 {
    with_palette(palette, |palette| {
        let entry = |color: &u32| {
            let [_, red, green, blue] = color.to_be_bytes();
            [red, green, blue, 0]
        };
        let bytes: Vec<u8> = palette.colors[range(first, count)?].iter().flat_map(entry).collect();
        Ok(to.write(&bytes)?)
    })
}

extern "stdcall" fn palette_add_ref(palette: u32) -> u32 {
    count(state::get().display().palettes.get_mut(&palette).map(|palette| &mut palette.users), true)
}

extern "stdcall" fn palette_release(palette: u32) -> u32 {
    release_palette(&mut state::get().display(), palette)
}

pub(super) fn release_palette(display: &mut Display, palette: u32) -> u32 {
    let left = count(display.palettes.get_mut(&palette).map(|palette| &mut palette.users), false);
    if left == 0 && display.palettes.remove(&palette).is_some() {
        free(palette);
    }
    left
}

pub(super) extern "stdcall" fn set_palette(surface: u32, palette: u32) -> u32 {
    let mut display = state::get().display();
    let new = (palette != 0).then_some(palette);
    if new.is_some_and(|new| count(display.palettes.get_mut(&new).map(|palette| &mut palette.users), true) == 0) {
        return code(Err(Failure::INVALID_OBJECT));
    }
    let old = display.surfaces.get_mut(&surface).map(|surface| std::mem::replace(&mut surface.palette, new));
    let result = match (old, new) {
        (None, _) => Err(Failure::INVALID_OBJECT),
        (Some(None), None) => Err(Failure::NO_PALETTE),
        (Some(_), _) => Ok(()),
    };
    // The palette that left the surface or, if there is no such surface, the one that did not get there.
    if let Some(unused) = old.unwrap_or(new) {
        release_palette(&mut display, unused);
    }
    code(result)
}
