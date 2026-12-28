//! Direct3D 8. It has one device, which draws in software, for games that place the corners on the screen by
//! themselves. The states are kept by `d3d`, whose numbers are almost all the same, and the drawing is in `d3d_draw`.
//!
//! The order of the functions, the structures and the constants are the ones of `d3d8.h`.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::pixels::Format;

use crate::api::com::{Failure, code, free, unsupported};
use crate::api::d3d::{self, Group, add_ref, set_state, state_of};
use crate::api::d3d_draw::{self, Corners, Order};
use crate::api::ddraw::{self, SIZES};
use crate::api::{Export, Interface, export};
use crate::clock;
use crate::display::{Mode, Surface, new_version};
use crate::guest::Address;
use crate::state;
use crate::window;

const NOT_AVAILABLE: Failure = Failure(0x8876_086A);
const INVALID_CALL: Failure = Failure(0x8876_086C);

pub fn exports() -> Vec<Export> {
    vec![export("Direct3DCreate8", 4, direct3d_create8 as extern "stdcall" fn(_) -> _)]
}

extern "stdcall" fn direct3d_create8(_version: u32) -> u32 {
    d3d::new_counted(&DIRECT3D).unwrap_or(0)
}

const DIRECT3D: Interface = Interface {
    name: "IDirect3D8",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "RegisterSoftwareDevice",
        "GetAdapterCount",
        "GetAdapterIdentifier",
        "GetAdapterModeCount",
        "EnumAdapterModes",
        "GetAdapterDisplayMode",
        "CheckDeviceType",
        "CheckDeviceFormat",
        "CheckDeviceMultiSampleType",
        "CheckDepthStencilMatch",
        "GetDeviceCaps",
        "GetAdapterMonitor",
        "CreateDevice",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, direct3d_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, d3d::release as extern "stdcall" fn(_) -> _),
            export("GetAdapterCount", 4, get_adapter_count as extern "stdcall" fn(_) -> _),
            export("GetAdapterIdentifier", 16, get_adapter_identifier as extern "stdcall" fn(_, _, _, _) -> _),
            export("GetAdapterModeCount", 8, get_adapter_mode_count as extern "stdcall" fn(_, _) -> _),
            export("EnumAdapterModes", 16, enum_adapter_modes as extern "stdcall" fn(_, _, _, _) -> _),
            export("GetAdapterDisplayMode", 12, get_adapter_display_mode as extern "stdcall" fn(_, _, _) -> _),
            export("CheckDeviceType", 24, check_device_type as extern "stdcall" fn(_, _, _, _, _, _) -> _),
            export("CheckDeviceFormat", 28, check_device_format as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
            export("CheckDeviceMultiSampleType", 24, check_samples as extern "stdcall" fn(_, _, _, _, _, _) -> _),
            export("CheckDepthStencilMatch", 24, check_depth_match as extern "stdcall" fn(_, _, _, _, _, _) -> _),
            export("GetDeviceCaps", 16, get_adapter_caps as extern "stdcall" fn(_, _, _, _) -> _),
            export("CreateDevice", 28, create_device as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
        ]
    },
};

/// `IUnknown` and `IDirect3D8`, by their first number, as in the other objects below.
extern "stdcall" fn direct3d_query_interface(direct3d: u32, id: Address, to: Address) -> u32 {
    d3d::query_interface(direct3d, id, to, &[0, 0x1DD9_E8DA])
}

extern "stdcall" fn get_adapter_count(_direct3d: u32) -> u32 {
    1
}

/// `D3DADAPTER_IDENTIFIER8`, with only the names: it is a card of nobody.
extern "stdcall" fn get_adapter_identifier(_direct3d: u32, adapter: u32, _flags: u32, to: Address) -> u32 {
    const SIZE: usize = 1068;
    const DESCRIPTION: usize = 512;
    if adapter != 0 {
        return INVALID_CALL.0;
    }
    let mut identifier = [0; SIZE];
    for (at, name) in [(0, &b"display"[..]), (DESCRIPTION, b"WinTux Layer")] {
        identifier[at..at + name.len()].copy_from_slice(name);
    }
    code(to.write(&identifier).map_err(Failure::from))
}

extern "stdcall" fn get_adapter_mode_count(_direct3d: u32, adapter: u32) -> u32 {
    if adapter == 0 { u32::try_from(modes().count()).unwrap_or(0) } else { 0 }
}

/// The numbers of `D3DFORMAT` for the colors that we have.
const FORMATS: [(u32, Format); 6] = [
    (21, Format::Argb8888),
    (22, Format::Rgb8888),
    (23, Format::Rgb565),
    (24, Format::Rgb555),
    (25, Format::Argb1555),
    (26, Format::Argb4444),
];
/// The ones of the screen, and of what is drawn on.
const SCREEN_FORMATS: [Format; 2] = [Format::Rgb565, Format::Rgb8888];
const DEPTH_FORMAT: u32 = 80;

fn screen_format(number: u32) -> Option<Format> {
    format_of(number).filter(|format| SCREEN_FORMATS.contains(format))
}

/// Every size with every format.
fn modes() -> impl Iterator<Item = Mode> {
    let sizes = |format| SIZES.map(|(width, height)| Mode { width, height, format });
    SCREEN_FORMATS.into_iter().flat_map(sizes)
}

fn format_of(number: u32) -> Option<Format> {
    FORMATS.iter().find(|&&(known, _)| known == number).map(|&(_, format)| format)
}

fn number_of(format: Format) -> u32 {
    FORMATS.iter().find(|&&(_, known)| known == format).map_or(0, |&(number, _)| number)
}

/// The colors of a mode, which another part of the game could have made of a palette.
fn screen_of(mode: Mode) -> Format {
    if SCREEN_FORMATS.contains(&mode.format) { mode.format } else { Format::Rgb565 }
}

/// `D3DDISPLAYMODE`.
fn write_mode(to: Address, mode: Mode) -> Result<(), Failure> {
    const TIMES_A_SECOND: u32 = 60;
    Ok(to.write_numbers(&[mode.width, mode.height, TIMES_A_SECOND, number_of(screen_of(mode))])?)
}

