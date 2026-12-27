//! Regions and the last functions of coordinates, text and printing of GDI.EXE.

use super::api::{Call, Impl, far};
use super::gdi::{point, points, sides};
use super::kernel::text_at;
use super::user::{pack, rect16, wr16};
use crate::gui::gdi::{self as gdi32, Region};
use crate::gui::user as user32;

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

// ---- regions --------------------------------------------------------------------------------

/// CombineRgn(result, first, second, mode)
fn combine_rgn(c: &mut Call) -> u32 {
    const RGN_COPY: u16 = 5;
    let Some(a) = gdi32::region_of(c.w(1) as u32) else { return 0 };
    let b = gdi32::region_of(c.w(2) as u32);
    if b.is_none() && c.w(3) != RGN_COPY {
        return 0;
    }
    gdi32::set_region(c.w(0) as u32, gdi32::combine(&a, &b.unwrap_or_default(), c.w(3) as u32))
}

/// A new region that is a rectangle with round corners.
pub(super) fn sized_region([l, t, r, b]: [i32; 4], w: i32, h: i32) -> u32 {
    if r <= l || b <= t {
        return gdi32::new_region(Region::new());
    }
    let lines = gdi32::round_lines(r - l, b - t, w.abs(), h.abs());
    gdi32::new_region((t..).zip(lines).map(|(y, (from, to))| [l + from, y, l + to, y + 1]).collect())
}

/// GetClipRgn: the region itself, as a new one.
fn get_clip_rgn(c: &mut Call) -> u32 {
    gdi32::new_region(gdi32::clip_region(dc(c)))
}

/// ExtFloodFill(dc, x, y, color, type): until a border of the color, or while the color is that one.
fn ext_flood_fill(c: &mut Call) -> u32 {
    let (x, y) = point(c, dc(c), 1);
    gdi32::flood(dc(c), x, y, c.l(3), c.w(4) == 1)
}

fn offset_rgn(c: &mut Call) -> u32 {
    let h = c.w(0) as u32;
    gdi32::region_of(h).map_or(0, |r| gdi32::set_region(h, gdi32::shifted(&r, c.s(1) as i32, c.s(2) as i32)))
}

fn set_rect_rgn(c: &mut Call) -> u32 {
    let [l, t, r, b] = [1, 2, 3, 4].map(|i| c.s(i) as i32);
    gdi32::set_region(c.w(0) as u32, vec![[l.min(r), t.min(b), l.max(r), t.max(b)]]);
    0
}

fn pt_in_region(c: &mut Call) -> u32 {
    let region = gdi32::region_of(c.w(0) as u32);
    region.is_some_and(|r| gdi32::contains(&r, c.s(1) as i32, c.s(2) as i32)) as u32
}

fn rect_in_region(c: &mut Call) -> u32 {
    let (Some(region), p) = (gdi32::region_of(c.w(0) as u32), c.ptr(1)) else { return 0 };
    (p != 0 && !gdi32::combine(&region, &vec![unsafe { rect16(p) }], 1).is_empty()) as u32
}

fn create_elliptic_rgn_indirect(c: &mut Call) -> u32 {
    if c.ptr(0) == 0 { 0 } else { gdi32::new_region(gdi32::oval_region(unsafe { rect16(c.ptr(0)) })) }
}

/// CreatePolygonRgn(points, count, mode)
fn create_polygon_rgn(c: &mut Call) -> u32 {
    if c.ptr(0) == 0 {
        return 0;
    }
    gdi32::new_region(gdi32::polygon_region(&unsafe { points(0, c.ptr(0), c.s(1).max(0) as usize) }))
}

/// The region of argument 1, in the pixels of the DC.
fn region_on(c: &Call) -> Option<Region> {
    let map = gdi32::map_of(dc(c));
    let region = gdi32::region_of(c.w(1) as u32)?;
    Some(if map == gdi32::Map::TEXT {
        region
    } else {
        region.into_iter().map(|r| gdi32::rect_to_device(dc(c), r)).collect()
    })
}

