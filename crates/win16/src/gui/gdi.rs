//! gdi32.dll — software drawing. A DC draws on a window's buffer or, if it has
//! a selected bitmap (memory DC), on that bitmap's pixels.

mod bitmap;
mod blit;
mod dib;
mod objects;
mod section;
mod text;

mod mapping;

mod region;

mod shapes;

pub use bitmap::*;
pub use blit::*;
pub use dib::{VGA, get_dib_lines, set_dib_lines, stretch_dib};
pub use objects::*;
pub use section::*;
pub use text::*;

pub use mapping::*;

pub use region::*;

pub use shapes::*;

use super::draw::Buf;

use super::{cursor, palette};

use std::collections::BTreeMap;

use std::sync::atomic::{AtomicBool, Ordering};

use std::sync::{Arc, Mutex};

/// What a brush fills with.
#[derive(Clone)]
pub enum Paint {
    /// The null brush.
    Nothing,
    Solid(u32),
    /// One of the six HS_ line patterns, and its color.
    Hatch(u32, u32),
    /// A picture. `mono`: its black and white become the text and the background colors of the DC.
    Tile {
        w: i32,
        h: i32,
        px: Arc<[u32]>,
        mono: bool,
    },
}

/// A 16-bit LOGFONT: height, width, escapement, orientation and weight, four words of options, and 32 letters of name.
pub type LogFont = [u16; 25];

#[derive(Clone)]
enum Obj {
    Brush(Paint),
    /// `None` = null pen (no outline).
    Pen(Option<u32>),
    Font {
        fnt: u32,
        /// The LOGFONT it was created with, for GetObject.
        log: LogFont,
    },
    /// Pixels 0xFFRRGGBB, top to bottom.
    /// `mono`: created as 1 bit per pixel (its bits are read and written in that format); any other bitmap
    /// has the 32 bits per pixel the device reports.
    Bitmap {
        w: i32,
        h: i32,
        px: Vec<u32>,
        mono: bool,
    },
    Region(Region),
}

#[derive(Clone)]
struct Dc {
    hwnd: u32,
    /// Selected bitmap (memory DC); 0 = draws on window `hwnd`.
    bitmap: u32,
    /// The 1x1 bitmap a memory DC is created with, deleted with it.
    own_bitmap: u32,
    brush: u32,
    pen: u32,
    font: u32,
    text_color: u32,
    bk_color: u32,
    transparent: bool,
    pos: (i32, i32),
    /// SetTextAlign: TA_UPDATECP=1, TA_RIGHT=2, TA_CENTER=6, TA_BOTTOM=8, TA_BASELINE=24.
    align: u32,
    /// Logical palette selected (0 = the default one).
    palette: u32,
    /// Clipping region: nothing is drawn outside it.
    clip: Option<Region>,
    map: Map,
    /// How lines and shapes mix with what is below: R2_COPYPEN = 13.
    rop2: u32,
    brush_org: (i32, i32),
    /// States kept by SaveDC.
    saved: Vec<Dc>,
}

impl Dc {
    fn new(hwnd: u32, bitmap: u32) -> Dc {
        Dc {
            hwnd,
            bitmap,
            own_bitmap: 0,
            brush: STOCK_BASE,     // WHITE_BRUSH
            pen: STOCK_BASE + 7,   // BLACK_PEN
            font: STOCK_BASE + 17, // DEFAULT_GUI_FONT
            text_color: 0,
            bk_color: 0xFFFFFF,
            transparent: false,
            pos: (0, 0),
            align: 0,
            palette: 0,
            clip: None,
            map: Map::TEXT,
            rop2: R2_COPYPEN,
            brush_org: (0, 0),
            saved: Vec::new(),
        }
    }
}

struct Gdi {
    objs: BTreeMap<u32, Obj>,
    dcs: BTreeMap<u32, Dc>,
    next: u32,
}

impl Gdi {
    fn new_handle(&mut self) -> u32 {
        let (objs, dcs) = (&self.objs, &self.dcs);
        super::next_handle(&mut self.next, 0x1000, |h| objs.contains_key(&h) || dcs.contains_key(&h))
    }

    fn add_dc(&mut self, dc: Dc) -> u32 {
        let h = self.new_handle();
        if h != 0 {
            self.dcs.insert(h, dc);
        }
        h
    }
}