extern "stdcall" fn enum_adapter_modes(_direct3d: u32, adapter: u32, number: u32, to: Address) -> u32 {
    let mode = modes().nth(number as usize).filter(|_| adapter == 0);
    code(mode.ok_or(INVALID_CALL).and_then(|mode| write_mode(to, mode)))
}

extern "stdcall" fn get_adapter_display_mode(_direct3d: u32, _adapter: u32, to: Address) -> u32 {
    let mode = state::get().display().mode;
    code(write_mode(to, mode))
}

/// `D3DDEVTYPE_HAL`. Games refuse the slow one that Windows has only to compare.
const CARD: u32 = 1;

fn available(is_it: bool) -> u32 {
    if is_it { 0 } else { NOT_AVAILABLE.0 }
}

extern "stdcall" fn check_device_type(
    _direct3d: u32,
    _adapter: u32,
    kind: u32,
    screen: u32,
    target: u32,
    _windowed: u32,
) -> u32 {
    available(kind == CARD && screen == target && screen_format(target).is_some())
}

extern "stdcall" fn check_device_format(
    _direct3d: u32,
    _adapter: u32,
    kind: u32,
    _screen: u32,
    usage: u32,
    resource: u32,
    format: u32,
) -> u32 {
    const TARGET: u32 = 1;
    const DEPTH: u32 = 2;
    const SURFACE: u32 = 1;
    const TEXTURE: u32 = 3;
    let is_ready = match (resource, usage & (TARGET | DEPTH)) {
        (SURFACE, DEPTH) => format == DEPTH_FORMAT,
        (SURFACE, TARGET) => screen_format(format).is_some(),
        (SURFACE | TEXTURE, 0) => format_of(format).is_some(),
        _ => false,
    };
    available(kind == CARD && is_ready)
}

/// One sample for each point.
extern "stdcall" fn check_samples(_: u32, _: u32, _kind: u32, _format: u32, _windowed: u32, samples: u32) -> u32 {
    available(samples == 0)
}

extern "stdcall" fn check_depth_match(_: u32, _: u32, _kind: u32, _screen: u32, target: u32, depth: u32) -> u32 {
    available(screen_format(target).is_some() && depth == DEPTH_FORMAT)
}

extern "stdcall" fn get_adapter_caps(_direct3d: u32, _adapter: u32, kind: u32, to: Address) -> u32 {
    if kind == CARD { get_device_caps(0, to) } else { NOT_AVAILABLE.0 }
}

/// `D3DCAPS8`. Without levels of textures, so that games make only the largest one.
extern "stdcall" fn get_device_caps(_device: u32, to: Address) -> u32 {
    const COUNT: usize = 53;
    const LARGEST_SIDE: u32 = 2048;
    const MOST: u32 = 0xFFFF;
    let mut caps = [0; COUNT];
    for (at, number) in [
        (0, CARD),
        // In a window, and with textures that change.
        (3, 0x2008_0000),
        // Waits for the screen or not.
        (5, 0x8000_0001),
        // Corners and textures from any memory, and corners already on the screen.
        (7, 0x8_07F0),
        // Depth can be kept or not, and which side is hidden.
        (8, 0x72),
        // Fog by corner and by depth.
        (9, 0x111),
        (10, 0xFF),
        (11, 0x1FFF),
        (12, 0x1FFF),
        (13, 0xFF),
        (14, 0x8_4208),
        // Deep, with opaque parts, of any size.
        (15, 0x5),
        // The nearest point, or the four nearest ones.
        (16, 0x0300_0300),
        (19, 0x15),
        (21, 0x1F),
        (22, LARGEST_SIDE),
        (23, LARGEST_SIDE),
        (25, MOST),
        (26, LARGEST_SIDE),
        (27, 1),
        (28, 1.0e10_f32.to_bits()),
        (35, 1),
        (36, 0x187F),
        (37, 1),
        (38, 1),
        (44, 1.0_f32.to_bits()),
        (45, MOST),
        (46, MOST),
        (47, 1),
        (48, 255),
    ] {
        caps[at] = number;
    }
    code(to.write_numbers(&caps).map_err(Failure::from))
}

/// What only Direct3D 8 has of its devices.
#[derive(Default)]
struct Device {
    direct3d: u32,
    window: u32,
    /// The surface that is on the screen, which owns the one that waits.
    front: u32,
    /// The game wants what it drew to stay after it is shown.
    keeps_picture: bool,
    waits: bool,
    /// The states chosen since `BeginStateBlock`, which are only written down.
    recording: Option<Vec<State>>,
    blocks: BTreeMap<u32, Vec<State>>,
}

type State = (Group, u32, u32);

fn devices() -> MutexGuard<'static, BTreeMap<u32, Device>> {
    static DEVICES: Mutex<BTreeMap<u32, Device>> = Mutex::new(BTreeMap::new());
    DEVICES.lock().unwrap_or_else(PoisonError::into_inner)
}

fn with_device<T>(device: u32, action: impl FnOnce(&mut Device) -> Result<T, Failure>) -> Result<T, Failure> {
    devices().get_mut(&device).ok_or(INVALID_CALL).and_then(action)
}

extern "stdcall" fn create_device(
    direct3d: u32,
    _adapter: u32,
    kind: u32,
    focus: u32,
    _flags: u32,
    parameters: Address,
    to: Address,
) -> u32 {
    if kind != CARD {
        return NOT_AVAILABLE.0;
    }
    code(d3d::new_counted(&DEVICE).and_then(|device| {
        devices().insert(device, Device { direct3d, window: focus, ..Device::default() });
        if let Err(failure) = start(device, parameters) {
            release_device(device);
            return Err(failure);
        }
        add_ref(direct3d);
        Ok(to.write_u32(device)?)
    }))
}

