//! `opengl32.dll`: OpenGL 1.1, drawn in software. What the game chooses and the shapes that it gives are in
//! `wintux_core::opengl`; here they come from its memory, and are painted on the screen as the ones of Direct3D.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use wintux_core::opengl::{Array, Batch, Context, Layout, Part};
use wintux_core::pixels::Format;
use wintux_core::raster::Limits;
use wintux_core::text;

use crate::api::com::{Failure, unsupported};
use crate::api::error::{TRUE, success};
use crate::api::{Error, Export, ddraw, export, gdi32};
use crate::display::{Area, Mode, new_version};
use crate::guest::{Address, BadAddress};
use crate::scene::Drawing;
use crate::{clock, state, window};

const INVALID_VALUE: u32 = 0x0501;
const OUT_OF_MEMORY: u32 = 0x0505;

macro_rules! functions {
    ($($name:literal $bytes:literal $function:ident($($argument:tt),*) $(-> $result:tt)?;)*) => {
        vec![$(export($name, $bytes, $function as extern "stdcall" fn($($argument),*) $(-> $result)?)),*]
    };
}

pub fn exports() -> Vec<Export> {
    let mut all = functions! {
        "glAlphaFunc" 8 alpha_func(_, _);
        "glArrayElement" 4 array_element(_);
        "glBegin" 4 begin(_);
        "glBindTexture" 8 bind_texture(_, _);
        "glBlendFunc" 8 blend_func(_, _);
        "glClear" 4 clear(_);
        "glClearColor" 16 clear_color(_, _, _, _);
        "glClearDepth" 8 clear_depth(_);
        "glClearStencil" 4 ignore(_);
        "glColor3f" 12 color3f(_, _, _);
        "glColor3fv" 4 color3fv(_);
        "glColor3ub" 12 color3ub(_, _, _);
        "glColor3ubv" 4 color3ubv(_);
        "glColor4f" 16 color4f(_, _, _, _);
        "glColor4fv" 4 color4fv(_);
        "glColor4ub" 16 color4ub(_, _, _, _);
        "glColor4ubv" 4 color4ubv(_);
        "glColorPointer" 16 color_pointer(_, _, _, _);
        "glCullFace" 4 cull_face(_);
        "glDeleteTextures" 8 delete_textures(_, _);
        "glDepthFunc" 4 depth_func(_);
        "glDepthMask" 4 depth_mask(_);
        "glDepthRange" 16 depth_range(_, _);
        "glDisable" 4 disable(_);
        "glDisableClientState" 4 disable_client_state(_);
        "glDrawArrays" 12 draw_arrays(_, _, _);
        "glDrawBuffer" 4 draw_buffer(_);
        "glDrawElements" 16 draw_elements(_, _, _, _);
        "glEnable" 4 enable(_);
        "glEnableClientState" 4 enable_client_state(_);
        "glEnd" 0 end();
        "glFinish" 0 finish();
        "glFlush" 0 finish();
        "glFogf" 8 fogf(_, _);
        "glFogfv" 8 fogfv(_, _);
        "glFogi" 8 fogi(_, _);
        "glFrontFace" 4 front_face(_);
        "glFrustum" 48 frustum(_, _, _, _, _, _);
        "glGenTextures" 8 gen_textures(_, _);
        "glGetBooleanv" 8 get_booleans(_, _);
        "glGetDoublev" 8 get_doubles(_, _);
        "glGetError" 0 get_error() -> _;
        "glGetFloatv" 8 get_floats(_, _);
        "glGetIntegerv" 8 get_integers(_, _);
        "glGetString" 4 get_string(_) -> _;
        "glHint" 8 ignore2(_, _);
        "glIsEnabled" 4 is_enabled(_) -> _;
        "glIsTexture" 4 is_texture(_) -> _;
        "glLineWidth" 4 ignore(_);
        "glLoadIdentity" 0 load_identity();
        "glLoadMatrixf" 4 load_matrix(_);
        "glMatrixMode" 4 matrix_mode(_);
        "glMultMatrixf" 4 mult_matrix(_);
        "glNormalPointer" 12 normal_pointer(_, _, _);
        "glOrtho" 48 ortho(_, _, _, _, _, _);
        "glPixelStoref" 8 pixel_store_f(_, _);
        "glPixelStorei" 8 pixel_store(_, _);
        "glPointSize" 4 ignore(_);
        "glPolygonMode" 8 polygon_mode(_, _);
        "glPolygonOffset" 8 polygon_offset(_, _);
        "glPopAttrib" 0 pop_attrib();
        "glPopMatrix" 0 pop_matrix();
        "glPushAttrib" 4 push_attrib(_);
        "glPushMatrix" 0 push_matrix();
        "glReadBuffer" 4 ignore(_);
        "glReadPixels" 28 read_pixels(_, _, _, _, _, _, _);
        "glRotatef" 16 rotate(_, _, _, _);
        "glScalef" 12 scale(_, _, _);
        "glScissor" 16 scissor(_, _, _, _);
        "glShadeModel" 4 shade_model(_);
        "glTexCoord2f" 8 tex_coord(_, _);
        "glTexCoord2fv" 4 tex_coord_from(_);
        "glTexCoordPointer" 16 tex_coord_pointer(_, _, _, _);
        "glTexEnvf" 12 tex_env_f(_, _, _);
        "glTexEnvfv" 12 tex_env_fv(_, _, _);
        "glTexEnvi" 12 tex_env_i(_, _, _);
        "glTexImage2D" 36 tex_image(_, _, _, _, _, _, _, _, _);
        "glTexParameterf" 12 tex_parameter_f(_, _, _);
        "glTexParameterfv" 12 tex_parameter_fv(_, _, _);
        "glTexParameteri" 12 tex_parameter_i(_, _, _);
        "glTexSubImage2D" 36 tex_sub_image(_, _, _, _, _, _, _, _, _);
        "glTranslatef" 12 translate(_, _, _);
        "glVertex2f" 8 vertex2(_, _);
        "glVertex2fv" 4 vertex2_from(_);
        "glVertex2i" 8 vertex2_whole(_, _);
        "glVertex3f" 12 vertex3(_, _, _);
        "glVertex3fv" 4 vertex3_from(_);
        "glVertexPointer" 16 vertex_pointer(_, _, _, _);
        "glViewport" 16 viewport(_, _, _, _);
    };
    all.extend(functions! {
        "wglChoosePixelFormat" 8 choose_pixel_format(_, _) -> _;
        "wglCreateContext" 4 create_context(_) -> _;
        "wglDeleteContext" 4 delete_context(_) -> _;
        "wglDescribePixelFormat" 16 describe_pixel_format(_, _, _, _) -> _;
        "wglGetCurrentContext" 0 get_current_context() -> _;
        "wglGetCurrentDC" 0 get_current_dc() -> _;
        "wglGetPixelFormat" 4 get_pixel_format(_) -> _;
        "wglGetProcAddress" 4 get_proc_address(_) -> _;
        "wglMakeCurrent" 8 make_current(_, _) -> _;
        "wglSetPixelFormat" 12 set_pixel_format(_, _, _) -> _;
        "wglShareLists" 8 share_lists(_, _) -> _;
        "wglSwapBuffers" 4 swap_buffers(_) -> _;
        "wglSwapIntervalEXT" 4 swap_interval(_) -> _;
    });
    all
}