static GDI: Mutex<Gdi> = Mutex::new(Gdi { objs: BTreeMap::new(), dcs: BTreeMap::new(), next: 0x1000 });

/// COLORREF (0x00BBGGRR) -> pixel 0xFFRRGGBB. It can also be the number of a palette entry (0x0100nnnn).
pub fn colorref_to_px(c: u32) -> u32 {
    if c >> 24 == 1 {
        return if palette::enabled() { palette::pixel(c & 0xFF) } else { palette::pixel_without_screen(c & 0xFFFF) };
    }
    0xFF00_0000 | ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
}

fn px_to_colorref(p: u32) -> u32 {
    ((p & 0xFF) << 16) | (p & 0xFF00) | ((p >> 16) & 0xFF)
}

fn lookup(g: &Gdi, h: u32) -> Option<Obj> {
    if (STOCK_BASE..STOCK_BASE + 32).contains(&h) { stock(h - STOCK_BASE) } else { g.objs.get(&h).cloned() }
}

fn add_locked(g: &mut Gdi, obj: Obj) -> u32 {
    let h = g.new_handle();
    if h != 0 {
        g.objs.insert(h, obj);
    }
    h
}

fn add(obj: Obj) -> u32 {
    add_locked(&mut GDI.lock().unwrap(), obj)
}

/// Window that a DC draws on (0 = a bitmap).
pub fn window_of(hdc: u32) -> u32 {
    GDI.lock().unwrap().dcs.get(&hdc).map_or(0, |d| d.hwnd)
}

// ---- DCs ----------------------------------------------------------------------------------

pub fn dc_for_window(hwnd: u32) -> u32 {
    let mut g = GDI.lock().unwrap();
    g.add_dc(Dc::new(hwnd, 0))
}

/// A DC of the whole screen, on which nothing can be drawn: programs only ask about it.
pub fn screen_dc() -> u32 {
    dc_for_window(1)
}

pub fn release_dc(h: u32) {
    GDI.lock().unwrap().dcs.remove(&h);
}

/// Runs `f` on the DC's target pixels (window or bitmap). `f` must not call GDI.
/// A DIB section's memory is read before and the pixels `f` changed are written back after.
pub fn with_dc_target<R>(hdc: u32, f: impl FnOnce(&mut [u32], i32, i32) -> R) -> Option<R> {
    with_dc_lines(hdc, (0, i32::MAX), f)
}

thread_local! {
    static KEPT: std::cell::Cell<Vec<u32>> = const { std::cell::Cell::new(Vec::new()) };
}

/// The same, for an `f` that only draws on the lines from `top` to `bottom`: with a clipping region, the others do not have
/// to be kept.
fn with_dc_lines<R>(hdc: u32, (top, bottom): (i32, i32), f: impl FnOnce(&mut [u32], i32, i32) -> R) -> Option<R> {
    let (hwnd, bmp, clip) = {
        let g = GDI.lock().unwrap();
        let d = g.dcs.get(&hdc)?;
        (d.hwnd, d.bitmap, d.clip.clone())
    };
    let f = |px: &mut [u32], w: i32, h: i32| {
        let Some(clip) = clip else { return f(px, w, h) };
        let top = top.clamp(0, h);
        let bottom = bottom.clamp(top, h);
        let lines = (top * w) as usize..(bottom * w) as usize;
        // the memory of the last time: asking the system for it takes longer than the drawing
        let mut kept = KEPT.take();
        kept.clear();
        kept.extend_from_slice(&px[lines.clone()]);
        let result = f(px, w, h);
        for [l, t, r, b] in clip {
            let (l, r) = (l.max(0), r.min(w));
            for y in t.max(top)..b.min(bottom) {
                if l < r {
                    let line = (y * w + l) as usize..(y * w + r) as usize;
                    kept[line.start - lines.start..line.end - lines.start].copy_from_slice(&px[line]);
                }
            }
        }
        px[lines].copy_from_slice(&kept);
        KEPT.set(kept);
        result
    };
    if bmp != 0 {
        let dib = DIBS.lock().unwrap().get(&bmp).cloned();
        let mut g = GDI.lock().unwrap();
        return match g.objs.get_mut(&bmp) {
            Some(Obj::Bitmap { w, h, px, .. }) => {
                let (w, h) = (*w, *h);
                let Some(dib) = dib else { return Some(f(px, w, h)) };
                unsafe { dib.load(px, w, h) };
                let before = px.clone();
                let r = f(px, w, h);
                unsafe { dib.store(px, &before, w, h) };
                Some(r)
            }
            _ => None,
        };
    }
    super::user::with_buf(hwnd, f)
}