/// Makes the surfaces of the screen, as `D3DPRESENT_PARAMETERS` says, and puts the states as they were at first.
fn start(device: u32, parameters: Address) -> Result<(), Failure> {
    const COPY: u32 = 3;
    const AT_ONCE: u32 = 0x8000_0000;
    const NEEDS_DEPTH: u32 = 7;
    let [width, height, format, _, _, effect, window, _windowed, has_depth, depth_format, _, _, interval] =
        parameters.read_numbers::<13>()?;
    if has_depth != 0 && depth_format != DEPTH_FORMAT {
        return Err(unsupported(&format!("Direct3D 8: depth of the format {depth_format}")));
    }
    let now = state::get().display().mode;
    let size = |asked: u32, now: u32| if asked == 0 { now } else { asked };
    let format = if format == 0 { Some(screen_of(now)) } else { screen_format(format) };
    let format = format.ok_or_else(|| unsupported("Direct3D 8: a screen of another format"))?;
    let mode = Mode { width: size(width, now.width), height: size(height, now.height), format };
    let window = with_device(device, |device| Ok(if window == 0 { device.window } else { window }))?;

    stop(device);
    state::get().display().window = window;
    ddraw::change_mode(mode);
    let (front, back) = ddraw::new_screen(&SURFACE, mode, has_depth != 0)?;
    window::open();
    // The front one has the other, and the device draws on it.
    ddraw::surface_add_ref(back);
    set_state(device, Group::Target, 0, back);
    if has_depth == 0 {
        set_state(device, Group::Render, NEEDS_DEPTH, 0);
    }
    with_device(device, |device| {
        device.front = front;
        device.keeps_picture = effect >= COPY;
        device.waits = interval != AT_ONCE;
        Ok(())
    })?;
    // The game sees what it got.
    Ok(parameters.write_numbers(&[mode.width, mode.height, number_of(format), 1])?)
}

/// Lets the surfaces of the screen and everything that the game chose go.
fn stop(device: u32) {
    let chosen = d3d::take_states(device);
    let front = with_device(device, |device| Ok(std::mem::take(&mut device.front))).unwrap_or(0);
    for (group, kind, value) in chosen.into_iter().filter(|&(_, _, value)| value != 0) {
        match (group, kind) {
            (Group::Target, _) => _ = ddraw::surface_release(value),
            (Group::Texture, _) => _ = d3d::texture_release(value),
            (Group::Stream | Group::Order, 0) => _ = release_buffer(value),
            _ => {}
        }
    }
    if front != 0 {
        ddraw::surface_release(front);
    }
}

