//! Less common functions of GDI.EXE: coordinates, shapes, clipping, pictures in the format of files.

use super::api::{Call, Impl};
use super::gdi::{area, point, points, sides};
use super::kernel::{global_info, put_text};
use super::user::{pack, put_rect16, rd32, rdu16, rect16, trans_call, wr16};
use crate::gui::gdi::{self as gdi32, Oval, Paint};

fn dc(c: &Call) -> u32 {
    c.w(0) as u32
}

fn pair((x, y): (i32, i32)) -> u32 {
    pack(x as u16, y as u16)
}

fn zero(_c: &mut Call) -> u32 {
    0
}

fn one(_c: &mut Call) -> u32 {
    1
}

// ---- coordinates ----------------------------------------------------------------------------

fn get_map_mode(c: &mut Call) -> u32 {
    gdi32::map_of(dc(c)).mode
}

fn set_map_mode(c: &mut Call) -> u32 {
    gdi32::set_map_mode(dc(c), c.w(1) as u32)
}

fn xy(c: &Call) -> (i32, i32) {
    (c.s(1) as i32, c.s(2) as i32)
}

fn set_window_org(c: &mut Call) -> u32 {
    pair(gdi32::set_org(dc(c), true, xy(c), false))
}

fn offset_window_org(c: &mut Call) -> u32 {
    pair(gdi32::set_org(dc(c), true, xy(c), true))
}

fn set_viewport_org(c: &mut Call) -> u32 {
    pair(gdi32::set_org(dc(c), false, xy(c), false))
}

fn set_window_ext(c: &mut Call) -> u32 {
    pair(gdi32::set_ext(dc(c), true, xy(c)))
}

fn set_viewport_ext(c: &mut Call) -> u32 {
    pair(gdi32::set_ext(dc(c), false, xy(c)))
}

fn get_window_org(c: &mut Call) -> u32 {
    pair(gdi32::map_of(dc(c)).window_org)
}

fn get_window_ext(c: &mut Call) -> u32 {
    pair(gdi32::map_of(dc(c)).window_ext)
}

fn get_viewport_ext(c: &mut Call) -> u32 {
    pair(gdi32::map_of(dc(c)).view_ext)
}

/// LPtoDP and DPtoLP: converts points where they are.
fn convert_points(c: &Call, f: fn(gdi32::Map, (i32, i32)) -> (i32, i32)) -> u32 {
    let (map, p) = (gdi32::map_of(dc(c)), c.ptr(1));
    if p == 0 {
        return 0;
    }
    for at in (0..c.s(2).max(0) as u32).map(|i| p + i * 4) {
        unsafe {
            let (x, y) = f(map, (rdu16(at) as i16 as i32, rdu16(at + 2) as i16 as i32));
            wr16(at, x as u16);
            wr16(at + 2, y as u16);
        }
    }
    1
}

fn lp_to_dp(c: &mut Call) -> u32 {
    convert_points(c, gdi32::Map::to_device)
}

fn dp_to_lp(c: &mut Call) -> u32 {
    convert_points(c, gdi32::Map::to_logical)
}

/// a * b / c, or -32768 when it does not fit.
fn mul_div(a: i16, b: i16, c: i16) -> i16 {
    let (n, half) = (a as i32 * b as i32, (c as i32 / 2).abs());
    if c == 0 {
        return i16::MIN;
    }
    i16::try_from((n + if n < 0 { -half } else { half }) / c as i32).unwrap_or(i16::MIN)
}

fn mul_div_h(c: &mut Call) -> u32 {
    mul_div(c.s(0), c.s(1), c.s(2)) as u16 as u32
}

// ---- brushes, pens and shapes ---------------------------------------------------------------