/// Copies the region (sx, sy, w, h) of the DC; pixels outside the target become black.
fn read_region(hdc: u32, sx: i32, sy: i32, w: i32, h: i32) -> Option<Vec<u32>> {
    let bmp = GDI.lock().unwrap().dcs.get(&hdc)?.bitmap;
    if let Some(dib) = DIBS.lock().unwrap().get(&bmp) {
        // straight from its memory, without the rest of the picture
        let (bw, bh, _) = bitmap_size(bmp)?;
        let mut out = vec![0xFF00_0000; (w.max(0) * h.max(0)) as usize];
        let (x0, x1) = (sx.max(0), (sx + w).min(bw));
        if x0 >= x1 {
            return Some(out);
        }
        for y in sy.max(0)..(sy + h).min(bh) {
            let at = ((y - sy) * w + x0 - sx) as usize;
            unsafe { dib.load_row(&mut out[at..at + (x1 - x0) as usize], x0 as usize, y, bh) };
        }
        return Some(out);
    }
    // it only reads: there are no lines to be kept
    with_dc_lines(hdc, (0, 0), |px, bw, bh| {
        let mut out = Vec::with_capacity((w.max(0) * h.max(0)) as usize);
        for y in 0..h {
            for x in 0..w {
                let (tx, ty) = (sx + x, sy + y);
                out.push(if tx >= 0 && ty >= 0 && tx < bw && ty < bh {
                    px[(ty * bw + tx) as usize]
                } else {
                    0xFF00_0000
                });
            }
        }
        out
    })
}

#[allow(non_snake_case)]
pub extern "stdcall" fn CreateCompatibleDC(_hdc: u32) -> u32 {
    let mut g = GDI.lock().unwrap();
    let bmp = add_locked(&mut g, Obj::Bitmap { w: 1, h: 1, px: vec![0xFF00_0000], mono: false }); // default 1x1 bitmap
    g.add_dc(Dc { own_bitmap: bmp, ..Dc::new(0, bmp) })
}

#[allow(non_snake_case)]
pub extern "stdcall" fn DeleteDC(hdc: u32) -> i32 {
    let mut g = GDI.lock().unwrap();
    let Some(dc) = g.dcs.remove(&hdc) else { return 0 };
    g.objs.remove(&dc.own_bitmap);
    1
}

#[allow(non_snake_case)]
pub extern "stdcall" fn GetDeviceCaps(_hdc: u32, idx: u32) -> i32 {
    // millimeters, at the 96 pixels per inch reported below
    let mm = |pixels: usize| (pixels * 254 / 960) as i32;
    match idx {
        2 => 1,                                // TECHNOLOGY: raster display
        4 => mm(super::user::desktop_w()),     // HORZSIZE
        6 => mm(super::user::desktop_h()),     // VERTSIZE
        8 => super::user::desktop_w() as i32,  // HORZRES
        10 => super::user::desktop_h() as i32, // VERTRES
        12 if palette::enabled() => 8,         // BITSPIXEL
        24 if palette::enabled() => 20,        // NUMCOLORS: the fixed ones
        38 if palette::enabled() => 0x3B99,    // RASTERCAPS: bitmaps, DIBs, stretching and a palette
        104 if palette::enabled() => 256,      // SIZEPALETTE
        106 if palette::enabled() => 20,       // NUMRESERVED
        108 if palette::enabled() => 18,       // COLORRES
        12 => 32,                              // BITSPIXEL
        14 => 1,                               // PLANES
        16 | 18 => -1,                         // NUMBRUSHES, NUMPENS: any
        24 => 4096,                            // NUMCOLORS: some programs take -1 for black and white
        28 => 0x0F,                            // CURVECAPS: circles, pies, chords, ellipses
        30 => 0x02,                            // LINECAPS: polylines
        32 => 0x0F,                            // POLYGONALCAPS: polygons, rectangles, scan lines
        36 => 1,                               // CLIPCAPS: rectangles
        38 => 0x3A99,                          // RASTERCAPS: the same without the palette
        40 | 42 => 36,                         // ASPECTX / Y
        44 => 51,                              // ASPECTXY
        88 | 90 => 96,                         // LOGPIXELSX / Y
        _ => 0,
    }
}