const DEVICE: Interface = Interface {
    name: "IDirect3DDevice8",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "TestCooperativeLevel",
        "GetAvailableTextureMem",
        "ResourceManagerDiscardBytes",
        "GetDirect3D",
        "GetDeviceCaps",
        "GetDisplayMode",
        "GetCreationParameters",
        "SetCursorProperties",
        "SetCursorPosition",
        "ShowCursor",
        "CreateAdditionalSwapChain",
        "Reset",
        "Present",
        "GetBackBuffer",
        "GetRasterStatus",
        "SetGammaRamp",
        "GetGammaRamp",
        "CreateTexture",
        "CreateVolumeTexture",
        "CreateCubeTexture",
        "CreateVertexBuffer",
        "CreateIndexBuffer",
        "CreateRenderTarget",
        "CreateDepthStencilSurface",
        "CreateImageSurface",
        "CopyRects",
        "UpdateTexture",
        "GetFrontBuffer",
        "SetRenderTarget",
        "GetRenderTarget",
        "GetDepthStencilSurface",
        "BeginScene",
        "EndScene",
        "Clear",
        "SetTransform",
        "GetTransform",
        "MultiplyTransform",
        "SetViewport",
        "GetViewport",
        "SetMaterial",
        "GetMaterial",
        "SetLight",
        "GetLight",
        "LightEnable",
        "GetLightEnable",
        "SetClipPlane",
        "GetClipPlane",
        "SetRenderState",
        "GetRenderState",
        "BeginStateBlock",
        "EndStateBlock",
        "ApplyStateBlock",
        "CaptureStateBlock",
        "DeleteStateBlock",
        "CreateStateBlock",
        "SetClipStatus",
        "GetClipStatus",
        "GetTexture",
        "SetTexture",
        "GetTextureStageState",
        "SetTextureStageState",
        "ValidateDevice",
        "GetInfo",
        "SetPaletteEntries",
        "GetPaletteEntries",
        "SetCurrentTexturePalette",
        "GetCurrentTexturePalette",
        "DrawPrimitive",
        "DrawIndexedPrimitive",
        "DrawPrimitiveUP",
        "DrawIndexedPrimitiveUP",
        "ProcessVertices",
        "CreateVertexShader",
        "SetVertexShader",
        "GetVertexShader",
        "DeleteVertexShader",
        "SetVertexShaderConstant",
        "GetVertexShaderConstant",
        "GetVertexShaderDeclaration",
        "GetVertexShaderFunction",
        "SetStreamSource",
        "GetStreamSource",
        "SetIndices",
        "GetIndices",
        "CreatePixelShader",
        "SetPixelShader",
        "GetPixelShader",
        "DeletePixelShader",
        "SetPixelShaderConstant",
        "GetPixelShaderConstant",
        "GetPixelShaderFunction",
        "DrawRectPatch",
        "DrawTriPatch",
        "DeletePatch",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, device_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release_device as extern "stdcall" fn(_) -> _),
            export("TestCooperativeLevel", 4, d3d::scene as extern "stdcall" fn(_) -> _),
            export("GetAvailableTextureMem", 4, get_available_memory as extern "stdcall" fn(_) -> _),
            export("ResourceManagerDiscardBytes", 8, accept as extern "stdcall" fn(_, _) -> _),
            export("GetDirect3D", 8, get_direct3d as extern "stdcall" fn(_, _) -> _),
            export("GetDeviceCaps", 8, get_device_caps as extern "stdcall" fn(_, _) -> _),
            export("GetDisplayMode", 8, get_display_mode as extern "stdcall" fn(_, _) -> _),
            export("GetCreationParameters", 8, get_creation_parameters as extern "stdcall" fn(_, _) -> _),
            export("Reset", 8, reset as extern "stdcall" fn(_, _) -> _),
            export("Present", 20, present as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("GetBackBuffer", 16, get_back_buffer as extern "stdcall" fn(_, _, _, _) -> _),
            export("CreateTexture", 32, create_texture as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
            export("CreateVertexBuffer", 24, create_vertex_buffer as extern "stdcall" fn(_, _, _, _, _, _) -> _),
            export("CreateIndexBuffer", 24, create_index_buffer as extern "stdcall" fn(_, _, _, _, _, _) -> _),
            export("CreateImageSurface", 20, create_image_surface as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("CopyRects", 24, copy_rects as extern "stdcall" fn(_, _, _, _, _, _) -> _),
            export("UpdateTexture", 12, update_texture as extern "stdcall" fn(_, _, _) -> _),
            export("GetFrontBuffer", 8, get_front_buffer as extern "stdcall" fn(_, _) -> _),
            export("GetRenderTarget", 8, get_render_target as extern "stdcall" fn(_, _) -> _),
            export("GetDepthStencilSurface", 8, get_depth_surface as extern "stdcall" fn(_, _) -> _),
            export("BeginScene", 4, d3d::scene as extern "stdcall" fn(_) -> _),
            export("EndScene", 4, d3d::scene as extern "stdcall" fn(_) -> _),
            export("Clear", 28, clear as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
            export("SetViewport", 8, set_viewport as extern "stdcall" fn(_, _) -> _),
            export("GetViewport", 8, get_viewport as extern "stdcall" fn(_, _) -> _),
            export("SetRenderState", 12, set_render_state as extern "stdcall" fn(_, _, _) -> _),
            export("GetRenderState", 12, d3d::get_render_state as extern "stdcall" fn(_, _, _) -> _),
            export("BeginStateBlock", 4, begin_state_block as extern "stdcall" fn(_) -> _),
            export("EndStateBlock", 8, end_state_block as extern "stdcall" fn(_, _) -> _),
            export("ApplyStateBlock", 8, apply_state_block as extern "stdcall" fn(_, _) -> _),
            export("CaptureStateBlock", 8, capture_state_block as extern "stdcall" fn(_, _) -> _),
            export("DeleteStateBlock", 8, delete_state_block as extern "stdcall" fn(_, _) -> _),
            export("GetTexture", 12, d3d::get_texture as extern "stdcall" fn(_, _, _) -> _),
            export("SetTexture", 12, set_texture as extern "stdcall" fn(_, _, _) -> _),
            export("GetTextureStageState", 16, d3d::get_stage_state as extern "stdcall" fn(_, _, _, _) -> _),
            export("SetTextureStageState", 16, set_stage_state as extern "stdcall" fn(_, _, _, _) -> _),
            export("DrawPrimitive", 16, draw_primitive as extern "stdcall" fn(_, _, _, _) -> _),
            export("DrawIndexedPrimitive", 24, draw_indexed as extern "stdcall" fn(_, _, _, _, _, _) -> _),
            export("DrawPrimitiveUP", 20, draw_given as extern "stdcall" fn(_, _, _, _, _) -> _),
            export(
                "DrawIndexedPrimitiveUP",
                36,
                draw_given_indexed as extern "stdcall" fn(_, _, _, _, _, _, _, _, _) -> _,
            ),
            export("SetVertexShader", 8, set_vertex_shader as extern "stdcall" fn(_, _) -> _),
            export("GetVertexShader", 8, get_vertex_shader as extern "stdcall" fn(_, _) -> _),
            export("SetStreamSource", 16, set_stream_source as extern "stdcall" fn(_, _, _, _) -> _),
            export("SetIndices", 12, set_indices as extern "stdcall" fn(_, _, _) -> _),
            export("SetPixelShader", 8, set_pixel_shader as extern "stdcall" fn(_, _) -> _),
        ]
    },
};

extern "stdcall" fn device_query_interface(device: u32, id: Address, to: Address) -> u32 {
    d3d::query_interface(device, id, to, &[0, 0x7385_E5DF])
}

extern "stdcall" fn release_device(device: u32) -> u32 {
    if d3d::is_last_user(device) {
        stop(device);
        let removed = devices().remove(&device);
        if let Some(Device { direct3d, .. }) = removed {
            d3d::release(direct3d);
        }
    }
    d3d::release(device)
}

/// As a card of 128 MB, a good one at the time.
extern "stdcall" fn get_available_memory(_device: u32) -> u32 {
    128 << 20
}

extern "stdcall" fn accept(_device: u32, _: u32) -> u32 {
    0
}

extern "stdcall" fn get_direct3d(device: u32, to: Address) -> u32 {
    code(with_device(device, |device| Ok(device.direct3d)).and_then(|direct3d| {
        add_ref(direct3d);
        Ok(to.write_u32(direct3d)?)
    }))
}

extern "stdcall" fn get_display_mode(_device: u32, to: Address) -> u32 {
    get_adapter_display_mode(0, 0, to)
}

/// `D3DDEVICE_CREATION_PARAMETERS`: the card, its kind, the window and how corners are placed.
extern "stdcall" fn get_creation_parameters(device: u32, to: Address) -> u32 {
    const IN_SOFTWARE: u32 = 0x20;
    let window = with_device(device, |device| Ok(device.window));
    code(window.and_then(|window| Ok(to.write_numbers(&[0, CARD, window, IN_SOFTWARE])?)))
}

extern "stdcall" fn reset(device: u32, parameters: Address) -> u32 {
    code(start(device, parameters))
}

/// Shows what was drawn. All of it: parts would only be for other windows.
extern "stdcall" fn present(device: u32, _from: Address, _to: Address, _window: u32, _dirty: Address) -> u32 {
    code(with_device(device, |device| Ok((device.front, device.keeps_picture, device.waits))).and_then(
        |(front, keeps_picture, waits)| {
            if waits {
                clock::wait_for_screen();
            }
            if keeps_picture {
                return ddraw::load(front, back_of(front)?);
            }
            state::get().display().flip(front).ok_or(INVALID_CALL)
        },
    ))
}

fn back_of(front: u32) -> Result<u32, Failure> {
    let display = state::get().display();
    display.surfaces.get(&front).and_then(|front| front.back.first().copied()).ok_or(INVALID_CALL)
}

/// Gives a surface to the game, with one more user.
fn give_surface(surface: u32, to: Address) -> Result<(), Failure> {
    to.write_u32(surface)?;
    ddraw::surface_add_ref(surface);
    Ok(())
}

extern "stdcall" fn get_back_buffer(device: u32, _number: u32, _kind: u32, to: Address) -> u32 {
    code(with_device(device, |device| Ok(device.front)).and_then(back_of).and_then(|back| give_surface(back, to)))
}

extern "stdcall" fn get_render_target(device: u32, to: Address) -> u32 {
    code(give_surface(state_of(device, Group::Target, 0), to))
}

extern "stdcall" fn get_depth_surface(device: u32, to: Address) -> u32 {
    let target = state_of(device, Group::Target, 0);
    let depth = state::get().display().surfaces.get(&target).and_then(|target| target.depth);
    code(depth.ok_or(Failure(0x8876_0866)).and_then(|depth| give_surface(depth, to)))
}

/// The sizes of a texture and of its smaller levels. Without a count, all of them.
fn levels((width, height): (u32, u32), count: u32) -> impl Iterator<Item = (u32, u32)> {
    let most = u32::BITS - (width | height).leading_zeros();
    let count = if count == 0 { most } else { count.min(most) };
    (0..count).map(move |level| ((width >> level).max(1), (height >> level).max(1)))
}

extern "stdcall" fn create_texture(
    _device: u32,
    width: u32,
    height: u32,
    count: u32,
    usage: u32,
    format: u32,
    pool: u32,
    to: Address,
) -> u32 {
    const TARGET_OR_DEPTH: u32 = 3;
    let make = || {
        if usage & TARGET_OR_DEPTH != 0 {
            return Err(unsupported("Direct3D 8: drawing on a texture"));
        }
        let format = known_format(format)?;
        let mut surfaces = Vec::new();
        for (width, height) in levels((width, height), count) {
            surfaces.push(ddraw::new_picture(&SURFACE, Mode { width, height, format }, pool == IN_MEMORY)?);
        }
        d3d::new_texture_of(&TEXTURE, surfaces, to)
    };
    code(make())
}

fn known_format(number: u32) -> Result<Format, Failure> {
    format_of(number).ok_or_else(|| {
        unsupported(&format!("Direct3D 8: pictures of the format {number:#x}"));
        INVALID_CALL
    })
}

/// `D3DPOOL_SYSTEMMEM`.
const IN_MEMORY: u32 = 2;

extern "stdcall" fn create_image_surface(_device: u32, width: u32, height: u32, format: u32, to: Address) -> u32 {
    code(known_format(format).and_then(|format| {
        let surface = ddraw::new_picture(&SURFACE, Mode { width, height, format }, true)?;
        Ok(to.write_u32(surface)?)
    }))
}

/// Copies rectangles, each one to a point of the other surface; without points, to the same place.
extern "stdcall" fn copy_rects(
    _device: u32,
    source: u32,
    areas: Address,
    count: u32,
    target: u32,
    points: Address,
) -> u32 {
    let copy = || {
        if areas == Address(0) {
            return copy_part(source, None, target, (0, 0));
        }
        for number in 0..count {
            let corners = areas.after(number * 16)?.read_numbers::<4>()?.map(u32::cast_signed);
            let point = if points == Address(0) {
                (corners[0], corners[1])
            } else {
                let [x, y] = points.after(number * 8)?.read_numbers::<2>()?.map(u32::cast_signed);
                (x, y)
            };
            copy_part(source, Some(corners), target, point)?;
        }
        Ok(())
    };
    code(copy())
}

fn copy_part(source: u32, corners: Option<[i32; 4]>, target: u32, (x, y): (i32, i32)) -> Result<(), Failure> {
    ddraw::copy(target, source, |target, source| {
        let from = corners.map_or(Some(source.whole()), |corners| source.area(corners)).ok_or(INVALID_CALL)?;
        let (width, height) = (from.width.cast_signed(), from.height.cast_signed());
        let to = target.area([x, y, x.saturating_add(width), y.saturating_add(height)]).ok_or(INVALID_CALL)?;
        Ok((to, from, None))
    })
}

/// Copies all the levels of a texture.
extern "stdcall" fn update_texture(_device: u32, source: u32, target: u32) -> u32 {
    let (from, to) = (d3d::surfaces_of(source), d3d::surfaces_of(target));
    code(from.into_iter().zip(to).try_for_each(|(source, target)| ddraw::load(target, source)))
}

/// What is on the screen, in 32 bits.
extern "stdcall" fn get_front_buffer(_device: u32, to: u32) -> u32 {
    let mut display = state::get().display();
    let Some(picture) = display.picture() else { return INVALID_CALL.0 };
    let Some(surface) = display.surfaces.get_mut(&to) else { return INVALID_CALL.0 };
    if (surface.width, surface.height, surface.format) != (picture.width, picture.height, Format::Argb8888) {
        return INVALID_CALL.0;
    }
    surface.version = new_version();
    code((0..).zip(picture.colors.chunks_exact(picture.width as usize)).try_for_each(|(y, row)| {
        let row: Vec<u8> = row.iter().flat_map(|color| (color | 0xFF00_0000).to_le_bytes()).collect();
        Ok(surface.address(0, y)?.write(&row)?)
    }))
}

/// Without areas, all of the viewport.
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

/// `D3DVIEWPORT8`: its corner, its size, and the depths, which are only for corners that we would place.
extern "stdcall" fn set_viewport(device: u32, from: Address) -> u32 {
    code(from.read_numbers::<6>().map_err(Failure::from).map(|numbers| {
        for (kind, number) in (0..).zip(numbers) {
            choose(device, Group::Area, kind, number);
        }
    }))
}

extern "stdcall" fn get_viewport(device: u32, to: Address) -> u32 {
    code(to.write_numbers(&[0, 1, 2, 3, 4, 5].map(|kind| state_of(device, Group::Area, kind))).map_err(Failure::from))
}

/// Everything that the game chooses comes here: it is only written down between `BeginStateBlock` and
/// `EndStateBlock`.
fn choose(device: u32, group: Group, kind: u32, value: u32) -> u32 {
    let is_recorded = with_device(device, |device| {
        Ok(device.recording.as_mut().map(|chosen| chosen.push((group, kind, value))).is_some())
    });
    match is_recorded {
        Err(failure) => failure.0,
        Ok(true) => 0,
        Ok(false) => apply(device, (group, kind, value)),
    }
}

fn apply(device: u32, (group, kind, value): State) -> u32 {
    match (group, kind) {
        (Group::Texture, stage) => d3d::set_texture(device, stage, value),
        // The device is one more user of its buffers.
        (Group::Stream | Group::Order, 0) => {
            if value != 0 && add_ref(value) == 0 {
                return INVALID_CALL.0;
            }
            let old = state_of(device, group, 0);
            set_state(device, group, 0, value);
            if old != 0 {
                release_buffer(old);
            }
            0
        }
        _ => set_state(device, group, kind, value),
    }
}

extern "stdcall" fn set_render_state(device: u32, kind: u32, value: u32) -> u32 {
    choose(device, Group::Render, kind, value)
}

extern "stdcall" fn set_stage_state(device: u32, stage: u32, kind: u32, value: u32) -> u32 {
    choose(device, Group::Stage(stage), kind, value)
}

extern "stdcall" fn set_texture(device: u32, stage: u32, texture: u32) -> u32 {
    choose(device, Group::Texture, stage, texture)
}

/// The format of the corners. Programs for the card are not made here, so a number is always a format.
extern "stdcall" fn set_vertex_shader(device: u32, format: u32) -> u32 {
    choose(device, Group::Corners, 0, format)
}

extern "stdcall" fn get_vertex_shader(device: u32, to: Address) -> u32 {
    code(to.write_u32(state_of(device, Group::Corners, 0)).map_err(Failure::from))
}

/// Only none.
extern "stdcall" fn set_pixel_shader(_device: u32, shader: u32) -> u32 {
    if shader == 0 { 0 } else { INVALID_CALL.0 }
}

extern "stdcall" fn set_stream_source(device: u32, stream: u32, buffer: u32, size: u32) -> u32 {
    if stream != 0 {
        return if buffer == 0 { 0 } else { INVALID_CALL.0 };
    }
    let result = choose(device, Group::Stream, 0, buffer);
    if result == 0 { choose(device, Group::Stream, 1, size) } else { result }
}

extern "stdcall" fn set_indices(device: u32, buffer: u32, first: u32) -> u32 {
    let result = choose(device, Group::Order, 0, buffer);
    if result == 0 { choose(device, Group::Order, 1, first) } else { result }
}

extern "stdcall" fn begin_state_block(device: u32) -> u32 {
    code(with_device(device, |device| {
        device.recording = Some(Vec::new());
        Ok(())
    }))
}

extern "stdcall" fn end_state_block(device: u32, to: Address) -> u32 {
    code(with_device(device, |device| {
        let chosen = device.recording.take().ok_or(INVALID_CALL)?;
        let number = device.blocks.last_key_value().map_or(1, |(last, _)| last + 1);
        device.blocks.insert(number, chosen);
        Ok(to.write_u32(number)?)
    }))
}

extern "stdcall" fn apply_state_block(device: u32, number: u32) -> u32 {
    code(with_device(device, |device| device.blocks.get(&number).cloned().ok_or(INVALID_CALL)).map(|chosen| {
        for state in chosen {
            apply(device, state);
        }
    }))
}

/// The same states of the block, with what they are now.
extern "stdcall" fn capture_state_block(device: u32, number: u32) -> u32 {
    code(with_device(device, |kept| {
        for (group, kind, value) in kept.blocks.get_mut(&number).ok_or(INVALID_CALL)? {
            *value = state_of(device, *group, *kind);
        }
        Ok(())
    }))
}

extern "stdcall" fn delete_state_block(device: u32, number: u32) -> u32 {
    code(with_device(device, |device| device.blocks.remove(&number).map(|_| ()).ok_or(INVALID_CALL)))
}

/// How many corners some shapes have, by `D3DPRIMITIVETYPE`.
fn corner_count(kind: u32, shapes: u32) -> Result<u32, Failure> {
    match kind {
        1 => Ok(shapes),
        2 => Ok(shapes.saturating_mul(2)),
        3 => Ok(shapes.saturating_add(1)),
        4 => Ok(shapes.saturating_mul(3)),
        5 | 6 => Ok(shapes.saturating_add(2)),
        _ => Err(INVALID_CALL),
    }
}

/// `count` corners of the buffer of the device, from one of them.
fn corners_in_use(device: u32, first: u32, count: u32) -> Result<Corners, Failure> {
    let size = state_of(device, Group::Stream, 1);
    let buffer = buffers().get(&state_of(device, Group::Stream, 0)).copied().ok_or(INVALID_CALL)?;
    let (start, end) = (first.saturating_mul(size), first.saturating_add(count).saturating_mul(size));
    if end > buffer.size {
        return Err(INVALID_CALL);
    }
    let format = state_of(device, Group::Corners, 0);
    Ok(Corners { format, from: Address(buffer.memory).after(start)?, count, size: Some(size), flags: 0 })
}

extern "stdcall" fn draw_primitive(device: u32, kind: u32, first: u32, shapes: u32) -> u32 {
    let draw = || d3d_draw::draw(device, kind, corners_in_use(device, first, corner_count(kind, shapes)?)?, None);
    code(draw())
}

/// The numbers of the corners start at the first one that the game says that it uses.
extern "stdcall" fn draw_indexed(device: u32, kind: u32, first: u32, count: u32, start: u32, shapes: u32) -> u32 {
    let draw = || {
        let base = state_of(device, Group::Order, 1);
        let corners = corners_in_use(device, base.wrapping_add(first), count)?;
        let buffer = buffers().get(&state_of(device, Group::Order, 0)).copied().ok_or(INVALID_CALL)?;
        let count = corner_count(kind, shapes)?;
        if start.saturating_add(count).saturating_mul(2) > buffer.size {
            return Err(INVALID_CALL);
        }
        let from = Address(buffer.memory).after(start * 2)?;
        d3d_draw::draw(device, kind, corners, Some(Order { from, count, first }))
    };
    code(draw())
}

/// The corners are where the game says, and not in a buffer.
extern "stdcall" fn draw_given(device: u32, kind: u32, shapes: u32, from: Address, size: u32) -> u32 {
    let format = state_of(device, Group::Corners, 0);
    let corners = corner_count(kind, shapes).map(|count| Corners { format, from, count, size: Some(size), flags: 0 });
    code(corners.and_then(|corners| d3d_draw::draw(device, kind, corners, None)))
}

extern "stdcall" fn draw_given_indexed(
    device: u32,
    kind: u32,
    first: u32,
    count: u32,
    shapes: u32,
    order: Address,
    order_format: u32,
    from: Address,
    size: u32,
) -> u32 {
    let draw = || {
        if order_format != NUMBERS_OF_16_BITS {
            return Err(unsupported("Direct3D 8: corners by numbers of 32 bits"));
        }
        let from = from.after(first.saturating_mul(size))?;
        let corners = Corners { format: state_of(device, Group::Corners, 0), from, count, size: Some(size), flags: 0 };
        let order = Order { from: order, count: corner_count(kind, shapes)?, first };
        d3d_draw::draw(device, kind, corners, Some(order))
    };
    code(draw())
}

/// Memory with corners, or with their numbers.
#[derive(Clone, Copy)]
struct Buffer {
    memory: u32,
    size: u32,
}

fn buffers() -> MutexGuard<'static, BTreeMap<u32, Buffer>> {
    static BUFFERS: Mutex<BTreeMap<u32, Buffer>> = Mutex::new(BTreeMap::new());
    BUFFERS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn new_buffer(interface: &Interface, size: u32, to: Address) -> Result<(), Failure> {
    if size == 0 {
        return Err(INVALID_CALL);
    }
    let memory = state::get().heaps().take(size)?;
    Address(memory).clear(size)?;
    let buffer = d3d::new_counted(interface)?;
    buffers().insert(buffer, Buffer { memory, size });
    Ok(to.write_u32(buffer)?)
}

extern "stdcall" fn create_vertex_buffer(
    _device: u32,
    size: u32,
    _usage: u32,
    _format: u32,
    _pool: u32,
    to: Address,
) -> u32 {
    code(new_buffer(&VERTEX_BUFFER, size, to))
}

/// `D3DFMT_INDEX16`.
const NUMBERS_OF_16_BITS: u32 = 101;

extern "stdcall" fn create_index_buffer(
    _device: u32,
    size: u32,
    _usage: u32,
    format: u32,
    _pool: u32,
    to: Address,
) -> u32 {
    if format != NUMBERS_OF_16_BITS {
        return code(Err(unsupported("Direct3D 8: corners by numbers of 32 bits")));
    }
    code(new_buffer(&INDEX_BUFFER, size, to))
}

const BUFFER_ORDER: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetDevice",
    "SetPrivateData",
    "GetPrivateData",
    "FreePrivateData",
    "SetPriority",
    "GetPriority",
    "PreLoad",
    "GetType",
    "Lock",
    "Unlock",
    "GetDesc",
];

