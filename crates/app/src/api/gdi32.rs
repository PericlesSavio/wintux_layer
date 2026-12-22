//! Drawing without DirectDraw.

use std::collections::BTreeMap;

use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("CreatePalette", 4, create_palette as extern "stdcall" fn(_) -> _),
        export("DeleteObject", 4, delete_object as extern "stdcall" fn(_) -> _),
        export("GetDeviceCaps", 8, get_device_caps as extern "stdcall" fn(_, _) -> _),
        export("GetStockObject", 4, get_stock_object as extern "stdcall" fn(_) -> _),
        export("GetSystemPaletteEntries", 16, get_system_palette_entries as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetSystemPaletteUse", 4, get_system_palette_use as extern "stdcall" fn(_) -> _),
        export("RealizePalette", 4, realize_palette as extern "stdcall" fn(_) -> _),
        export("SelectPalette", 12, select_palette as extern "stdcall" fn(_, _, _) -> _),
        export("SetPaletteEntries", 16, set_palette_entries as extern "stdcall" fn(_, _, _, _) -> _),
    ]
}

/// Objects that always exist: this number plus the one by which programs ask for them.
const STOCK: u32 = 0x0100_0000;
const STOCK_PALETTE: u32 = STOCK + 15;

/// The palettes of the program. While DirectDraw has the screen only its own palettes change the colors, so all that
/// is known about these ones is how many colors they have.
#[derive(Default)]
pub struct Palettes {
    sizes: BTreeMap<u32, u16>,
    created: u32,
    chosen: Option<u32>,
}

/// From a `LOGPALETTE`: its version, how many colors it has, and the colors.
extern "stdcall" fn create_palette(from: Address) -> u32 {
    /// Unlike any handle of another kind.
    const FIRST: u32 = 0x0200_0000;
    let Ok([first]) = from.read_numbers() else { return 0 };
    let Ok(size) = u16::try_from(first >> 16) else { return 0 };
    let mut palettes = state::get().palettes();
    palettes.created += 1;
    let palette = FIRST + palettes.created * 4;
    palettes.sizes.insert(palette, size);
    palette
}

/// Returns how many colors changed.
extern "stdcall" fn set_palette_entries(palette: u32, first: u32, count: u32, _colors: Address) -> u32 {
    let size = state::get().palettes().sizes.get(&palette).copied().unwrap_or(0);
    count.min(u32::from(size).saturating_sub(first))
}

/// Returns the palette that was in use.
extern "stdcall" fn select_palette(_context: u32, palette: u32, _is_background: i32) -> u32 {
    let mut palettes = state::get().palettes();
    if palette != STOCK_PALETTE && !palettes.sizes.contains_key(&palette) {
        return 0;
    }
    palettes.chosen.replace(palette).unwrap_or(STOCK_PALETTE)
}

/// Returns how many colors of the screen changed: none, because DirectDraw has it.
extern "stdcall" fn realize_palette(_context: u32) -> u32 {
    0
}

extern "stdcall" fn get_system_palette_use(_context: u32) -> u32 {
    const WITH_SYSTEM_COLORS: u32 = 1;
    WITH_SYSTEM_COLORS
}

extern "stdcall" fn delete_object(object: u32) -> i32 {
    let is_stock = (STOCK..STOCK + 32).contains(&object);
    (is_stock || state::get().palettes().sizes.remove(&object).is_some()).into()
}

extern "stdcall" fn get_stock_object(number: u32) -> u32 {
    STOCK + number
}

extern "stdcall" fn get_device_caps(_context: u32, what: u32) -> u32 {
    const WIDTH: u32 = 8;
    const HEIGHT: u32 = 10;
    const BITS: u32 = 12;
    const PLANES: u32 = 14;
    match what {
        WIDTH => state::get().display().mode.width,
        HEIGHT => state::get().display().mode.height,
        BITS => state::get().display().mode.format.bytes() * 8,
        PLANES => 1,
        _ => {
            state::get().report.add_not_found(format!("GetDeviceCaps {what}"));
            0
        }
    }
}

/// The twenty colors that Windows keeps for itself, half at each end of the palette, as red, green and blue.
const SYSTEM_COLORS: [[u8; 3]; 20] = [
    [0, 0, 0],
    [128, 0, 0],
    [0, 128, 0],
    [128, 128, 0],
    [0, 0, 128],
    [128, 0, 128],
    [0, 128, 128],
    [192, 192, 192],
    [192, 220, 192],
    [166, 202, 240],
    [255, 251, 240],
    [160, 160, 164],
    [128, 128, 128],
    [255, 0, 0],
    [0, 255, 0],
    [255, 255, 0],
    [0, 0, 255],
    [255, 0, 255],
    [0, 255, 255],
    [255, 255, 255],
];

/// Returns how many colors were written or, without a place to write, how many there are.
extern "stdcall" fn get_system_palette_entries(_context: u32, first: u32, count: u32, to: Address) -> u32 {
    const COUNT: u32 = 256;
    const HALF: usize = 10;
    if to == Address(0) {
        return COUNT;
    }
    let mut entries = [[0; 4]; COUNT as usize];
    for (index, [red, green, blue]) in SYSTEM_COLORS.into_iter().enumerate() {
        let place = if index < HALF { index } else { COUNT as usize - 2 * HALF + index };
        entries[place] = [red, green, blue, 0];
    }
    let end = first.saturating_add(count).min(COUNT);
    let Some(chosen) = entries.get(first as usize..end as usize) else { return 0 };
    if to.write(chosen.as_flattened()).is_ok() { end - first } else { 0 }
}