/// Whether OpenGL 1.1 has a function with this name: one that we do not have ends the program only when it is called,
/// because games take the addresses of all of them. The ones of extensions have the name of who made them at the end.
pub fn is_known(name: &str) -> bool {
    const MAKERS: [&str; 8] = ["ARB", "EXT", "SGIS", "SGI", "NV", "NVIDIA", "WIN", "3DFX"];
    let rest = name.strip_prefix("wgl").or_else(|| name.strip_prefix("gl"));
    rest.is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_uppercase()))
        && !MAKERS.iter().any(|maker| name.ends_with(maker))
}

#[derive(Default)]
struct Kept {
    contexts: BTreeMap<u32, Context>,
    current: u32,
    /// The context of GDI that the game gave with it.
    drawn_on: u32,
    /// The surface on the screen, the one that waits to be shown, and whether the game draws on the first one.
    front: u32,
    back: u32,
    draws_on_front: bool,
    /// Pictures are shown without waiting for the screen.
    is_in_a_hurry: bool,
}

fn kept() -> MutexGuard<'static, Kept> {
    static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Uses the current context. Without one, nothing happens, as in Windows.
fn with<T: Default>(action: impl FnOnce(&mut Context) -> T) -> T {
    let mut kept = kept();
    let current = kept.current;
    kept.contexts.get_mut(&current).map(action).unwrap_or_default()
}

/// The same, with something that comes from the memory of the game.
fn with_read<T>(read: Result<T, BadAddress>, action: impl FnOnce(&mut Context, T)) {
    with(|context| match read {
        Ok(value) => action(context, value),
        Err(BadAddress) => context.fail(INVALID_VALUE),
    });
}

fn read_reals<const COUNT: usize>(from: Address) -> Result<[f32; COUNT], BadAddress> {
    Ok(from.read_numbers::<COUNT>()?.map(f32::from_bits))
}

/// Gives what is ready to the scene, which paints it before anyone sees the surface.
fn paint(kept: &mut Kept) {
    let target = if kept.draws_on_front { kept.front } else { kept.back };
    let depths = state::get().display_to_draw().surfaces.get(&kept.back).and_then(|back| back.depth);
    let Some(context) = kept.contexts.get_mut(&kept.current) else { return };
    context.take_unknown().iter().for_each(|unknown| _ = unsupported(unknown));
    let mut display = state::get().display_to_draw();
    let display = &mut *display;
    if let Some(target) = display.surfaces.get_mut(&target) {
        target.version = new_version();
    }
    for Batch { kind, corners, texture, style, part } in context.take() {
        let Some(area) = area_of(part) else { continue };
        let limits = Limits { x: area.x..area.x + area.width, y: area.y..area.y + area.height };
        let drawing = Drawing { target, depths, limits, kind, corners, texture, style };
        display.scene.add(drawing, &display.surfaces);
    }
}