const VERTEX_BUFFER: Interface =
    Interface { name: "IDirect3DVertexBuffer8", order: BUFFER_ORDER, methods: buffer_methods };
const INDEX_BUFFER: Interface =
    Interface { name: "IDirect3DIndexBuffer8", order: BUFFER_ORDER, methods: buffer_methods };

fn buffer_methods() -> Vec<Export> {
    vec![
        export("QueryInterface", 12, buffer_query_interface as extern "stdcall" fn(_, _, _) -> _),
        export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
        export("Release", 4, release_buffer as extern "stdcall" fn(_) -> _),
        export("Lock", 20, lock_buffer as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("Unlock", 4, d3d::scene as extern "stdcall" fn(_) -> _),
    ]
}

/// `IDirect3DResource8`, `IDirect3DVertexBuffer8` and `IDirect3DIndexBuffer8`.
extern "stdcall" fn buffer_query_interface(buffer: u32, id: Address, to: Address) -> u32 {
    d3d::query_interface(buffer, id, to, &[0, 0x1B36_BB7B, 0x8AEE_EAC7, 0x0E68_9C9A])
}

extern "stdcall" fn release_buffer(buffer: u32) -> u32 {
    let left = d3d::release(buffer);
    let gone = if left == 0 { buffers().remove(&buffer) } else { None };
    if let Some(gone) = gone {
        free(gone.memory);
    }
    left
}

/// What was drawn already read its corners, so the memory is always free to be written.
extern "stdcall" fn lock_buffer(buffer: u32, start: u32, _size: u32, to: Address, _flags: u32) -> u32 {
    let place = buffers().get(&buffer).filter(|buffer| start < buffer.size).map(|buffer| buffer.memory + start);
    code(place.ok_or(INVALID_CALL).and_then(|place| Ok(to.write_u32(place)?)))
}

const TEXTURE: Interface = Interface {
    name: "IDirect3DTexture8",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetDevice",
        "SetPrivateData",
        "GetPrivateData",
        "FreePrivateData",
        "SetPriority",
        "GetPriority",
        "PreLoad",
        "GetType",
        "SetLOD",
        "GetLOD",
        "GetLevelCount",
        "GetLevelDesc",
        "GetSurfaceLevel",
        "LockRect",
        "UnlockRect",
        "AddDirtyRect",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, texture_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, d3d::texture_release as extern "stdcall" fn(_) -> _),
            export("GetDevice", 8, get_device as extern "stdcall" fn(_, _) -> _),
            export("SetPriority", 8, accept as extern "stdcall" fn(_, _) -> _),
            export("PreLoad", 4, d3d::scene as extern "stdcall" fn(_) -> _),
            export("GetType", 4, texture_type as extern "stdcall" fn(_) -> _),
            export("SetLOD", 8, accept as extern "stdcall" fn(_, _) -> _),
            export("GetLevelCount", 4, get_level_count as extern "stdcall" fn(_) -> _),
            export("GetLevelDesc", 12, get_level_description as extern "stdcall" fn(_, _, _) -> _),
            export("GetSurfaceLevel", 12, get_surface_level as extern "stdcall" fn(_, _, _) -> _),
            export("LockRect", 20, lock_level as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("UnlockRect", 8, unlock_level as extern "stdcall" fn(_, _) -> _),
            export("AddDirtyRect", 8, accept as extern "stdcall" fn(_, _) -> _),
        ]
    },
};

