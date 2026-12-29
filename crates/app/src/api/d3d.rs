//! Direct3D of DirectX 6, which DirectDraw gives. It has one device, which places and lights the corners when the game
//! does not. The drawing is in `d3d_draw`.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::api::com::{Failure, code, count, free, new_object, refuse_interface};
use wintux_core::light::{Light, Material};
use wintux_core::matrix::{self, Matrix};

use crate::api::d3d_draw::{self, Corners, Order};
use crate::api::{Interface, ddraw, export};
use crate::call::call_game;
use crate::guest::Address;
use crate::state;

/// The objects of Direct3D, with how many users each one has.
fn objects() -> MutexGuard<'static, BTreeMap<u32, u32>> {
    static OBJECTS: Mutex<BTreeMap<u32, u32>> = Mutex::new(BTreeMap::new());
    OBJECTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An object with one user.
pub fn new_counted(interface: &Interface) -> Result<u32, Failure> {
    let object = new_object(interface)?;
    objects().insert(object, 1);
    Ok(object)
}

pub fn give_new(interface: &Interface, to: Address) -> Result<(), Failure> {
    Ok(to.write_u32(new_counted(interface)?)?)
}

pub fn is_last_user(object: u32) -> bool {
    objects().get(&object) == Some(&1)
}

pub extern "stdcall" fn add_ref(object: u32) -> u32 {
    count(objects().get_mut(&object), true)
}

/// The last user of an object lets it go, with the states that it had.
pub extern "stdcall" fn release(object: u32) -> u32 {
    let is_freed = {
        let mut objects = objects();
        let left = count(objects.get_mut(&object), false);
        if left != 0 {
            return left;
        }
        objects.remove(&object).is_some()
    };
    if is_freed {
        free(object);
        states().retain(|&(owner, _, _), _| owner != object);
    }
    0
}

/// Gives the same object for the interfaces that it has, which differ by their first number.
pub fn query_interface(object: u32, id: Address, to: Address, interfaces: &[u32]) -> u32 {
    let mut bytes = [0; 16];
    code(id.read(&mut bytes).map_err(Failure::from).and_then(|()| {
        let first = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        if !interfaces.contains(&first) {
            to.write_u32(0)?;
            return Err(refuse_interface(&bytes));
        }
        add_ref(object);
        Ok(to.write_u32(object)?)
    }))
}

/// The surfaces of each texture, from the largest one, which have one more user while the texture is there. Only the
/// textures of Direct3D 8 have more than one.
fn textures() -> MutexGuard<'static, BTreeMap<u32, Vec<u32>>> {
    static TEXTURES: Mutex<BTreeMap<u32, Vec<u32>>> = Mutex::new(BTreeMap::new());
    TEXTURES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The texture that a surface is a level of.
pub fn texture_with(surface: u32) -> Option<u32> {
    textures().iter().find(|(_, surfaces)| surfaces.contains(&surface)).map(|(texture, _)| *texture)
}

/// `IID_IDirect3DTexture2`, as it is in memory.
pub const TEXTURE2_ID: [u8; 16] = *b"\x02\x15\x28\x93\xf8\x8c\xd0\x11\x89\xab\x00\xa0\xc9\x05\x41\x29";

/// The texture of a surface, which a game asks of the surface.
pub fn new_texture(surface: u32, to: Address) -> Result<(), Failure> {
    ddraw::surface_add_ref(surface);
    new_texture_of(&TEXTURE, vec![surface], to)
}

/// A texture that takes these surfaces, each one with a user for it.
pub fn new_texture_of(interface: &Interface, surfaces: Vec<u32>, to: Address) -> Result<(), Failure> {
    let object = new_counted(interface)?;
    textures().insert(object, surfaces);
    Ok(to.write_u32(object)?)
}

const TEXTURE: Interface = Interface {
    name: "IDirect3DTexture2",
    order: &["QueryInterface", "AddRef", "Release", "GetHandle", "PaletteChanged", "Load"],
    methods: || {
        vec![
            export("QueryInterface", 12, texture_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, texture_release as extern "stdcall" fn(_) -> _),
            export("GetHandle", 12, texture_handle as extern "stdcall" fn(_, _, _) -> _),
            export("Load", 8, load as extern "stdcall" fn(_, _) -> _),
        ]
    },
};

extern "stdcall" fn texture_query_interface(texture: u32, id: Address, to: Address) -> u32 {
    query_interface(texture, id, to, &[0, 0x9328_1502])
}

/// The number by which DirectX 5 knows the texture: its surface, which stays when the game lets the texture go.
extern "stdcall" fn texture_handle(texture: u32, _device: u32, to: Address) -> u32 {
    let surface = if textures().contains_key(&texture) { surface_of(texture) } else { None };
    code(surface.ok_or(Failure::INVALID_PARAMETERS).and_then(|surface| Ok(to.write_u32(surface)?)))
}

/// The picture of another texture becomes the one of this texture.
extern "stdcall" fn load(texture: u32, source: u32) -> u32 {
    let is_texture = |object: &u32| textures().contains_key(object);
    let surfaces = [texture, source].iter().all(is_texture).then(|| surface_of(texture).zip(surface_of(source)));
    let surfaces = surfaces.flatten();
    code(surfaces.ok_or(Failure::INVALID_PARAMETERS).and_then(|(target, source)| ddraw::load(target, source)))
}

/// The last user of the texture lets its surfaces go.
pub extern "stdcall" fn texture_release(texture: u32) -> u32 {
    let left = release(texture);
    let surfaces = if left == 0 { textures().remove(&texture) } else { None };
    for surface in surfaces.into_iter().flatten() {
        ddraw::surface_release(surface);
    }
    left
}

