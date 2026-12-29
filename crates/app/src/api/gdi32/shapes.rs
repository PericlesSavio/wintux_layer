//! Brushes, points and rectangles.

use wintux_core::gdi::ColorRef;

use super::{Context, Object, create_pen, draw, moved, with_context};
use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("CreateHatchBrush", 8, create_hatch_brush as extern "stdcall" fn(_, _) -> _),
        export("CreatePatternBrush", 4, create_pattern_brush as extern "stdcall" fn(_) -> _),
        export("CreateBrushIndirect", 4, create_brush_indirect as extern "stdcall" fn(_) -> _),
        export("CreatePenIndirect", 4, create_pen_indirect as extern "stdcall" fn(_) -> _),
        export("CreateSolidBrush", 4, create_solid_brush as extern "stdcall" fn(_) -> _),
        export("GetClipBox", 8, get_clip_box as extern "stdcall" fn(_, _) -> _),
        export("GetDCOrgEx", 8, get_context_org as extern "stdcall" fn(_, _) -> _),
        export("GetPixel", 12, get_pixel as extern "stdcall" fn(_, _, _) -> _),
        export("ExcludeClipRect", 20, exclude_clip_rect as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("IntersectClipRect", 20, intersect_clip_rect as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("RectVisible", 8, is_rect_visible as extern "stdcall" fn(_, _) -> _),
        export("UnrealizeObject", 4, unrealize_object as extern "stdcall" fn(_) -> _),
        export("SetPixelV", 16, set_pixel_only as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetPixel", 16, set_pixel as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetWindowOrgEx", 8, get_window_org as extern "stdcall" fn(_, _) -> _),
        export("SetViewportExtEx", 16, keep_extent as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetWindowExtEx", 16, keep_extent as extern "stdcall" fn(_, _, _, _) -> _),
        export("ScaleViewportExtEx", 24, keep_scale as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("ScaleWindowExtEx", 24, keep_scale as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("GetViewportOrgEx", 8, get_viewport_org as extern "stdcall" fn(_, _) -> _),
        export("OffsetViewportOrgEx", 16, offset_viewport_org as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetViewportOrgEx", 16, set_viewport_org as extern "stdcall" fn(_, _, _, _) -> _),
        export("PtVisible", 12, is_point_visible as extern "stdcall" fn(_, _, _) -> _),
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

/// `LOGPEN`: its style, its width as a point, of which the second number has no use, and its color.
extern "stdcall" fn create_pen_indirect(from: Address) -> u32 {
    match from.read_numbers() {
        Ok([style, width, _, color]) => create_pen(style, width, color),
        Err(_) => value_or(0, Err(Error::NOACCESS)),
    }
}

/// Where the brush starts is always the same place, and the colors of a palette are found again by themselves.
extern "stdcall" fn unrealize_object(_object: u32) -> i32 {
    TRUE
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

/// Changes one of the measures of a context. The old one is written in `old`, when it is given.
fn change_measure(context: u32, old: Address, change: impl FnOnce(&mut Context) -> (i32, i32)) -> i32 {
    success(with_context(context, change).and_then(|before| if old == Address(0) { Ok(()) } else { tell(before, old) }))
}

fn tell((x, y): (i32, i32), to: Address) -> Result<(), Error> {
    Ok(to.write_numbers(&[x, y].map(i32::cast_unsigned))?)
}

/// Chooses which point of the drawings goes to the corner.
extern "stdcall" fn set_window_org(context: u32, x: i32, y: i32, old: Address) -> i32 {
    change_measure(context, old, |context| std::mem::replace(&mut context.logical, (x, y)))
}

extern "stdcall" fn get_window_org(context: u32, to: Address) -> i32 {
    success(with_context(context, |context| context.logical).and_then(|origin| tell(origin, to)))
}

/// Chooses where that point goes.
extern "stdcall" fn set_viewport_org(context: u32, x: i32, y: i32, old: Address) -> i32 {
    change_measure(context, old, |context| std::mem::replace(&mut context.viewport, (x, y)))
}

extern "stdcall" fn offset_viewport_org(context: u32, x: i32, y: i32, old: Address) -> i32 {
    change_measure(context, old, |context| {
        let (old_x, old_y) = context.viewport;
        std::mem::replace(&mut context.viewport, (old_x.saturating_add(x), old_y.saturating_add(y)))
    })
}

extern "stdcall" fn get_viewport_org(context: u32, to: Address) -> i32 {
    success(with_context(context, |context| context.viewport).and_then(|origin| tell(origin, to)))
}

/// How many units there are in how many dots. When drawings are measured in dots, the only way here, Windows does not
/// change it either: it is always one in one.
extern "stdcall" fn keep_extent(context: u32, _x: i32, _y: i32, old: Address) -> i32 {
    change_measure(context, old, |_| (1, 1))
}

extern "stdcall" fn keep_scale(context: u32, _: i32, _: i32, _: i32, _: i32, old: Address) -> i32 {
    change_measure(context, old, |_| (1, 1))
}

/// Whether a point is where drawing goes.
extern "stdcall" fn is_point_visible(context: u32, x: i32, y: i32) -> i32 {
    value_or(FALSE, is_visible(context, [x, y, x.saturating_add(1), y.saturating_add(1)]))
}

const ERROR: u32 = 0;
const NULL_REGION: u32 = 1;
const SIMPLE_REGION: u32 = 2;
const COMPLEX_REGION: u32 = 3;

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

/// Whether some part of a rectangle is where drawing goes.
extern "stdcall" fn is_rect_visible(context: u32, rect: Address) -> i32 {
    let rect = rect.read_numbers().map_err(Error::from).map(|rect| rect.map(u32::cast_signed));
    value_or(FALSE, rect.and_then(|rect| is_visible(context, rect)))
}

fn is_visible(context: u32, rect: [i32; 4]) -> Result<i32, Error> {
    let context = state::get().gdi().context(context)?.clone();
    let mut is_visible = FALSE;
    draw(&context, |canvas| {
        is_visible = canvas.inside(rect).is_some().into();
        Ok(())
    })?;
    Ok(is_visible)
}

/// Where the corner of a context is on the screen: the one of its window, if it is of one.
extern "stdcall" fn get_context_org(context: u32, to: Address) -> i32 {
    let corner = with_context(context, |context| context.window.map_or([0; 2], |[left, top, ..]| [left, top]));
    success(corner.and_then(|corner| Ok(to.write_numbers(&corner.map(i32::cast_unsigned))?)))
}

/// Leaves, of where drawing goes, only what is also in this rectangle.
pub extern "stdcall" fn intersect_clip_rect(context: u32, left: i32, top: i32, right: i32, bottom: i32) -> u32 {
    let cut = with_context(context, |context| {
        let new = context.cut([left, top, right, bottom]);
        if new[0] >= new[2] || new[1] >= new[3] { NULL_REGION } else { SIMPLE_REGION }
    });
    value_or(ERROR, cut.map_err(|_| Error::INVALID_HANDLE))
}

/// Leaves this rectangle out of where drawing goes.
extern "stdcall" fn exclude_clip_rect(context: u32, left: i32, top: i32, right: i32, bottom: i32) -> u32 {
    let cut = with_context(context, |context| {
        let hole = context.on_device([left, top, right, bottom]);
        context.holes.push(hole);
        COMPLEX_REGION
    });
    value_or(ERROR, cut.map_err(|_| Error::INVALID_HANDLE))
}