/// `IDirect3DResource8`, `IDirect3DBaseTexture8` and `IDirect3DTexture8`.
extern "stdcall" fn texture_query_interface(texture: u32, id: Address, to: Address) -> u32 {
    d3d::query_interface(texture, id, to, &[0, 0x1B36_BB7B, 0xB421_1CFA, 0xE4CD_D575])
}

/// Games have one device, so it is the one of every texture and surface.
extern "stdcall" fn get_device(_object: u32, to: Address) -> u32 {
    let device = devices().keys().next().copied();
    code(device.ok_or(INVALID_CALL).and_then(|device| {
        add_ref(device);
        Ok(to.write_u32(device)?)
    }))
}

/// `D3DRTYPE_TEXTURE`.
extern "stdcall" fn texture_type(_texture: u32) -> u32 {
    3
}

extern "stdcall" fn get_level_count(texture: u32) -> u32 {
    u32::try_from(d3d::surfaces_of(texture).len()).unwrap_or(0)
}

fn surface_at(texture: u32, level: u32) -> Result<u32, Failure> {
    d3d::surfaces_of(texture).get(level as usize).copied().ok_or(INVALID_CALL)
}

extern "stdcall" fn get_level_description(texture: u32, level: u32, to: Address) -> u32 {
    surface_at(texture, level).map_or_else(|failure| failure.0, |surface| get_description(surface, to))
}