/// A LOGBRUSH: style, color and hatch, which is a bitmap or a picture in memory for the patterns.
pub(super) fn brush_from(style: u16, color: u32, hatch: u16) -> u32 {
    match style {
        0 => gdi32::CreateSolidBrush(color),
        1 => gdi32::new_brush(Paint::Nothing),
        2 => gdi32::new_brush(Paint::Hatch(hatch as u32, color)),
        3 => gdi32::CreatePatternBrush(hatch as u32),
        5 => {
            let Some((base, size)) = global_info(hatch) else { return 0 };
            let bitmap = unsafe {
                gdi32::bitmap_from_dib(std::slice::from_raw_parts(base as usize as *const u8, size as usize))
            };
            let brush = gdi32::CreatePatternBrush(bitmap);
            gdi32::DeleteObject(bitmap);
            brush
        }
        _ => 0,
    }
}

fn create_brush_indirect(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    if p == 0 { 0 } else { unsafe { brush_from(rdu16(p), rd32(p + 2), rdu16(p + 6)) } }
}

fn create_hatch_brush(c: &mut Call) -> u32 {
    gdi32::new_brush(Paint::Hatch(c.w(0) as u32, c.l(1)))
}

/// A LOGPEN: style, width (a point) and color.
fn create_pen_indirect(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    if p == 0 {
        return 0;
    }
    unsafe { gdi32::CreatePen(rdu16(p) as u32, rdu16(p + 2) as i16 as i32, rd32(p + 6)) }
}

fn ellipse(c: &mut Call) -> u32 {
    gdi32::oval(dc(c), sides(c, dc(c), 1), Oval::Whole)
}

fn arc(c: &mut Call) -> u32 {
    gdi32::oval(dc(c), sides(c, dc(c), 1), Oval::Arc(point(c, dc(c), 5), point(c, dc(c), 7)))
}

fn pie(c: &mut Call) -> u32 {
    gdi32::oval(dc(c), sides(c, dc(c), 1), Oval::Pie(point(c, dc(c), 5), point(c, dc(c), 7)))
}

/// LineDDA(x1, y1, x2, y2, procedure, data): calls the procedure for each point but the last.
fn line_dda(c: &mut Call) -> u32 {
    let (from, to, proc16, data) = ((c.s(0) as i32, c.s(1) as i32), xy_at(c, 2), c.l(4), c.l(5));
    let mut all = Vec::new();
    gdi32::line_points(from, to, |x, y| all.push((x, y)));
    all.pop();
    for (x, y) in all {
        trans_call(proc16, &[x as u16, y as u16, (data >> 16) as u16, data as u16]);
    }
    0
}

fn xy_at(c: &Call, k: usize) -> (i32, i32) {
    (c.s(k) as i32, c.s(k + 1) as i32)
}

fn get_rop2(c: &mut Call) -> u32 {
    gdi32::rop2_of(dc(c))
}

fn set_rop2(c: &mut Call) -> u32 {
    gdi32::set_rop2(dc(c), c.w(1) as u32)
}

fn set_brush_org(c: &mut Call) -> u32 {
    // the program counts from the corner of the screen
    let (left, top) = crate::gui::user::dc_origin(dc(c));
    let (x, y) = gdi32::set_brush_org(dc(c), c.s(1) as i32 - left, c.s(2) as i32 - top);
    pair((x + left, y + top))
}

// ---- regions and clipping -------------------------------------------------------------------

/// The sides of a region, from argument 0, the smaller first.
fn region_sides(c: &Call) -> [i32; 4] {
    let ((l, t), (r, b)) = (xy_at(c, 0), xy_at(c, 2));
    [l.min(r), t.min(b), l.max(r), t.max(b)]
}

fn create_rect_rgn(c: &mut Call) -> u32 {
    gdi32::new_region(vec![region_sides(c)])
}

fn create_elliptic_rgn(c: &mut Call) -> u32 {
    gdi32::new_region(gdi32::oval_region(region_sides(c)))
}

fn intersect_clip_rect(c: &mut Call) -> u32 {
    gdi32::clip_to(dc(c), sides(c, dc(c), 1))
}

fn exclude_clip_rect(c: &mut Call) -> u32 {
    gdi32::clip_out(dc(c), sides(c, dc(c), 1))
}

