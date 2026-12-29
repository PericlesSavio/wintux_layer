//! DirectDraw, of DirectX 1, 5 and 6: the whole screen, and the surfaces that games draw on.
//!
//! The order of the functions, the structures and the constants are the ones of `ddraw.h`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use wintux_core::pixels::Format;

use crate::api::com::{Failure, code, count, free, new_object, query_interface, refuse_interface, unsupported};
use crate::api::{Export, Interface, d3d, d3d5, d3d7, export, gdi32, user32};
use crate::call::call_game;
use crate::clock;
use crate::display::{Area, Clipper, Display, GamePalette, Mirror, Mode, Surface, new_version};
use crate::guest::Address;
use crate::linux::Access;
use crate::state;
use crate::window;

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
extern "stdcall" fn direct_draw_enumerate(callback: u32, context: u32) -> u32 {
    const MAIN: u32 = 0;
    code(display_names().ok_or(Failure::OUT_OF_MEMORY).map(|(description, name)| {
        call_game(callback, [MAIN, description, name, context]);
    }))
}

/// The same, with the number of the monitor, which the main one does not have. The flags ask for other kinds of
/// displays, and there are none.
extern "stdcall" fn direct_draw_enumerate_ex(callback: u32, context: u32, _flags: u32) -> u32 {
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

extern "stdcall" fn direct_draw_create_ex(_driver: Address, to: Address, id: Address, _outer: u32) -> u32 {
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

const SURFACE: Interface = Interface {
    name: "IDirectDrawSurface",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "AddAttachedSurface",
        "AddOverlayDirtyRect",
        "Blt",
        "BltBatch",
        "BltFast",
        "DeleteAttachedSurface",
        "EnumAttachedSurfaces",
        "EnumOverlayZOrders",
        "Flip",
        "GetAttachedSurface",
        "GetBltStatus",
        "GetCaps",
        "GetClipper",
        "GetColorKey",
        "GetDC",
        "GetFlipStatus",
        "GetOverlayPosition",
        "GetPalette",
        "GetPixelFormat",
        "GetSurfaceDesc",
        "Initialize",
        "IsLost",
        "Lock",
        "ReleaseDC",
        "Restore",
        "SetClipper",
        "SetColorKey",
        "SetOverlayPosition",
        "SetPalette",
        "Unlock",
        "UpdateOverlay",
        "UpdateOverlayDisplay",
        "UpdateOverlayZOrder",
        "GetDDInterface",
        "PageLock",
        "PageUnlock",
        "SetSurfaceDesc",
    ],
    methods: || {
        vec![
            export("PageLock", 8, is_done as extern "stdcall" fn(_, _) -> _),
            export("PageUnlock", 8, is_done as extern "stdcall" fn(_, _) -> _),
            export("QueryInterface", 12, surface_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, surface_add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, surface_release as extern "stdcall" fn(_) -> _),
            export("Blt", 24, blt as extern "stdcall" fn(_, _, _, _, _, _) -> _),
            export("BltFast", 24, blt_fast as extern "stdcall" fn(_, _, _, _, _, _) -> _),
            export("Flip", 12, flip as extern "stdcall" fn(_, _, _) -> _),
            export("GetAttachedSurface", 12, get_attached_surface as extern "stdcall" fn(_, _, _) -> _),
            export("EnumAttachedSurfaces", 12, enum_attached_surfaces as extern "stdcall" fn(_, _, _) -> _),
            export("AddAttachedSurface", 8, add_attached_surface as extern "stdcall" fn(_, _) -> _),
            export("GetPixelFormat", 8, get_pixel_format as extern "stdcall" fn(_, _) -> _),
            export("GetDC", 8, surface_get_dc as extern "stdcall" fn(_, _) -> _),
            export("GetSurfaceDesc", 8, get_surface_desc as extern "stdcall" fn(_, _) -> _),
            export("ReleaseDC", 8, surface_release_dc as extern "stdcall" fn(_, _) -> _),
            export("IsLost", 4, is_lost as extern "stdcall" fn(_) -> _),
            export("Lock", 20, lock as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("Restore", 4, is_lost as extern "stdcall" fn(_) -> _),
            export("GetBltStatus", 8, is_done as extern "stdcall" fn(_, _) -> _),
            export("GetClipper", 8, get_clipper as extern "stdcall" fn(_, _) -> _),
            export("GetFlipStatus", 8, is_done as extern "stdcall" fn(_, _) -> _),
            export("SetClipper", 8, set_clipper as extern "stdcall" fn(_, _) -> _),
            export("GetCaps", 8, surface_caps as extern "stdcall" fn(_, _) -> _),
            export("GetColorKey", 12, get_color_key as extern "stdcall" fn(_, _, _) -> _),
            export("GetPalette", 8, get_palette as extern "stdcall" fn(_, _) -> _),
            export("SetColorKey", 12, set_color_key as extern "stdcall" fn(_, _, _) -> _),
            export("SetPalette", 8, set_palette as extern "stdcall" fn(_, _) -> _),
            export("Unlock", 8, unlock as extern "stdcall" fn(_, _) -> _),
        ]
    },
};

/// Of DirectX 6 and 7: the same functions, with more at the end, and descriptions that are longer. The one of DirectX 7
/// has the last four.
const SURFACE7: Interface = Interface {
    name: "IDirectDrawSurface7",
    order: &{
        const MORE: [&str; 9] = [
            "SetPrivateData",
            "GetPrivateData",
            "FreePrivateData",
            "GetUniquenessValue",
            "ChangeUniquenessValue",
            "SetPriority",
            "GetPriority",
            "SetLOD",
            "GetLOD",
        ];
        let mut order = [""; 49];
        let mut at = 0;
        while at < SURFACE.order.len() {
            order[at] = SURFACE.order[at];
            at += 1;
        }
        while at < order.len() {
            order[at] = MORE[at - SURFACE.order.len()];
            at += 1;
        }
        order
    },
    methods: || {
        let mut methods = (SURFACE.methods)();
        for method in &mut methods {
            if method.name == "EnumAttachedSurfaces" {
                *method =
                    export("EnumAttachedSurfaces", 12, enum_attached_surfaces4 as extern "stdcall" fn(_, _, _) -> _);
            }
        }
        methods.extend([
            export("SetPrivateData", 20, set_private_data as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("GetPrivateData", 16, get_private_data as extern "stdcall" fn(_, _, _, _) -> _),
            export("FreePrivateData", 8, free_private_data as extern "stdcall" fn(_, _) -> _),
        ]);
        methods
    },
};

const PALETTE: Interface = Interface {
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

const CLIPPER: Interface = Interface {
    name: "IDirectDrawClipper",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetClipList",
        "GetHWnd",
        "Initialize",
        "IsClipListChanged",
        "SetClipList",
        "SetHWnd",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, clipper_add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, clipper_release as extern "stdcall" fn(_) -> _),
            export("GetHWnd", 8, get_clipper_window as extern "stdcall" fn(_, _) -> _),
            export("SetHWnd", 12, set_clipper_window as extern "stdcall" fn(_, _, _) -> _),
        ]
    },
};

/// The driver to use makes no difference: there is one screen.
extern "stdcall" fn direct_draw_create(_driver: Address, to: Address, _outer: u32) -> u32 {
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
fn start_draw() {
    state::get().display().is_left_to_windows = false;
    gdi32::close_screen();
}

/// The screen is of DirectDraw again, if it was left to the windows.
fn take_screen() {
    if std::mem::take(&mut state::get().display().is_left_to_windows) {
        gdi32::close_screen();
    }
}

const FULL_SCREEN: u32 = 0x01;

extern "stdcall" fn set_cooperative_level(_draw: u32, window: u32, flags: u32) -> u32 {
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

extern "stdcall" fn set_display_mode(_draw: u32, width: u32, height: u32, bits: u32) -> u32 {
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

extern "stdcall" fn restore_display_mode(_draw: u32) -> u32 {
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
extern "stdcall" fn flip_to_gdi(_draw: u32) -> u32 {
    0
}

/// The surface where the windows of GDI are drawn: the one that is on the screen, if there is one.
extern "stdcall" fn get_gdi_surface(_draw: u32, to: Address) -> u32 {
    let mut display = state::get().display();
    let primary = display.surfaces.iter_mut().find(|(_, surface)| surface.is_primary);
    let found = primary.map(|(&handle, surface)| {
        surface.users += 1;
        handle
    });
    drop(display);
    code(to.write_u32(found.unwrap_or(0)).map_err(Failure::from).and(found.map(|_| ()).ok_or(Failure::NOT_FOUND)))
}

extern "stdcall" fn wait_for_vertical_blank(_draw: u32, _flags: u32, _event: u32) -> u32 {
    clock::wait_for_screen();
    0
}

/// How many pictures the screen shows in a second.
extern "stdcall" fn get_monitor_frequency(_draw: u32, to: Address) -> u32 {
    code(to.write_u32(clock::REFRESH_RATE).map_err(Failure::from))
}

/// Whether the screen is between two pictures.
extern "stdcall" fn get_vertical_blank_status(_draw: u32, to: Address) -> u32 {
    code(to.write_u32(clock::is_between_pictures().into()).map_err(Failure::from))
}

// `DDSURFACEDESC`: 27 numbers, and `DDSURFACEDESC2` of DirectX 6: 31, with three more numbers of capabilities and
// the stage of a texture. Positions of the ones in use.
const DESC_SIZE: u32 = 108;
const DESC2_SIZE: u32 = 124;
const DESC_COUNT: usize = 31;
const FLAGS: usize = 1;
const HEIGHT: usize = 2;
const WIDTH: usize = 3;
const PITCH: usize = 4;
const BACK_BUFFER_COUNT: usize = 5;
const PIXELS: usize = 9;
const KEY: usize = 16;
/// `DDPIXELFORMAT`: size, flags, name, bits, and the masks of red, green, blue and alpha.
const PIXEL_FORMAT: usize = 18;
const CAPABILITIES: usize = 26;

const HAS_CAPABILITIES: u32 = 0x01;
const HAS_HEIGHT: u32 = 0x02;
const HAS_WIDTH: u32 = 0x04;
const HAS_PITCH: u32 = 0x08;
const HAS_BACK_BUFFER_COUNT: u32 = 0x20;
const HAS_PIXELS: u32 = 0x0800;
const HAS_PIXEL_FORMAT: u32 = 0x1000;
const HAS_SOURCE_KEY: u32 = 0x1_0000;

const PALETTE_8_BITS: u32 = 0x20;
const RGB: u32 = 0x40;
/// The pixels have a part for how opaque they are.
const ALPHA_PIXELS: u32 = 0x01;

const BACK_BUFFER: u32 = 0x04;
const COMPLEX: u32 = 0x08;
/// `DDSCAPS_3DDEVICE`.
const FOR_3D: u32 = 0x2000;
const FLIP: u32 = 0x10;
const FRONT_BUFFER: u32 = 0x20;
const OFF_SCREEN: u32 = 0x40;
const PRIMARY: u32 = 0x0200;
const SYSTEM_MEMORY: u32 = 0x0800;
const TEXTURE: u32 = 0x1000;
const VIDEO_MEMORY: u32 = 0x4000;
const VISIBLE: u32 = 0x8000;
const DEPTH_BUFFER: u32 = 0x2_0000;

/// Largest side of a surface, and more than any screen of the time.
const MAX_SIDE: u32 = 4096;
const MAX_BACK_BUFFERS: u32 = 8;

type Description = [u32; DESC_COUNT];

/// Of either size: the rest of the shorter one is zero.
fn read_description(from: Address) -> Result<Description, Failure> {
    let mut description = [0; DESC_COUNT];
    match from.read_u32()? {
        DESC_SIZE => description[..27].copy_from_slice(&from.read_numbers::<27>()?),
        DESC2_SIZE => description = from.read_numbers()?,
        _ => return Err(Failure::INVALID_PARAMETERS),
    }
    Ok(description)
}

/// With the size that is in it.
fn write_description(to: Address, description: &Description) -> Result<(), Failure> {
    let count = if description[0] == DESC2_SIZE { DESC_COUNT } else { 27 };
    Ok(to.write_numbers(&description[..count])?)
}

/// The surfaces of a longer description are of DirectX 6 and 7.
fn interface_of(description: &Description) -> &'static Interface {
    if description[0] == DESC2_SIZE { &SURFACE7 } else { &SURFACE }
}

fn describe_format(format: Format) -> [u32; 8] {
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

fn describe(surface: &Surface, size: u32) -> Description {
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

extern "stdcall" fn get_display_mode(_draw: u32, to: Address) -> u32 {
    let mode = state::get().display().mode;
    code(read_description(to).and_then(|asked| write_description(to, &describe_mode(mode, asked[0]))))
}

extern "stdcall" fn enum_display_modes(_draw: u32, _flags: u32, like: Address, context: u32, callback: u32) -> u32 {
    enumerate_modes(DESC_SIZE, like, context, callback)
}

extern "stdcall" fn enum_display_modes4(_draw: u32, _flags: u32, like: Address, context: u32, callback: u32) -> u32 {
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

extern "stdcall" fn create_surface(_draw: u32, description: Address, to: Address, _outer: u32) -> u32 {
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

fn read_format(description: &Description) -> Result<Format, Failure> {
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

impl Surface {
    pub fn is_for_depth(&self) -> bool {
        self.capabilities & DEPTH_BUFFER != 0
    }

    pub fn is_in_memory(&self) -> bool {
        self.capabilities & SYSTEM_MEMORY != 0
    }

    pub fn is_texture(&self) -> bool {
        self.capabilities & TEXTURE != 0
    }
}

/// Uses a surface, with the screen locked.
pub fn with_surface<T>(surface: u32, action: impl FnOnce(&mut Surface) -> Result<T, Failure>) -> Result<T, Failure> {
    state::get().display().surfaces.get_mut(&surface).ok_or(Failure::INVALID_OBJECT).and_then(action)
}

/// `IID_IDirectDrawSurface4` and `IID_IDirectDrawSurface7`, as they are in memory.
const SURFACE4_ID: [u8; 16] = *b"\x30\x86\x2b\x0b\x35\xad\xd0\x11\x8e\xa6\x00\x60\x97\x97\xea\x5b";
const SURFACE7_ID: [u8; 16] = *b"\x80\x5a\x67\x06\x9b\x3b\xd2\x11\xb9\x2f\x00\x60\x97\x97\xea\x5b";

/// `IID_IDirectDrawSurface2` and `IID_IDirectDrawSurface3`.
const SURFACE2_ID: [u8; 16] = *b"\x85\x58\x80\x57\xec\x6e\xcf\x11\x94\x41\xa8\x23\x03\xc1\x0e\x27";
const SURFACE3_ID: [u8; 16] = *b"\x00\x4e\x04\xda\xb2\x69\xd0\x11\xa1\xd5\x00\xaa\x00\xb8\xdf\xbb";

/// A surface of DirectX 6 with the colors of the screen, for the frames of a film.
pub fn new_plain_surface((width, height): (u32, u32)) -> Result<u32, Failure> {
    let format = state::get().display().mode.format;
    add_surface(&SURFACE7, Mode { width, height, format }, OFF_SCREEN | SYSTEM_MEMORY, Vec::new())
}

/// A surface is also a texture of Direct3D.
extern "stdcall" fn surface_query_interface(surface: u32, id: Address, to: Address) -> u32 {
    let mut bytes = [0; 16];
    if id.read(&mut bytes).is_ok()
        && bytes == d3d::TEXTURE2_ID
        && state::get().display().surfaces.contains_key(&surface)
    {
        return code(d3d::new_texture(surface, to));
    }
    // The surfaces of DirectX 6 and 7 are asked for by their own number too.
    if [SURFACE4_ID, SURFACE7_ID].contains(&bytes) && is_newest(surface) {
        surface_add_ref(surface);
        return code(to.write_u32(surface).map_err(Failure::from));
    }
    // The ones of DirectX 2 and 5 are the first one with more functions at the end.
    if [SURFACE2_ID, SURFACE3_ID].contains(&bytes) {
        surface_add_ref(surface);
        return code(to.write_u32(surface).map_err(Failure::from));
    }
    // An older one becomes one of DirectX 6 or 7, which has all that it had, in the same places.
    if [SURFACE4_ID, SURFACE7_ID].contains(&bytes) && state::get().display().surfaces.contains_key(&surface) {
        return code(become_newest(surface).and_then(|()| {
            surface_add_ref(surface);
            Ok(to.write_u32(surface)?)
        }));
    }
    query_interface(surface, id, to)
}

/// Whether it is a surface of DirectX 6 or 7.
fn is_newest(surface: u32) -> bool {
    Address(surface).read_u32().ok() == state::get().modules().table(&SURFACE7).ok()
}

fn become_newest(surface: u32) -> Result<(), Failure> {
    let table = state::get().modules().table(&SURFACE7).map_err(|_| Failure::OUT_OF_MEMORY)?;
    Ok(Address(surface).write_u32(table)?)
}

pub extern "stdcall" fn surface_add_ref(surface: u32) -> u32 {
    count(state::get().display().surfaces.get_mut(&surface).map(|surface| &mut surface.users), true)
}

pub extern "stdcall" fn surface_release(surface: u32) -> u32 {
    release_surface(&mut state::get().display(), surface)
}

fn release_surface(display: &mut Display, handle: u32) -> u32 {
    let left = count(display.surfaces.get_mut(&handle).map(|surface| &mut surface.users), false);
    if left == 0 {
        if display.surfaces.get(&handle).is_some_and(|surface| surface.is_primary) {
            display.keep_picture();
        }
        if let Some(surface) = display.surfaces.remove(&handle) {
            free(handle);
            if !surface.is_lent {
                free(surface.pixels.0);
            }
            if let Some(palette) = surface.palette {
                release_palette(display, palette);
            }
            if let Some(clipper) = surface.clipper {
                release_clipper(display, clipper);
            }
            for back in surface.back.into_iter().chain(surface.depth) {
                release_surface(display, back);
            }
        }
    }
    left
}

/// Only a surface for depth can be attached, and only one.
extern "stdcall" fn add_attached_surface(surface: u32, attached: u32) -> u32 {
    let mut display = state::get().display();
    let is_depth = display.surfaces.get(&attached).is_some_and(|other| other.capabilities & DEPTH_BUFFER != 0);
    let Some(own) = display.surfaces.get_mut(&surface) else { return Failure::INVALID_OBJECT.0 };
    if !is_depth {
        return unsupported("surface attached that is not for depth").0;
    }
    if own.depth.is_some() || surface == attached {
        return Failure::CANNOT_ATTACH.0;
    }
    own.depth = Some(attached);
    count(display.surfaces.get_mut(&attached).map(|other| &mut other.users), true);
    0
}

/// A context of GDI that draws on the surface, so that the game can write on it.
extern "stdcall" fn surface_get_dc(surface: u32, to: Address) -> u32 {
    code(with_surface(surface, |_| Ok(())).and_then(|()| Ok(to.write_u32(gdi32::new_context(surface))?)))
}

extern "stdcall" fn surface_release_dc(surface: u32, context: u32) -> u32 {
    mark_changed(surface);
    code(if gdi32::release_context(context) { Ok(()) } else { Err(Failure::INVALID_PARAMETERS) })
}

extern "stdcall" fn get_surface_desc(surface: u32, to: Address) -> u32 {
    code(read_description(to).and_then(|asked| {
        let description = with_surface(surface, |surface| Ok(describe(surface, asked[0])))?;
        write_description(to, &description)
    }))
}

/// `DDPIXELFORMAT`, the same as in the description of the surface. Its size must be set.
extern "stdcall" fn get_pixel_format(surface: u32, to: Address) -> u32 {
    const SIZE: u32 = 32;
    code(to.read_u32().map_err(Failure::from).and_then(|size| {
        if size != SIZE {
            return Err(Failure::INVALID_PARAMETERS);
        }
        let format = with_surface(surface, |surface| Ok(describe_format(surface.format)))?;
        Ok(to.write_numbers(&format)?)
    }))
}

/// The game keeps something of its own with the surface.
extern "stdcall" fn set_private_data(surface: u32, id: Address, data: Address, size: u32, flags: u32) -> u32 {
    const IS_OBJECT: u32 = 1;
    const MOST: u32 = 0x10_0000;
    if flags & IS_OBJECT != 0 {
        return unsupported("an object kept with a surface").0;
    }
    if size > MOST {
        return Failure::INVALID_PARAMETERS.0;
    }
    let set = || {
        let mut number = [0; 16];
        id.read(&mut number)?;
        let mut kept = vec![0; size as usize];
        data.read(&mut kept)?;
        let mut display = state::get().display();
        display.surfaces.get_mut(&surface).ok_or(Failure::INVALID_OBJECT)?.notes.insert(number, kept);
        Ok(())
    };
    code(set())
}

/// Gives it back, and its size. When there is less room than that, only the size.
extern "stdcall" fn get_private_data(surface: u32, id: Address, to: Address, size: Address) -> u32 {
    let get = || {
        let mut number = [0; 16];
        id.read(&mut number)?;
        let kept = with_surface(surface, |surface| surface.notes.get(&number).cloned().ok_or(Failure::NOT_FOUND))?;
        let room = size.read_u32()? as usize;
        size.write_u32(u32::try_from(kept.len()).unwrap_or(u32::MAX))?;
        if room < kept.len() { Err(Failure::MORE_DATA) } else { Ok(to.write(&kept)?) }
    };
    code(get())
}

extern "stdcall" fn free_private_data(surface: u32, id: Address) -> u32 {
    let mut number = [0; 16];
    code(id.read(&mut number).map_err(Failure::from).and_then(|()| {
        let mut display = state::get().display();
        let surface = display.surfaces.get_mut(&surface).ok_or(Failure::INVALID_OBJECT)?;
        surface.notes.remove(&number).map(drop).ok_or(Failure::NOT_FOUND)
    }))
}

/// Our surfaces are in the memory of the program, so they are never lost and have nothing to restore.
/// Copies and flips end before their functions return, so a surface can always copy and flip, and has done it.
extern "stdcall" fn is_done(surface: u32, _flags: u32) -> u32 {
    code(with_surface(surface, |_| Ok(())))
}

extern "stdcall" fn is_lost(surface: u32) -> u32 {
    code(with_surface(surface, |_| Ok(())))
}

/// Null means the whole surface.
fn read_area(surface: &Surface, from: Address) -> Result<Area, Failure> {
    if from == Address(0) {
        return Ok(surface.whole());
    }
    let corners = from.read_numbers::<4>()?.map(u32::cast_signed);
    surface.area(corners).ok_or(Failure::INVALID_RECT)
}

/// The flags only say how to wait and what the game will do.
extern "stdcall" fn lock(surface: u32, area: Address, to: Address, _flags: u32, _event: u32) -> u32 {
    code(read_description(to).and_then(|asked| {
        with_surface(surface, |surface| {
            if surface.is_locked {
                return Err(Failure::SURFACE_BUSY);
            }
            let area = read_area(surface, area)?;
            let mut description = describe(surface, asked[0]);
            description[FLAGS] |= HAS_PIXELS;
            description[PIXELS] = surface.address(area.x, area.y)?.0;
            write_description(to, &description)?;
            surface.is_locked = true;
            surface.version = new_version();
            Ok(())
        })
    }))
}

extern "stdcall" fn unlock(surface: u32, _pixels: u32) -> u32 {
    code(with_surface(surface, |surface| {
        surface.version = new_version();
        if std::mem::take(&mut surface.is_locked) { Ok(()) } else { Err(Failure::NOT_LOCKED) }
    }))
}

extern "stdcall" fn get_attached_surface(surface: u32, capabilities: Address, to: Address) -> u32 {
    code(capabilities.read_u32().map_err(Failure::from).and_then(|wanted| {
        let mut display = state::get().display();
        let surface = display.surfaces.get(&surface).ok_or(Failure::INVALID_OBJECT)?;
        let has =
            |handle: &u32| display.surfaces.get(handle).is_some_and(|other| other.capabilities & wanted == wanted);
        let found = surface.back.iter().copied().find(has).ok_or(Failure::NOT_FOUND)?;
        to.write_u32(found)?;
        count(display.surfaces.get_mut(&found).map(|surface| &mut surface.users), true);
        Ok(())
    }))
}

extern "stdcall" fn enum_attached_surfaces(surface: u32, context: u32, callback: u32) -> u32 {
    enumerate_attached(surface, DESC_SIZE, context, callback)
}

extern "stdcall" fn enum_attached_surfaces4(surface: u32, context: u32, callback: u32) -> u32 {
    enumerate_attached(surface, DESC2_SIZE, context, callback)
}

/// Tells the game about the surfaces attached to one: its depth, and the next one of the ones that take turns on the
/// screen, which are in a ring. Each is given with one more user, which the game has to release.
fn enumerate_attached(surface: u32, size: u32, context: u32, callback: u32) -> u32 {
    const GO_ON: u32 = 1;
    let found: Vec<u32> = {
        let mut display = state::get().display();
        let Some(asked) = display.surfaces.get(&surface) else { return Failure::INVALID_OBJECT.0 };
        let next = display.surfaces.iter().find_map(|(&front, first)| {
            let ring: Vec<u32> = std::iter::once(front).chain(first.back.iter().copied()).collect();
            let place = ring.iter().position(|&handle| handle == surface).filter(|_| ring.len() > 1)?;
            ring.get((place + 1) % ring.len()).copied()
        });
        let found: Vec<u32> = next.into_iter().chain(asked.depth).collect();
        for handle in &found {
            count(display.surfaces.get_mut(handle).map(|surface| &mut surface.users), true);
        }
        found
    };
    let Ok(place) = state::get().heaps().take(DESC2_SIZE) else { return Failure::OUT_OF_MEMORY.0 };
    let mut result = Ok(());
    let mut goes_on = true;
    for handle in found {
        let description = state::get().display().surfaces.get(&handle).map(|surface| describe(surface, size));
        match description {
            Some(description) if goes_on => {
                result = write_description(Address(place), &description);
                goes_on = result.is_ok() && call_game(callback, [handle, place, context]) == GO_ON;
            }
            _ => {
                surface_release(handle);
            }
        }
    }
    state::get().heaps().give_back(place);
    code(result)
}

extern "stdcall" fn flip(surface: u32, target: u32, _flags: u32) -> u32 {
    if target != 0 {
        return code(Err(unsupported("Flip to a chosen surface")));
    }
    clock::wait_for_screen();
    let mut display = state::get().display();
    let is_locked = |handle: &u32| display.surfaces.get(handle).is_some_and(|surface| surface.is_locked);
    let result = match display.surfaces.get(&surface) {
        None => Err(Failure::INVALID_OBJECT),
        Some(front) if is_locked(&surface) || front.back.iter().any(is_locked) => Err(Failure::SURFACE_BUSY),
        Some(_) => Ok(()),
    };
    code(result.and_then(|()| display.flip(surface).ok_or(Failure::NOT_FLIPPABLE)))
}

const SOURCE_KEY: u32 = 0x08;

extern "stdcall" fn set_color_key(surface: u32, flags: u32, key: Address) -> u32 {
    code(with_surface(surface, |surface| {
        if flags != SOURCE_KEY {
            return Err(unsupported(&format!("color key of kind {flags:#x}")));
        }
        // The game gives a range, of which the cards of the time only used the first color.
        surface.key = if key == Address(0) { None } else { Some(key.read_u32()?) };
        surface.version = new_version();
        Ok(())
    }))
}

/// The range of the color that is not drawn, which here is always of one color.
extern "stdcall" fn get_color_key(surface: u32, flags: u32, to: Address) -> u32 {
    code(with_surface(surface, |surface| {
        let key = surface.key.filter(|_| flags == SOURCE_KEY).ok_or(Failure::NO_COLOR_KEY)?;
        Ok(to.write_numbers(&[key, key])?)
    }))
}

/// `DDSCAPS`, or `DDSCAPS2` since DirectX 6, which has three more numbers.
extern "stdcall" fn surface_caps(surface: u32, to: Address) -> u32 {
    let is_newest = is_newest(surface);
    code(with_surface(surface, |surface| {
        let caps = [surface.capabilities, 0, 0, 0];
        Ok(to.write_numbers(&caps[..if is_newest { 4 } else { 1 }])?)
    }))
}

/// The palette of a surface, which then has one more user.
extern "stdcall" fn get_palette(surface: u32, to: Address) -> u32 {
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

extern "stdcall" fn blt(target: u32, to: Address, source: u32, from: Address, flags: u32, effects: Address) -> u32 {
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

extern "stdcall" fn blt_fast(target: u32, x: i32, y: i32, source: u32, from: Address, flags: u32) -> u32 {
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
fn mark_changed(surface: u32) {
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

const COLORS: u32 = 256;

extern "stdcall" fn create_palette(_draw: u32, flags: u32, entries: Address, to: Address, _outer: u32) -> u32 {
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

fn release_palette(display: &mut Display, palette: u32) -> u32 {
    let left = count(display.palettes.get_mut(&palette).map(|palette| &mut palette.users), false);
    if left == 0 && display.palettes.remove(&palette).is_some() {
        free(palette);
    }
    left
}

extern "stdcall" fn set_palette(surface: u32, palette: u32) -> u32 {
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

extern "stdcall" fn create_clipper(_draw: u32, _flags: u32, to: Address, _outer: u32) -> u32 {
    code(new_object(&CLIPPER).and_then(|object| {
        state::get().display().clippers.insert(object, Clipper { users: 1, window: 0 });
        Ok(to.write_u32(object)?)
    }))
}

extern "stdcall" fn clipper_add_ref(clipper: u32) -> u32 {
    count(state::get().display().clippers.get_mut(&clipper).map(|clipper| &mut clipper.users), true)
}

extern "stdcall" fn clipper_release(clipper: u32) -> u32 {
    release_clipper(&mut state::get().display(), clipper)
}

fn release_clipper(display: &mut Display, clipper: u32) -> u32 {
    let left = count(display.clippers.get_mut(&clipper).map(|clipper| &mut clipper.users), false);
    if left == 0 && display.clippers.remove(&clipper).is_some() {
        free(clipper);
    }
    left
}

extern "stdcall" fn set_clipper_window(clipper: u32, _flags: u32, window: u32) -> u32 {
    let mut display = state::get().display();
    let found = display.clippers.get_mut(&clipper).map(|clipper| clipper.window = window);
    code(found.ok_or(Failure::INVALID_OBJECT))
}

extern "stdcall" fn get_clipper_window(clipper: u32, to: Address) -> u32 {
    let window = state::get().display().clippers.get(&clipper).map(|clipper| clipper.window);
    code(window.ok_or(Failure::INVALID_OBJECT).and_then(|window| Ok(to.write_u32(window)?)))
}

/// The clipper of a surface, which then has one more user.
extern "stdcall" fn get_clipper(surface: u32, to: Address) -> u32 {
    let mut display = state::get().display();
    let found = match display.surfaces.get(&surface) {
        Some(surface) => surface.clipper.ok_or(Failure::NO_CLIPPER),
        None => Err(Failure::INVALID_OBJECT),
    };
    code(found.and_then(|clipper| {
        to.write_u32(clipper).map_err(|_| Failure::INVALID_PARAMETERS)?;
        count(display.clippers.get_mut(&clipper).map(|clipper| &mut clipper.users), true);
        Ok(())
    }))
}

extern "stdcall" fn set_clipper(surface: u32, clipper: u32) -> u32 {
    let mut display = state::get().display();
    let new = (clipper != 0).then_some(clipper);
    if new.is_some_and(|new| count(display.clippers.get_mut(&new).map(|clipper| &mut clipper.users), true) == 0) {
        return code(Err(Failure::INVALID_OBJECT));
    }
    let old = display.surfaces.get_mut(&surface).map(|surface| std::mem::replace(&mut surface.clipper, new));
    let result = match (old, new) {
        (None, _) => Err(Failure::INVALID_OBJECT),
        (Some(None), None) => Err(Failure::NO_CLIPPER),
        (Some(_), _) => Ok(()),
    };
    // As in `set_palette`.
    if let Some(unused) = old.unwrap_or(new) {
        release_clipper(&mut display, unused);
    }
    code(result)
}