extern "stdcall" fn get_surface_level(texture: u32, level: u32, to: Address) -> u32 {
    code(surface_at(texture, level).and_then(|surface| give_surface(surface, to)))
}

extern "stdcall" fn lock_level(texture: u32, level: u32, to: Address, area: Address, flags: u32) -> u32 {
    surface_at(texture, level).map_or_else(|failure| failure.0, |surface| lock(surface, to, area, flags))
}

extern "stdcall" fn unlock_level(texture: u32, level: u32) -> u32 {
    surface_at(texture, level).map_or_else(|failure| failure.0, |surface| unlock(surface))
}

const SURFACE: Interface = Interface {
    name: "IDirect3DSurface8",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetDevice",
        "SetPrivateData",
        "GetPrivateData",
        "FreePrivateData",
        "GetContainer",
        "GetDesc",
        "LockRect",
        "UnlockRect",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, surface_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, ddraw::surface_add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, ddraw::surface_release as extern "stdcall" fn(_) -> _),
            export("GetDevice", 8, get_device as extern "stdcall" fn(_, _) -> _),
            export("GetContainer", 12, get_container as extern "stdcall" fn(_, _, _) -> _),
            export("GetDesc", 8, get_description as extern "stdcall" fn(_, _) -> _),
            export("LockRect", 16, lock as extern "stdcall" fn(_, _, _, _) -> _),
            export("UnlockRect", 4, unlock as extern "stdcall" fn(_) -> _),
        ]
    },
};