/// `IID_IDirect3D3`, as it is in memory.
pub const DIRECT3D3_ID: [u8; 16] = *b"\x40\x32\x22\xbb\x2b\xe7\xd0\x11\xa9\xb4\x00\xaa\x00\xc0\x99\x3e";

/// Direct3D, which a game asks of DirectDraw.
pub fn new_direct3d(to: Address) -> Result<(), Failure> {
    give_new(&DIRECT3D, to)
}

const DIRECT3D: Interface = Interface {
    name: "IDirect3D3",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "EnumDevices",
        "CreateLight",
        "CreateMaterial",
        "CreateViewport",
        "FindDevice",
        "CreateDevice",
        "CreateVertexBuffer",
        "EnumZBufferFormats",
        "EvictManagedTextures",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, direct3d_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("EnumDevices", 12, enumerate_devices as extern "stdcall" fn(_, _, _) -> _),
            export("FindDevice", 12, find_device as extern "stdcall" fn(_, _, _) -> _),
            export("EnumZBufferFormats", 16, enumerate_depth_formats as extern "stdcall" fn(_, _, _, _) -> _),
            export("CreateDevice", 20, create_device as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("CreateViewport", 12, create_viewport as extern "stdcall" fn(_, _, _) -> _),
            export("CreateMaterial", 12, create_material as extern "stdcall" fn(_, _, _) -> _),
            export("CreateLight", 12, create_light as extern "stdcall" fn(_, _, _) -> _),
        ]
    },
};

/// `IUnknown` and `IDirect3D3`, by their first number.
extern "stdcall" fn direct3d_query_interface(direct3d: u32, id: Address, to: Address) -> u32 {
    query_interface(direct3d, id, to, &[0, 0xBB22_3240])
}

/// `IID_IDirect3DRGBDevice`, the device of Direct3D that draws in software, as it is in memory.
pub const SOFTWARE_DEVICE: [u8; 16] = *b"\x60\x5c\x66\xa4\x73\x26\xcf\x11\xa3\x1a\x00\xaa\x00\xb9\x33\x56";
pub const SOFTWARE_NAME: &[u8] = b"RGB Emulation\0";

/// `D3DDEVICEDESC` of DirectX 6.
const DEVICE_DESC_SIZE: usize = 252;
/// The one of DirectX 5.
const OLD_DESC_SIZE: usize = 204;

/// Vertices with floating numbers, buffers, vertices and textures in the memory of the program, and drawing vertices
/// already transformed.
pub const ABILITIES: u32 = 0x1 | 0x10 | 0x40 | 0x100 | 0x400;

/// What the device does, which is the same for the card and for the software: drawing triangles and lines with colors,
/// textures, depth and blending, in 16 and 32 bits. Some games draw by themselves when the card does nothing.
pub fn device_description() -> [u8; DEVICE_DESC_SIZE] {
    let mut description = [0; DEVICE_DESC_SIZE];
    let mut set = |at: usize, number: u32| description[at..at + 4].copy_from_slice(&number.to_le_bytes());
    set(0, 252);
    const ALL_FLAGS: u32 = 0x7FF;
    const COLOR_RGB: u32 = 2;
    set(4, ALL_FLAGS);
    set(8, COLOR_RGB);
    set(12, ABILITIES);
    // Lines and triangles: the same.
    for at in [44, 100] {
        set(at, 56);
        for (offset, capabilities) in
            [(8, 0x1FF), (12, 0xFF), (16, 0x1FFF), (20, 0x1FFF), (24, 0xFF), (28, 0x1FF_FFFF), (32, 0x1FF)]
        {
            set(at + offset, capabilities);
        }
        for (offset, capabilities) in [(36, 0x3F), (40, 0xFF), (44, 0x1F)] {
            set(at + offset, capabilities);
        }
    }
    const BITS_16: u32 = 0x400;
    const BITS_32: u32 = 0x100;
    set(156, BITS_16 | BITS_32);
    set(160, BITS_16);
    // The ways to mix a color with the one of the texture that are drawn, among them the two and the four times
    // brighter ones, and one texture at once.
    const MIXES: u32 = 0x187F;
    set(244, MIXES);
    set(248, 1 | 1 << 16);
    // Vertices at most, and the sides of textures.
    for (at, number) in [(168, 0xFFFF), (172, 1), (176, 1), (180, 1024), (184, 1024)] {
        set(at, number);
    }
    description
}

/// The description in the size of a version of DirectX. The newer ones added to the end.
fn description_of_size(size: usize) -> Vec<u8> {
    let mut description = device_description().to_vec();
    description.truncate(size);
    description[..4].copy_from_slice(&u32::try_from(size).unwrap_or(0).to_le_bytes());
    description
}

/// Tells the game about the only device.
extern "stdcall" fn enumerate_devices(_direct3d: u32, callback: u32, context: u32) -> u32 {
    code(tell_device(&SOFTWARE_DEVICE, SOFTWARE_NAME, callback, context).map(|_| ()))
}

/// Tells the game about a device, and returns the answer of the game.
pub fn tell_device(id: &[u8; 16], name: &[u8], callback: u32, context: u32) -> Result<u32, Failure> {
    let description = device_description();
    let data = [&id[..], &description, &description, name].concat();
    let length = |data: &[u8]| u32::try_from(data.len()).unwrap_or(u32::MAX);
    let place = state::get().heaps().take(length(&data)).map_err(|_| Failure::OUT_OF_MEMORY)?;
    let result = Address(place).write(&data).map_err(Failure::from).map(|()| {
        let card = place + 16;
        let software = card + length(&description);
        let name = software + length(&description);
        // Its name is also its description.
        call_game(callback, [place, name, name, card, software, context])
    });
    state::get().heaps().give_back(place);
    result
}

