//! Brushes, points and rectangles.

use wintux_core::gdi::ColorRef;

use super::{Object, draw, moved, with_context};
use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("CreateHatchBrush", 8, create_hatch_brush as extern "stdcall" fn(_, _) -> _),
        export("CreatePatternBrush", 4, create_pattern_brush as extern "stdcall" fn(_) -> _),
        export("CreateBrushIndirect", 4, create_brush_indirect as extern "stdcall" fn(_) -> _),
        export("CreateSolidBrush", 4, create_solid_brush as extern "stdcall" fn(_) -> _),
        export("GetClipBox", 8, get_clip_box as extern "stdcall" fn(_, _) -> _),
        export("GetPixel", 12, get_pixel as extern "stdcall" fn(_, _, _) -> _),
        export("IntersectClipRect", 20, intersect_clip_rect as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("SetPixelV", 16, set_pixel_only as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetPixel", 16, set_pixel as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetWindowOrgEx", 16, set_window_org as extern "stdcall" fn(_, _, _, _) -> _),
    ]
}

extern "stdcall" fn create_solid_brush(color: ColorRef) -> u32 {
    state::get().gdi().add(Object::Brush(Some(color)))
}

/// `LOGBRUSH`: its style, its color and its lines or picture.
extern "stdcall" fn create_brush_indirect(from: Address) -> u32 {
    const SOLID: u32 = 0;
    const NULL: u32 = 1;
    const HATCHED: u32 = 2;
    match from.read_numbers() {
        Ok([SOLID, color, _]) => create_solid_brush(color),
        Ok([NULL, ..]) => state::get().gdi().add(Object::Brush(None)),
        Ok([HATCHED, color, lines]) => create_hatch_brush(lines, color),
        Ok([_, _, picture]) => create_pattern_brush(picture),
        Err(_) => value_or(0, Err(Error::NOACCESS)),
    }
}

/// Its lines are not drawn: it paints all with their color.
extern "stdcall" fn create_hatch_brush(_style: u32, color: ColorRef) -> u32 {
    state::get().report.add_not_found("gdi32.dll: CreateHatchBrush, the lines".to_owned());
    create_solid_brush(color)
}

/// The picture is not drawn: it paints all with gray, as the halves of white and black that programs most use it for.
extern "stdcall" fn create_pattern_brush(_bitmap: u32) -> u32 {
    const GRAY: ColorRef = 0x80_8080;
    state::get().report.add_not_found("gdi32.dll: CreatePatternBrush, the picture".to_owned());
    create_solid_brush(GRAY)
}

const CLR_INVALID: ColorRef = u32::MAX;

/// Reads or paints a point, and returns the color that it has.
fn at_point(context: u32, (x, y): (i32, i32), new: Option<ColorRef>) -> ColorRef {
    let point = || {
        let context = state::get().gdi().context(context)?.clone();
        let mut color = CLR_INVALID;
        draw(&context, |canvas| {
            let rect = [x, y, x.saturating_add(1), y.saturating_add(1)];
            if let Some(new) = new {
                canvas.fill(rect, new)?;
            }
            let Some(area) = canvas.inside(rect) else { return Ok(()) };
            let mut dot = vec![0; canvas.format.bytes() as usize];
            canvas.target.read(area.x, area.y, &mut dot)?;
            if let Some(found) = canvas.format.colors(&dot, canvas.palette).next() {
                let [blue, green, red, _] = found.to_le_bytes();
                color = u32::from_le_bytes([red, green, blue, 0]);
            }
            Ok(())
        })?;
        Ok(color)
    };
    value_or(CLR_INVALID, point())
}

extern "stdcall" fn get_pixel(context: u32, x: i32, y: i32) -> ColorRef {
    at_point(context, (x, y), None)
}

extern "stdcall" fn set_pixel(context: u32, x: i32, y: i32, color: ColorRef) -> ColorRef {
    at_point(context, (x, y), Some(color))
}

/// The same, telling only whether it was done.
extern "stdcall" fn set_pixel_only(context: u32, x: i32, y: i32, color: ColorRef) -> i32 {
    const OUTSIDE: ColorRef = u32::MAX;
    (set_pixel(context, x, y, color) != OUTSIDE).into()
}

/// Chooses which point of the drawings goes to the corner. The old one is written in `old`, when it is given.
extern "stdcall" fn set_window_org(context: u32, x: i32, y: i32, old: Address) -> i32 {
    let before = with_context(context, |context| std::mem::replace(&mut context.logical, (x, y)));
    success(before.and_then(|(old_x, old_y)| {
        if old != Address(0) {
            old.write_numbers(&[old_x, old_y].map(i32::cast_unsigned))?;
        }
        Ok(())
    }))
}

const ERROR: u32 = 0;
const NULL_REGION: u32 = 1;
const SIMPLE_REGION: u32 = 2;

/// The rectangle where drawing goes, as the drawings count it. Returns the kind of region.
extern "stdcall" fn get_clip_box(context: u32, to: Address) -> u32 {
    let find = || {
        let context = state::get().gdi().context(context)?.clone();
        let mut limits = [0; 4];
        draw(&context, |canvas| {
            let (x, y) = canvas.origin;
            limits = moved(canvas.limits, (x.saturating_neg(), y.saturating_neg()));
            Ok(())
        })?;
        let is_empty = limits[0] >= limits[2] || limits[1] >= limits[3];
        let limits = if is_empty { [0; 4] } else { limits };
        to.write_numbers(&limits.map(i32::cast_unsigned))?;
        Ok(if is_empty { NULL_REGION } else { SIMPLE_REGION })
    };
    value_or(ERROR, find())
}

/// Leaves, of where drawing goes, only what is also in this rectangle.
pub extern "stdcall" fn intersect_clip_rect(context: u32, left: i32, top: i32, right: i32, bottom: i32) -> u32 {
    let cut = with_context(context, |context| {
        let ((view_x, view_y), (x, y)) = (context.viewport, context.logical);
        let rect = moved([left, top, right, bottom], (view_x.saturating_sub(x), view_y.saturating_sub(y)));
        let old = context.clip.unwrap_or([i32::MIN, i32::MIN, i32::MAX, i32::MAX]);
        let new = [old[0].max(rect[0]), old[1].max(rect[1]), old[2].min(rect[2]), old[3].min(rect[3])];
        context.clip = Some(new);
        if new[0] >= new[2] || new[1] >= new[3] { NULL_REGION } else { SIMPLE_REGION }
    });
    value_or(ERROR, cut.map_err(|_| Error::INVALID_HANDLE))
}
