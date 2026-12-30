//! The object of DirectDraw: its versions, what the card can do, and how games ask for it.

use crate::api::com::{Failure, code, count, free, new_object, refuse_interface};
use crate::api::{Interface, d3d, d3d5, d3d7, export, gdi32};
use crate::call::call_game;
use crate::guest::Address;
use crate::linux::Access;
use crate::state;
use std::sync::OnceLock;

use super::clipper::create_clipper;
use super::create::create_surface;
use super::modes::{
    enum_display_modes, enum_display_modes4, flip_to_gdi, get_display_mode, get_gdi_surface, get_monitor_frequency,
    get_vertical_blank_status, restore_display_mode, set_cooperative_level, set_display_mode, wait_for_vertical_blank,
};
use super::palette::create_palette;

/// The description and the name of the only display, where the game can read them.
fn display_names() -> Option<(u32, u32)> {
    const DESCRIPTION: &[u8] = b"Primary Display Driver\0";
    const NAMES: &[u8] = b"Primary Display Driver\0display\0";
    static PLACE: OnceLock<Option<u32>> = OnceLock::new();
    let place = *PLACE.get_or_init(|| {
        let size = u32::try_from(NAMES.len()).ok()?;
        let mut memory = state::get().memory();
        let region = memory.reserve(0, size).ok()?;
        memory.commit(region.base, size, Access::Write).ok()?;
        Address(region.base).write(NAMES).ok()?;
        Some(region.base)
    });
    let place = place?;
    Some((place, place + u32::try_from(DESCRIPTION.len()).ok()?))
}

/// Tells the game about the only display, the main one, which has no number of its own.
pub(super) extern "stdcall" fn direct_draw_enumerate(callback: u32, context: u32) -> u32 {
    const MAIN: u32 = 0;
    code(display_names().ok_or(Failure::OUT_OF_MEMORY).map(|(description, name)| {
        call_game(callback, [MAIN, description, name, context]);
    }))
}

/// The same, with the number of the monitor, which the main one does not have. The flags ask for other kinds of
/// displays, and there are none.
pub(super) extern "stdcall" fn direct_draw_enumerate_ex(callback: u32, context: u32, _flags: u32) -> u32 {
    const MAIN: u32 = 0;
    code(display_names().ok_or(Failure::OUT_OF_MEMORY).map(|(description, name)| {
        call_game(callback, [MAIN, description, name, context, 0]);
    }))
}

/// The names of the functions of `IDirectDraw`, which `IDirectDraw2` continues.
const DRAW_ORDER: [&str; 23] = [
    "QueryInterface",
    "AddRef",
    "Release",
    "Compact",
    "CreateClipper",
    "CreatePalette",
    "CreateSurface",
    "DuplicateSurface",
    "EnumDisplayModes",
    "EnumSurfaces",
    "FlipToGDISurface",
    "GetCaps",
    "GetDisplayMode",
    "GetFourCCCodes",
    "GetGDISurface",
    "GetMonitorFrequency",
    "GetScanLine",
    "GetVerticalBlankStatus",
    "Initialize",
    "RestoreDisplayMode",
    "SetCooperativeLevel",
    "SetDisplayMode",
    "WaitForVerticalBlank",
];