fn paint_rgn(c: &mut Call) -> u32 {
    region_on(c).map_or(0, |r| gdi32::fill_region(dc(c), &r, 0))
}

fn fill_rgn(c: &mut Call) -> u32 {
    region_on(c).map_or(0, |r| gdi32::fill_region(dc(c), &r, c.w(2) as u32))
}

/// FrameRgn(dc, region, brush, width, height)
fn frame_rgn(c: &mut Call) -> u32 {
    let (w, h) = gdi32::map_of(dc(c)).size_to_device((c.s(3) as i32, c.s(4) as i32));
    region_on(c).map_or(0, |r| gdi32::fill_region(dc(c), &gdi32::border(&r, w.abs(), h.abs()), c.w(2) as u32))
}

fn invert_rgn(c: &mut Call) -> u32 {
    const DSTINVERT: u32 = 0x0055_0009;
    let Some(region) = region_on(c) else { return 0 };
    for [l, t, r, b] in region {
        gdi32::BitBlt(dc(c), l, t, r - l, b - t, 0, 0, 0, DSTINVERT);
    }
    1
}

/// GetUpdateRgn(window, region, erase): this layer always repaints the whole client area.
fn get_update_rgn(c: &mut Call) -> u32 {
    gdi32::set_region(c.w(1) as u32, user32::update_rect(dc(c)).into_iter().collect())
}

fn invalidate_rgn(c: &mut Call) -> u32 {
    unsafe { user32::InvalidateRect(dc(c), 0, c.w(2) as i32) as u32 }
}

fn validate_rgn(c: &mut Call) -> u32 {
    user32::validate(dc(c));
    0
}

// ---- shapes and text ------------------------------------------------------------------------

/// RoundRect(dc, left, top, right, bottom, width and height of the ellipse of the corners)
fn round_rect(c: &mut Call) -> u32 {
    let (w, h) = gdi32::map_of(dc(c)).size_to_device((c.s(5) as i32, c.s(6) as i32));
    gdi32::round_rectangle(dc(c), sides(c, dc(c), 1), w.abs(), h.abs())
}

fn flood_fill(c: &mut Call) -> u32 {
    let (x, y) = point(c, dc(c), 1);
    gdi32::flood_fill(dc(c), x, y, c.l(3))
}

fn extent(hdc: u32, p: u32, n: i32) -> (i32, i32) {
    let mut size = [0i32; 2];
    unsafe { gdi32::GetTextExtentPoint32A(hdc, p as usize as *const u8, n, size.as_mut_ptr()) };
    gdi32::size_to_logical(hdc, size[0], size[1])
}

/// GetTextExtentPoint(dc, text, length, size)
fn get_text_extent_point(c: &mut Call) -> u32 {
    let (text, to) = (c.ptr(1), c.ptr(3));
    if text == 0 || to == 0 {
        return 0;
    }
    let (w, h) = extent(dc(c), text, c.s(2) as i32);
    unsafe {
        wr16(to, w as u16);
        wr16(to + 2, h as u16);
    }
    1
}

/// GetCharWidth(dc, first, last, widths)
fn get_char_width(c: &mut Call) -> u32 {
    let (first, last, to) = (c.w(1), c.w(2).min(255), c.ptr(3));
    if to == 0 {
        return 0;
    }
    for (i, ch) in (0..).zip(first..=last) {
        let ch = ch as u8;
        let (w, _) = extent(dc(c), &raw const ch as usize as u32, 1);
        unsafe { wr16(to + i * 2, w as u16) };
    }
    1
}

/// GetCharABCWidths(dc, first, last, result): the space before each letter, its width and the space after it. The
/// letters here have those spaces in their width.
fn get_char_abc_widths(c: &mut Call) -> u32 {
    let (first, last, to) = (c.w(1), c.w(2).min(255), c.ptr(3));
    if to == 0 {
        return 0;
    }
    for (i, ch) in (0..).zip(first..=last) {
        let ch = ch as u8;
        let (w, _) = extent(dc(c), &raw const ch as usize as u32, 1);
        // SAFETY: the program gives three words for each letter.
        unsafe { [0, w as u16, 0].iter().zip(0..).for_each(|(v, k)| wr16(to + i * 6 + k * 2, *v)) };
    }
    1
}