fn area_of(part: Part) -> Option<Area> {
    let [x, y, width, height] = part.map(|side| u32::try_from(side).unwrap_or(0));
    (width > 0 && height > 0).then_some(Area { x, y, width, height })
}

/// There is one kind of surface: 32 bits, two pictures, and 16 bits of depth.
const PIXEL_FORMAT: i32 = 1;

pub extern "stdcall" fn choose_pixel_format(_context: u32, _wanted: Address) -> i32 {
    PIXEL_FORMAT
}

pub extern "stdcall" fn get_pixel_format(_context: u32) -> i32 {
    PIXEL_FORMAT
}

pub extern "stdcall" fn set_pixel_format(_context: u32, format: i32, _wanted: Address) -> i32 {
    success(if format == PIXEL_FORMAT { Ok(()) } else { Err(Error::INVALID_PARAMETER) })
}

/// `PIXELFORMATDESCRIPTOR`. Returns how many there are.
pub extern "stdcall" fn describe_pixel_format(_context: u32, format: i32, size: u32, to: Address) -> i32 {
    const SIZE: usize = 40;
    const WINDOW_OPENGL_AND_TWO_PICTURES: u8 = 0x04 | 0x20 | 0x01;
    if to == Address(0) {
        return PIXEL_FORMAT;
    }
    let mut description = [0; SIZE];
    (description[0], description[2], description[4]) = (40, 1, WINDOW_OPENGL_AND_TWO_PICTURES);
    // The bits of the colors, each part with where it starts, and the bits of the depth.
    description[9..18].copy_from_slice(&[32, 8, 16, 8, 8, 8, 0, 0, 0]);
    description[23] = 16;
    let is_good = format == PIXEL_FORMAT && size as usize >= SIZE;
    let result = if is_good { to.write(&description).map_err(Error::from) } else { Err(Error::INVALID_PARAMETER) };
    if success(result) == TRUE { PIXEL_FORMAT } else { 0 }
}

extern "stdcall" fn create_context(_drawn_on: u32) -> u32 {
    const FIRST: u32 = 0x0004_0001;
    let mut kept = kept();
    let context = kept.contexts.last_key_value().map_or(FIRST, |(last, _)| last + 1);
    // It has the size of the window when it is first used.
    kept.contexts.insert(context, Context::new(0, 0));
    context
}

extern "stdcall" fn delete_context(context: u32) -> i32 {
    let mut kept = kept();
    if kept.current == context {
        paint(&mut kept);
        kept.current = 0;
    }
    success(kept.contexts.remove(&context).map(|_| ()).ok_or(Error::INVALID_HANDLE))
}

extern "stdcall" fn get_current_context() -> u32 {
    kept().current
}

extern "stdcall" fn get_current_dc() -> u32 {
    let kept = kept();
    if kept.current == 0 { 0 } else { kept.drawn_on }
}

/// Every context has its own textures.
extern "stdcall" fn share_lists(_from: u32, _to: u32) -> i32 {
    unsupported("OpenGL: two contexts with the same textures");
    0
}

extern "stdcall" fn make_current(drawn_on: u32, context: u32) -> i32 {
    {
        let mut kept = kept();
        paint(&mut kept);
        if context == 0 {
            kept.current = 0;
            return TRUE;
        }
        if !kept.contexts.contains_key(&context) {
            return success(Err(Error::INVALID_HANDLE));
        }
    }
    let window = gdi32::window_of(drawn_on).unwrap_or_else(|| state::get().display().window);
    success(open_screen(window).map_err(|_| Error::NOT_ENOUGH_MEMORY).map(|(width, height)| {
        let mut kept = kept();
        (kept.current, kept.drawn_on) = (context, drawn_on);
        if let Some(context) = kept.contexts.get_mut(&context) {
            if context.size() == [0, 0] {
                *context = Context::new(width, height);
            } else {
                context.resize(width, height);
            }
        }
    }))
}