/// Finds the only device, by its number or in any other way that it fits. The size of the answer must be set.
extern "stdcall" fn find_device(_direct3d: u32, search: Address, to: Address) -> u32 {
    code(find(&[(SOFTWARE_DEVICE, false)], search, to))
}

/// Finds the first of these devices that fits, each one with whether it is a card.
pub fn find(devices: &[([u8; 16], bool)], search: Address, to: Address) -> Result<(), Failure> {
    const SEARCH_SIZE: u32 = 92;
    const BY_NUMBER: u32 = 2;
    const BY_CARD: u32 = 4;
    const NUMBER: u32 = 16;
    let mut number = [0; 16];
    search.after(NUMBER)?.read(&mut number)?;
    let [search_size, flags, wants_card] = search.read_numbers()?;
    // Its size, the number of the device and both descriptions.
    let size = match to.read_u32()? {
        524 => DEVICE_DESC_SIZE,
        428 => OLD_DESC_SIZE,
        _ => return Err(Failure::INVALID_PARAMETERS),
    };
    if search_size != SEARCH_SIZE {
        return Err(Failure::INVALID_PARAMETERS);
    }
    let fits = |&&(id, is_card): &&([u8; 16], bool)| {
        (flags & BY_NUMBER == 0 || number == id) && (flags & BY_CARD == 0 || (wants_card != 0) == is_card)
    };
    let (id, _) = devices.iter().find(fits).ok_or(Failure::NOT_FOUND)?;
    let description = description_of_size(size);
    Ok(to.after(4)?.write(&[&id[..], &description, &description].concat())?)
}

/// Tells the game about the only format for depth, as `DDPIXELFORMAT`: 16 bits.
pub extern "stdcall" fn enumerate_depth_formats(_direct3d: u32, _kind: Address, callback: u32, context: u32) -> u32 {
    const DEPTH: u32 = 0x400;
    tell_each(&[[32, DEPTH, 0, 16, 0, 0xFFFF, 0, 0]], callback, context)
}

/// Calls the game with each description, until it says that it is enough.
pub fn tell_each<const COUNT: usize>(formats: &[[u32; COUNT]], callback: u32, context: u32) -> u32 {
    const GO_ON: u32 = 1;
    let size = u32::try_from(COUNT * 4).unwrap_or(0);
    let Ok(place) = state::get().heaps().take(size) else { return Failure::OUT_OF_MEMORY.0 };
    let mut result = Ok(());
    for format in formats {
        result = Address(place).write_numbers(format).map_err(Failure::from);
        if result.is_err() || call_game(callback, [place, context]) != GO_ON {
            break;
        }
    }
    state::get().heaps().give_back(place);
    code(result)
}

/// A device that draws on a surface, which has one more user while the device is there.
extern "stdcall" fn create_device(_direct3d: u32, _kind: Address, surface: u32, to: Address, _outer: u32) -> u32 {
    code(new_object(&DEVICE).and_then(|device| start_device(device, surface, to)))
}

pub fn start_device(device: u32, surface: u32, to: Address) -> Result<(), Failure> {
    objects().insert(device, 1);
    if ddraw::surface_add_ref(surface) != 0 {
        set_state(device, Group::Target, 0, surface);
    }
    Ok(to.write_u32(device)?)
}

const DEVICE: Interface = Interface {
    name: "IDirect3DDevice3",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetCaps",
        "GetStats",
        "AddViewport",
        "DeleteViewport",
        "NextViewport",
        "EnumTextureFormats",
        "BeginScene",
        "EndScene",
        "GetDirect3D",
        "SetCurrentViewport",
        "GetCurrentViewport",
        "SetRenderTarget",
        "GetRenderTarget",
        "Begin",
        "BeginIndexed",
        "Vertex",
        "Index",
        "End",
        "GetRenderState",
        "SetRenderState",
        "GetLightState",
        "SetLightState",
        "SetTransform",
        "GetTransform",
        "MultiplyTransform",
        "DrawPrimitive",
        "DrawIndexedPrimitive",
        "SetClipStatus",
        "GetClipStatus",
        "DrawPrimitiveStrided",
        "DrawIndexedPrimitiveStrided",
        "DrawPrimitiveVB",
        "DrawIndexedPrimitiveVB",
        "ComputeSphereVisibility",
        "GetTexture",
        "SetTexture",
        "GetTextureStageState",
        "SetTextureStageState",
        "ValidateDevice",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, device_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, device_release as extern "stdcall" fn(_) -> _),
            export("GetCaps", 12, get_caps as extern "stdcall" fn(_, _, _) -> _),
            export("AddViewport", 8, add_viewport as extern "stdcall" fn(_, _) -> _),
            export("DeleteViewport", 8, delete_viewport as extern "stdcall" fn(_, _) -> _),
            export("BeginScene", 4, scene as extern "stdcall" fn(_) -> _),
            export("EndScene", 4, scene as extern "stdcall" fn(_) -> _),
            export("SetCurrentViewport", 8, set_current_viewport as extern "stdcall" fn(_, _) -> _),
            export("SetClipStatus", 8, set_clip_status as extern "stdcall" fn(_, _) -> _),
            export("GetClipStatus", 8, get_clip_status as extern "stdcall" fn(_, _) -> _),
            export("DrawPrimitive", 24, draw_primitive as extern "stdcall" fn(_, _, _, _, _, _) -> _),
            export("DrawIndexedPrimitive", 32, draw_indexed as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
            export("GetRenderState", 12, get_render_state as extern "stdcall" fn(_, _, _) -> _),
            export("SetRenderState", 12, set_render_state as extern "stdcall" fn(_, _, _) -> _),
            export("GetLightState", 12, get_light_state as extern "stdcall" fn(_, _, _) -> _),
            export("SetLightState", 12, set_light_state as extern "stdcall" fn(_, _, _) -> _),
            export("SetTransform", 12, set_transform as extern "stdcall" fn(_, _, _) -> _),
            export("GetTransform", 12, get_transform as extern "stdcall" fn(_, _, _) -> _),
            export("MultiplyTransform", 12, multiply_transform as extern "stdcall" fn(_, _, _) -> _),
            export("GetTexture", 12, get_texture as extern "stdcall" fn(_, _, _) -> _),
            export("SetTexture", 12, set_texture as extern "stdcall" fn(_, _, _) -> _),
            export("GetTextureStageState", 16, get_stage_state as extern "stdcall" fn(_, _, _, _) -> _),
            export("SetTextureStageState", 16, set_stage_state as extern "stdcall" fn(_, _, _, _) -> _),
            export("EnumTextureFormats", 12, enumerate_texture_formats as extern "stdcall" fn(_, _, _) -> _),
        ]
    },
};

