//! Figures with an outline, drawn with the pen, and an inside, painted with the brush.

use wintux_core::gdi::{self, ColorRef};

use super::{Context, draw, with_context};
use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("DPtoLP", 12, from_device as extern "stdcall" fn(_, _, _) -> _),
        export("Ellipse", 20, ellipse as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("LPtoDP", 12, to_device as extern "stdcall" fn(_, _, _) -> _),
        export("Polygon", 12, polygon as extern "stdcall" fn(_, _, _) -> _),
        export("Polyline", 12, polyline as extern "stdcall" fn(_, _, _) -> _),
        export("Rectangle", 20, rectangle as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("SetPolyFillMode", 8, set_poly_fill_mode as extern "stdcall" fn(_, _) -> _),
        export("SetROP2", 8, set_rop2 as extern "stdcall" fn(_, _) -> _),
    ]
}

/// The points that a program gives, one after the other.
fn read_points(from: Address, count: i32) -> Result<Vec<(i32, i32)>, Error> {
    const MOST: u32 = 0x4000;
    let count = u32::try_from(count).ok().filter(|&count| count <= MOST).ok_or(Error::INVALID_PARAMETER)?;
    (0..count)
        .map(|index| {
            let [x, y] = from.after(index * 8)?.read_numbers()?;
            Ok((x.cast_signed(), y.cast_signed()))
        })
        .collect()
}

/// Paints the rows of the inside, each as left, line and right, and then the outline.
fn figure(context: u32, rows: &[[i32; 3]], outline: &[(i32, i32)]) -> Result<(), Error> {
    let (pen, brush, context): (Option<ColorRef>, Option<ColorRef>, Context) = {
        let mut gdi = state::get().gdi();
        let pen = gdi.pen_color(context)?;
        let context = gdi.context(context)?.clone();
        (pen, gdi.brush_color(context.brush).flatten(), context)
    };
    draw(&context, |canvas| {
        if let Some(brush) = brush {
            for &[left, y, right] in rows {
                canvas.fill([left, y, right, y.saturating_add(1)], brush)?;
            }
        }
        pen.map_or(Ok(()), |pen| canvas.dots(outline.iter().copied(), pen))
    })
}

/// The outline is inside the rectangle, whose right and bottom are not part of it.
extern "stdcall" fn rectangle(context: u32, left: i32, top: i32, right: i32, bottom: i32) -> i32 {
    let (left, right) = (left.min(right), left.max(right));
    let (top, bottom) = (top.min(bottom), top.max(bottom));
    if left == right || top == bottom {
        return success(Ok(()));
    }
    let corners = [(left, top), (right - 1, top), (right - 1, bottom - 1), (left, bottom - 1)];
    let rows: Vec<_> = (top..bottom).map(|y| [left, y, right]).collect();
    success(figure(context, &rows, &gdi::closed_line(&corners)))
}

extern "stdcall" fn ellipse(context: u32, left: i32, top: i32, right: i32, bottom: i32) -> i32 {
    let rows = gdi::ellipse([left.min(right), top.min(bottom), left.max(right), top.max(bottom)]);
    success(figure(context, &rows, &gdi::outline(&rows)))
}

extern "stdcall" fn polygon(context: u32, points: Address, count: i32) -> i32 {
    success(read_points(points, count).and_then(|points| {
        if points.len() < 2 {
            return Err(Error::INVALID_PARAMETER);
        }
        figure(context, &gdi::polygon(&points), &gdi::closed_line(&points))
    }))
}

/// Lines from each point to the next one. The current position does not change.
extern "stdcall" fn polyline(context: u32, points: Address, count: i32) -> i32 {
    success(read_points(points, count).and_then(|points| {
        let lines: Vec<_> = points.windows(2).flat_map(|ends| gdi::line(ends[0], ends[1])).collect();
        figure(context, &[], &lines)
    }))
}

/// How a polygon that crosses itself is painted. Only the usual way is done, where each crossing changes sides.
extern "stdcall" fn set_poly_fill_mode(_context: u32, mode: i32) -> i32 {
    const ALTERNATE: i32 = 1;
    if mode != ALTERNATE {
        state::get().report.add_not_found("gdi32.dll: SetPolyFillMode, polygons that cross themselves".to_owned());
    }
    ALTERNATE
}

/// How the pen combines with what is there. Only the usual way is done, where it covers it.
extern "stdcall" fn set_rop2(context: u32, mode: u32) -> u32 {
    const COVER: u32 = 13;
    if mode != COVER {
        state::get().report.add_not_found(format!("gdi32.dll: SetROP2 {mode}"));
    }
    value_or(0, with_context(context, |_| COVER))
}

/// Changes points between how the drawings count them and how the window does.
fn change_points(context: u32, points: Address, count: i32, direction: i32) -> i32 {
    let change = || {
        let (viewport, logical) = with_context(context, |context| (context.viewport, context.logical))?;
        let (across, down) = ((viewport.0 - logical.0) * direction, (viewport.1 - logical.1) * direction);
        let changed = read_points(points, count)?.into_iter();
        let numbers: Vec<u32> = changed
            .flat_map(|(x, y)| [x.saturating_add(across), y.saturating_add(down)].map(i32::cast_unsigned))
            .collect();
        Ok(points.write_numbers(&numbers)?)
    };
    success(change())
}

extern "stdcall" fn to_device(context: u32, points: Address, count: i32) -> i32 {
    change_points(context, points, count, 1)
}

extern "stdcall" fn from_device(context: u32, points: Address, count: i32) -> i32 {
    change_points(context, points, count, -1)
}
