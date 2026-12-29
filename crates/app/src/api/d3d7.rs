//! Direct3D of DirectX 7, which DirectDraw gives. It draws as the one of DirectX 6, in `d3d`, but its textures are the
//! surfaces themselves, and the device is its own viewport.

#![deny(unsafe_code)]

use crate::api::com::{Failure, code};
use crate::api::d3d::{self, Group, state_of};
use crate::api::d3d_draw::{self, Corners, Order};
use crate::api::{Interface, ddraw, export};
use crate::call::call_game;
use crate::guest::Address;
use crate::state;

/// `IID_IDirect3D7`, as it is in memory.
pub const ID: [u8; 16] = *b"\x77\x9e\x04\xf5\x61\x48\xd2\x11\xa4\x07\x00\xa0\xc9\x06\x29\xa8";

/// Direct3D, which a game asks of DirectDraw.
pub fn new_direct3d(to: Address) -> Result<(), Failure> {
    Ok(to.write_u32(d3d::new_counted(&DIRECT3D)?)?)
}

const DIRECT3D: Interface = Interface {
    name: "IDirect3D7",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "EnumDevices",
        "CreateDevice",
        "CreateVertexBuffer",
        "EnumZBufferFormats",
        "EvictManagedTextures",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, direct3d_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, d3d::add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, d3d::release as extern "stdcall" fn(_) -> _),
            export("EnumDevices", 12, enumerate_devices as extern "stdcall" fn(_, _, _) -> _),
            export("CreateDevice", 16, create_device as extern "stdcall" fn(_, _, _, _) -> _),
            export("EnumZBufferFormats", 16, d3d::enumerate_depth_formats as extern "stdcall" fn(_, _, _, _) -> _),
            // The textures are in the memory of the program, so there is no card from which to take them.
            export("EvictManagedTextures", 4, d3d::scene as extern "stdcall" fn(_) -> _),
        ]
    },
};

/// `IUnknown` and `IDirect3D7`, by their first number, and the DirectDraw that it is a part of.
extern "stdcall" fn direct3d_query_interface(direct3d: u32, id: Address, to: Address) -> u32 {
    let mut bytes = [0; 16];
    if id.read(&mut bytes).is_ok() && bytes == ddraw::DRAW7_ID {
        return code(ddraw::new_draw(id, to));
    }
    d3d::query_interface(direct3d, id, to, &[0, 0xF504_9E77])
}

/// `IID_IDirect3DHALDevice`, the device of a card, as it is in memory.
pub const CARD_DEVICE: [u8; 16] = *b"\xe0\x3d\xe6\x84\xaa\x46\xcf\x11\x81\x6f\x00\x00\xc0\x20\x15\x6e";

/// The devices, with their names and descriptions: the one in software, and the one of a card. Most games of the time
/// only want a card, so both are there. They draw in the same way.
const DEVICES: [(&[u8], &[u8], [u8; 16]); 2] = [
    (b"RGB Emulation\0", b"Microsoft Direct3D RGB Software Emulation\0", d3d::SOFTWARE_DEVICE),
    (b"Direct3D HAL\0", b"Microsoft Direct3D Hardware acceleration through Direct3D HAL\0", CARD_DEVICE),
];

/// `D3DDEVICEDESC7`.
const DESCRIPTION_SIZE: usize = 236;

/// The same abilities that `d3d` tells, in the order of DirectX 7.
fn description(device: [u8; 16]) -> [u8; DESCRIPTION_SIZE] {
    /// `D3DDEVCAPS_HWRASTERIZATION`.
    const DRAWS_IN_CARD: u32 = 0x8_0000;
    /// Both of the older descriptions start with four numbers of which only the last one is here.
    const MOVED: usize = 40;
    let old = d3d::device_description();
    let mut new = [0; DESCRIPTION_SIZE];
    let is_card = if device == CARD_DEVICE { DRAWS_IN_CARD } else { 0 };
    let mut set = |at: usize, number: u32| new[at..at + 4].copy_from_slice(&number.to_le_bytes());
    set(0, d3d::ABILITIES | is_card);
    // The bits of the screen and of depth.
    set(116, 0x400 | 0x100);
    set(120, 0x400);
    // The sides of textures, how many times they repeat and how long they may be.
    for (at, number) in [(124, 1), (128, 1), (132, 1024), (136, 1024), (140, 1024), (144, 1024), (148, 1)] {
        set(at, number);
    }
    // One place in textures; the usual operations; and one texture at once.
    for (at, number) in [(176, 1), (180, 0x3FF), (184, 1 | 1 << 16)] {
        set(at, number);
    }
    set(192, 1.0e10_f32.to_bits());
    new[4..116].copy_from_slice(&old[4 + MOVED..116 + MOVED]);
    new[196..212].copy_from_slice(&device);
    new
}

