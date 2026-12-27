//! gdi32.dll — software drawing. A DC draws on a window's buffer or, if it has
//! a selected bitmap (memory DC), on that bitmap's pixels.

mod dib;
mod mapping;
mod region;
mod shapes;
pub use dib::{VGA, get_dib_lines, set_dib_lines, stretch_dib};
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

/// The LOGFONT of the fonts of the system.
fn system_font() -> LogFont {
    let mut log = [0; 25];
    (log[0], log[4]) = (super::text::LINE_H as u16, 400);
    for (word, pair) in log[9..].iter_mut().zip(b"MS Sans Serif\0".chunks(2)) {
        *word = u16::from_le_bytes([pair[0], pair[1]]);
    }
    log
}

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

/// COLORREF (0x00BBGGRR) -> pixel 0xFFRRGGBB. On a 256-color screen it can also be the number of a palette entry
/// (0x0100nnnn).
pub fn colorref_to_px(c: u32) -> u32 {
    if c >> 24 == 1 && palette::enabled() {
        return palette::pixel(c & 0xFF);
    }
    0xFF00_0000 | ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
}

fn px_to_colorref(p: u32) -> u32 {
    ((p & 0xFF) << 16) | (p & 0xFF00) | ((p >> 16) & 0xFF)
}

/// System colors (COLOR_*), as COLORREF.
pub static DESKTOP_COLOR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x808000);

/// The ones the program changed, only for itself.
static SYS_COLORS: Mutex<BTreeMap<u32, u32>> = Mutex::new(BTreeMap::new());

/// SetSysColors. The color of the desktop is not the program's.
pub fn set_sys_color(i: u32, color: u32) {
    if i != 1 {
        SYS_COLORS.lock().unwrap().insert(i, color & 0xFF_FFFF);
    }
}

pub fn sys_color(i: u32) -> u32 {
    if let Some(color) = SYS_COLORS.lock().unwrap().get(&i) {
        return *color;
    }
    match i {
        1 => DESKTOP_COLOR.load(Ordering::Relaxed), // DESKTOP (default: teal)
        2 | 13 => 0x800000,                         // ACTIVECAPTION, HIGHLIGHT
        5 | 9 | 14 | 20 => 0xFFFFFF,                // WINDOW, CAPTIONTEXT, HIGHLIGHTTEXT, BTNHIGHLIGHT
        6..=8 => 0x000000,                          // WINDOWFRAME, MENUTEXT, WINDOWTEXT
        18 | 19 => 0x000000,                        // BTNTEXT, INACTIVECAPTIONTEXT
        16 | 17 => 0x808080,                        // BTNSHADOW, GRAYTEXT
        _ => 0xC0C0C0,
    }
}

fn stock(i: u32) -> Option<Obj> {
    Some(match i {
        0 => Obj::Brush(Paint::Solid(0xFFFFFF)),
        1 => Obj::Brush(Paint::Solid(0xC0C0C0)),
        2 => Obj::Brush(Paint::Solid(0x808080)),
        3 => Obj::Brush(Paint::Solid(0x404040)),
        4 => Obj::Brush(Paint::Solid(0x000000)),
        5 => Obj::Brush(Paint::Nothing),
        6 => Obj::Pen(Some(0xFFFFFF)),
        7 => Obj::Pen(Some(0x000000)),
        8 => Obj::Pen(None),
        10..=17 => Obj::Font { fnt: 0, log: system_font() },
        _ => return None,
    })
}

const STOCK_BASE: u32 = 0x0F00;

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

/// Color (COLORREF) of a brush; `None` if it is null, a picture or not a brush.
pub fn brush_color(h: u32) -> Option<u32> {
    match brush_paint(h)? {
        Paint::Solid(c) | Paint::Hatch(_, c) => Some(c),
        _ => None,
    }
}

pub fn brush_paint(h: u32) -> Option<Paint> {
    match lookup(&GDI.lock().unwrap(), h) {
        Some(Obj::Brush(p)) => Some(p),
        _ => None,
    }
}

/// Color (COLORREF) of a pen; `Some(None)` is the null pen.
pub fn pen_color(h: u32) -> Option<Option<u32>> {
    match lookup(&GDI.lock().unwrap(), h) {
        Some(Obj::Pen(c)) => Some(c),
        _ => None,
    }
}

pub fn new_brush(p: Paint) -> u32 {
    add(Obj::Brush(p))
}

pub fn is_object(h: u32) -> bool {
    lookup(&GDI.lock().unwrap(), h).is_some()
}

/// Window that a DC draws on (0 = a bitmap).
pub fn window_of(hdc: u32) -> u32 {
    GDI.lock().unwrap().dcs.get(&hdc).map_or(0, |d| d.hwnd)
}

/// Bitmap dimension (SetBitmapDimension/GetBitmapDimension): just a value stored per handle.
static BMP_DIM: Mutex<BTreeMap<u32, (i32, i32)>> = Mutex::new(BTreeMap::new());

pub fn set_bitmap_dim(h: u32, x: i32, y: i32) -> (i32, i32) {
    BMP_DIM.lock().unwrap().insert(h, (x, y)).unwrap_or((0, 0))
}