/// The device keeps the viewport, which then has one more user.
pub extern "stdcall" fn add_viewport(_device: u32, viewport: u32) -> u32 {
    if add_ref(viewport) == 0 { Failure::INVALID_PARAMETERS.0 } else { 0 }
}

/// The device lets the viewport go, which then has one user less.
pub extern "stdcall" fn delete_viewport(_device: u32, viewport: u32) -> u32 {
    if objects().contains_key(&viewport) {
        viewport_release(viewport);
        0
    } else {
        Failure::INVALID_PARAMETERS.0
    }
}

/// The device draws only in the part of the surface that the viewport says.
pub extern "stdcall" fn set_current_viewport(device: u32, viewport: u32) -> u32 {
    if !objects().contains_key(&viewport) {
        return Failure::INVALID_PARAMETERS.0;
    }
    set_state(device, Group::Viewport, 0, viewport)
}

/// `D3DCLIPSTATUS`: which of its numbers are there, the clipping, and the part of the surface that was drawn on.
const CLIP_STATUS: usize = 8;
const HAS_EXTENTS: u32 = 2;

/// The game chooses from which part of the surface the next drawings grow.
pub extern "stdcall" fn set_clip_status(device: u32, from: Address) -> u32 {
    if !objects().contains_key(&device) {
        return Failure::INVALID_PARAMETERS.0;
    }
    code(from.read_numbers::<CLIP_STATUS>().map_err(Failure::from).map(|[flags, _, left, right, top, bottom, ..]| {
        if flags & HAS_EXTENTS != 0 {
            d3d_draw::set_extents(device, Some([left, right, top, bottom].map(f32::from_bits)));
        }
    }))
}

/// Tells which part of the surface was drawn on. Revenant repairs only this part before the next picture.
pub extern "stdcall" fn get_clip_status(device: u32, to: Address) -> u32 {
    if !objects().contains_key(&device) {
        return Failure::INVALID_PARAMETERS.0;
    }
    let [left, right, top, bottom] = d3d_draw::extents(device).map(f32::to_bits);
    code(to.write_numbers(&[HAS_EXTENTS, 0, left, right, top, bottom, 0, 0]).map_err(Failure::from))
}

/// Draws triangles, lines or points from corners that come one after the other.
extern "stdcall" fn draw_primitive(
    device: u32,
    kind: u32,
    format: u32,
    corners: Address,
    count: u32,
    flags: u32,
) -> u32 {
    code(d3d_draw::draw(device, kind, Corners { format, from: corners, count, size: None, flags }, None))
}

/// The same, with the corners in the order of a list of numbers of 16 bits.
extern "stdcall" fn draw_indexed(
    device: u32,
    kind: u32,
    format: u32,
    corners: Address,
    count: u32,
    order: Address,
    order_count: u32,
    flags: u32,
) -> u32 {
    let corners = Corners { format, from: corners, count, size: None, flags };
    code(d3d_draw::draw(device, kind, corners, Some(Order { from: order, count: order_count, first: 0 })))
}

/// The same as `EnumDevices` says, in the size that the game gives.
pub extern "stdcall" fn get_caps(_device: u32, card: Address, software: Address) -> u32 {
    let describe = |to: Address| -> Result<(), Failure> {
        if to == Address(0) {
            return Ok(());
        }
        let size = to.read_u32()? as usize;
        if !(4..=DEVICE_DESC_SIZE).contains(&size) {
            return Err(Failure::INVALID_PARAMETERS);
        }
        let mut description = device_description();
        description[..4].copy_from_slice(&to.read_u32()?.to_le_bytes());
        Ok(to.write(&description[..size])?)
    };
    code(describe(card).and_then(|()| describe(software)))
}

/// `IUnknown` and `IDirect3DDevice3`, by their first number.
extern "stdcall" fn device_query_interface(device: u32, id: Address, to: Address) -> u32 {
    query_interface(device, id, to, &[0, 0xB0AB_3B60])
}

/// The part of the surface where a device draws.
pub extern "stdcall" fn create_viewport(_direct3d: u32, to: Address, _outer: u32) -> u32 {
    code(give_new(&VIEWPORT, to))
}