fn get_clip_box(c: &mut Call) -> u32 {
    let (rect, kind) = gdi32::clip_box(dc(c));
    if c.ptr(1) != 0 {
        unsafe { put_rect16(c.ptr(1), gdi32::rect_to_logical(dc(c), rect)) };
    }
    kind
}

fn rect_visible(c: &mut Call) -> u32 {
    let p = c.ptr(1);
    (p != 0 && gdi32::is_visible(dc(c), gdi32::rect_to_device(dc(c), unsafe { rect16(p) }))) as u32
}

// ---- pictures -------------------------------------------------------------------------------

fn stretch_blt(c: &mut Call) -> u32 {
    let (dst, src) = (dc(c), c.w(5) as u32);
    let ([x, y, w, h], [sx, sy, sw, sh]) = (area(c, dst, 1), area(c, src, 6));
    gdi32::StretchBlt(dst, x, y, w, h, src, sx, sy, sw, sh, c.l(10)) as u32
}

fn get_dibits(c: &mut Call) -> u32 {
    let (bits, header) = (c.ptr(4), c.ptr(5));
    if header == 0 {
        return 0;
    }
    unsafe { gdi32::get_dib_lines(c.w(1) as u32, c.w(2) as i32, c.w(3) as i32, bits, header, c.w(6) == 1) }
}

fn set_dibits(c: &mut Call) -> u32 {
    let (bits, header) = (c.ptr(4), c.ptr(5));
    if bits == 0 || header == 0 {
        return 0;
    }
    unsafe { gdi32::set_dib_lines(c.w(1) as u32, c.w(2) as i32, c.w(3) as i32, bits, header, c.w(6) == 1) }
}

/// StretchDIBits(hdc, position and size of both rectangles, bits, header, colors, raster operation)
fn stretch_dibits(c: &mut Call) -> u32 {
    let (bits, header) = (c.ptr(9), c.ptr(10));
    if bits == 0 || header == 0 {
        return 0;
    }
    let source = [c.s(5) as i32, c.s(6) as i32, c.s(7) as i32, c.s(8) as i32];
    unsafe { gdi32::stretch_dib(dc(c), area(c, dc(c), 1), source, (bits, header, c.w(11) == 1), c.l(12)) }
}

fn create_discardable_bitmap(c: &mut Call) -> u32 {
    gdi32::new_bitmap(c.s(1) as i32, c.s(2) as i32)
}

// ---- devices and fonts ----------------------------------------------------------------------

/// CreateDC and CreateIC: only for the screen and for the DIB driver, of which Director brings a
/// copy with another name; there is no printer.
fn create_dc(c: &mut Call) -> u32 {
    match super::kernel::text_at(c.ptr(0)).to_ascii_uppercase().as_str() {
        "DISPLAY" => gdi32::screen_dc(),
        "DIB" | "DIB.DRV" | "DIRDIB" | "DIRDIB.DRV" => super::gdi::dib_dc(c.ptr(3)),
        _ => 0,
    }
}

fn get_text_face(c: &mut Call) -> u32 {
    put_text(c.ptr(2), c.w(1) as usize, b"MS Sans Serif")
}

// ---- what metafiles use ---------------------------------------------------------------------