/// Makes the surfaces of the screen with the size of the window, unless they are already there.
fn open_screen(window: u32) -> Result<(i32, i32), Failure> {
    const MOST: i32 = 4096;
    let size = state::get().windows().get(window).map(|window| (window.width, window.height));
    let now = state::get().display().mode;
    let (width, height) = size
        .filter(|&(width, height)| width > 0 && height > 0)
        .unwrap_or((now.width.cast_signed(), now.height.cast_signed()));
    let (width, height) = (width.min(MOST), height.min(MOST));
    let mode = Mode { width: width.cast_unsigned(), height: height.cast_unsigned(), format: Format::Rgb8888 };
    let old = kept().front;
    let is_there = state::get()
        .display()
        .surfaces
        .get(&old)
        .is_some_and(|surface| (surface.width, surface.height) == (mode.width, mode.height));
    if old != 0 && is_there {
        return Ok((width, height));
    }
    if old != 0 {
        kept().front = 0;
        ddraw::surface_release(old);
    }
    state::get().display().window = window;
    ddraw::change_mode(mode);
    let (front, back) = ddraw::new_own_screen(mode)?;
    window::open();
    let mut kept = kept();
    (kept.front, kept.back, kept.draws_on_front) = (front, back, false);
    Ok((width, height))
}

pub extern "stdcall" fn swap_buffers(_context: u32) -> i32 {
    let (front, waits) = {
        let mut kept = kept();
        paint(&mut kept);
        (kept.front, !kept.is_in_a_hurry)
    };
    if waits {
        clock::wait_for_screen();
    }
    success(state::get().display().flip(front).ok_or(Error::INVALID_HANDLE))
}

/// `WGL_EXT_swap_control`: how many times the screen is drawn before each picture is shown.
extern "stdcall" fn swap_interval(times: i32) -> i32 {
    kept().is_in_a_hurry = times == 0;
    TRUE
}

/// The functions of the extensions, of which there is one.
extern "stdcall" fn get_proc_address(name: Address) -> u32 {
    const LONGEST: u32 = 128;
    let name = name.read_text(LONGEST).ok().flatten().map(|name| text::decode(&name)).unwrap_or_default();
    if name == "wglSwapIntervalEXT" {
        let mut modules = state::get().modules();
        let function = wintux_core::pe::Function::Name(name);
        return modules.handle("opengl32.dll").and_then(|dll| modules.function(dll, &function)?).unwrap_or(0);
    }
    state::get().report.add_not_found(format!("OpenGL: the extension {name}"));
    0
}

/// `glGetString`: who made it, its name, its version and its extensions.
extern "stdcall" fn get_string(what: u32) -> u32 {
    static TEXTS: Mutex<BTreeMap<u32, u32>> = Mutex::new(BTreeMap::new());
    let text: &[u8] = match what {
        0x1F00 => b"WinTux Layer\0",
        0x1F01 => b"Software\0",
        0x1F02 => b"1.1.0\0",
        0x1F03 => b"WGL_EXT_swap_control \0",
        _ => {
            with(|context| context.fail(0x0500));
            return 0;
        }
    };
    let mut texts = TEXTS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(&address) = texts.get(&what) {
        return address;
    }
    let size = u32::try_from(text.len()).unwrap_or(0);
    let Ok(address) = state::get().heaps().take(size) else { return 0 };
    if Address(address).write(text).is_err() {
        return 0;
    }
    texts.insert(what, address);
    address
}

extern "stdcall" fn get_error() -> u32 {
    with(Context::take_error)
}

extern "stdcall" fn ignore(_: u32) {}

extern "stdcall" fn ignore2(_: u32, _: u32) {}

extern "stdcall" fn finish() {
    paint(&mut kept());
}

/// The picture that is on the screen, or the one that waits.
extern "stdcall" fn draw_buffer(which: u32) {
    const FRONT: [u32; 4] = [0x0400, 0x0402, 0x0404, 0x0408];
    let mut kept = kept();
    paint(&mut kept);
    kept.draws_on_front = FRONT.contains(&which);
}

extern "stdcall" fn clear(bits: u32) {
    let mut kept = kept();
    let kept = &mut *kept;
    paint(kept);
    let target = if kept.draws_on_front { kept.front } else { kept.back };
    let Some(context) = kept.contexts.get_mut(&kept.current) else { return };
    let clear = context.clear(bits);
    let Some(area) = area_of(clear.part) else { return };
    let display = state::get().display();
    let fill = |surface: Option<u32>, value: Option<u32>| match (surface, value) {
        (Some(surface), Some(value)) => {
            display.surfaces.get(&surface).map_or(Ok(()), |surface| surface.fill(area, value))
        }
        _ => Ok(()),
    };
    let depths = display.surfaces.get(&kept.back).and_then(|back| back.depth);
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "it is from 0 to 1")]
    let depth = clear.depth.map(|depth| (depth * 65535.0) as u32);
    if fill(Some(target), clear.color).and_then(|()| fill(depths, depth)).is_err() {
        context.fail(OUT_OF_MEMORY);
    }
}