const VIEWPORT: Interface = Interface {
    name: "IDirect3DViewport3",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "Initialize",
        "GetViewport",
        "SetViewport",
        "TransformVertices",
        "LightElements",
        "SetBackground",
        "GetBackground",
        "SetBackgroundDepth",
        "GetBackgroundDepth",
        "Clear",
        "AddLight",
        "DeleteLight",
        "NextLight",
        "GetViewport2",
        "SetViewport2",
        "SetBackgroundDepth2",
        "GetBackgroundDepth2",
        "Clear2",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, viewport_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, viewport_release as extern "stdcall" fn(_) -> _),
            export("SetViewport", 8, set_viewport as extern "stdcall" fn(_, _) -> _),
            export("SetViewport2", 8, set_viewport2 as extern "stdcall" fn(_, _) -> _),
            export("AddLight", 8, add_light as extern "stdcall" fn(_, _) -> _),
            export("DeleteLight", 8, delete_light as extern "stdcall" fn(_, _) -> _),
            export("Clear", 16, clear as extern "stdcall" fn(_, _, _, _) -> _),
            export("Clear2", 28, clear2 as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
            export("SetBackground", 8, set_background as extern "stdcall" fn(_, _) -> _),
            export("GetBackground", 12, get_background as extern "stdcall" fn(_, _, _) -> _),
        ]
    },
};

/// `IUnknown` and `IDirect3DViewport`, `2` and `3`, by their first number: each one adds to the one before.
extern "stdcall" fn viewport_query_interface(viewport: u32, id: Address, to: Address) -> u32 {
    query_interface(viewport, id, to, &[0, 0x4417_C146, 0x9328_1500, 0xB0AB_3B61])
}

/// The last user of the viewport lets its lights go.
extern "stdcall" fn viewport_release(viewport: u32) -> u32 {
    let lights = lights_of(viewport);
    let left = release(viewport);
    if left == 0 {
        for light in lights {
            release(light);
        }
    }
    left
}

fn lights_of(viewport: u32) -> Vec<u32> {
    let states = states();
    let lights = states.range((viewport, Group::Lights, 0)..=(viewport, Group::Lights, u32::MAX));
    lights.map(|(&(_, _, light), _)| light).collect()
}

/// The lights of a viewport that are on.
pub fn lights(viewport: u32) -> Vec<Light> {
    lights_of(viewport).into_iter().filter_map(|light| Light::new(&numbers_of(light, Group::Numbers))).collect()
}

/// The viewport keeps the light, which then has one more user.
extern "stdcall" fn add_light(viewport: u32, light: u32) -> u32 {
    let is_free = [viewport, light].iter().all(|object| objects().contains_key(object));
    if !is_free || lights_of(viewport).contains(&light) {
        return Failure::INVALID_PARAMETERS.0;
    }
    add_ref(light);
    set_state(viewport, Group::Lights, light, 1)
}

extern "stdcall" fn delete_light(viewport: u32, light: u32) -> u32 {
    if states().remove(&(viewport, Group::Lights, light)).is_none() {
        return Failure::INVALID_PARAMETERS.0;
    }
    release(light);
    0
}

/// `D3DVIEWPORT` and `D3DVIEWPORT2`: the size, the corner and the size of the part of the surface, two pairs of numbers
/// that say what is seen, and the depths.
const VIEWPORT_NUMBERS: usize = 11;

/// The part of the surface, and how many points there are from its middle for each unit of what is seen.
extern "stdcall" fn set_viewport(viewport: u32, from: Address) -> u32 {
    choose_viewport(viewport, from, |[width, height], [across, down, ..]| {
        ([2.0 * across / width, 2.0 * down / height, 1.0], [0.0; 3])
    })
}

/// The part of the surface, and the corner and the size of what is seen, with its depths.
extern "stdcall" fn set_viewport2(viewport: u32, from: Address) -> u32 {
    choose_viewport(viewport, from, |_, [left, top, width, height, nearest, farthest]| {
        let deep = farthest - nearest;
        (
            [2.0 / width, 2.0 / height, 1.0 / deep],
            [-2.0 * left / width - 1.0, 1.0 - 2.0 * top / height, -nearest / deep],
        )
    })
}

/// Keeps the part of the surface, and how much what is seen grows and moves to fit in it.
fn choose_viewport(viewport: u32, from: Address, seen: impl FnOnce([f32; 2], [f32; 6]) -> ([f32; 3], [f32; 3])) -> u32 {
    if !objects().contains_key(&viewport) {
        return Failure::INVALID_PARAMETERS.0;
    }
    code(from.read_numbers::<VIEWPORT_NUMBERS>().map_err(Failure::from).map(|numbers| {
        let [_, x, y, width, height, rest @ ..] = numbers;
        for (kind, number) in (0..).zip([x, y, width, height]) {
            set_state(viewport, Group::Area, kind, number);
        }
        #[expect(clippy::cast_precision_loss, reason = "the sides of a surface are small")]
        let (scale, offset) = seen([width as f32, height as f32], rest.map(f32::from_bits));
        for (kind, number) in (0..).zip(scale.iter().chain(&offset)) {
            set_state(viewport, Group::Seen, kind, number.to_bits());
        }
    }))
}

/// Fills parts of the viewport with the nearest color that has no material: black, and with the farthest depth.
extern "stdcall" fn clear(viewport: u32, count: u32, areas: Address, what: u32) -> u32 {
    clear2(viewport, count, areas, what, 0, 1.0, 0)
}