// ---- coordinates ----------------------------------------------------------------------------

/// GetDCOrg: where the DC of a window is on the screen.
fn get_dc_org(c: &mut Call) -> u32 {
    pair(user32::dc_origin(dc(c)))
}

fn get_viewport_org(c: &mut Call) -> u32 {
    pair(gdi32::map_of(dc(c)).view_org)
}

fn offset_viewport_org(c: &mut Call) -> u32 {
    pair(gdi32::set_org(dc(c), false, (c.s(1) as i32, c.s(2) as i32), true))
}

/// ScaleWindowExt and ScaleViewportExt (dc, x multiplier, x divisor, y multiplier, y divisor)
pub(super) fn scale_ext(c: &Call, window: bool) -> (i32, i32) {
    let map = gdi32::map_of(dc(c));
    let (w, h) = if window { map.window_ext } else { map.view_ext };
    let s = |i: usize| c.s(i) as i32;
    gdi32::set_ext(dc(c), window, (gdi32::scale(w, s(1), s(2)), gdi32::scale(h, s(3), s(4))))
}

fn scale_window_ext(c: &mut Call) -> u32 {
    pair(scale_ext(c, true))
}

fn scale_viewport_ext(c: &mut Call) -> u32 {
    pair(scale_ext(c, false))
}

fn pt_visible(c: &mut Call) -> u32 {
    let (x, y) = point(c, dc(c), 1);
    gdi32::is_visible(dc(c), [x, y, x + 1, y + 1]) as u32
}

// ---- the palette of the system --------------------------------------------------------------

/// SetSystemPaletteUse: all the colors are always the program's; this only remembers the answer (SYSPAL_STATIC = 1).
static PALETTE_USE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

fn set_system_palette_use(c: &mut Call) -> u32 {
    PALETTE_USE.swap(c.w(1) as u32, std::sync::atomic::Ordering::Relaxed)
}

fn get_system_palette_use(_c: &mut Call) -> u32 {
    PALETTE_USE.load(std::sync::atomic::Ordering::Relaxed)
}

fn is_gdi_object(c: &mut Call) -> u32 {
    gdi32::is_object(c.w(0) as u32) as u32
}

// ---- printing and common dialog boxes -------------------------------------------------------

/// StartDoc and the others: there is no printer (SP_ERROR).
fn no_printer(_c: &mut Call) -> u32 {
    0xFFFF
}

/// GetFileTitle(path, buffer, size)
fn get_file_title(c: &mut Call) -> u32 {
    let path = text_at(c.ptr(0));
    let name = path.rsplit(['\\', '/', ':']).next().unwrap_or("");
    if name.is_empty() || name.contains(['*', '?']) {
        return 0xFFFF;
    }
    let name = crate::gui::text::to_ansi(name);
    if name.len() + 1 > c.w(2) as usize {
        return name.len() as u32 + 1; // the size it needs
    }
    super::kernel::put_text(c.ptr(1), c.w(2) as usize, &name);
    0
}