extern "stdcall" fn read_pixels(x: i32, y: i32, width: i32, height: i32, format: u32, kind: u32, to: Address) {
    let mut kept = kept();
    let kept = &mut *kept;
    paint(kept);
    let target = if kept.draws_on_front { kept.front } else { kept.back };
    let Some(context) = kept.contexts.get_mut(&kept.current) else { return };
    let (Ok(wide), Ok(high)) = (u32::try_from(width), u32::try_from(height)) else {
        return context.fail(INVALID_VALUE);
    };
    let Some(layout) = context.layout((wide, high), (format, kind), false) else { return };
    let read = || {
        let display = state::get().display();
        let surface = display.surfaces.get(&target).ok_or(BadAddress)?;
        let colors = surface.read(surface.whole())?;
        // From the bottom to the top. What is out of the surface is black.
        let point = |row: i32, column: i32| {
            let (row, column) = (u32::try_from(context.size()[1] - 1 - row).ok()?, u32::try_from(column).ok()?);
            let start = (row * surface.width + column) as usize * 4;
            let bytes = colors.get(start..start + 4).filter(|_| column < surface.width)?;
            Some(u32::from_le_bytes(bytes.try_into().ok()?))
        };
        let points = (y..y + height).flat_map(|row| (x..x + width).map(move |column| (row, column)));
        let points = layout.points.write(points.map(|(row, column)| point(row, column).unwrap_or(0)));
        let mut bytes = vec![0; layout.size()];
        let to = to.after(u32::try_from(layout.start).map_err(|_| BadAddress)?)?;
        to.read(&mut bytes)?;
        layout.fill(&mut bytes, &points);
        to.write(&bytes)
    };
    if read().is_err() {
        context.fail(INVALID_VALUE);
    }
}

extern "stdcall" fn enable(what: u32) {
    with(|context| context.turn(what, true));
}

extern "stdcall" fn disable(what: u32) {
    with(|context| context.turn(what, false));
}

extern "stdcall" fn is_enabled(what: u32) -> u32 {
    with(|context| context.is_on(what)).into()
}

extern "stdcall" fn alpha_func(function: u32, reference: f32) {
    with(|context| context.choose_opaque(function, reference));
}

extern "stdcall" fn blend_func(source: u32, target: u32) {
    with(|context| context.choose_blend(source, target));
}

extern "stdcall" fn depth_func(function: u32) {
    with(|context| context.choose_depth(function));
}

extern "stdcall" fn depth_mask(writes: u8) {
    with(|context| context.write_depth(writes != 0));
}

#[expect(clippy::cast_possible_truncation, reason = "it is from 0 to 1")]
extern "stdcall" fn depth_range(nearest: f64, farthest: f64) {
    with(|context| context.choose_depths(nearest as f32, farthest as f32));
}

#[expect(clippy::cast_possible_truncation, reason = "it is from 0 to 1")]
extern "stdcall" fn clear_depth(depth: f64) {
    with(|context| context.choose_clear_depth(depth as f32));
}

extern "stdcall" fn clear_color(red: f32, green: f32, blue: f32, opacity: f32) {
    with(|context| context.choose_clear_color([red, green, blue, opacity]));
}

extern "stdcall" fn cull_face(face: u32) {
    with(|context| context.choose_hidden(face));
}

extern "stdcall" fn front_face(turn: u32) {
    with(|context| context.choose_front(turn));
}

extern "stdcall" fn shade_model(kind: u32) {
    with(|context| context.choose_shade(kind));
}

extern "stdcall" fn polygon_mode(_face: u32, kind: u32) {
    with(|context| context.choose_polygon(kind));
}

extern "stdcall" fn polygon_offset(factor: f32, units: f32) {
    with(|context| context.choose_offset(factor, units));
}

extern "stdcall" fn viewport(x: i32, y: i32, width: i32, height: i32) {
    with(|context| context.choose_viewport([x, y, width, height]));
}

extern "stdcall" fn scissor(x: i32, y: i32, width: i32, height: i32) {
    with(|context| context.choose_scissor([x, y, width, height]));
}

extern "stdcall" fn fogf(what: u32, value: f32) {
    with(|context| context.choose_fog(what, [value, 0.0, 0.0, 0.0]));
}

#[expect(clippy::cast_precision_loss, reason = "the numbers of the kinds are small")]
extern "stdcall" fn fogi(what: u32, value: i32) {
    fogf(what, value as f32);
}

/// Only the colors have four numbers.
fn read_values(what: u32, color: u32, from: Address) -> Result<[f32; 4], BadAddress> {
    if what == color { read_reals(from) } else { Ok([f32::from_bits(from.read_u32()?), 0.0, 0.0, 0.0]) }
}

extern "stdcall" fn fogfv(what: u32, from: Address) {
    const COLOR: u32 = 0x0B66;
    with_read(read_values(what, COLOR, from), |context, values| context.choose_fog(what, values));
}

extern "stdcall" fn tex_env_f(_target: u32, what: u32, value: f32) {
    with(|context| context.choose_environment(what, [value, 0.0, 0.0, 0.0]));
}

#[expect(clippy::cast_precision_loss, reason = "the numbers of the kinds are small")]
extern "stdcall" fn tex_env_i(target: u32, what: u32, value: i32) {
    tex_env_f(target, what, value as f32);
}

