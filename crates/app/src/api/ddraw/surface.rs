//! What games do with a surface: write to it, show it, attach another one to it.

use crate::api::com::{Failure, code, count, free, query_interface, unsupported};
use crate::api::{Interface, d3d, export, gdi32};
use crate::call::call_game;
use crate::clock;
use crate::display::{Area, Display, Surface, new_version};
use crate::fixes;
use crate::guest::Address;
use crate::state;

use super::blit::{blt, blt_fast, mark_changed};
use super::clipper::{get_clipper, release_clipper, set_clipper};
use super::descriptions::{
    DEPTH_BUFFER, DESC_SIZE, DESC2_SIZE, FLAGS, HAS_PIXELS, PIXELS, SYSTEM_MEMORY, TEXTURE, describe, describe_format,
    read_description, write_description,
};
use super::palette::{get_palette, release_palette, set_palette};

pub(super) const SURFACE: Interface = Interface {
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
pub(super) const SURFACE7: Interface = Interface {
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
pub(super) fn read_area(surface: &Surface, from: Address) -> Result<Area, Failure> {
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
    let is_shown = with_surface(surface, |surface| {
        surface.version = new_version();
        if std::mem::take(&mut surface.is_locked) { Ok(surface.is_primary) } else { Err(Failure::NOT_LOCKED) }
    });
    if is_shown == Ok(true) && fixes::draws_too_fast() {
        clock::wait_for_screen();
    }
    code(is_shown.map(drop))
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