/// The same, with the color and the depth that the game wants.
extern "stdcall" fn clear2(
    viewport: u32,
    count: u32,
    areas: Address,
    what: u32,
    color: u32,
    depth: f32,
    _stencil: u32,
) -> u32 {
    let device = device_of_viewport(viewport).ok_or(Failure::INVALID_PARAMETERS);
    code(device.and_then(|device| d3d_draw::clear((device, viewport), Some((areas, count)), what, color, depth)))
}

/// The colors of a surface that light reaches.
pub extern "stdcall" fn create_material(_direct3d: u32, to: Address, _outer: u32) -> u32 {
    code(give_new(&MATERIAL, to))
}

const MATERIAL: Interface = Interface {
    name: "IDirect3DMaterial3",
    order: &["QueryInterface", "AddRef", "Release", "SetMaterial", "GetMaterial", "GetHandle"],
    methods: || {
        vec![
            export("QueryInterface", 12, material_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("SetMaterial", 8, set_material as extern "stdcall" fn(_, _) -> _),
            export("GetHandle", 12, get_handle as extern "stdcall" fn(_, _, _) -> _),
        ]
    },
};

/// The numbers of `D3DMATERIAL` after its size. Its texture is only for the first Direct3D.
extern "stdcall" fn set_material(material: u32, from: Address) -> u32 {
    keep_numbers::<17>(material, from)
}

/// The material that lights the corners, if the game chose one.
pub fn material(device: u32) -> Option<Material> {
    let material = state_of(device, Group::Light, 1);
    objects().contains_key(&material).then(|| Material::new(&numbers_of(material, Group::Numbers)))
}

/// Keeps what a structure has after its size.
fn keep_numbers<const COUNT: usize>(object: u32, from: Address) -> u32 {
    if !objects().contains_key(&object) {
        return Failure::INVALID_PARAMETERS.0;
    }
    code(from.after(4).and_then(Address::read_numbers::<COUNT>).map_err(Failure::from).map(|numbers| {
        for (kind, number) in (0..).zip(numbers) {
            set_state(object, Group::Numbers, kind, number);
        }
    }))
}

/// The first numbers of a group, which are zero until the game chooses.
pub fn numbers_of<const COUNT: usize>(object: u32, group: Group) -> [u32; COUNT] {
    let mut numbers = [0; COUNT];
    for (&(_, _, kind), &value) in states().range((object, group, 0)..=(object, group, u32::MAX)) {
        if let Some(number) = numbers.get_mut(kind as usize) {
            *number = value;
        }
    }
    numbers
}

/// `IUnknown` and `IDirect3DMaterial`, `2` and `3`, by their first number.
extern "stdcall" fn material_query_interface(material: u32, id: Address, to: Address) -> u32 {
    query_interface(material, id, to, &[0, 0x4417_C144, 0x9328_1503, 0xCA9C_46F4])
}

/// The states of each device that the game chose, by their group and kind.
fn states() -> MutexGuard<'static, BTreeMap<(u32, Group, u32), u32>> {
    static STATES: Mutex<BTreeMap<(u32, Group, u32), u32>> = Mutex::new(BTreeMap::new());
    STATES.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Light,
    Render,
    /// Of the stage of textures with this number.
    Stage(u32),
    /// The textures of the stages, by their number, each with one more user while the device has it.
    Texture,
    /// The material of the background of a viewport.
    Background,
    /// The surface of a device.
    Target,
    /// Of DirectX 7: the Direct3D that made a device, and which kind of device it is.
    Origin,
    /// The viewport of a device.
    Viewport,
    /// The corner and the size of a viewport, or of a device of Direct3D 8, which is its own viewport.
    Area,
    /// How much what is seen grows and moves to fit in a viewport: three numbers for each one.
    Seen,
    /// The lights of a viewport, by their object.
    Lights,
    /// What describes a light or a material.
    Numbers,
    /// Of Direct3D 8: the format of the corners.
    Corners,
    /// The buffer with the corners, and the size of each one.
    Stream,
    /// The buffer with the numbers of the corners, and the corner that is the number zero.
    Order,
}

impl Group {
    /// What a device has before the game chooses, as DirectX 6 has it.
    fn default(self, kind: u32) -> u32 {
        const COLOR_RGB: u32 = 2;
        const DISABLE: u32 = 1;
        const MODULATE: u32 = 4;
        const SELECT_FIRST: u32 = 2;
        const FROM_TEXTURE: u32 = 2;
        const FROM_CURRENT: u32 = 1;
        const WRAP: u32 = 1;
        const POINT: u32 = 1;
        match (self, kind) {
            // The colors in RGB, and the colors of the vertices are used.
            (Self::Light, 3) => COLOR_RGB,
            (Self::Light, 8) => 1,
            // How colors and opacity of the first stage come from the texture, and the other stages are off.
            (Self::Stage(0), 1) => MODULATE,
            (Self::Stage(0), 4) => SELECT_FIRST,
            (Self::Stage(_), 1 | 4) => DISABLE,
            (Self::Stage(_), 2 | 5) => FROM_TEXTURE,
            (Self::Stage(_), 3 | 6) => FROM_CURRENT,
            // Each stage uses the coordinates of its own number, which wrap, and the nearest point.
            (Self::Stage(stage), 11) => stage,
            (Self::Stage(_), 12..=14) => WRAP,
            (Self::Stage(_), 16..=18 | 21) => POINT,
            // Depth is used if the surface has it, textures are deep, colors change along the triangle, and only
            // the triangles that turn as a clock are drawn.
            (Self::Render, 4 | 7 | 14) => 1,
            (Self::Render, 9 | 19) => 2,
            (Self::Render, 20) => 1,
            (Self::Render, 22) => 3,
            (Self::Render, 23) => 4,
            (Self::Render, 25) => 8,
            // Where fog ends.
            (Self::Render, 37) => 1.0_f32.to_bits(),
            _ => 0,
        }
    }
}