extern "stdcall" fn enumerate_devices(_direct3d: u32, callback: u32, context: u32) -> u32 {
    const GO_ON: u32 = 1;
    let mut result = Ok(());
    for (name, about, device) in DEVICES {
        let data = [&description(device)[..], about, name].concat();
        let size = |bytes: usize| u32::try_from(bytes).unwrap_or(0);
        let Ok(place) = state::get().heaps().take(size(data.len())) else { return Failure::OUT_OF_MEMORY.0 };
        result = Address(place).write(&data).map_err(Failure::from);
        let about_at = place + size(DESCRIPTION_SIZE);
        let goes_on =
            result.is_ok() && call_game(callback, [about_at, about_at + size(about.len()), place, context]) == GO_ON;
        state::get().heaps().give_back(place);
        if !goes_on {
            break;
        }
    }
    code(result)
}

/// A device that draws on a surface, which has one more user while the device is there.
extern "stdcall" fn create_device(direct3d: u32, kind: Address, surface: u32, to: Address) -> u32 {
    let create = || {
        let mut number = [0; 16];
        kind.read(&mut number)?;
        to.write_u32(0)?;
        if !DEVICES.iter().any(|(_, _, device)| *device == number) {
            return Err(Failure::NOT_FOUND);
        }
        if ddraw::surface_add_ref(surface) == 0 {
            return Err(Failure::INVALID_PARAMETERS);
        }
        let device = d3d::new_counted(&DEVICE)?;
        d3d::set_state(device, Group::Target, 0, surface);
        d3d::add_ref(direct3d);
        d3d::set_state(device, Group::Origin, MAKER, direct3d);
        d3d::set_state(device, Group::Origin, IS_CARD, u32::from(number == CARD_DEVICE));
        Ok(to.write_u32(device)?)
    };
    code(create())
}

/// The two things that are kept of `Group::Origin`.
const MAKER: u32 = 0;
const IS_CARD: u32 = 1;

const DEVICE: Interface = Interface {
    name: "IDirect3DDevice7",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetCaps",
        "EnumTextureFormats",
        "BeginScene",
        "EndScene",
        "GetDirect3D",
        "SetRenderTarget",
        "GetRenderTarget",
        "Clear",
        "SetTransform",
        "GetTransform",
        "SetViewport",
        "MultiplyTransform",
        "GetViewport",
        "SetMaterial",
        "GetMaterial",
        "SetLight",
        "GetLight",
        "SetRenderState",
        "GetRenderState",
        "BeginStateBlock",
        "EndStateBlock",
        "PreLoad",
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
        "ApplyStateBlock",
        "CaptureStateBlock",
        "DeleteStateBlock",
        "CreateStateBlock",
        "Load",
        "LightEnable",
        "GetLightEnable",
        "SetClipPlane",
        "GetClipPlane",
        "GetInfo",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, device_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, d3d::add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, device_release as extern "stdcall" fn(_) -> _),
            export("GetCaps", 8, get_caps as extern "stdcall" fn(_, _) -> _),
            export("EnumTextureFormats", 12, d3d::enumerate_texture_formats as extern "stdcall" fn(_, _, _) -> _),
            export("BeginScene", 4, d3d::scene as extern "stdcall" fn(_) -> _),
            export("EndScene", 4, d3d::scene as extern "stdcall" fn(_) -> _),
            export("GetDirect3D", 8, get_direct3d as extern "stdcall" fn(_, _) -> _),
            export("SetRenderTarget", 12, set_render_target as extern "stdcall" fn(_, _, _) -> _),
            export("GetRenderTarget", 8, get_render_target as extern "stdcall" fn(_, _) -> _),
            export("Clear", 28, clear as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
            export("SetTransform", 12, d3d::set_transform as extern "stdcall" fn(_, _, _) -> _),
            export("GetTransform", 12, d3d::get_transform as extern "stdcall" fn(_, _, _) -> _),
            export("MultiplyTransform", 12, d3d::multiply_transform as extern "stdcall" fn(_, _, _) -> _),
            export("SetViewport", 8, set_viewport as extern "stdcall" fn(_, _) -> _),
            export("GetViewport", 8, get_viewport as extern "stdcall" fn(_, _) -> _),
            export("SetMaterial", 8, d3d::accept as extern "stdcall" fn(_, _) -> _),
            export("SetRenderState", 12, d3d::set_render_state as extern "stdcall" fn(_, _, _) -> _),
            export("GetRenderState", 12, d3d::get_render_state as extern "stdcall" fn(_, _, _) -> _),
            export("DrawPrimitive", 24, draw_primitive as extern "stdcall" fn(_, _, _, _, _, _) -> _),
            export("DrawIndexedPrimitive", 32, draw_indexed as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
            export("GetTexture", 12, get_texture as extern "stdcall" fn(_, _, _) -> _),
            export("SetTexture", 12, set_texture as extern "stdcall" fn(_, _, _) -> _),
            export("GetTextureStageState", 16, d3d::get_stage_state as extern "stdcall" fn(_, _, _, _) -> _),
            export("SetTextureStageState", 16, d3d::set_stage_state as extern "stdcall" fn(_, _, _, _) -> _),
        ]
    },
};