const DRAW: Interface = Interface {
    name: "IDirectDraw",
    order: &DRAW_ORDER,
    methods: || {
        vec![
            export("QueryInterface", 12, draw_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, draw_add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, draw_release as extern "stdcall" fn(_) -> _),
            export("CreateClipper", 16, create_clipper as extern "stdcall" fn(_, _, _, _) -> _),
            export("CreatePalette", 20, create_palette as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("CreateSurface", 16, create_surface as extern "stdcall" fn(_, _, _, _) -> _),
            export("EnumDisplayModes", 20, enum_display_modes as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("GetCaps", 12, get_caps as extern "stdcall" fn(_, _, _) -> _),
            export("GetDisplayMode", 8, get_display_mode as extern "stdcall" fn(_, _) -> _),
            export("RestoreDisplayMode", 4, restore_display_mode as extern "stdcall" fn(_) -> _),
            export("Initialize", 8, initialize as extern "stdcall" fn(_, _) -> _),
            export("FlipToGDISurface", 4, flip_to_gdi as extern "stdcall" fn(_) -> _),
            export("GetGDISurface", 8, get_gdi_surface as extern "stdcall" fn(_, _) -> _),
            export("SetCooperativeLevel", 12, set_cooperative_level as extern "stdcall" fn(_, _, _) -> _),
            export("SetDisplayMode", 16, set_display_mode as extern "stdcall" fn(_, _, _, _) -> _),
            export("GetMonitorFrequency", 8, get_monitor_frequency as extern "stdcall" fn(_, _) -> _),
            export("GetVerticalBlankStatus", 8, get_vertical_blank_status as extern "stdcall" fn(_, _) -> _),
            export("WaitForVerticalBlank", 12, wait_for_vertical_blank as extern "stdcall" fn(_, _, _) -> _),
        ]
    },
};

/// Of DirectX 5: the same, with the refresh rate in `SetDisplayMode` and one more function.
const DRAW2: Interface = Interface {
    name: "IDirectDraw2",
    order: &{
        let mut order = [""; 24];
        let mut at = 0;
        while at < DRAW_ORDER.len() {
            order[at] = DRAW_ORDER[at];
            at += 1;
        }
        order[23] = "GetAvailableVidMem";
        order
    },
    methods: || {
        let mut methods = (DRAW.methods)();
        for method in &mut methods {
            if method.name == "SetDisplayMode" {
                *method = export("SetDisplayMode", 24, set_display_mode2 as extern "stdcall" fn(_, _, _, _, _, _) -> _);
            }
        }
        methods.push(export(
            "GetAvailableVidMem",
            16,
            get_available_video_memory as extern "stdcall" fn(_, _, _, _) -> _,
        ));
        methods
    },
};

/// Of DirectX 6 and 7: the same as `IDirectDraw2`, with more functions, and descriptions of surfaces that are longer.
/// The one of DirectX 7 has the last two.
const DRAW7: Interface = Interface {
    name: "IDirectDraw7",
    order: &{
        const MORE: [&str; 6] = [
            "GetSurfaceFromDC",
            "RestoreAllSurfaces",
            "TestCooperativeLevel",
            "GetDeviceIdentifier",
            "StartModeTest",
            "EvaluateMode",
        ];
        let mut order = [""; 30];
        let mut at = 0;
        while at < DRAW_ORDER.len() {
            order[at] = DRAW_ORDER[at];
            at += 1;
        }
        order[23] = "GetAvailableVidMem";
        let mut more = 0;
        while more < MORE.len() {
            order[24 + more] = MORE[more];
            more += 1;
        }
        order
    },
    methods: || {
        let mut methods = (DRAW2.methods)();
        for method in &mut methods {
            if method.name == "EnumDisplayModes" {
                *method =
                    export("EnumDisplayModes", 20, enum_display_modes4 as extern "stdcall" fn(_, _, _, _, _) -> _);
            }
        }
        methods.extend([
            export("GetDeviceIdentifier", 12, get_device_identifier as extern "stdcall" fn(_, _, _) -> _),
            export("RestoreAllSurfaces", 4, flip_to_gdi as extern "stdcall" fn(_) -> _),
            export("TestCooperativeLevel", 4, flip_to_gdi as extern "stdcall" fn(_) -> _),
        ]);
        methods
    },
};

/// Whether the number is of one of the versions of `IDirectDraw`.
pub fn is_draw(id: &[u8; 16]) -> bool {
    [DRAW_ID, DRAW2_ID, DRAW4_ID, DRAW7_ID].contains(id)
}

/// `IID_IDirectDraw`, `IID_IDirectDraw2`, `IID_IDirectDraw4` and `IID_IDirectDraw7`, as they are in memory.
const DRAW_ID: [u8; 16] = *b"\x80\xdb\x14\x6c\x33\xa7\xce\x11\xa5\x21\x00\x20\xaf\x0b\xe5\x60";
const DRAW2_ID: [u8; 16] = *b"\xe0\xf3\xa6\xb3\x43\x2b\xcf\x11\xa2\xde\x00\xaa\x00\xb9\x33\x56";
const DRAW4_ID: [u8; 16] = *b"\x9a\x50\x59\x9c\xbd\x39\xd1\x11\x8c\x4a\x00\xc0\x4f\xd9\x30\xc5";
pub const DRAW7_ID: [u8; 16] = *b"\xc0\x5e\xe6\x15\x9c\x3b\xd2\x11\xb9\x2f\x00\x60\x97\x97\xea\x5b";

/// All versions use the same screen, so each one is another object for the same thing.
extern "stdcall" fn draw_query_interface(_draw: u32, id: Address, to: Address) -> u32 {
    code(new_draw(id, to))
}

/// The classes of DirectDraw and of DirectDraw 7 for COM, as they are in memory.
pub const CLASS: [u8; 16] = *b"\xe0\x0e\xb7\xd7\x40\x43\xcf\x11\xb0\x63\x00\x20\xaf\xc2\xcd\x35";
pub const CLASS7: [u8; 16] = *b"\x96\x51\x30\x3c\xdb\x50\xd3\x11\x9c\xfe\x00\xc0\x4f\xd9\x30\xc5";

/// A new object of the version with this number.
pub fn new_draw(id: Address, to: Address) -> Result<(), Failure> {
    let mut bytes = [0; 16];
    id.read(&mut bytes)?;
    let interface = match bytes {
        DRAW_ID => &DRAW,
        DRAW2_ID => &DRAW2,
        DRAW4_ID | DRAW7_ID => &DRAW7,
        d3d::DIRECT3D3_ID => return d3d::new_direct3d(to),
        d3d5::ID => return d3d5::new_direct3d(to),
        d3d7::ID => return d3d7::new_direct3d(to),
        _ => {
            to.write_u32(0)?;
            return Err(refuse_interface(&bytes));
        }
    };
    let object = new_object(interface)?;
    state::get().display().draws.insert(object, 1);
    Ok(to.write_u32(object)?)
}

pub(super) extern "stdcall" fn direct_draw_create_ex(_driver: Address, to: Address, id: Address, _outer: u32) -> u32 {
    start_draw();
    code(new_draw(id, to))
}

/// What COM creates has to choose its card before it is used. There is only one.
extern "stdcall" fn initialize(_draw: u32, _card: Address) -> u32 {
    0
}

extern "stdcall" fn set_display_mode2(draw: u32, width: u32, height: u32, bits: u32, _rate: u32, _flags: u32) -> u32 {
    set_display_mode(draw, width, height, bits)
}

/// As much as a card of the time had.
const VIDEO_MEMORY_SIZE: u32 = 8 << 20;

/// `DDCAPS`, of the card and of the emulation, which are the same: Direct3D, copies with stretching, filling and a color
/// key, and palettes of 256 colors. The rest is zero, which says that nothing else is done.
extern "stdcall" fn get_caps(_draw: u32, card: Address, emulation: Address) -> u32 {
    const DIRECT3D: u32 = 0x01;
    const BLT: u32 = 0x40;
    const BLT_STRETCH: u32 = 0x200;
    const PALETTE: u32 = 0x8000;
    const COLOR_KEY: u32 = 0x40_0000;
    const BLT_COLOR_FILL: u32 = 0x0400_0000;
    const SOURCE_KEY_IN_BLT: u32 = 0x200;
    const PALETTE_8_BITS: u32 = 0x04;
    const PALETTE_ALL_256: u32 = 0x40;
    const NUMBERS: u32 = 17;
    let describe = |to: Address| -> Result<(), Failure> {
        if to == Address(0) {
            return Ok(());
        }
        let size = to.read_u32()?;
        if !(4 * NUMBERS..=1024).contains(&size) {
            return Err(Failure::INVALID_PARAMETERS);
        }
        to.after(4)?.write(&vec![0; size as usize - 4])?;
        let mut caps = [0; NUMBERS as usize];
        caps[..4].copy_from_slice(&[
            size,
            DIRECT3D | BLT | BLT_STRETCH | PALETTE | COLOR_KEY | BLT_COLOR_FILL,
            0,
            SOURCE_KEY_IN_BLT,
        ]);
        caps[6] = PALETTE_8_BITS | PALETTE_ALL_256;
        caps[15..].copy_from_slice(&[VIDEO_MEMORY_SIZE, VIDEO_MEMORY_SIZE]);
        Ok(to.write_numbers(&caps)?)
    };
    code(describe(card).and_then(|()| describe(emulation)))
}

/// `DDDEVICEIDENTIFIER`: the names of the driver and of the card, and numbers of the maker and the card. A card of no
/// maker, as the display that `DirectDrawEnumerateA` gives: games that know some cards by their numbers find none.
extern "stdcall" fn get_device_identifier(_draw: u32, to: Address, _flags: u32) -> u32 {
    const NAME_SIZE: usize = 512;
    const SIZE: usize = 2 * NAME_SIZE + 8 + 4 * 4 + 16;
    let mut identifier = vec![0; SIZE];
    identifier[..b"display".len()].copy_from_slice(b"display");
    let description = b"Primary Display Driver";
    identifier[NAME_SIZE..NAME_SIZE + description.len()].copy_from_slice(description);
    code(to.write(&identifier).map_err(Failure::from))
}

/// All of the video memory, all of it free.
extern "stdcall" fn get_available_video_memory(_draw: u32, _kind: Address, total: Address, free: Address) -> u32 {
    const MEMORY: u32 = VIDEO_MEMORY_SIZE;
    let write = |to: Address| if to == Address(0) { Ok(()) } else { to.write_u32(MEMORY) };
    code(write(total).and_then(|()| write(free)).map_err(Failure::from))
}

/// The driver to use makes no difference: there is one screen.
pub(super) extern "stdcall" fn direct_draw_create(_driver: Address, to: Address, _outer: u32) -> u32 {
    start_draw();
    code(new_object(&DRAW).and_then(|object| {
        state::get().display().draws.insert(object, 1);
        Ok(to.write_u32(object)?)
    }))
}

extern "stdcall" fn draw_add_ref(draw: u32) -> u32 {
    count(state::get().display().draws.get_mut(&draw), true)
}

extern "stdcall" fn draw_release(draw: u32) -> u32 {
    let mut display = state::get().display();
    let left = count(display.draws.get_mut(&draw), false);
    if left == 0 && display.draws.remove(&draw).is_some() {
        free(draw);
        // The screen goes with the last one, even when the game did not release it. It stays only until another is made.
        if display.draws.is_empty() {
            display.is_screen_left = true;
        }
    }
    left
}

/// A new object of DirectDraw has the screen from the start.
pub(super) fn start_draw() {
    state::get().display().is_left_to_windows = false;
    gdi32::close_screen();
}