/// A far pointer to a byte of a global block, which may be larger than a segment.
pub(super) fn far_in_block(sel: u16, at: u32) -> u32 {
    far(sel + ((at >> 16) as u16) * 8, at as u16)
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "GDI", name: "COMBINERGN", sig: "wwww", f: combine_rgn },
    Impl { module: "GDI", name: "GETCLIPRGN", sig: "w", f: get_clip_rgn },
    Impl { module: "GDI", name: "EXTFLOODFILL", sig: "wwwlw", f: ext_flood_fill },
    Impl { module: "GDI", name: "OFFSETRGN", sig: "www", f: offset_rgn },
    Impl { module: "GDI", name: "SETRECTRGN", sig: "wwwww", f: set_rect_rgn },
    Impl { module: "GDI", name: "PTINREGION", sig: "www", f: pt_in_region },
    Impl { module: "GDI", name: "RECTINREGION", sig: "wp", f: rect_in_region },
    Impl { module: "GDI", name: "RECTINREGIONOLD", sig: "wp", f: rect_in_region },
    Impl { module: "GDI", name: "CREATEELLIPTICRGNINDIRECT", sig: "p", f: create_elliptic_rgn_indirect },
    Impl { module: "GDI", name: "CREATEPOLYGONRGN", sig: "pww", f: create_polygon_rgn },
    Impl { module: "GDI", name: "PAINTRGN", sig: "ww", f: paint_rgn },
    Impl { module: "GDI", name: "FILLRGN", sig: "www", f: fill_rgn },
    Impl { module: "GDI", name: "FRAMERGN", sig: "wwwww", f: frame_rgn },
    Impl { module: "GDI", name: "INVERTRGN", sig: "ww", f: invert_rgn },
    Impl { module: "USER", name: "GETUPDATERGN", sig: "www", f: get_update_rgn },
    Impl { module: "USER", name: "INVALIDATERGN", sig: "www", f: invalidate_rgn },
    Impl { module: "USER", name: "VALIDATERGN", sig: "ww", f: validate_rgn },
    Impl { module: "GDI", name: "ROUNDRECT", sig: "wwwwwww", f: round_rect },
    Impl { module: "GDI", name: "FLOODFILL", sig: "wwwl", f: flood_fill },
    Impl { module: "GDI", name: "GETTEXTEXTENTPOINT", sig: "wpwp", f: get_text_extent_point },
    Impl { module: "GDI", name: "GETCHARWIDTH", sig: "wwwp", f: get_char_width },
    Impl { module: "GDI", name: "GETCHARABCWIDTHS", sig: "wwwp", f: get_char_abc_widths },
    Impl { module: "GDI", name: "GETDCORG", sig: "w", f: get_dc_org },
    Impl { module: "GDI", name: "GETVIEWPORTORG", sig: "w", f: get_viewport_org },
    Impl { module: "GDI", name: "OFFSETVIEWPORTORG", sig: "www", f: offset_viewport_org },
    Impl { module: "GDI", name: "SCALEWINDOWEXT", sig: "wwwww", f: scale_window_ext },
    Impl { module: "GDI", name: "SCALEVIEWPORTEXT", sig: "wwwww", f: scale_viewport_ext },
    Impl { module: "GDI", name: "PTVISIBLE", sig: "www", f: pt_visible },
    Impl { module: "GDI", name: "SETSYSTEMPALETTEUSE", sig: "ww", f: set_system_palette_use },
    Impl { module: "GDI", name: "GETSYSTEMPALETTEUSE", sig: "w", f: get_system_palette_use },
    Impl { module: "GDI", name: "ISGDIOBJECT", sig: "w", f: is_gdi_object },
    Impl { module: "GDI", name: "SETMAPPERFLAGS", sig: "wl", f: zero },
    Impl { module: "GDI", name: "GETPOLYFILLMODE", sig: "w", f: one }, // ALTERNATE
    Impl { module: "GDI", name: "GETSTRETCHBLTMODE", sig: "w", f: one },
    Impl { module: "GDI", name: "STARTDOC", sig: "wp", f: no_printer },
    Impl { module: "GDI", name: "ENDDOC", sig: "w", f: no_printer },
    Impl { module: "GDI", name: "STARTPAGE", sig: "w", f: no_printer },
    Impl { module: "GDI", name: "ENDPAGE", sig: "w", f: no_printer },
    Impl { module: "GDI", name: "SETABORTPROC", sig: "wl", f: no_printer },
    Impl { module: "COMMDLG", name: "ORD5", sig: "p", f: zero }, // ChooseColor: as if the user gave up
    Impl { module: "COMMDLG", name: "ORD15", sig: "p", f: zero }, // ChooseFont
    Impl { module: "COMMDLG", name: "ORD20", sig: "p", f: zero }, // PrintDlg
    Impl { module: "COMMDLG", name: "ORD27", sig: "ppw", f: get_file_title },
];