// ---- DC state -----------------------------------------------------------------------------

#[allow(non_snake_case)]
pub extern "stdcall" fn SetTextColor(hdc: u32, c: u32) -> u32 {
    let mut g = GDI.lock().unwrap();
    g.dcs.get_mut(&hdc).map_or(u32::MAX, |d| std::mem::replace(&mut d.text_color, c))
}

#[allow(non_snake_case)]
pub extern "stdcall" fn SetBkColor(hdc: u32, c: u32) -> u32 {
    let mut g = GDI.lock().unwrap();
    g.dcs.get_mut(&hdc).map_or(u32::MAX, |d| std::mem::replace(&mut d.bk_color, c))
}

#[allow(non_snake_case)]
pub extern "stdcall" fn SetBkMode(hdc: u32, mode: u32) -> u32 {
    let mut g = GDI.lock().unwrap();
    g.dcs.get_mut(&hdc).map_or(0, |d| {
        let old = if d.transparent { 1 } else { 2 };
        d.transparent = mode == 1; // TRANSPARENT
        old
    })
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn MoveToEx(hdc: u32, x: i32, y: i32, old: *mut i32) -> i32 {
    unsafe {
        let mut g = GDI.lock().unwrap();
        let Some(dc) = g.dcs.get_mut(&hdc) else { return 0 };
        if !old.is_null() {
            *old = dc.pos.0;
            *old.add(1) = dc.pos.1;
        }
        dc.pos = (x, y);
        1
    }
}

/// Fill and outline color of the DC.
fn style_of(hdc: u32) -> Option<(Option<Ink>, Option<u32>)> {
    let g = GDI.lock().unwrap();
    let dc = g.dcs.get(&hdc)?;
    let brush = match lookup(&g, dc.brush) {
        Some(Obj::Brush(p)) => ink(&p, dc),
        _ => None,
    };
    let pen = match lookup(&g, dc.pen) {
        Some(Obj::Pen(c)) => c,
        _ => None,
    };
    Some((brush, pen))
}

// ---- drawing ------------------------------------------------------------------------------

#[allow(non_snake_case)]
pub extern "stdcall" fn LineTo(hdc: u32, x1: i32, y1: i32) -> i32 {
    let Some((_, pen)) = style_of(hdc) else { return 0 };
    let from = {
        let mut g = GDI.lock().unwrap();
        let dc = g.dcs.get_mut(&hdc).unwrap();
        std::mem::replace(&mut dc.pos, (x1, y1))
    };
    let Some(c) = pen else { return 1 };
    // Windows leaves the last point out; it only shows where a line mixed with what is below meets another
    let whole = rop2_of(hdc) == R2_COPYPEN;
    let color = colorref_to_px(c);
    draw_mixed(hdc, |b| {
        line_points(from, (x1, y1), |x, y| {
            if whole || (x, y) != (x1, y1) {
                b.put(x, y, color);
            }
        })
    });
    1
}

#[allow(non_snake_case)]
pub extern "stdcall" fn GetPixel(hdc: u32, x: i32, y: i32) -> u32 {
    with_dc_target(hdc, |px, w, h| {
        if x >= 0 && y >= 0 && x < w && y < h { px_to_colorref(px[(y * w + x) as usize]) } else { u32::MAX }
    })
    .unwrap_or(u32::MAX)
}

#[allow(non_snake_case)]
pub extern "stdcall" fn SetPixel(hdc: u32, x: i32, y: i32, c: u32) -> u32 {
    with_dc_target(hdc, |px, w, h| {
        if x >= 0 && y >= 0 && x < w && y < h {
            px[(y * w + x) as usize] = colorref_to_px(c);
        }
    });
    c
}

/// Polyline: connects the points with the current pen.
pub fn polyline(hdc: u32, pts: &[(i32, i32)]) -> i32 {
    let Some(first) = pts.first() else { return 0 };
    let mut old = [0i32; 2];
    unsafe { MoveToEx(hdc, first.0, first.1, old.as_mut_ptr()) };
    for p in &pts[1..] {
        LineTo(hdc, p.0, p.1);
    }
    1
}

/// Polygon: fills (even-odd rule, scanline) with the brush and outlines with the pen.
pub fn polygon(hdc: u32, pts: &[(i32, i32)]) -> i32 {
    if pts.len() < 3 {
        return polyline(hdc, pts);
    }
    let Some((brush, _)) = style_of(hdc) else { return 0 };
    if let Some(ink) = brush {
        let (ymin, ymax) = (pts.iter().map(|p| p.1).min().unwrap(), pts.iter().map(|p| p.1).max().unwrap());
        draw_mixed(hdc, |buf| {
            for y in ymin.max(0)..=ymax.min(buf.h - 1) {
                region::polygon_line(pts, y).into_iter().for_each(|(x0, x1)| ink.fill(buf, [x0, y, x1, y + 1]));
            }
        });
    }
    let mut closed = pts.to_vec();
    closed.push(pts[0]);
    polyline(hdc, &closed)
}

/// Background color of the DC (COLORREF).
pub fn bk_color_of(hdc: u32) -> u32 {
    GDI.lock().unwrap().dcs.get(&hdc).map_or(0xFF_FFFF, |d| d.bk_color)
}

/// Fills a rectangle of the DC with a color.
pub fn fill(hdc: u32, [l, t, r, b]: [i32; 4], color: u32) {
    let px = colorref_to_px(color);
    with_dc_target(hdc, |buf, w, h| {
        for y in t.max(0)..b.min(h) {
            for x in l.max(0)..r.min(w) {
                buf[(y * w + x) as usize] = px;
            }
        }
    });
}

/// Background mode: 1 = TRANSPARENT, 2 = OPAQUE.
pub fn bk_mode_of(hdc: u32) -> u32 {
    text_style(hdc).map_or(2, |t| if t.1.is_none() { 1 } else { 2 })
}

// ---- state of a DC, regions -------------------------------------------------------------------

/// SaveDC: how many states are kept now.
pub fn save_dc(hdc: u32) -> u32 {
    let mut g = GDI.lock().unwrap();
    let Some(dc) = g.dcs.get_mut(&hdc) else { return 0 };
    let copy = Dc { saved: Vec::new(), ..dc.clone() };
    dc.saved.push(copy);
    dc.saved.len() as u32
}

/// RestoreDC: `level` is what SaveDC returned or, if negative, how many states to go back.
pub fn restore_dc(hdc: u32, level: i32) -> bool {
    let mut g = GDI.lock().unwrap();
    let Some(dc) = g.dcs.get_mut(&hdc) else { return false };
    let at = if level < 0 { dc.saved.len() as i32 + level } else { level - 1 };
    if at < 0 || at as usize >= dc.saved.len() {
        return false;
    }
    let mut saved = std::mem::take(&mut dc.saved);
    saved.truncate(at as usize + 1);
    if let Some(old) = saved.pop() {
        *dc = Dc { saved, ..old };
    }
    true
}

pub fn new_region(region: Region) -> u32 {
    add(Obj::Region(region))
}

/// SelectClipRgn: region 0 removes the clipping.
pub fn select_clip(hdc: u32, region: u32) -> u32 {
    if region != 0 {
        return SelectObject(hdc, region);
    }
    GDI.lock().unwrap().dcs.get_mut(&hdc).map_or(0, |d| {
        d.clip = None;
        2 // SIMPLEREGION
    })
}

pub fn position(hdc: u32) -> (i32, i32) {
    GDI.lock().unwrap().dcs.get(&hdc).map_or((0, 0), |d| d.pos)
}

/// Rectangle: filled with the brush and outlined with the pen.
pub fn rectangle(hdc: u32, [l, t, r, b]: [i32; 4]) -> u32 {
    let Some((brush, pen)) = style_of(hdc) else { return 0 };
    draw_mixed(hdc, |buf| {
        if let Some(ink) = brush {
            ink.fill(buf, [l, t, r, b]);
        }
        if let Some(c) = pen {
            buf.frame(l, t, r, b, colorref_to_px(c), colorref_to_px(c));
        }
    });
    1
}

// ---- logical palettes -------------------------------------------------------------------------

/// SelectPalette: returns the previous one.
pub fn select_palette(hdc: u32, h: u32) -> u32 {
    let mut g = GDI.lock().unwrap();
    let Some(dc) = g.dcs.get_mut(&hdc) else { return 0 };
    let old = if dc.palette == 0 { STOCK_BASE + 15 } else { dc.palette };
    dc.palette = if h == STOCK_BASE + 15 { 0 } else { h };
    old
}

pub fn palette_of(hdc: u32) -> u32 {
    GDI.lock().unwrap().dcs.get(&hdc).map_or(0, |d| d.palette)
}

/// AnimatePalette: the pixels already on the windows and in the bitmaps change too.
pub fn animate_palette(h: u32, start: usize, new: &[palette::Entry]) -> u32 {
    let (count, changed) = palette::set_entries(h, start, new, true);
    if !changed.is_empty() {
        let mut map = [0u32; 256];
        changed.iter().for_each(|&(i, px)| map[i as usize] = px);
        let recolor = |px: &mut [u32]| {
            for p in px {
                let new = map[(*p >> 24) as usize];
                if new != 0 {
                    *p = new;
                }
            }
        };
        super::user::each_buffer(recolor);
        for o in GDI.lock().unwrap().objs.values_mut() {
            if let Obj::Bitmap { px, .. } = o {
                recolor(px);
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_made_with_numbers_of_the_palette_has_its_colors() {
        // 2x1 pixels of 8 bits, whose colors 0 and 1 are the entries 1 and 0 of the palette
        let mut dib = [0u32; 11];
        dib[..4].copy_from_slice(&[40, 2, 1, 8 << 16 | 1]);
        dib[8] = 2;
        dib[10] = 1; // the words 1 and 0
        let (header, bits) = (dib.as_ptr() as usize as u32, [0u8, 1, 0, 0]);
        let palette = palette::create(vec![[10, 20, 30, 0], [200, 100, 50, 0]]);
        let hdc = CreateCompatibleDC(0);
        select_palette(hdc, palette);
        let bitmap = unsafe { CreateDIBitmap(hdc, header, 4, bits.as_ptr() as usize as u32, header, 1) };
        let Some(Obj::Bitmap { px, .. }) = GDI.lock().unwrap().objs.get(&bitmap).cloned() else { panic!() };
        assert_eq!(px, [0xFFC8_6432, 0xFF0A_141E]);
        release_dc(hdc);
    }

    #[test]
    fn a_font_keeps_its_description() {
        let mut log = [0; 25];
        (log[0], log[4], log[9]) = (20, 700, u16::from_le_bytes(*b"Ar"));
        let font = create_font(0, log);
        assert_eq!(logical_font(font), Some(log));
        DeleteObject(font);
        assert_eq!(logical_font(font), None);
        assert_eq!(logical_font(STOCK_BASE + 13).map(|l| l[9].to_le_bytes()), Some(*b"MS"));
    }

    /// A bottom-up DIB: rows are stored last first, and only the pixels GDI changed go back to memory.
    #[test]
    fn dib_section_memory() {
        let (w, h) = (3, 2);
        // 8 bits per pixel, rows of 4 bytes; palette: black, red, and red again
        let mut mem = vec![1u8, 0, 2, 0, 0, 1, 0, 0];
        let dib = Dib {
            bits: mem.as_mut_ptr() as usize,
            stride: 4,
            bpp: 8,
            top_down: false,
            pal: vec![0xFF00_0000, 0xFFFF_0000, 0xFFFF_0000],
            masks: [0; 3],
        };
        let mut px = vec![0; 6];
        unsafe { dib.load(&mut px, w, h) };
        assert_eq!(px, [0xFF00_0000, 0xFFFF_0000, 0xFF00_0000, 0xFFFF_0000, 0xFF00_0000, 0xFFFF_0000]);
        let before = px.clone();
        px[1] = 0xFF00_0000; // top row, middle: black
        unsafe { dib.store(&px, &before, w, h) };
        // index 2 (a duplicate red) is kept where nothing changed
        assert_eq!(mem, [1, 0, 2, 0, 0, 0, 0, 0]);

        // 16 bits, 5-6-5
        let mut mem16 = vec![0u8; 4];
        let dib16 = Dib {
            bits: mem16.as_mut_ptr() as usize,
            stride: 4,
            bpp: 16,
            top_down: true,
            pal: Vec::new(),
            masks: [0xF800, 0x07E0, 0x001F],
        };
        let px16 = [0xFFFF_FFFF, 0xFF00_FF00];
        unsafe { dib16.store(&px16, &[0, 0], 2, 1) };
        assert_eq!(mem16, [0xFF, 0xFF, 0xE0, 0x07]);
        let mut back = [0u32; 2];
        unsafe { dib16.load(&mut back, 2, 1) };
        assert_eq!(back, px16);
    }
}