pub fn set_state(device: u32, group: Group, kind: u32, value: u32) -> u32 {
    if !objects().contains_key(&device) {
        return Failure::INVALID_PARAMETERS.0;
    }
    let old = states().insert((device, group, kind), value);
    if old != Some(value) {
        d3d_draw::forget_style();
    }
    0
}

/// What the game chose, or what was there before.
pub fn state_of(device: u32, group: Group, kind: u32) -> u32 {
    states().get(&(device, group, kind)).copied().unwrap_or_else(|| group.default(kind))
}

/// The viewports with their devices.
fn device_of_viewport(viewport: u32) -> Option<u32> {
    let states = states();
    let mut current = states.iter().filter(|&(&(_, group, _), _)| group == Group::Viewport);
    current.find(|&(_, &current)| current == viewport).map(|(&(device, _, _), _)| device)
}

/// The surface of a texture. In DirectX 7, the texture is the surface.
pub fn surface_of(texture: u32) -> Option<u32> {
    let textures = textures();
    let own = (texture != 0).then_some(texture);
    textures.get(&texture).map_or(own, |surfaces| surfaces.first().copied())
}

pub fn surfaces_of(texture: u32) -> Vec<u32> {
    textures().get(&texture).cloned().unwrap_or_default()
}

/// Everything that was chosen for a device, which it no longer has.
pub fn take_states(device: u32) -> Vec<(Group, u32, u32)> {
    d3d_draw::forget_style();
    d3d_draw::set_extents(device, None);
    let mut states = states();
    let chosen = states.extract_if(.., |&(owner, _, _), _| owner == device);
    chosen.map(|((_, group, kind), value)| (group, kind, value)).collect()
}

fn get_state(device: u32, group: Group, kind: u32, to: Address) -> u32 {
    if !objects().contains_key(&device) {
        return Failure::INVALID_PARAMETERS.0;
    }
    code(to.write_u32(state_of(device, group, kind)).map_err(Failure::from))
}

/// The last user of the device lets its states, matrices and textures go.
pub extern "stdcall" fn device_release(device: u32) -> u32 {
    let textures: Vec<u32> = states()
        .iter()
        .filter(|&(&(owner, group, _), _)| owner == device && group == Group::Texture)
        .map(|(_, &texture)| texture)
        .collect();
    let surface = state_of(device, Group::Target, 0);
    let left = release(device);
    if left == 0 {
        d3d_draw::forget_style();
        d3d_draw::set_extents(device, None);
        if surface != 0 {
            ddraw::surface_release(surface);
        }
        forget_transforms(device);
        for texture in textures.into_iter().filter(|&texture| texture != 0) {
            texture_release(texture);
        }
    }
    left
}

/// Drawing is done at once, so a scene only begins and ends.
pub extern "stdcall" fn scene(device: u32) -> u32 {
    if objects().contains_key(&device) { 0 } else { Failure::INVALID_PARAMETERS.0 }
}

pub extern "stdcall" fn set_render_state(device: u32, kind: u32, value: u32) -> u32 {
    set_state(device, Group::Render, kind, value)
}

pub extern "stdcall" fn get_render_state(device: u32, kind: u32, to: Address) -> u32 {
    get_state(device, Group::Render, kind, to)
}

pub extern "stdcall" fn set_stage_state(device: u32, stage: u32, kind: u32, value: u32) -> u32 {
    // How the texture goes on after its sides, for both at once.
    const BEYOND: u32 = 12;
    if kind == BEYOND {
        set_state(device, Group::Stage(stage), 13, value);
        set_state(device, Group::Stage(stage), 14, value);
    }
    set_state(device, Group::Stage(stage), kind, value)
}

pub extern "stdcall" fn get_stage_state(device: u32, stage: u32, kind: u32, to: Address) -> u32 {
    get_state(device, Group::Stage(stage), kind, to)
}

/// The device keeps the texture of a stage, or none, and lets the one before go.
pub extern "stdcall" fn set_texture(device: u32, stage: u32, texture: u32) -> u32 {
    if !objects().contains_key(&device) || (texture != 0 && !textures().contains_key(&texture)) {
        return Failure::INVALID_PARAMETERS.0;
    }
    if texture != 0 {
        add_ref(texture);
    }
    let old = states().insert((device, Group::Texture, stage), texture);
    d3d_draw::forget_style();
    if let Some(old) = old.filter(|&old| old != 0) {
        texture_release(old);
    }
    0
}

/// The texture of a stage, which then has one more user, or zero.
pub extern "stdcall" fn get_texture(device: u32, stage: u32, to: Address) -> u32 {
    if !objects().contains_key(&device) {
        return Failure::INVALID_PARAMETERS.0;
    }
    let texture = states().get(&(device, Group::Texture, stage)).copied().unwrap_or(0);
    if texture != 0 {
        add_ref(texture);
    }
    code(to.write_u32(texture).map_err(Failure::from))
}

/// The matrices of each device: of the world, of the view and of the projection, by their number.
fn transforms() -> MutexGuard<'static, BTreeMap<(u32, u32), Matrix>> {
    static TRANSFORMS: Mutex<BTreeMap<(u32, u32), Matrix>> = Mutex::new(BTreeMap::new());
    TRANSFORMS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn forget_transforms(device: u32) {
    transforms().retain(|&(owner, _), _| owner != device);
}