extern "stdcall" fn surface_query_interface(surface: u32, id: Address, to: Address) -> u32 {
    const SURFACE8: u32 = 0xB96E_EBCA;
    match id.read_u32() {
        Ok(0 | SURFACE8) => code(give_surface(surface, to)),
        _ => crate::api::com::query_interface(surface, id, to),
    }
}

/// What a surface belongs to: its texture or, for the others, the device.
extern "stdcall" fn get_container(surface: u32, id: Address, to: Address) -> u32 {
    if let Some(texture) = d3d::texture_with(surface) {
        return texture_query_interface(texture, id, to);
    }
    let device = devices().keys().next().copied();
    device.map_or(INVALID_CALL.0, |device| device_query_interface(device, id, to))
}

/// `D3DSURFACE_DESC`.
fn describe(surface: &Surface) -> [u32; 8] {
    const SURFACE: u32 = 1;
    const MANAGED: u32 = 1;
    let format = if surface.is_for_depth() { DEPTH_FORMAT } else { number_of(surface.format) };
    let pool = if surface.is_in_memory() {
        IN_MEMORY
    } else if surface.is_texture() {
        MANAGED
    } else {
        0
    };
    [format, SURFACE, 0, pool, surface.pitch * surface.height, 0, surface.width, surface.height]
}

extern "stdcall" fn get_description(surface: u32, to: Address) -> u32 {
    code(ddraw::with_surface(surface, |surface| Ok(to.write_numbers(&describe(surface))?)))
}

/// Gives the bytes from a row to the next one, and where the first one is: `D3DLOCKED_RECT`.
extern "stdcall" fn lock(surface: u32, to: Address, area: Address, flags: u32) -> u32 {
    const ONLY_TO_READ: u32 = 0x10;
    code(ddraw::with_surface(surface, |surface| {
        let area = if area == Address(0) {
            surface.whole()
        } else {
            surface.area(area.read_numbers::<4>()?.map(u32::cast_signed)).ok_or(INVALID_CALL)?
        };
        if surface.is_locked {
            return Err(INVALID_CALL);
        }
        to.write_numbers(&[surface.pitch, surface.address(area.x, area.y)?.0])?;
        if flags & ONLY_TO_READ == 0 {
            surface.is_locked = true;
            surface.version = new_version();
        }
        Ok(())
    }))
}

extern "stdcall" fn unlock(surface: u32) -> u32 {
    code(ddraw::with_surface(surface, |surface| {
        if std::mem::take(&mut surface.is_locked) {
            surface.version = new_version();
        }
        Ok(())
    }))
}