extern "stdcall" fn tex_env_fv(_target: u32, what: u32, from: Address) {
    const COLOR: u32 = 0x2201;
    with_read(read_values(what, COLOR, from), |context, values| context.choose_environment(what, values));
}

extern "stdcall" fn push_attrib(_which: u32) {
    with(Context::push_choices);
}

extern "stdcall" fn pop_attrib() {
    with(Context::pop_choices);
}

extern "stdcall" fn matrix_mode(mode: u32) {
    with(|context| context.choose_matrix(mode));
}

extern "stdcall" fn load_identity() {
    with(|context| context.load_matrix(wintux_core::matrix::IDENTITY));
}

extern "stdcall" fn load_matrix(from: Address) {
    with_read(read_reals(from), Context::load_matrix);
}

extern "stdcall" fn mult_matrix(from: Address) {
    with_read(read_reals(from), |context, matrix| context.multiply_matrix(&matrix));
}

extern "stdcall" fn push_matrix() {
    with(Context::push_matrix);
}

extern "stdcall" fn pop_matrix() {
    with(Context::pop_matrix);
}

extern "stdcall" fn translate(x: f32, y: f32, z: f32) {
    with(|context| context.translate([x, y, z]));
}

extern "stdcall" fn scale(x: f32, y: f32, z: f32) {
    with(|context| context.scale([x, y, z]));
}

extern "stdcall" fn rotate(angle: f32, x: f32, y: f32, z: f32) {
    with(|context| context.rotate(angle, [x, y, z]));
}

extern "stdcall" fn ortho(left: f64, right: f64, bottom: f64, top: f64, near: f64, far: f64) {
    with(|context| context.see_box([left, right, bottom, top, near, far]));
}

extern "stdcall" fn frustum(left: f64, right: f64, bottom: f64, top: f64, near: f64, far: f64) {
    with(|context| context.see_deep([left, right, bottom, top, near, far]));
}

extern "stdcall" fn gen_textures(count: i32, to: Address) {
    const MOST: u32 = 0x1_0000;
    let count = u32::try_from(count).unwrap_or(0).min(MOST);
    with(|context| {
        let textures = context.new_textures(count);
        if to.write_numbers(&textures).is_err() {
            context.fail(INVALID_VALUE);
        }
    });
}

extern "stdcall" fn delete_textures(count: i32, from: Address) {
    const MOST: u32 = 0x1_0000;
    for index in 0..u32::try_from(count).unwrap_or(0).min(MOST) {
        with_read(from.after(index * 4).and_then(Address::read_u32), Context::delete_texture);
    }
}

extern "stdcall" fn bind_texture(_target: u32, texture: u32) {
    with(|context| context.bind_texture(texture));
}

extern "stdcall" fn is_texture(texture: u32) -> u32 {
    with(|context| context.is_texture(texture)).into()
}

extern "stdcall" fn tex_parameter_i(_target: u32, what: u32, value: u32) {
    with(|context| context.choose_texture(what, value));
}

#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "`as` keeps it in range")]
extern "stdcall" fn tex_parameter_f(target: u32, what: u32, value: f32) {
    tex_parameter_i(target, what, value as u32);
}

extern "stdcall" fn tex_parameter_fv(target: u32, what: u32, from: Address) {
    if let Ok(value) = from.read_u32() {
        tex_parameter_f(target, what, f32::from_bits(value));
    }
}

extern "stdcall" fn pixel_store(what: u32, value: u32) {
    with(|context| context.choose_store(what, value));
}

#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "`as` keeps it in range")]
extern "stdcall" fn pixel_store_f(what: u32, value: f32) {
    pixel_store(what, value as u32);
}

fn read_picture(layout: &Layout, from: Address) -> Result<Vec<u8>, BadAddress> {
    let mut bytes = vec![0; layout.size()];
    from.after(u32::try_from(layout.start).map_err(|_| BadAddress)?)?.read(&mut bytes)?;
    Ok(bytes)
}

/// Only the largest level is used: the smaller ones are the same picture.
extern "stdcall" fn tex_image(
    _target: u32,
    level: i32,
    internal: u32,
    width: u32,
    height: u32,
    border: i32,
    format: u32,
    kind: u32,
    from: Address,
) {
    if level != 0 {
        return;
    }
    with(|context| {
        if border != 0 {
            return context.fail(INVALID_VALUE);
        }
        let Some(layout) = context.layout((width, height), (format, kind), true) else { return };
        if from == Address(0) {
            return context.give_picture(internal, &layout, None);
        }
        match read_picture(&layout, from) {
            Ok(bytes) => context.give_picture(internal, &layout, Some(&bytes)),
            Err(BadAddress) => context.fail(INVALID_VALUE),
        }
    });
}