/// The kinds of matrices, which are 1 to 3, of a device that exists.
fn check_transform(device: u32, kind: u32) -> Result<(), Failure> {
    if objects().contains_key(&device) && (1..=3).contains(&kind) { Ok(()) } else { Err(Failure::INVALID_PARAMETERS) }
}

fn read_matrix(from: Address) -> Result<Matrix, Failure> {
    let numbers: [u32; 16] = from.read_numbers()?;
    Ok(numbers.map(f32::from_bits))
}

pub fn transform(device: u32, kind: u32) -> Matrix {
    transforms().get(&(device, kind)).copied().unwrap_or(matrix::IDENTITY)
}

pub extern "stdcall" fn set_transform(device: u32, kind: u32, from: Address) -> u32 {
    code(check_transform(device, kind).and_then(|()| {
        let matrix = read_matrix(from)?;
        transforms().insert((device, kind), matrix);
        Ok(())
    }))
}

pub extern "stdcall" fn get_transform(device: u32, kind: u32, to: Address) -> u32 {
    code(check_transform(device, kind).and_then(|()| Ok(to.write_numbers(&transform(device, kind).map(f32::to_bits))?)))
}

/// The matrix that the game gives, and then the one that the device had.
pub extern "stdcall" fn multiply_transform(device: u32, kind: u32, from: Address) -> u32 {
    code(check_transform(device, kind).and_then(|()| {
        let product = matrix::multiply(&read_matrix(from)?, &transform(device, kind));
        transforms().insert((device, kind), product);
        Ok(())
    }))
}

pub extern "stdcall" fn set_light_state(device: u32, kind: u32, value: u32) -> u32 {
    set_state(device, Group::Light, kind, value)
}

pub extern "stdcall" fn get_light_state(device: u32, kind: u32, to: Address) -> u32 {
    get_state(device, Group::Light, kind, to)
}

/// Accepted and not kept, for an object that exists: nothing is lit.
pub extern "stdcall" fn accept(object: u32, _description: Address) -> u32 {
    if objects().contains_key(&object) { 0 } else { Failure::INVALID_PARAMETERS.0 }
}

/// The number by which the device knows the object: the object itself.
extern "stdcall" fn get_handle(object: u32, _device: u32, to: Address) -> u32 {
    if !objects().contains_key(&object) {
        return Failure::INVALID_PARAMETERS.0;
    }
    code(to.write_u32(object).map_err(Failure::from))
}

/// The material that would clear the viewport. Its handle is checked; nothing is cleared.
extern "stdcall" fn set_background(viewport: u32, material: u32) -> u32 {
    if !objects().contains_key(&material) {
        return Failure::INVALID_PARAMETERS.0;
    }
    set_state(viewport, Group::Background, 0, material)
}

/// The material of the background, and whether there is one.
extern "stdcall" fn get_background(viewport: u32, to: Address, is_set: Address) -> u32 {
    if !objects().contains_key(&viewport) {
        return Failure::INVALID_PARAMETERS.0;
    }
    let material = states().get(&(viewport, Group::Background, 0)).copied().unwrap_or(0);
    code(to.write_u32(material).and_then(|()| is_set.write_u32(u32::from(material != 0))).map_err(Failure::from))
}

/// The formats that a surface of DirectDraw can have, as `DDPIXELFORMAT`: 16 bits with 5 for red, 6 for green and 5
/// for blue, with 5 for each one and one for opaque or not, or with 4 for each one and 4 for how opaque it is.
pub const TEXTURE_FORMATS: [[u32; 8]; 3] = {
    const RGB: u32 = 0x40;
    const ALPHA_PIXELS: u32 = 1;
    [
        [32, RGB, 0, 16, 0xF800, 0x07E0, 0x001F, 0],
        [32, RGB | ALPHA_PIXELS, 0, 16, 0x7C00, 0x03E0, 0x001F, 0x8000],
        [32, RGB | ALPHA_PIXELS, 0, 16, 0x0F00, 0x00F0, 0x000F, 0xF000],
    ]
};

pub extern "stdcall" fn enumerate_texture_formats(_device: u32, callback: u32, context: u32) -> u32 {
    tell_each(&TEXTURE_FORMATS, callback, context)
}

/// A light, which lights what is drawn in the viewports that have it.
pub extern "stdcall" fn create_light(_direct3d: u32, to: Address, _outer: u32) -> u32 {
    code(give_new(&LIGHT, to))
}

const LIGHT: Interface = Interface {
    name: "IDirect3DLight",
    order: &["QueryInterface", "AddRef", "Release", "Initialize", "SetLight", "GetLight"],
    methods: || {
        vec![
            export("QueryInterface", 12, light_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("SetLight", 8, set_light as extern "stdcall" fn(_, _) -> _),
        ]
    },
};

/// The numbers of `D3DLIGHT`, or of `D3DLIGHT2`, which is larger and tells if the light is on.
extern "stdcall" fn set_light(light: u32, from: Address) -> u32 {
    const FLAGS: u32 = 18;
    const ACTIVE: u32 = 1;
    const NEW_SIZE: u32 = 80;
    match from.read_u32() {
        Err(bad) => Failure::from(bad).0,
        Ok(size) if size >= NEW_SIZE => keep_numbers::<{ Light::NUMBERS }>(light, from),
        Ok(_) => match keep_numbers::<{ Light::NUMBERS - 1 }>(light, from) {
            0 => set_state(light, Group::Numbers, FLAGS, ACTIVE),
            failure => failure,
        },
    }
}

/// `IUnknown` and `IDirect3DLight`, by their first number.
extern "stdcall" fn light_query_interface(light: u32, id: Address, to: Address) -> u32 {
    query_interface(light, id, to, &[0, 0x4417_C142])
}