/// `IUnknown` and `IDirect3DDevice7`, by their first number.
extern "stdcall" fn device_query_interface(device: u32, id: Address, to: Address) -> u32 {
    d3d::query_interface(device, id, to, &[0, 0xF504_9E79])
}

/// The Direct3D that made the device, which then has one more user.
extern "stdcall" fn get_direct3d(device: u32, to: Address) -> u32 {
    let direct3d = state_of(device, Group::Origin, MAKER);
    d3d::add_ref(direct3d);
    code(to.write_u32(direct3d).map_err(Failure::from))
}

/// The last user of the device lets its surface, its textures and the Direct3D that made it go.
extern "stdcall" fn device_release(device: u32) -> u32 {
    if !d3d::is_last_user(device) {
        return d3d::release(device);
    }
    d3d::release(state_of(device, Group::Origin, MAKER));
    let kept = d3d::take_states(device).into_iter();
    let kept = kept.filter(|(group, _, surface)| matches!(group, Group::Texture | Group::Target) && *surface != 0);
    kept.for_each(|(_, _, surface)| {
        ddraw::surface_release(surface);
    });
    d3d::forget_transforms(device);
    d3d::release(device)
}

extern "stdcall" fn get_caps(device: u32, to: Address) -> u32 {
    let kind = if state_of(device, Group::Origin, IS_CARD) == 0 { d3d::SOFTWARE_DEVICE } else { CARD_DEVICE };
    code(to.write(&description(kind)).map_err(Failure::from))
}

/// A device keeps a surface in the place of the one that it had.
fn keep(device: u32, group: Group, stage: u32, surface: u32) -> u32 {
    if surface != 0 && ddraw::surface_add_ref(surface) == 0 {
        return Failure::INVALID_PARAMETERS.0;
    }
    let old = state_of(device, group, stage);
    let result = d3d::set_state(device, group, stage, surface);
    let unused = if result == 0 { old } else { surface };
    if unused != 0 {
        ddraw::surface_release(unused);
    }
    result
}

/// Gives a surface that a device keeps, which then has one more user.
fn give(device: u32, group: Group, stage: u32, to: Address) -> u32 {
    let surface = state_of(device, group, stage);
    if surface != 0 {
        ddraw::surface_add_ref(surface);
    }
    code(to.write_u32(surface).map_err(Failure::from))
}

extern "stdcall" fn set_render_target(device: u32, surface: u32, _flags: u32) -> u32 {
    if surface == 0 { Failure::INVALID_PARAMETERS.0 } else { keep(device, Group::Target, 0, surface) }
}

extern "stdcall" fn get_render_target(device: u32, to: Address) -> u32 {
    give(device, Group::Target, 0, to)
}

extern "stdcall" fn set_texture(device: u32, stage: u32, surface: u32) -> u32 {
    keep(device, Group::Texture, stage, surface)
}

extern "stdcall" fn get_texture(device: u32, stage: u32, to: Address) -> u32 {
    give(device, Group::Texture, stage, to)
}

/// Without areas, the whole viewport.
extern "stdcall" fn clear(
    device: u32,
    count: u32,
    areas: Address,
    what: u32,
    color: u32,
    depth: f32,
    _stencil: u32,
) -> u32 {
    let areas = (count != 0 && areas != Address(0)).then_some((areas, count));
    code(d3d_draw::clear((device, device), areas, what, color, depth))
}

/// `D3DVIEWPORT7`: its corner, its size and its depths.
const VIEWPORT_NUMBERS: usize = 6;

extern "stdcall" fn set_viewport(device: u32, from: Address) -> u32 {
    code(from.read_numbers::<VIEWPORT_NUMBERS>().map_err(Failure::from).map(|numbers| {
        for (kind, number) in (0..).zip(numbers) {
            d3d::set_state(device, Group::Area, kind, number);
        }
    }))
}

extern "stdcall" fn get_viewport(device: u32, to: Address) -> u32 {
    let numbers: Vec<u32> = (0..6).map(|kind| state_of(device, Group::Area, kind)).collect();
    code(to.write_numbers(&numbers).map_err(Failure::from))
}

/// Draws triangles, lines or points from corners that come one after the other.
extern "stdcall" fn draw_primitive(
    device: u32,
    kind: u32,
    format: u32,
    corners: Address,
    count: u32,
    _flags: u32,
) -> u32 {
    code(d3d_draw::draw(device, kind, Corners { format, from: corners, count, size: None, flags: 0 }, None))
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
    _flags: u32,
) -> u32 {
    let corners = Corners { format, from: corners, count, size: None, flags: 0 };
    code(d3d_draw::draw(device, kind, corners, Some(Order { from: order, count: order_count, first: 0 })))
}