extern "stdcall" fn tex_sub_image(
    _target: u32,
    level: i32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    format: u32,
    kind: u32,
    from: Address,
) {
    if level != 0 {
        return;
    }
    with(|context| {
        let Some(layout) = context.layout((width, height), (format, kind), true) else { return };
        match read_picture(&layout, from) {
            Ok(bytes) => context.give_part((x, y), &layout, &bytes),
            Err(BadAddress) => context.fail(INVALID_VALUE),
        }
    });
}

fn parts<const COUNT: usize>(bytes: [u8; COUNT]) -> [f32; COUNT] {
    bytes.map(|byte| f32::from(byte) / 255.0)
}

fn choose_color([red, green, blue]: [f32; 3]) {
    with(|context| context.choose_color([red, green, blue, 1.0]));
}

extern "stdcall" fn color3f(red: f32, green: f32, blue: f32) {
    choose_color([red, green, blue]);
}

extern "stdcall" fn color3fv(from: Address) {
    with_read(read_reals(from), |context, [red, green, blue]| context.choose_color([red, green, blue, 1.0]));
}

extern "stdcall" fn color3ub(red: u8, green: u8, blue: u8) {
    choose_color(parts([red, green, blue]));
}

extern "stdcall" fn color3ubv(from: Address) {
    let mut bytes = [0; 3];
    with_read(from.read(&mut bytes), |context, ()| {
        let [red, green, blue] = parts(bytes);
        context.choose_color([red, green, blue, 1.0]);
    });
}

extern "stdcall" fn color4f(red: f32, green: f32, blue: f32, opacity: f32) {
    with(|context| context.choose_color([red, green, blue, opacity]));
}

extern "stdcall" fn color4fv(from: Address) {
    with_read(read_reals(from), Context::choose_color);
}

extern "stdcall" fn color4ub(red: u8, green: u8, blue: u8, opacity: u8) {
    with(|context| context.choose_color(parts([red, green, blue, opacity])));
}

extern "stdcall" fn color4ubv(from: Address) {
    with_read(from.read_u32(), |context, color| context.choose_color(parts(color.to_le_bytes())));
}

extern "stdcall" fn tex_coord(u: f32, v: f32) {
    with(|context| context.choose_place(u, v));
}

extern "stdcall" fn tex_coord_from(from: Address) {
    with_read(read_reals(from), |context, [u, v]| context.choose_place(u, v));
}

extern "stdcall" fn begin(shape: u32) {
    with(|context| context.begin(shape));
}

extern "stdcall" fn end() {
    end_shape(|_| ());
}

/// Ends what the action draws. Many corners are given to the scene, so that they do not fill the memory.
fn end_shape(action: impl FnOnce(&mut Context)) {
    const MANY: usize = 0x8000;
    let mut kept = kept();
    let current = kept.current;
    let Some(context) = kept.contexts.get_mut(&current) else { return };
    action(context);
    context.end();
    if context.waiting() > MANY {
        paint(&mut kept);
    }
}

extern "stdcall" fn vertex2(x: f32, y: f32) {
    with(|context| context.corner([x, y, 0.0]));
}

#[expect(clippy::cast_precision_loss, reason = "they are places on a screen")]
extern "stdcall" fn vertex2_whole(x: i32, y: i32) {
    vertex2(x as f32, y as f32);
}

extern "stdcall" fn vertex2_from(from: Address) {
    with_read(read_reals(from), |context, [x, y]| context.corner([x, y, 0.0]));
}

extern "stdcall" fn vertex3(x: f32, y: f32, z: f32) {
    with(|context| context.corner([x, y, z]));
}

extern "stdcall" fn vertex3_from(from: Address) {
    with_read(read_reals(from), Context::corner);
}

/// The places of the arrays of the game.
const CORNERS: usize = 0;
const COLORS: usize = 1;
const PLACES: usize = 2;

fn turn_array(which: u32, is_on: bool) {
    const VERTEX_ARRAY: u32 = 0x8074;
    const COLOR_ARRAY: u32 = 0x8076;
    const TEXTURE_ARRAY: u32 = 0x8078;
    const NORMAL_ARRAY: u32 = 0x8075;
    let place = match which {
        VERTEX_ARRAY => CORNERS,
        COLOR_ARRAY => COLORS,
        TEXTURE_ARRAY => PLACES,
        NORMAL_ARRAY => return,
        _ => {
            if is_on {
                unsupported(&format!("OpenGL: the array {which:#x}"));
            }
            return;
        }
    };
    with(|context| context.arrays[place].is_on = is_on);
}

extern "stdcall" fn enable_client_state(which: u32) {
    turn_array(which, true);
}

extern "stdcall" fn disable_client_state(which: u32) {
    turn_array(which, false);
}

fn choose_array(place: usize, count: u32, kind: u32, step: u32, from: u32) {
    with(|context| {
        if !(1..=4).contains(&count) {
            return context.fail(INVALID_VALUE);
        }
        let mut array = Array { is_on: context.arrays[place].is_on, count, kind, step, from };
        if step == 0 {
            array.step = count * array.number_size();
        }
        context.arrays[place] = array;
    });
}