/// Points of a polygon in memory, in pixels.
pub(super) fn points_at(hdc: u32, p: u32, n: usize) -> Vec<(i32, i32)> {
    unsafe { points(hdc, p, n) }
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "GDI", name: "GETMAPMODE", sig: "w", f: get_map_mode },
    Impl { module: "GDI", name: "SETMAPMODE", sig: "ww", f: set_map_mode },
    Impl { module: "GDI", name: "SETWINDOWORG", sig: "www", f: set_window_org },
    Impl { module: "GDI", name: "OFFSETWINDOWORG", sig: "www", f: offset_window_org },
    Impl { module: "GDI", name: "SETVIEWPORTORG", sig: "www", f: set_viewport_org },
    Impl { module: "GDI", name: "SETWINDOWEXT", sig: "www", f: set_window_ext },
    Impl { module: "GDI", name: "SETVIEWPORTEXT", sig: "www", f: set_viewport_ext },
    Impl { module: "GDI", name: "GETWINDOWORG", sig: "w", f: get_window_org },
    Impl { module: "GDI", name: "GETWINDOWEXT", sig: "w", f: get_window_ext },
    Impl { module: "GDI", name: "GETVIEWPORTEXT", sig: "w", f: get_viewport_ext },
    Impl { module: "GDI", name: "LPTODP", sig: "wpw", f: lp_to_dp },
    Impl { module: "GDI", name: "DPTOLP", sig: "wpw", f: dp_to_lp },
    Impl { module: "GDI", name: "MULDIV", sig: "www", f: mul_div_h },
    Impl { module: "GDI", name: "CREATEBRUSHINDIRECT", sig: "p", f: create_brush_indirect },
    Impl { module: "GDI", name: "CREATEHATCHBRUSH", sig: "wl", f: create_hatch_brush },
    Impl { module: "GDI", name: "CREATEPENINDIRECT", sig: "p", f: create_pen_indirect },
    Impl { module: "GDI", name: "ELLIPSE", sig: "wwwww", f: ellipse },
    Impl { module: "GDI", name: "ARC", sig: "wwwwwwwww", f: arc },
    Impl { module: "GDI", name: "PIE", sig: "wwwwwwwww", f: pie },
    Impl { module: "GDI", name: "LINEDDA", sig: "wwwwll", f: line_dda },
    Impl { module: "GDI", name: "GETROP2", sig: "w", f: get_rop2 },
    Impl { module: "GDI", name: "SETROP2", sig: "ww", f: set_rop2 },
    Impl { module: "GDI", name: "SETBRUSHORG", sig: "www", f: set_brush_org },
    Impl { module: "GDI", name: "CREATERECTRGN", sig: "wwww", f: create_rect_rgn },
    Impl { module: "GDI", name: "CREATEELLIPTICRGN", sig: "wwww", f: create_elliptic_rgn },
    Impl { module: "GDI", name: "INTERSECTCLIPRECT", sig: "wwwww", f: intersect_clip_rect },
    Impl { module: "GDI", name: "EXCLUDECLIPRECT", sig: "wwwww", f: exclude_clip_rect },
    Impl { module: "GDI", name: "GETCLIPBOX", sig: "wp", f: get_clip_box },
    Impl { module: "GDI", name: "RECTVISIBLE", sig: "wp", f: rect_visible },
    Impl { module: "GDI", name: "RECTVISIBLEOLD", sig: "wp", f: rect_visible },
    Impl { module: "GDI", name: "STRETCHBLT", sig: "wwwwwwwwwwl", f: stretch_blt },
    Impl { module: "GDI", name: "GETDIBITS", sig: "wwwwppw", f: get_dibits },
    Impl { module: "GDI", name: "SETDIBITS", sig: "wwwwppw", f: set_dibits },
    Impl { module: "GDI", name: "STRETCHDIBITS", sig: "wwwwwwwwwppwl", f: stretch_dibits },
    Impl { module: "GDI", name: "SETSTRETCHBLTMODE", sig: "ww", f: one }, // pixels are always repeated or skipped
    Impl { module: "GDI", name: "CREATEDISCARDABLEBITMAP", sig: "www", f: create_discardable_bitmap },
    Impl { module: "GDI", name: "CREATEDC", sig: "pppp", f: create_dc },
    Impl { module: "GDI", name: "CREATEIC", sig: "pppp", f: create_dc },
    Impl { module: "GDI", name: "ESCAPE", sig: "wwwpp", f: zero }, // what only printers do
    Impl { module: "GDI", name: "GETTEXTFACE", sig: "wwp", f: get_text_face },
];

#[cfg(test)]
mod tests {
    use super::mul_div;

    #[test]
    fn products_are_rounded_and_overflow_is_told() {
        assert_eq!((mul_div(7, 3, 2), mul_div(-7, 3, 2), mul_div(7, 3, -2), mul_div(100, 96, 72)), (11, -11, -11, 133));
        assert_eq!((mul_div(1, 1, 0), mul_div(1000, 1000, 1)), (i16::MIN, i16::MIN));
    }
}
