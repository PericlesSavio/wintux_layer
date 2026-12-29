//! The Direct3D of DirectX 5: the one of DirectX 6, where the texture and what is done with it are states of the
//! device, and corners are of one of three kinds.

#![deny(unsafe_code)]

use crate::api::com::{Failure, code, new_object, unsupported};
use crate::api::d3d::{self, Group};
use crate::api::d3d_draw::{self, Corners, Order};
use crate::api::{Interface, d3d7, ddraw, export};
use crate::guest::Address;

/// `IID_IDirect3D2`, as it is in memory.
pub const ID: [u8; 16] = *b"\xc1\x1e\xae\x6a\x2a\x66\xd0\x11\x88\x9d\x00\xaa\x00\xbb\xb7\x6a";

pub fn new_direct3d(to: Address) -> Result<(), Failure> {
    d3d::give_new(&DIRECT3D, to)
}

const DIRECT3D: Interface = Interface {
    name: "IDirect3D2",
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
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, direct3d_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, d3d::add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, d3d::release as extern "stdcall" fn(_) -> _),
            export("EnumDevices", 12, enumerate_devices as extern "stdcall" fn(_, _, _) -> _),
            export("CreateLight", 12, d3d::create_light as extern "stdcall" fn(_, _, _) -> _),
            export("CreateMaterial", 12, d3d::create_material as extern "stdcall" fn(_, _, _) -> _),
            export("CreateViewport", 12, d3d::create_viewport as extern "stdcall" fn(_, _, _) -> _),
            export("FindDevice", 12, find_device as extern "stdcall" fn(_, _, _) -> _),
            export("CreateDevice", 16, create_device as extern "stdcall" fn(_, _, _, _) -> _),
        ]
    },
};

/// It is also the DirectDraw that made it.
extern "stdcall" fn direct3d_query_interface(direct3d: u32, id: Address, to: Address) -> u32 {
    let mut bytes = [0; 16];
    if id.read(&mut bytes).is_ok() && ddraw::is_draw(&bytes) {
        return code(ddraw::new_draw(id, to));
    }
    d3d::query_interface(direct3d, id, to, &[0, 0x6AAE_1EC1])
}

/// `IID_IDirect3DMMXDevice`, the faster one in software, as it is in memory.
const FASTER_DEVICE: [u8; 16] = *b"\xa1\x49\x19\x88\xf3\xd6\xd0\x11\x89\xab\x00\xa0\xc9\x05\x41\x29";

/// The devices, with whether each one is a card. Some games only want a card, and others look for the ones in software
/// by their number, so all are there. They draw in the same way.
const DEVICES: [([u8; 16], &[u8], bool); 3] = [
    (d3d::SOFTWARE_DEVICE, d3d::SOFTWARE_NAME, false),
    (FASTER_DEVICE, b"MMX Emulation\0", false),
    (d3d7::CARD_DEVICE, b"Direct3D HAL\0", true),
];

/// Tells the game about the devices, until it says that it is enough. The descriptions are of the size of DirectX 6, as
/// in the Windows that have it: games made with it count on that.
extern "stdcall" fn enumerate_devices(_direct3d: u32, callback: u32, context: u32) -> u32 {
    const STOP: u32 = 0;
    for (id, name, _) in DEVICES {
        match d3d::tell_device(&id, name, callback, context) {
            Ok(STOP) => break,
            Ok(_) => {}
            Err(failure) => return failure.0,
        }
    }
    0
}

/// The card first, for a game that does not say what it wants.
extern "stdcall" fn find_device(_direct3d: u32, search: Address, to: Address) -> u32 {
    let [software, faster, card] = DEVICES.map(|(id, _, is_card)| (id, is_card));
    code(d3d::find(&[card, software, faster], search, to))
}

/// A device that draws on a surface, which has one more user while the device is there.
extern "stdcall" fn create_device(_direct3d: u32, _kind: Address, surface: u32, to: Address) -> u32 {
    code(new_object(&DEVICE).and_then(|device| d3d::start_device(device, surface, to)))
}

const DEVICE: Interface = Interface {
    name: "IDirect3DDevice2",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetCaps",
        "SwapTextureHandles",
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
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, device_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, d3d::add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, d3d::device_release as extern "stdcall" fn(_) -> _),
            export("GetCaps", 12, d3d::get_caps as extern "stdcall" fn(_, _, _) -> _),
            export("AddViewport", 8, d3d::add_viewport as extern "stdcall" fn(_, _) -> _),
            export("DeleteViewport", 8, d3d::delete_viewport as extern "stdcall" fn(_, _) -> _),
            export("EnumTextureFormats", 12, enumerate_texture_formats as extern "stdcall" fn(_, _, _) -> _),
            export("BeginScene", 4, d3d::scene as extern "stdcall" fn(_) -> _),
            export("EndScene", 4, d3d::scene as extern "stdcall" fn(_) -> _),
            export("SetCurrentViewport", 8, d3d::set_current_viewport as extern "stdcall" fn(_, _) -> _),
            export("SetClipStatus", 8, d3d::set_clip_status as extern "stdcall" fn(_, _) -> _),
            export("GetClipStatus", 8, d3d::get_clip_status as extern "stdcall" fn(_, _) -> _),
            export("GetRenderState", 12, d3d::get_render_state as extern "stdcall" fn(_, _, _) -> _),
            export("SetRenderState", 12, set_render_state as extern "stdcall" fn(_, _, _) -> _),
            export("GetLightState", 12, d3d::get_light_state as extern "stdcall" fn(_, _, _) -> _),
            export("SetLightState", 12, d3d::set_light_state as extern "stdcall" fn(_, _, _) -> _),
            export("SetTransform", 12, d3d::set_transform as extern "stdcall" fn(_, _, _) -> _),
            export("GetTransform", 12, d3d::get_transform as extern "stdcall" fn(_, _, _) -> _),
            export("MultiplyTransform", 12, d3d::multiply_transform as extern "stdcall" fn(_, _, _) -> _),
            export("DrawPrimitive", 24, draw_primitive as extern "stdcall" fn(_, _, _, _, _, _) -> _),
            export("DrawIndexedPrimitive", 32, draw_indexed as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
        ]
    },
};