extern "stdcall" fn vertex_pointer(count: u32, kind: u32, step: u32, from: u32) {
    choose_array(CORNERS, count, kind, step, from);
}

extern "stdcall" fn color_pointer(count: u32, kind: u32, step: u32, from: u32) {
    choose_array(COLORS, count, kind, step, from);
}

/// The side that each corner is turned to matters only to lights.
extern "stdcall" fn normal_pointer(_kind: u32, _step: u32, _from: u32) {}

extern "stdcall" fn tex_coord_pointer(count: u32, kind: u32, step: u32, from: u32) {
    choose_array(PLACES, count, kind, step, from);
}

/// Gives the corner that has this number in the arrays.
fn give_corner(context: &mut Context, index: u32) -> Result<(), BadAddress> {
    let [corners, colors, places] = context.arrays;
    let read = |array: &Array, is_color: bool| {
        let mut bytes = [0; 32];
        let bytes = &mut bytes[..(array.count * array.number_size()) as usize];
        let distance = index.checked_mul(array.step).ok_or(BadAddress)?;
        Address(array.from).after(distance)?.read(bytes)?;
        Ok::<_, BadAddress>(array.read(bytes, is_color))
    };
    if colors.is_on {
        context.choose_color(read(&colors, true)?);
    }
    if places.is_on {
        let [u, v, ..] = read(&places, false)?;
        context.choose_place(u, v);
    }
    if corners.is_on {
        let [x, y, z, _] = read(&corners, false)?;
        context.corner([x, y, z]);
    }
    Ok(())
}

extern "stdcall" fn array_element(index: u32) {
    with(|context| {
        if give_corner(context, index).is_err() {
            context.fail(INVALID_VALUE);
        }
    });
}

/// More than any game of the time draws at once.
const MOST_CORNERS: u32 = 0x10_0000;

fn draw_corners(shape: u32, mut indexes: impl Iterator<Item = u32>) {
    end_shape(|context| {
        context.begin(shape);
        if indexes.try_for_each(|index| give_corner(context, index)).is_err() {
            context.fail(INVALID_VALUE);
        }
    });
}

extern "stdcall" fn draw_arrays(shape: u32, first: u32, count: u32) {
    if count > MOST_CORNERS {
        return with(|context| context.fail(INVALID_VALUE));
    }
    draw_corners(shape, (0..count).map(|index| first.wrapping_add(index)));
}

extern "stdcall" fn draw_elements(shape: u32, count: u32, kind: u32, from: Address) {
    let size = match kind {
        0x1401 => 1,
        0x1403 => 2,
        0x1405 => 4,
        _ => return with(|context| context.fail(0x0500)),
    };
    if count > MOST_CORNERS {
        return with(|context| context.fail(INVALID_VALUE));
    }
    let mut bytes = vec![0; count as usize * size];
    if from.read(&mut bytes).is_err() {
        return with(|context| context.fail(INVALID_VALUE));
    }
    let number = |bytes: &[u8]| bytes.iter().rev().fold(0, |number, &byte| number << 8 | u32::from(byte));
    draw_corners(shape, bytes.chunks_exact(size).map(number));
}

/// Gives the numbers of a state, in the form that the game wants.
fn give_numbers<const SIZE: usize>(what: u32, to: Address, form: impl Fn(f64) -> [u8; SIZE]) {
    with(|context| match context.numbers(what) {
        Some(numbers) => {
            let bytes: Vec<u8> = numbers.into_iter().flat_map(form).collect();
            if to.write(&bytes).is_err() {
                context.fail(INVALID_VALUE);
            }
        }
        None => {
            unsupported(&format!("OpenGL: glGet {what:#x}"));
            context.fail(0x0500);
        }
    });
}

#[expect(clippy::cast_possible_truncation, reason = "`as` keeps it in range")]
extern "stdcall" fn get_integers(what: u32, to: Address) {
    give_numbers(what, to, |number| (number as i32).to_le_bytes());
}

#[expect(clippy::cast_possible_truncation, reason = "the game wants this precision")]
extern "stdcall" fn get_floats(what: u32, to: Address) {
    give_numbers(what, to, |number| (number as f32).to_le_bytes());
}

extern "stdcall" fn get_doubles(what: u32, to: Address) {
    give_numbers(what, to, f64::to_le_bytes);
}

extern "stdcall" fn get_booleans(what: u32, to: Address) {
    give_numbers(what, to, |number| [u8::from(number != 0.0)]);
}

#[cfg(test)]
mod tests {
    use super::is_known;

    #[test]
    fn functions_of_extensions_are_not_of_opengl() {
        assert!(is_known("glAccum") && is_known("wglUseFontBitmapsA") && is_known("glTexImage1D"));
        assert!(!is_known("glMTexCoord2fSGIS") && !is_known("wglGetDeviceGammaRampNVIDIA") && !is_known("glide"));
    }
}