pub fn get_bitmap_dim(h: u32) -> (i32, i32) {
    BMP_DIM.lock().unwrap().get(&h).copied().unwrap_or((0, 0))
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
    let (hwnd, bmp, clip) = {
        let g = GDI.lock().unwrap();
        let d = g.dcs.get(&hdc)?;
        (d.hwnd, d.bitmap, d.clip.clone())
    };
    let f = |px: &mut [u32], w: i32, h: i32| {
        let Some(clip) = clip else { return f(px, w, h) };
        let mut kept = px.to_vec();
        let result = f(px, w, h);
        for [l, t, r, b] in clip {
            let (l, r) = (l.max(0), r.min(w));
            for y in t.max(0)..b.min(h) {
                if l < r {
                    let line = (y * w + l) as usize..(y * w + r) as usize;
                    kept[line.clone()].copy_from_slice(&px[line]);
                }
            }
        }
        px.copy_from_slice(&kept);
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
    with_dc_target(hdc, |px, bw, bh| {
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

// ---- DIB decoding (used by LoadBitmap and the like) ---------------------------------------

/// Decodes a DIB (BITMAPINFOHEADER + palette + pixels) to (w, h, top-down pixels).
pub unsafe fn decode_dib(hdr: u32, bits_at: Option<u32>) -> Option<(i32, i32, Vec<u32>)> {
    unsafe { decode_dib_rows(hdr, bits_at, None, None) }
}

/// `indices`: the color table has the numbers of entries of this palette (DIB_PAL_COLORS). `rows`: only this many lines are in
/// memory.
unsafe fn decode_dib_rows(
    hdr: u32,
    bits_at: Option<u32>,
    indices: Option<u32>,
    rows: Option<i32>,
) -> Option<(i32, i32, Vec<u32>)> {
    unsafe {
        // The DIB may be at an unaligned address (e.g. inside a resource block): unaligned read.
        let rd32 = |o: u32| std::ptr::read_unaligned((hdr + o) as usize as *const u32);
        let rd16 = |o: u32| std::ptr::read_unaligned((hdr + o) as usize as *const u16) as u32;
        let size = rd32(0);
        if size < 12 {
            return None;
        }
        // the older BITMAPCOREHEADER has sizes of 16 bits and colors of 3 bytes
        let is_core = size == 12;
        let (w, h_raw, bpp, comp) = if is_core {
            (rd16(4) as i32, rd16(6) as i32, rd16(10), 0)
        } else {
            (rd32(4) as i32, rd32(8) as i32, rd16(14), rd32(16))
        };
        let each = if is_core { 3 } else { 4 };
        let rle = matches!((comp, bpp), (1, 8) | (2, 4));
        if comp != 0 && comp != 3 && !rle {
            return None;
        }
        let h = rows.unwrap_or(h_raw.abs()).min(h_raw.abs());
        let top_down = h_raw < 0;
        let ncolors = if bpp <= 8 {
            match if is_core { 0 } else { rd32(32) } {
                0 => 1 << bpp,
                n => n,
            }
        } else {
            0
        };
        let pal = hdr + size + if comp == 3 && size == 40 { 12 } else { 0 };
        let bits = bits_at.unwrap_or(pal + ncolors * if indices.is_some() { 2 } else { each });
        let mut table: Vec<u32> = (0..ncolors)
            .map(|i| {
                let c = |o| *((pal + i * each + o) as usize as *const u8) as u32;
                if let Some(h) = indices {
                    let n = std::ptr::read_unaligned((pal + i * 2) as usize as *const u16);
                    palette::pixel_in(h, n as u32)
                } else {
                    0xFF00_0000 | (c(2) << 16) | (c(1) << 8) | c(0)
                }
            })
            .collect();
        if bpp == 8 && indices.is_none() {
            palette::mark(&mut table);
        }
        let color = |i: u8| table.get(i as usize).copied().unwrap_or(0xFF00_0000);
        if rle {
            let size = match rd32(20) as usize {
                0 => (w as usize + 4) * h as usize * 2, // not told: the end mark comes before
                n => n,
            };
            let next = (0..size).map(|i| *((bits as usize + i) as *const u8));
            return Some((w, h, dib::unpack_rle(next, bpp == 4, w, h).into_iter().map(color).collect()));
        }
        let stride = (w as u32 * bpp).div_ceil(32) * 4;
        let mut px = vec![0xFF00_0000u32; (w * h) as usize];
        for y in 0..h {
            let src_row = if top_down { y } else { h - 1 - y };
            let row = bits + src_row as u32 * stride;
            for x in 0..w as u32 {
                let b = |o: u32| *((row + o) as usize as *const u8) as u32;
                let idx_color = |i: u32| table[i.min(ncolors.saturating_sub(1)) as usize];
                px[(y * w + x as i32) as usize] = match bpp {
                    1 => idx_color((b(x / 8) >> (7 - x % 8)) & 1),
                    4 => idx_color(if x % 2 == 0 { b(x / 2) >> 4 } else { b(x / 2) & 0xF }),
                    8 => idx_color(b(x)),
                    16 => {
                        let v = b(x * 2) | (b(x * 2 + 1) << 8);
                        let (r, g, bl) = ((v >> 10) & 31, (v >> 5) & 31, v & 31);
                        0xFF00_0000 | ((r * 255 / 31) << 16) | ((g * 255 / 31) << 8) | (bl * 255 / 31)
                    }
                    24 => 0xFF00_0000 | (b(x * 3 + 2) << 16) | (b(x * 3 + 1) << 8) | b(x * 3),
                    32 => 0xFF00_0000 | (b(x * 4 + 2) << 16) | (b(x * 4 + 1) << 8) | b(x * 4),
                    _ => return None,
                };
            }
        }
        Some((w, h, px))
    }
}

// ---- objects ------------------------------------------------------------------------------

#[allow(non_snake_case)]
pub extern "stdcall" fn GetStockObject(i: u32) -> u32 {
    if stock(i).is_some() { STOCK_BASE + i } else { 0 }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn CreateSolidBrush(color: u32) -> u32 {
    add(Obj::Brush(Paint::Solid(color)))
}

#[allow(non_snake_case)]
pub extern "stdcall" fn CreatePen(style: u32, _width: i32, color: u32) -> u32 {
    add(Obj::Pen(if style == 5 { None } else { Some(color) })) // PS_NULL = 5
}

/// The program passes less than it says to CreateBitmap: its color bitmaps start black.
pub static IGNORE_COLOR_BITS: AtomicBool = AtomicBool::new(false);

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn CreateBitmap(w: i32, h: i32, _planes: u32, bpp: u32, bits: *const u8) -> u32 {
    unsafe {
        let (w, h) = (w.max(1), h.max(1));
        let mut px = vec![0xFF00_0000u32; (w * h) as usize];
        if bpp == 1 && !bits.is_null() {
            let stride = ((w + 15) / 16 * 2) as usize; // lines aligned to 16 bits
            for y in 0..h as usize {
                for x in 0..w as usize {
                    if *bits.add(y * stride + x / 8) & (0x80 >> (x % 8)) != 0 {
                        px[y * w as usize + x] = 0xFFFF_FFFF;
                    }
                }
            }
        }
        if bpp == 32 && !bits.is_null() && !IGNORE_COLOR_BITS.load(Ordering::Relaxed) {
            let n = bits_stride(w, false) * h as usize;
            set_bitmap_bits(w, h, &mut px, false, std::slice::from_raw_parts(bits, n));
        }
        add(Obj::Bitmap { w, h, px, mono: bpp == 1 })
    }
}

// ---- GetBitmapBits / SetBitmapBits ----------------------------------------------------------

/// Bytes per row of a bitmap's bits: lines of 16-bit words for monochrome, 4 bytes per pixel otherwise.
fn bits_stride(w: i32, mono: bool) -> usize {
    if mono { (w as usize).div_ceil(16) * 2 } else { w as usize * 4 }
}

/// The bits of a bitmap as a program reads them: monochrome bitmaps are 1 bit per pixel (1 = white),
/// the others 32 bits per pixel (B, G, R, 0), top line first.
fn bitmap_bits(w: i32, h: i32, px: &[u32], mono: bool) -> Vec<u8> {
    let stride = bits_stride(w, mono);
    let mut out = vec![0u8; stride * h as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let p = px[y * w as usize + x];
            if mono {
                if p & 0xFF_FFFF != 0 {
                    out[y * stride + x / 8] |= 0x80 >> (x % 8);
                }
            } else {
                out[y * stride + x * 4..y * stride + x * 4 + 3].copy_from_slice(&[
                    p as u8,
                    (p >> 8) as u8,
                    (p >> 16) as u8,
                ]);
            }
        }
    }
    out
}

/// Replaces the first `bits.len()` bytes worth of a bitmap's pixels (same format as `bitmap_bits`); a pixel
/// that `bits` only covers in part is left as it was. Returns how many bytes were used.
fn set_bitmap_bits(w: i32, h: i32, px: &mut [u32], mono: bool, bits: &[u8]) -> usize {
    let stride = bits_stride(w, mono);
    let used = bits.len().min(stride * h as usize);
    for y in 0..h as usize {
        for x in 0..w as usize {
            let at = y * stride + if mono { x / 8 } else { x * 4 };
            let need = if mono { at + 1 } else { at + 3 };
            if need > used {
                continue;
            }
            px[y * w as usize + x] = if mono {
                if bits[at] & (0x80 >> (x % 8)) != 0 { 0xFFFF_FFFF } else { 0xFF00_0000 }
            } else {
                0xFF00_0000 | (bits[at + 2] as u32) << 16 | (bits[at + 1] as u32) << 8 | bits[at] as u32
            };
        }
    }
    used
}

/// Bits per pixel and bytes per line of a DIB section, whose bits a program reads in the format it asked for.
pub fn dib_layout(hbmp: u32) -> Option<(u32, usize)> {
    DIBS.lock().unwrap().get(&hbmp).map(|d| (d.bpp, d.stride))
}

/// The lines of a DIB section from the top, each with the part of the `count` bytes of the program that it takes.
fn dib_lines(hbmp: u32, count: u32) -> Option<Vec<(usize, *mut u8, usize)>> {
    let (_, h, _) = bitmap_size(hbmp)?;
    let dibs = DIBS.lock().unwrap();
    let d = dibs.get(&hbmp)?;
    let left = |y: i32| (count as usize).saturating_sub(y as usize * d.stride).min(d.stride);
    Some((0..h).map(|y| (y as usize * d.stride, d.row(y, h), left(y))).collect())
}

/// Copies up to `count` bytes of the bitmap's bits into `buf`; returns the number of bytes copied (0 if
/// `hbmp` is not a bitmap).
#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn GetBitmapBits(hbmp: u32, count: u32, buf: *mut u8) -> u32 {
    unsafe {
        if let Some(lines) = dib_lines(hbmp, count).filter(|_| !buf.is_null()) {
            return lines
                .iter()
                .map(|&(at, row, n)| (std::ptr::copy_nonoverlapping(row, buf.add(at), n), n as u32).1)
                .sum();
        }
        let g = GDI.lock().unwrap();
        let Some(Obj::Bitmap { w, h, px, mono }) = g.objs.get(&hbmp) else { return 0 };
        let bits = bitmap_bits(*w, *h, px, *mono);
        let n = bits.len().min(count as usize);
        if !buf.is_null() {
            std::ptr::copy_nonoverlapping(bits.as_ptr(), buf, n);
        }
        n as u32
    }
}

/// Sets the bitmap's pixels from `count` bytes of bits; returns the number of bytes used.
#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn SetBitmapBits(hbmp: u32, count: u32, buf: *const u8) -> u32 {
    unsafe {
        if buf.is_null() {
            return 0;
        }
        if let Some(lines) = dib_lines(hbmp, count) {
            return lines
                .iter()
                .map(|&(at, row, n)| (std::ptr::copy_nonoverlapping(buf.add(at), row, n), n as u32).1)
                .sum();
        }
        let mut g = GDI.lock().unwrap();
        let Some(Obj::Bitmap { w, h, px, mono }) = g.objs.get_mut(&hbmp) else { return 0 };
        let n = (count as usize).min(bits_stride(*w, *mono) * *h as usize);
        set_bitmap_bits(*w, *h, px, *mono, std::slice::from_raw_parts(buf, n)) as u32
    }
}

// ---- DIB sections ---------------------------------------------------------------------------

/// The memory of a DIB section, where the program reads and writes the pixels in the DIB's own format.
/// GDI draws on the bitmap's pixels: `with_dc_target` keeps the two in step.
#[derive(Clone)]
struct Dib {
    bits: usize,
    stride: usize,
    bpp: u32,
    top_down: bool,
    /// Color table (0xFFRRGGBB) of up to 8 bits per pixel.
    pal: Vec<u32>,
    /// Red, green and blue masks of 16 and 32 bits per pixel.
    masks: [u32; 3],
}

static DIBS: Mutex<BTreeMap<u32, Dib>> = Mutex::new(BTreeMap::new());

/// 8-bit value of a color channel stored under `mask`.
fn channel(v: u32, mask: u32) -> u32 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let max = mask >> shift;
    ((v & mask) >> shift) * 255 / max
}

fn unchannel(c: u32, mask: u32) -> u32 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let max = mask >> shift;
    ((c * max + 127) / 255) << shift
}