extern "stdcall" fn device_query_interface(device: u32, id: Address, to: Address) -> u32 {
    d3d::query_interface(device, id, to, &[0, 0x9328_1501])
}

/// The same formats, each one in the description of a surface, `DDSURFACEDESC`.
extern "stdcall" fn enumerate_texture_formats(_device: u32, callback: u32, context: u32) -> u32 {
    const DESCRIPTION_SIZE: u32 = 108;
    const CAPS_AND_FORMAT: u32 = 0x1001;
    const TEXTURE: u32 = 0x1000;
    let descriptions = d3d::TEXTURE_FORMATS.map(|format| {
        let mut description = [0; 27];
        (description[0], description[1], description[26]) = (DESCRIPTION_SIZE, CAPS_AND_FORMAT, TEXTURE);
        description[18..26].copy_from_slice(&format);
        description
    });
    d3d::tell_each(&descriptions, callback, context)
}

/// The states of textures go to the first stage, which DirectX 6 put in their place.
extern "stdcall" fn set_render_state(device: u32, kind: u32, value: u32) -> u32 {
    const TEXTURE: u32 = 1;
    const BEYOND: u32 = 3;
    const LARGER: u32 = 17;
    const SMALLER: u32 = 18;
    const BEYOND_SIDES: u32 = 44;
    const BEYOND_TOP: u32 = 45;
    let stage = |kind, value| {
        d3d::set_stage_state(device, 0, kind, value);
    };
    match kind {
        TEXTURE => {
            d3d::set_state(device, Group::Texture, 0, value);
            choose_operations(device, d3d::state_of(device, Group::Render, BLEND));
        }
        BEYOND => stage(12, value),
        BEYOND_SIDES => stage(13, value),
        BEYOND_TOP => stage(14, value),
        LARGER => stage(16, value),
        SMALLER => stage(17, value),
        BLEND => choose_operations(device, value),
        _ => {}
    }
    d3d::set_state(device, Group::Render, kind, value)
}

/// `D3DRENDERSTATE_TEXTUREMAPBLEND`.
const BLEND: u32 = 21;

/// The first stage mixes the texture with the colors of the corners as `D3DTEXTUREBLEND` says.
fn choose_operations(device: u32, blend: u32) {
    let texture = d3d::surface_of(d3d::state_of(device, Group::Texture, 0));
    let (color, opacity) = operations(blend, texture.is_some_and(ddraw::has_opacity));
    d3d::set_stage_state(device, 0, 1, color);
    d3d::set_stage_state(device, 0, 4, opacity);
}

/// The operations for the color and for the opacity, which comes from the corners when the texture has none.
fn operations(blend: u32, has_opacity: bool) -> (u32, u32) {
    const OF_TEXTURE: u32 = 2;
    const OF_CORNERS: u32 = 3;
    const MODULATE: u32 = 4;
    const ADD: u32 = 7;
    const BY_OPACITY_OF_TEXTURE: u32 = 13;
    let modulated = (MODULATE, if has_opacity { OF_TEXTURE } else { OF_CORNERS });
    match blend {
        // Decal and copy.
        1 | 7 => (OF_TEXTURE, OF_TEXTURE),
        // Not chosen yet, and the usual one.
        0 | 2 => modulated,
        3 => (BY_OPACITY_OF_TEXTURE, OF_CORNERS),
        4 => (MODULATE, MODULATE),
        8 => (ADD, OF_CORNERS),
        other => {
            unsupported(&format!("Direct3D: textures by the way {other}"));
            modulated
        }
    }
}

/// The three kinds of corners, as `D3DFVF`: with a normal, with colors, or with colors and already on the screen.
fn format_of(kind: u32) -> Result<u32, Failure> {
    match kind {
        1 => Ok(0x112),
        2 => Ok(0x1E2),
        3 => Ok(0x1C4),
        _ => Err(Failure::INVALID_PARAMETERS),
    }
}

extern "stdcall" fn draw_primitive(device: u32, kind: u32, corner: u32, from: Address, count: u32, flags: u32) -> u32 {
    code(
        format_of(corner)
            .and_then(|format| d3d_draw::draw(device, kind, Corners { format, from, count, size: None, flags }, None)),
    )
}

extern "stdcall" fn draw_indexed(
    device: u32,
    kind: u32,
    corner: u32,
    from: Address,
    count: u32,
    order: Address,
    order_count: u32,
    flags: u32,
) -> u32 {
    code(format_of(corner).and_then(|format| {
        let order = Order { from: order, count: order_count, first: 0 };
        d3d_draw::draw(device, kind, Corners { format, from, count, size: None, flags }, Some(order))
    }))
}