impl Dib {
    fn row(&self, y: i32, h: i32) -> *mut u8 {
        let r = if self.top_down { y } else { h - 1 - y };
        (self.bits + r as usize * self.stride) as *mut u8
    }

    /// Memory -> pixels.
    unsafe fn load(&self, px: &mut [u32], w: i32, h: i32) {
        for y in 0..h {
            unsafe { self.load_row(&mut px[(y * w) as usize..((y + 1) * w) as usize], 0, y, h) };
        }
    }

    /// Part of a line, from pixel `left`.
    unsafe fn load_row(&self, out: &mut [u32], left: usize, y: i32, h: i32) {
        unsafe {
            let pal = |i: u32| self.pal.get(i as usize).copied().unwrap_or(0xFF00_0000);
            let row = self.row(y, h);
            {
                for (x, p) in out.iter_mut().enumerate().map(|(i, p)| (left + i, p)) {
                    *p = match self.bpp {
                        1 => pal(((*row.add(x / 8) >> (7 - x % 8)) & 1) as u32),
                        4 => pal(((*row.add(x / 2) >> if x % 2 == 0 { 4 } else { 0 }) & 0xF) as u32),
                        8 => pal(*row.add(x) as u32),
                        16 => {
                            let v = std::ptr::read_unaligned(row.add(x * 2) as *const u16) as u32;
                            0xFF00_0000
                                | channel(v, self.masks[0]) << 16
                                | channel(v, self.masks[1]) << 8
                                | channel(v, self.masks[2])
                        }
                        24 => {
                            0xFF00_0000
                                | (*row.add(x * 3 + 2) as u32) << 16
                                | (*row.add(x * 3 + 1) as u32) << 8
                                | *row.add(x * 3) as u32
                        }
                        _ => {
                            let v = std::ptr::read_unaligned(row.add(x * 4) as *const u32);
                            0xFF00_0000
                                | channel(v, self.masks[0]) << 16
                                | channel(v, self.masks[1]) << 8
                                | channel(v, self.masks[2])
                        }
                    };
                }
            }
        }
    }

    /// The pixels that changed (`px` against `before`) -> memory. Palette DIBs take the nearest color.
    unsafe fn store(&self, px: &[u32], before: &[u32], w: i32, h: i32) {
        unsafe {
            let mut nearest: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
            for y in 0..h {
                let row = self.row(y, h);
                for x in 0..w as usize {
                    let i = y as usize * w as usize + x;
                    let p = px[i];
                    if p == before[i] {
                        continue;
                    }
                    let mut index = |p: u32| {
                        if self.bpp == 8 && palette::enabled() && (1..=254).contains(&(p >> 24)) {
                            return p >> 24;
                        }
                        *nearest.entry(p).or_insert_with(|| {
                            let ch = |c: u32, s: u32| ((c >> s) & 0xFF) as i32;
                            (0..self.pal.len())
                                .min_by_key(|&k| {
                                    (0..3).map(|s| (ch(self.pal[k], s * 8) - ch(p, s * 8)).pow(2)).sum::<i32>()
                                })
                                .unwrap_or(0) as u32
                        })
                    };
                    let (r, g, b) = ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
                    match self.bpp {
                        1 => {
                            let m = 0x80u8 >> (x % 8);
                            let byte = row.add(x / 8);
                            *byte = if index(p) != 0 { *byte | m } else { *byte & !m };
                        }
                        4 => {
                            let byte = row.add(x / 2);
                            let v = index(p) as u8 & 0xF;
                            *byte = if x % 2 == 0 { (*byte & 0x0F) | v << 4 } else { (*byte & 0xF0) | v };
                        }
                        8 => *row.add(x) = index(p) as u8,
                        16 => {
                            let v =
                                unchannel(r, self.masks[0]) | unchannel(g, self.masks[1]) | unchannel(b, self.masks[2]);
                            std::ptr::write_unaligned(row.add(x * 2) as *mut u16, v as u16);
                        }
                        24 => {
                            *row.add(x * 3) = b as u8;
                            *row.add(x * 3 + 1) = g as u8;
                            *row.add(x * 3 + 2) = r as u8;
                        }
                        _ => {
                            let v =
                                unchannel(r, self.masks[0]) | unchannel(g, self.masks[1]) | unchannel(b, self.masks[2]);
                            std::ptr::write_unaligned(row.add(x * 4) as *mut u32, v);
                        }
                    }
                }
            }
        }
    }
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
pub extern "stdcall" fn SelectObject(hdc: u32, h: u32) -> u32 {
    let mut g = GDI.lock().unwrap();
    if let Some(Obj::Bitmap { .. }) = g.objs.get(&h) {
        // apart, not to copy the picture. Only in a memory DC, which always has one: Visual Basic also tries with the
        // one of a window, and goes on drawing in the window
        return g.dcs.get_mut(&hdc).filter(|dc| dc.bitmap != 0).map_or(0, |dc| std::mem::replace(&mut dc.bitmap, h));
    }
    let Some(obj) = lookup(&g, h) else { return 0 };
    let Some(dc) = g.dcs.get_mut(&hdc) else { return 0 };
    let slot = match obj {
        Obj::Brush(_) => &mut dc.brush,
        Obj::Pen(_) => &mut dc.pen,
        Obj::Font { .. } => &mut dc.font,
        Obj::Bitmap { .. } => &mut dc.bitmap,
        Obj::Region(r) => {
            let kind = region_kind(&r);
            dc.clip = Some(r);
            return kind;
        }
    };
    std::mem::replace(slot, h)
}

#[allow(non_snake_case)]
pub extern "stdcall" fn DeleteObject(h: u32) -> i32 {
    DIBS.lock().unwrap().remove(&h);
    BMP_DIM.lock().unwrap().remove(&h);
    (GDI.lock().unwrap().objs.remove(&h).is_some() || palette::delete(h)) as i32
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

/// Logical font; `fnt` = index+1 from `fnt::find` of the bitmap font that draws it (0 = built-in font).
pub fn create_font(fnt: u32, log: LogFont) -> u32 {
    add(Obj::Font { fnt, log })
}

/// The description a font was created with.
pub fn logical_font(h: u32) -> Option<LogFont> {
    match lookup(&GDI.lock().unwrap(), h) {
        Some(Obj::Font { log, .. }) => Some(log),
        _ => None,
    }
}

/// Index of the loaded bitmap font selected in the DC (0 = built-in font).
pub fn font_idx(hdc: u32) -> u32 {
    let g = GDI.lock().unwrap();
    match g.dcs.get(&hdc).and_then(|d| lookup(&g, d.font)) {
        Some(Obj::Font { fnt, .. }) => fnt,
        _ => 0,
    }
}

/// (text color, background color or None if transparent) of the DC.
pub fn text_style(hdc: u32) -> Option<(u32, Option<u32>)> {
    let g = GDI.lock().unwrap();
    let dc = g.dcs.get(&hdc)?;
    Some((dc.text_color, (!dc.transparent).then_some(dc.bk_color)))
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
pub extern "stdcall" fn SetTextAlign(hdc: u32, v: u32) -> u32 {
    GDI.lock().unwrap().dcs.get_mut(&hdc).map_or(u32::MAX, |d| std::mem::replace(&mut d.align, v))
}

#[allow(non_snake_case)]
pub extern "stdcall" fn GetTextAlign(hdc: u32) -> u32 {
    GDI.lock().unwrap().dcs.get(&hdc).map_or(u32::MAX, |d| d.align)
}

/// Current position, which TA_UPDATECP texts start from and move by their width.
pub fn advance_position(hdc: u32, width: i32) -> (i32, i32) {
    let mut g = GDI.lock().unwrap();
    let Some(d) = g.dcs.get_mut(&hdc) else { return (0, 0) };
    let at = d.pos;
    d.pos.0 += width;
    at
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn TextOutA(hdc: u32, x: i32, y: i32, s: *const u8, n: i32) -> i32 {
    unsafe {
        let Some((fg, bk)) = text_style(hdc) else { return 0 };
        let text = std::slice::from_raw_parts(s, n.max(0) as usize);
        let (mut x, mut y) = (x, y);
        let align = GetTextAlign(hdc);
        let font = super::fnt::get(font_idx(hdc));
        let (tw, lh, asc) = match &font {
            Some(f) => (f.width(text), f.height, f.ascent),
            None => (super::text::width(text), super::text::LINE_H, super::text::ASCENT),
        };
        if align & 1 != 0 {
            // TA_UPDATECP: ignores x/y, uses the current position and advances it by the text width.
            (x, y) = advance_position(hdc, tw);
        }
        match align & 6 {
            6 => x -= tw / 2,
            2 => x -= tw,
            _ => {}
        }
        if align & 24 == 24 {
            y -= asc;
        } else if align & 8 != 0 {
            y -= lh;
        }
        if std::env::var_os("WIN16_GDI_TRACE").is_some() {
            let d = with_dc_target(hdc, |_, w, h| (w, h));
            eprintln!("[gdi] text dc={hdc:x}{d:?} ({x},{y}) {:?} fg={fg:x}", String::from_utf8_lossy(text));
        }
        with_dc_target(hdc, |px, w, h| {
            let mut b = super::draw::Buf { px, w, h };
            if let Some(c) = bk {
                b.fill(x, y, x + tw, y + lh, colorref_to_px(c));
            }
            match &font {
                Some(f) => {
                    f.draw(b.px, b.w, b.h, x, y, text, colorref_to_px(fg));
                }
                None => {
                    b.text(x, y, text, colorref_to_px(fg));
                }
            }
        });
        1
    }
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn GetTextExtentPoint32A(hdc: u32, s: *const u8, n: i32, size: *mut i32) -> i32 {
    unsafe {
        let text = std::slice::from_raw_parts(s, n.max(0) as usize);
        match super::fnt::get(font_idx(hdc)) {
            Some(f) => {
                *size = f.width(text);
                *size.add(1) = f.height;
            }
            None => {
                *size = super::text::width(text);
                *size.add(1) = super::text::LINE_H;
            }
        }
        1
    }
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn GetTextMetricsA(hdc: u32, tm: *mut i32) -> i32 {
    unsafe {
        // TEXTMETRIC: tmHeight, tmAscent, tmDescent, tmInternalLeading, tmExternalLeading,
        //             tmAveCharWidth, tmMaxCharWidth, ...
        std::ptr::write_bytes(tm as *mut u8, 0, 56);
        if let Some(f) = super::fnt::get(font_idx(hdc)) {
            *tm = f.height;
            *tm.add(1) = f.ascent;
            *tm.add(2) = f.height - f.ascent;
            *tm.add(3) = f.internal_leading;
            *tm.add(4) = f.external_leading;
            *tm.add(5) = f.avg_width;
            *tm.add(6) = f.max_width;
            return 1;
        }
        *tm = super::text::LINE_H;
        *tm.add(1) = super::text::ASCENT;
        *tm.add(2) = super::text::LINE_H - super::text::ASCENT;
        *tm.add(5) = 8;
        *tm.add(6) = 16;
        1
    }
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

// ---- blits --------------------------------------------------------------------------------

const SRCCOPY: u32 = 0x00CC_0020;
const NOTSRCCOPY: u32 = 0x0033_0008;
const SRCPAINT: u32 = 0x00EE_0086;
const SRCAND: u32 = 0x0088_00C6;
const SRCINVERT: u32 = 0x0066_0046;
const PATCOPY: u32 = 0x00F0_0021;
const PATINVERT: u32 = 0x005A_0049;
const DSTINVERT: u32 = 0x0055_0009;
const BLACKNESS: u32 = 0x0000_0042;
const WHITENESS: u32 = 0x00FF_0062;

/// Whether the result changes with the source, by the truth table in the third byte of the code.
fn needs_source(rop: u32) -> bool {
    let table = (rop >> 16) & 0xFF;
    (table >> 2 ^ table) & 0x33 != 0
}

/// Any of the 256 raster operations, by its truth table.
fn mix3(table: u8, p: u32, s: u32, d: u32) -> u32 {
    (0..8).filter(|i| table >> i & 1 != 0).fold(0, |all, i| {
        let pick = |v: u32, bit: u32| if i >> bit & 1 != 0 { v } else { !v };
        all | pick(p, 2) & pick(s, 1) & pick(d, 0)
    })
}

fn apply_rop(rop: u32, src: u32, dst: u32, pat: u32) -> u32 {
    const A: u32 = 0xFF00_0000;
    match rop {
        SRCCOPY => src,
        NOTSRCCOPY => !src | A,
        // the masks of a sprite are black and white: what they let through keeps its palette entry
        SRCPAINT if src & 0xFF_FFFF == 0 => dst,
        SRCPAINT if dst & 0xFF_FFFF == 0 => src,
        SRCPAINT => src | dst | A,
        SRCAND if src & 0xFF_FFFF == 0xFF_FFFF => dst,
        SRCAND if dst & 0xFF_FFFF == 0xFF_FFFF => src,
        SRCAND => (src & dst) | A,
        SRCINVERT => (src ^ dst) | A,
        PATCOPY => pat,
        PATINVERT => (pat ^ dst) | A,
        DSTINVERT => !dst | A,
        BLACKNESS => A,
        WHITENESS => 0xFFFF_FFFF,
        _ => mix3((rop >> 16) as u8, pat, src, dst) | A,
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn BitBlt(
    dst: u32,
    dx: i32,
    dy: i32,
    w: i32,
    h: i32,
    src: u32,
    sx: i32,
    sy: i32,
    rop: u32,
) -> i32 {
    StretchBlt(dst, dx, dy, w, h, src, sx, sy, w, h, rop)
}

#[allow(non_snake_case)]
pub extern "stdcall" fn StretchBlt(
    dst: u32,
    dx: i32,
    dy: i32,
    dw: i32,
    dh: i32,
    src: u32,
    sx: i32,
    sy: i32,
    sw: i32,
    sh: i32,
    rop: u32,
) -> i32 {
    if std::env::var_os("WIN16_GDI_TRACE").is_some() {
        let d = with_dc_target(dst, |_, w, h| (w, h));
        let s = with_dc_target(src, |p, w, h| (w, h, p.iter().filter(|&&c| c & 0xFFFFFF != 0).count()));
        eprintln!(
            "[gdi] blit dst={dst:x}{d:?} ({dx},{dy},{dw},{dh}) src={src:x}{s:?} ({sx},{sy},{sw},{sh}) rop={rop:x}"
        );
    }
    // negative sizes go the other way: the picture is mirrored when only one of the two sides is
    let forward = |at: i32, size: i32| if size < 0 { (at + size, -size) } else { (at, size) };
    let mirror = ((dw < 0) != (sw < 0), (dh < 0) != (sh < 0));
    let ((dx, dw), (dy, dh)) = (forward(dx, dw), forward(dy, dh));
    let ((sx, sw), (sy, sh)) = (forward(sx, sw), forward(sy, sh));
    // what is asked from beyond the edges of a picture leaves the target as it was
    let whole = (dw, dh) == (sw, sh) && mirror == (false, false) && needs_source(rop);
    let bitmap = GDI.lock().unwrap().dcs.get(&src).map_or(0, |d| d.bitmap);
    let (dx, dy, dw, dh, sx, sy, sw, sh) = match bitmap_size(bitmap).filter(|_| whole && bitmap != 0) {
        Some((bw, bh, _)) => {
            let (left, top) = ((-sx).max(0), (-sy).max(0));
            let (w, h) = ((sx + sw).min(bw) - sx - left, (sy + sh).min(bh) - sy - top);
            if w <= 0 || h <= 0 {
                return 1;
            }
            (dx + left, dy + top, w, h, sx + left, sy + top, w, h)
        }
        None => (dx, dy, dw, dh, sx, sy, sw, sh),
    };
    let source = if needs_source(rop) {
        match read_region(src, sx, sy, sw, sh) {
            Some(mut v) if sw > 0 && sh > 0 => {
                mirror_pixels(&mut v, sw, mirror);
                Some(v)
            }
            _ => return 0,
        }
    } else {
        None
    };
    blit_pixels(dst, dx, dy, dw, dh, source.as_deref(), sw, sh, rop)
}

/// Swaps left and right, top and bottom.
fn mirror_pixels(px: &mut [u32], w: i32, (across, down): (bool, bool)) {
    if across {
        px.chunks_exact_mut(w as usize).for_each(<[u32]>::reverse);
    }
    if down {
        px.reverse();
        px.chunks_exact_mut(w as usize).for_each(<[u32]>::reverse);
    }
}

/// Draws `source` (sw x sh) scaled to (dx, dy, dw, dh) of the DC, applying the ROP.
#[allow(clippy::too_many_arguments)]
fn blit_pixels(
    dst: u32,
    dx: i32,
    dy: i32,
    dw: i32,
    dh: i32,
    source: Option<&[u32]>,
    sw: i32,
    sh: i32,
    rop: u32,
) -> i32 {
    if dw <= 0 || dh <= 0 {
        return 0;
    }
    let brush = style_of(dst).and_then(|s| s.0).unwrap_or(Ink::solid(0xFF00_0000));
    with_dc_target(dst, |px, bw, bh| {
        for y in 0..dh {
            for x in 0..dw {
                let (tx, ty) = (dx + x, dy + y);
                if tx < 0 || ty < 0 || tx >= bw || ty >= bh {
                    continue;
                }
                let s = source.map_or(0, |v| v[((y * sh / dh) * sw + x * sw / dw) as usize]);
                let i = (ty * bw + tx) as usize;
                px[i] = apply_rop(rop, s, px[i], brush.at(tx, ty));
            }
        }
    })
    .is_some() as i32
}

#[allow(non_snake_case)]
pub extern "stdcall" fn CreatePatternBrush(bitmap: u32) -> u32 {
    let Some(Obj::Bitmap { w, h, px, mono }) = lookup(&GDI.lock().unwrap(), bitmap) else { return 0 };
    add(Obj::Brush(Paint::Tile { w, h, px: px.into(), mono }))
}

/// A brush with the picture of a DIB in one piece: header, colors and pixels.
pub unsafe fn dib_brush(dib: u32) -> u32 {
    let Some((w, h, px)) = (unsafe { decode_dib(dib, None) }) else { return 0 };
    add(Obj::Brush(Paint::Tile { w, h, px: px.into(), mono: false }))
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn CreateDIBitmap(_hdc: u32, bih: u32, init: u32, bits: u32, bmi: u32, _usage: u32) -> u32 {
    unsafe {
        // CBM_INIT (4): initializes with the pixels; otherwise, a blank bitmap of the header's size.
        if init & 4 != 0
            && bits != 0
            && bmi != 0
            && let Some((w, h, px)) = decode_dib(bmi, Some(bits))
        {
            return add(Obj::Bitmap { w, h, px, mono: false });
        }
        let rd = |o: u32| std::ptr::read_unaligned((bih + o) as usize as *const i32);
        let (w, h) = (rd(4), rd(8).abs());
        add(Obj::Bitmap {
            w: w.max(1),
            h: h.max(1),
            px: vec![0xFF00_0000; (w.max(1) * h.max(1)) as usize],
            mono: false,
        })
    }
}

/// LoadBitmap: a bitmap from a DIB resource (header, palette and pixels together).
pub unsafe fn bitmap_from_dib(dib: &[u8]) -> u32 {
    unsafe {
        decode_dib(dib.as_ptr() as usize as u32, None)
            .map_or(0, |(w, h, px)| add(Obj::Bitmap { w, h, px, mono: false }))
    }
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

/// Text color of the DC (COLORREF).
pub fn text_color_of(hdc: u32) -> u32 {
    text_style(hdc).map_or(0, |t| t.0)
}

/// Background color of the DC (COLORREF).
pub fn bk_color_of(hdc: u32) -> u32 {
    GDI.lock().unwrap().dcs.get(&hdc).map_or(0xFF_FFFF, |d| d.bk_color)
}

/// (width, height, monochrome) of a bitmap.
pub fn bitmap_size(h: u32) -> Option<(i32, i32, bool)> {
    match GDI.lock().unwrap().objs.get(&h) {
        Some(Obj::Bitmap { w, h, mono, .. }) => Some((*w, *h, *mono)),
        _ => None,
    }
}

/// CreateCompatibleBitmap: a black bitmap of the screen's format.
pub fn new_bitmap(w: i32, h: i32) -> u32 {
    let (w, h) = (w.clamp(1, 4096), h.clamp(1, 4096));
    add(Obj::Bitmap { w, h, px: vec![0xFF00_0000; (w * h) as usize], mono: false })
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

// ---- pictures in the memory of the program ----------------------------------------------------

/// The header and the place in memory of a new DIB section of up to 8 bits per pixel.
pub struct NewDib<'a> {
    pub w: i32,
    pub h: i32,
    pub bpp: u32,
    pub top_down: bool,
    pub bits: u32,
    /// Color table, 0xFFRRGGBB.
    pub colors: &'a [u32],
}

pub fn dib_stride(w: i32, bpp: u32) -> usize {
    (w as u32 * bpp).div_ceil(32) as usize * 4
}

pub fn new_dib(d: &NewDib) -> u32 {
    let px = vec![0xFF00_0000; (d.w * d.h) as usize];
    let hbmp = add(Obj::Bitmap { w: d.w, h: d.h, px, mono: false });
    let mut pal = d.colors.to_vec();
    palette::mark(&mut pal);
    let (bits, stride) = (d.bits as usize, dib_stride(d.w, d.bpp));
    let dib = Dib { bits, stride, bpp: d.bpp, top_down: d.top_down, pal, masks: [0x7C00, 0x03E0, 0x001F] };
    DIBS.lock().unwrap().insert(hbmp, dib);
    hbmp
}

/// Color table of the DIB section selected in a DC.
pub fn dib_colors(hdc: u32) -> Vec<u32> {
    let bmp = GDI.lock().unwrap().dcs.get(&hdc).map_or(0, |d| d.bitmap);
    DIBS.lock().unwrap().get(&bmp).map_or(Vec::new(), |d| d.pal.clone())
}

pub fn set_dib_colors(hdc: u32, start: usize, colors: &[u32]) -> u32 {
    let bmp = GDI.lock().unwrap().dcs.get(&hdc).map_or(0, |d| d.bitmap);
    let mut all = DIBS.lock().unwrap();
    let Some(d) = all.get_mut(&bmp) else { return 0 };
    let n = colors.len().min(256usize.saturating_sub(start));
    if d.pal.len() < start + n {
        d.pal.resize(start + n, 0xFF00_0000);
    }
    d.pal[start..start + n].copy_from_slice(&colors[..n]);
    palette::mark(&mut d.pal);
    n as u32
}

/// SetDIBitsToDevice, whose source rectangle is measured from the bottom and whose bits may be only some of the lines.
#[allow(clippy::too_many_arguments)]
pub unsafe fn set_dib_bits(
    hdc: u32,
    (dx, dy, w, h): (i32, i32, i32, i32),
    (sx, sy): (i32, i32),
    (first, lines): (i32, i32),
    bits: u32,
    header: u32,
    indices: bool,
) -> u32 {
    let height = unsafe { std::ptr::read_unaligned((header + 8) as usize as *const i32) }.abs();
    let Some((bw, bh, px)) =
        (unsafe { decode_dib_rows(header, Some(bits), indices.then(|| palette_of(hdc)), Some(lines)) })
    else {
        return 0;
    };
    let top = (height - sy - h) - (height - first - bh); // line of `px` that goes to `dy`
    with_dc_target(hdc, |out, ow, oh| {
        for y in 0..h {
            for x in 0..w {
                let (tx, ty, ix, iy) = (dx + x, dy + y, sx + x, top + y);
                if tx >= 0 && ty >= 0 && tx < ow && ty < oh && ix >= 0 && iy >= 0 && ix < bw && iy < bh {
                    out[(ty * ow + tx) as usize] = px[(iy * bw + ix) as usize];
                }
            }
        }
    });
    bh as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bottom-up DIB: rows are stored last first, and only the pixels GDI changed go back to memory.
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

#[cfg(test)]
mod bitmap_bits_tests {
    use super::*;

    #[test]
    fn color_bitmap_bits_are_bgr_with_a_zero_byte() {
        let px = vec![0xFF11_2233, 0xFFAA_BBCC];
        let bits = bitmap_bits(2, 1, &px, false);
        assert_eq!(bits, [0x33, 0x22, 0x11, 0, 0xCC, 0xBB, 0xAA, 0]);
        let mut back = vec![0xFF00_0000; 2];
        assert_eq!(set_bitmap_bits(2, 1, &mut back, false, &bits), 8);
        assert_eq!(back, px);
    }

    /// The pictures of WinG: a program that asks for the bits gets the numbers of the colors it wrote.
    #[test]
    fn the_bits_of_a_dib_section_are_in_its_own_format() {
        let hbmp = add(Obj::Bitmap { w: 3, h: 2, px: vec![0xFF00_0000; 6], mono: false });
        let mut mem = vec![7u8, 8, 9, 0, 1, 2, 3, 0]; // the last line comes first
        let dib =
            Dib { bits: mem.as_mut_ptr() as usize, stride: 4, bpp: 8, top_down: false, pal: Vec::new(), masks: [0; 3] };
        DIBS.lock().unwrap().insert(hbmp, dib);
        assert_eq!(dib_layout(hbmp), Some((8, 4)));
        let mut out = [0xEEu8; 10];
        assert_eq!(unsafe { GetBitmapBits(hbmp, 10, out.as_mut_ptr()) }, 8);
        assert_eq!(out, [1, 2, 3, 0, 7, 8, 9, 0, 0xEE, 0xEE]);
        assert_eq!(unsafe { SetBitmapBits(hbmp, 5, [4, 5, 6, 0, 10].as_ptr()) }, 5);
        assert_eq!(mem, [10, 8, 9, 0, 4, 5, 6, 0]);
        DeleteObject(hbmp);
    }

    #[test]
    fn monochrome_bitmap_lines_are_padded_to_16_bits() {
        // 10 pixels wide: 2 bytes per line; white pixels at x = 0 and x = 9 on line 0
        let mut px = vec![0xFF00_0000; 20];
        px[0] = 0xFFFF_FFFF;
        px[9] = 0xFFFF_FFFF;
        let bits = bitmap_bits(10, 2, &px, true);
        assert_eq!(bits, [0x80, 0x40, 0, 0]);
        let mut back = vec![0xFF00_0000; 20];
        set_bitmap_bits(10, 2, &mut back, true, &bits);
        assert_eq!(back, px);
    }

    #[test]
    fn copies_stop_at_the_edges_of_the_picture() {
        const WHITENESS: u32 = 0x00FF_0062;
        const SRCCOPY: u32 = 0x00CC_0020;
        let picture = |w: i32| {
            let hdc = CreateCompatibleDC(0);
            SelectObject(hdc, unsafe { CreateBitmap(w, 1, 1, 32, std::ptr::null()) });
            hdc
        };
        let (from, to) = (picture(2), picture(4)); // black at first
        BitBlt(to, 0, 0, 4, 1, 0, 0, 0, WHITENESS);
        assert_eq!(BitBlt(to, 0, 0, 4, 1, from, 1, 0, SRCCOPY), 1);
        let row = read_region(to, 0, 0, 4, 1).unwrap();
        assert_eq!(row.iter().map(|c| c & 0xFF_FFFF).collect::<Vec<_>>(), [0, 0xFF_FFFF, 0xFF_FFFF, 0xFF_FFFF]);
    }

    #[test]
    fn partial_bits_change_only_the_pixels_they_cover() {
        let mut px = vec![0xFF00_0000; 3];
        // 2 bytes cover no whole pixel; 6 bytes cover one pixel and half of the next
        assert_eq!(set_bitmap_bits(3, 1, &mut px, false, &[1, 2]), 2);
        assert_eq!(px, [0xFF00_0000; 3]);
        assert_eq!(set_bitmap_bits(3, 1, &mut px, false, &[1, 2, 3, 0, 4, 5]), 6);
        assert_eq!(px, [0xFF03_0201, 0xFF00_0000, 0xFF00_0000]);
    }

    #[test]
    fn api_round_trip_through_a_real_handle() {
        let hbmp = unsafe { CreateBitmap(4, 2, 1, 32, std::ptr::null()) };
        let data: Vec<u8> = (0..32).map(|i| (i * 7) as u8).collect();
        let mut clean = data.clone();
        for p in clean.chunks_mut(4) {
            p[3] = 0; // the fourth byte of each pixel is not stored
        }
        unsafe {
            assert_eq!(SetBitmapBits(hbmp, 32, data.as_ptr()), 32);
            let mut out = vec![0xEEu8; 40];
            assert_eq!(GetBitmapBits(hbmp, 40, out.as_mut_ptr()), 32); // never more than the bitmap has
            assert_eq!(out[..32], clean[..]);
            assert_eq!(out[32], 0xEE);
            assert_eq!(GetBitmapBits(hbmp, 8, out.as_mut_ptr()), 8);
            assert_eq!(GetBitmapBits(0xDEAD, 8, out.as_mut_ptr()), 0); // not a bitmap
        }
        DeleteObject(hbmp);
    }
}
