//! Windows 3.x GDI.EXE, on top of `win32::gdi32` (16-bit handles, COLORREF in a DWORD).

use super::api::{Call, Impl};
use super::user::{pack, rect16};
use crate::gui::{gdi as gdi32, palette};
use std::collections::BTreeMap;
use std::sync::Mutex;

unsafe fn rd16(p: u32) -> i16 {
    unsafe { std::ptr::read_unaligned(p as usize as *const i16) }
}
unsafe fn wr16(p: u32, v: u16) {
    unsafe { std::ptr::write_unaligned(p as usize as *mut u16, v) }
}

fn zero(_c: &mut Call) -> u32 {
    0
}

fn one(_c: &mut Call) -> u32 {
    1
}

fn select_object(c: &mut Call) -> u32 {
    gdi32::SelectObject(c.w(0) as u32, c.w(1) as u32)
}

fn delete_object(c: &mut Call) -> u32 {
    if let Some(block) = DIB_BLOCKS.lock().unwrap().remove(&c.w(0)) {
        super::kernel::global_free_pub(block);
    }
    gdi32::DeleteObject(c.w(0) as u32) as u32
}

fn get_stock_object(c: &mut Call) -> u32 {
    gdi32::GetStockObject(c.w(0) as u32)
}

fn create_pen(c: &mut Call) -> u32 {
    gdi32::CreatePen(c.w(0) as u32, c.s(1) as i32, c.l(2))
}

fn create_solid_brush(c: &mut Call) -> u32 {
    gdi32::CreateSolidBrush(c.l(0))
}

fn create_pattern_brush(c: &mut Call) -> u32 {
    gdi32::CreatePatternBrush(c.w(0) as u32)
}

/// Logical font from its description: uses a loaded bitmap font (AddFontResource) if one has that name; otherwise, the
/// built-in one of the nearest size.
pub(super) fn make_font(log: gdi32::LogFont) -> u32 {
    let (height, weight) = (log[0] as i16 as i32, log[4] as i16 as i32);
    let name: Vec<u8> = log[9..].iter().flat_map(|w| w.to_le_bytes()).take_while(|b| *b != 0).collect();
    let name = String::from_utf8_lossy(&name);
    if std::env::var_os("WIN16_GDI_TRACE").is_some() {
        eprintln!("[gdi] CreateFont height={height} weight={weight} face={name:?}");
    }
    let idx = match crate::gui::fnt::find(&name, height) {
        0 => crate::gui::fnt::built_in(&name, height, weight >= 600),
        idx => idx,
    };
    gdi32::create_font(idx, log)
}

fn create_font(c: &mut Call) -> u32 {
    let mut log = [0; 25];
    (0..5).for_each(|i| log[i] = c.w(i));
    // the options are a byte each in the description
    (0..4).for_each(|i| log[5 + i] = c.w(5 + 2 * i) & 0xFF | c.w(6 + 2 * i) << 8);
    if c.ptr(13) != 0 {
        let name = unsafe { std::ffi::CStr::from_ptr(c.ptr(13) as usize as *const i8) }.to_bytes();
        for (i, letter) in name.iter().take(31).enumerate() {
            log[9 + i / 2] |= (*letter as u16) << (8 * (i % 2));
        }
    }
    make_font(log)
}

fn create_font_indirect(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    if p == 0 {
        return 0;
    }
    make_font(std::array::from_fn(|i| unsafe { rd16(p + i as u32 * 2) as u16 }))
}

fn create_compatible_dc(c: &mut Call) -> u32 {
    gdi32::CreateCompatibleDC(c.w(0) as u32)
}

/// Bitmaps of the DCs of the DIB driver, which go away with them.
static DRIVER_DCS: Mutex<BTreeMap<u32, u32>> = Mutex::new(BTreeMap::new());

/// CreateDC("DIB", ..., packed DIB): draws straight in the memory of the program.
pub(super) fn dib_dc(info: u32) -> u32 {
    if info == 0 {
        return 0;
    }
    let rd = |o: u32| unsafe { std::ptr::read_unaligned((info + o) as usize as *const i32) };
    let (size, w, height, bpp, used) = (rd(0) as u32, rd(4), rd(8), rd(12) as u32 >> 16, rd(32) as u32);
    let h = height.abs();
    if size < 40 || !(1..=8192).contains(&w) || !(1..=8192).contains(&h) || !matches!(bpp, 1 | 4 | 8 | 16 | 24) {
        return 0;
    }
    let entries = match (bpp, used) {
        (16 | 24, n) => n,
        (_, 0) => 1 << bpp,
        (_, n) => n,
    };
    let colors = unsafe { read_quads(info + size, entries.min(256) as usize) };
    let bits = info + size + entries * 4;
    let hbmp = gdi32::new_dib(&gdi32::NewDib { w, h, bpp, top_down: height < 0, bits, colors: &colors });
    let hdc = gdi32::CreateCompatibleDC(0);
    gdi32::SelectObject(hdc, hbmp);
    DRIVER_DCS.lock().unwrap().insert(hdc, hbmp);
    hdc
}

fn delete_dc(c: &mut Call) -> u32 {
    if let Some(bitmap) = DRIVER_DCS.lock().unwrap().remove(&(c.w(0) as u32)) {
        gdi32::DeleteDC(c.w(0) as u32);
        gdi32::DeleteObject(bitmap);
        return 1;
    }
    // the handle of a released window context stays valid in Windows, and programs delete it too
    gdi32::DeleteDC(c.w(0) as u32);
    1
}

pub(super) fn create_bitmap_of(w: i16, h: i16, planes: u16, bpp: u16, bits: u32) -> u32 {
    unsafe { gdi32::CreateBitmap(w as i32, h as i32, planes as u32, bpp as u32, bits as usize as *const u8) }
}

fn create_bitmap(c: &mut Call) -> u32 {
    unsafe {
        gdi32::CreateBitmap(c.s(0) as i32, c.s(1) as i32, c.w(2) as u32, c.w(3) as u32, c.ptr(4) as usize as *const u8)
    }
}

fn get_bitmap_bits(c: &mut Call) -> u32 {
    unsafe { gdi32::GetBitmapBits(c.w(0) as u32, c.l(1), c.ptr(2) as usize as *mut u8) }
}

fn set_bitmap_bits(c: &mut Call) -> u32 {
    unsafe { gdi32::SetBitmapBits(c.w(0) as u32, c.l(1), c.ptr(2) as usize as *const u8) }
}

fn create_dibitmap(c: &mut Call) -> u32 {
    unsafe { gdi32::CreateDIBitmap(c.w(0) as u32, c.ptr(1), c.l(2), c.ptr(3), c.ptr(4), c.w(5) as u32) }
}

/// Four arguments, from number `k`, that are a position and a size in a DC: in pixels.
pub(super) fn area(c: &Call, hdc: u32, k: usize) -> [i32; 4] {
    gdi32::area_to_device(hdc, c.s(k) as i32, c.s(k + 1) as i32, c.s(k + 2) as i32, c.s(k + 3) as i32)
}

/// Two arguments, from number `k`, that are a point in a DC: in pixels.
pub(super) fn point(c: &Call, hdc: u32, k: usize) -> (i32, i32) {
    gdi32::to_device(hdc, c.s(k) as i32, c.s(k + 1) as i32)
}

/// Four arguments, from number `k`, that are the sides of a rectangle in a DC: in pixels.
pub(super) fn sides(c: &Call, hdc: u32, k: usize) -> [i32; 4] {
    gdi32::rect_to_device(hdc, [c.s(k) as i32, c.s(k + 1) as i32, c.s(k + 2) as i32, c.s(k + 3) as i32])
}

fn bitblt(c: &mut Call) -> u32 {
    let (dst, src) = (c.w(0) as u32, c.w(5) as u32);
    let ([x, y, w, h], (sx, sy)) = (area(c, dst, 1), point(c, src, 6));
    // the size is one for both sides: only the scale of the destination, never its direction, applies to the source
    gdi32::StretchBlt(dst, x, y, w, h, src, sx, sy, c.s(3) as i32, c.s(4) as i32, c.l(8)) as u32
}

fn set_bk_color(c: &mut Call) -> u32 {
    gdi32::SetBkColor(c.w(0) as u32, c.l(1))
}

fn set_text_color(c: &mut Call) -> u32 {
    gdi32::SetTextColor(c.w(0) as u32, c.l(1))
}

fn set_bk_mode(c: &mut Call) -> u32 {
    gdi32::SetBkMode(c.w(0) as u32, c.w(1) as u32)
}

fn get_text_color(c: &mut Call) -> u32 {
    gdi32::text_color_of(c.w(0) as u32)
}

fn get_bk_mode(c: &mut Call) -> u32 {
    gdi32::bk_mode_of(c.w(0) as u32)
}

fn get_bk_color(c: &mut Call) -> u32 {
    gdi32::bk_color_of(c.w(0) as u32)
}

fn text_out(c: &mut Call) -> u32 {
    let hdc = c.w(0) as u32;
    let (x, y) = point(c, hdc, 1);
    unsafe { gdi32::TextOutA(hdc, x, y, c.ptr(3) as usize as *const u8, c.s(4) as i32) as u32 }
}

/// ExtTextOut(hdc, x, y, options, rectangle, text, length, distances): the distances between characters are ignored.
fn ext_text_out(c: &mut Call) -> u32 {
    const ETO_OPAQUE: u16 = 2;
    let (hdc, rect) = (c.w(0) as u32, c.ptr(4));
    if c.w(3) & ETO_OPAQUE != 0 && rect != 0 {
        let rect = gdi32::rect_to_device(hdc, unsafe { rect16(rect) });
        gdi32::fill(hdc, rect, gdi32::bk_color_of(hdc));
    }
    if c.w(6) == 0 {
        return 1;
    }
    let (x, y) = point(c, hdc, 1);
    unsafe { gdi32::TextOutA(hdc, x, y, c.ptr(5) as usize as *const u8, c.s(6) as i32) as u32 }
}

fn pat_blt(c: &mut Call) -> u32 {
    let hdc = c.w(0) as u32;
    let [x, y, w, h] = area(c, hdc, 1);
    gdi32::BitBlt(hdc, x, y, w, h, 0, 0, 0, c.l(5)) as u32
}

fn create_compatible_bitmap(c: &mut Call) -> u32 {
    gdi32::new_bitmap(c.s(1) as i32, c.s(2) as i32)
}

/// LOGBRUSH: style, color and hatch. LOGPEN: style, width as a point and color.
fn describe_other(c: &Call) -> u32 {
    let (h, size, p) = (c.w(0) as u32, c.w(1), c.ptr(2));
    let write = |words: &[u16]| {
        if p == 0 || (size as usize) < words.len() * 2 {
            return 0;
        }
        (0..).zip(words).for_each(|(i, v)| unsafe { wr16(p + i * 2, *v) });
        words.len() as u32 * 2
    };
    if let Some(log) = gdi32::logical_font(h) {
        return write(&log);
    }
    let color = |c: u32| (c as u16, (c >> 16) as u16);
    if let Some(pen) = gdi32::pen_color(h) {
        let (lo, hi) = color(pen.unwrap_or(0));
        return write(&[if pen.is_none() { 5 } else { 0 }, 1, 0, lo, hi]);
    }
    match gdi32::brush_paint(h) {
        Some(gdi32::Paint::Nothing) => write(&[1, 0, 0, 0]),
        Some(gdi32::Paint::Hatch(style, c)) => write(&[2, color(c).0, color(c).1, style as u16]),
        Some(gdi32::Paint::Solid(c)) => write(&[0, color(c).0, color(c).1, 0]),
        Some(gdi32::Paint::Tile { .. }) => write(&[3, 0, 0, 0]),
        None => 0,
    }
}

/// GetObject: bitmaps (type, width, height, bytes per line, planes, bits per pixel, bits), palettes, fonts, brushes and
/// pens.
fn get_object(c: &mut Call) -> u32 {
    let (size, p) = (c.w(1), c.ptr(2));
    if let Some(n) = palette::len(c.w(0) as u32).filter(|_| size >= 2 && p != 0) {
        unsafe { wr16(p, n as u16) };
        return 2;
    }
    let Some((w, h, mono)) = gdi32::bitmap_size(c.w(0) as u32).filter(|_| size >= 14 && p != 0) else {
        return describe_other(c);
    };
    let (bpp, stride) = gdi32::dib_layout(c.w(0) as u32).unwrap_or(if mono {
        (1, (w as usize).div_ceil(16) * 2)
    } else {
        (32, w as usize * 4)
    });
    unsafe {
        for (i, v) in [0, w as u16, h as u16, stride as u16, 1 | (bpp as u16) << 8, 0, 0].iter().enumerate() {
            wr16(p + i as u32 * 2, *v);
        }
    }
    14
}

fn get_text_extent(c: &mut Call) -> u32 {
    let mut sz = [0i32; 2];
    unsafe {
        gdi32::GetTextExtentPoint32A(c.w(0) as u32, c.ptr(1) as usize as *const u8, c.s(2) as i32, sz.as_mut_ptr())
    };
    let (w, h) = gdi32::size_to_logical(c.w(0) as u32, sz[0], sz[1]);
    pack(w as u16, h as u16) // DWORD: LOWORD = width, HIWORD = height
}

fn get_text_metrics(c: &mut Call) -> u32 {
    let p = c.ptr(1);
    let mut tm = [0i32; 14];
    unsafe {
        gdi32::GetTextMetricsA(c.w(0) as u32, tm.as_mut_ptr());
        std::ptr::write_bytes(p as usize as *mut u8, 0, 31);
        let map = gdi32::map_of(c.w(0) as u32);
        let across = |v: i32| map.size_to_logical((v, 0)).0.abs();
        let down = |v: i32| map.size_to_logical((0, v)).1.abs();
        // tmHeight, tmAscent, tmDescent, tmInternalLeading, tmExternalLeading, tmAveCharWidth, tmMaxCharWidth, tmWeight
        for (i, v) in
            [down(tm[0]), down(tm[1]), down(tm[2]), down(tm[3]), down(tm[4]), across(tm[5]), across(tm[6]), 400]
                .iter()
                .enumerate()
        {
            wr16(p + i as u32 * 2, *v as u16);
        }
    }
    1
}

fn get_device_caps(c: &mut Call) -> u32 {
    gdi32::GetDeviceCaps(c.w(0) as u32, c.w(1) as u32) as u32
}

pub(super) fn move_to(c: &mut Call) -> u32 {
    let mut old = [0i32; 2];
    let hdc = c.w(0) as u32;
    let (x, y) = point(c, hdc, 1);
    unsafe { gdi32::MoveToEx(hdc, x, y, old.as_mut_ptr()) };
    let (x, y) = gdi32::map_of(hdc).to_logical((old[0], old[1]));
    pack(x as u16, y as u16)
}

fn line_to(c: &mut Call) -> u32 {
    let hdc = c.w(0) as u32;
    let (x, y) = point(c, hdc, 1);
    gdi32::LineTo(hdc, x, y) as u32
}

/// Points of the program, in pixels.
pub(super) unsafe fn points(hdc: u32, p: u32, n: usize) -> Vec<(i32, i32)> {
    let map = gdi32::map_of(hdc);
    let at = |i: usize| unsafe { (rd16(p + i as u32 * 4) as i32, rd16(p + i as u32 * 4 + 2) as i32) };
    (0..n).map(|i| map.to_device(at(i))).collect()
}

fn polygon(c: &mut Call) -> u32 {
    let pts = unsafe { points(c.w(0) as u32, c.ptr(1), c.s(2).max(0) as usize) };
    gdi32::polygon(c.w(0) as u32, &pts) as u32
}

fn polyline(c: &mut Call) -> u32 {
    let pts = unsafe { points(c.w(0) as u32, c.ptr(1), c.s(2).max(0) as usize) };
    gdi32::polyline(c.w(0) as u32, &pts) as u32
}

fn get_pixel(c: &mut Call) -> u32 {
    let (x, y) = point(c, c.w(0) as u32, 1);
    gdi32::GetPixel(c.w(0) as u32, x, y)
}

fn set_pixel(c: &mut Call) -> u32 {
    let (x, y) = point(c, c.w(0) as u32, 1);
    gdi32::SetPixel(c.w(0) as u32, x, y, c.l(3))
}

// ---- fonts (AddFontResource / EnumFontFamilies) ------------------------------------------------

static FACES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
/// Global block (LOGFONT16 + TEXTMETRIC16) reused in EnumFontFamilies calls.
static ENUM_BLOCK: std::sync::Mutex<u16> = std::sync::Mutex::new(0);

/// Family names from the FONTDIR table (type 7) of a `.FON` font file (NE module).
fn font_faces(d: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let u16_at = |o: usize| d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let Some(h) = d.get(0x3C..0x40).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize) else { return out };
    if d.get(h..h + 2) != Some(b"NE") {
        return out;
    }
    let (Some(rs), Some(restab)) = (u16_at(h + 0x24), u16_at(h + 0x26)) else { return out };
    if rs == restab {
        return out;
    }
    let base = h + rs;
    let Some(shift) = u16_at(base) else { return out };
    let mut p = base + 2;
    while let Some(tid) = u16_at(p) {
        if tid == 0 {
            break;
        }
        let count = u16_at(p + 2).unwrap_or(0);
        p += 8;
        for _ in 0..count {
            let (o, l) = (u16_at(p).unwrap_or(0) << shift, u16_at(p + 2).unwrap_or(0) << shift);
            p += 12;
            if tid & 0x7FFF != 7 {
                continue;
            }
            // FONTDIR: count; per font: ordinal(2) + FONTINFO(113) + device name\0 + face name\0
            let Some(blob) = d.get(o..o + l) else { continue };
            let n = u16::from_le_bytes([blob[0], blob[1]]) as usize;
            let mut q = 2;
            for _ in 0..n {
                let hdr = q + 2;
                // does the descriptor have dfSize at the start? we scan the two strings after 113 bytes
                let s = hdr + 113;
                if s >= blob.len() {
                    break;
                }
                let dev_end = blob[s..].iter().position(|&c| c == 0).map_or(blob.len(), |i| s + i);
                let face_start = dev_end + 1;
                let face_end = blob[face_start.min(blob.len())..]
                    .iter()
                    .position(|&c| c == 0)
                    .map_or(blob.len(), |i| face_start + i);
                if face_start < blob.len() {
                    out.push(String::from_utf8_lossy(&blob[face_start..face_end]).into_owned());
                }
                q = face_end + 1;
            }
        }
    }
    out
}

fn add_font_resource(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    if p == 0 {
        return 0;
    }
    let path = unsafe { std::ffi::CStr::from_ptr(p as usize as *const i8) }.to_string_lossy().into_owned();
    let Ok(data) = std::fs::read(crate::host::files::host_path(&path)) else { return 0 };
    crate::gui::fnt::load_fon(&data);
    let faces = font_faces(&data);
    let n = faces.len().max(1) as u32;
    let mut all = FACES.lock().unwrap();
    for f in faces {
        if !all.iter().any(|x| x.eq_ignore_ascii_case(&f)) {
            all.push(f);
        }
    }
    n
}

/// EnumFontFamilies(hdc, family, far callback, lParam): calls the callback for each family.
fn enum_font_families(c: &mut Call) -> u32 {
    let (fam, proc16, lparam) = (c.ptr(1), c.l(2), c.l(3));
    let wanted = if fam == 0 {
        None
    } else {
        Some(unsafe { std::ffi::CStr::from_ptr(fam as usize as *const i8) }.to_string_lossy().into_owned())
    };
    let mut names: Vec<String> = FACES.lock().unwrap().clone();
    for stock in ["MS Sans Serif", "System", "Courier"] {
        names.push(stock.to_string());
    }
    let blk = {
        let mut g = ENUM_BLOCK.lock().unwrap();
        if *g == 0 {
            *g = super::kernel::global_alloc(128).unwrap_or(0);
        }
        *g
    };
    let Some((base, _)) = super::kernel::global_info(blk) else { return 0 };
    let mut last = 1;
    for name in names {
        if wanted.as_ref().is_some_and(|w| !w.eq_ignore_ascii_case(&name)) {
            continue;
        }
        unsafe {
            std::ptr::write_bytes(base as usize as *mut u8, 0, 128);
            // LOGFONT16 (50 bytes): height, width, escapement, orientation, weight | italic... | face[32]
            wr16(base, 12);
            wr16(base + 8, 400);
            let n = name.len().min(31);
            std::ptr::copy_nonoverlapping(name.as_ptr(), (base + 18) as usize as *mut u8, n);
            // TEXTMETRIC16 (31 bytes) right after the LOGFONT
            wr16(base + 64, 12);
            wr16(base + 66, 10);
            wr16(base + 68, 2);
            wr16(base + 74, 6);
            wr16(base + 76, 14);
            wr16(base + 78, 400);
        }
        let (lf, tm) = (blk as u32, blk as u32);
        let r = super::user::trans_call(
            proc16,
            &[lf as u16, 0, tm as u16, 64, 1, (lparam >> 16) as u16, lparam as u16], // RASTER_FONTTYPE
        );
        last = r & 0xFFFF;
        if last == 0 {
            break;
        }
    }
    last
}

fn set_bitmap_dimension(c: &mut Call) -> u32 {
    let (ox, oy) = gdi32::set_bitmap_dim(c.w(0) as u32, c.s(1) as i32, c.s(2) as i32);
    pack(ox as u16, oy as u16)
}

fn get_bitmap_dimension(c: &mut Call) -> u32 {
    let (x, y) = gdi32::get_bitmap_dim(c.w(0) as u32);
    pack(x as u16, y as u16)
}

fn set_text_align(c: &mut Call) -> u32 {
    gdi32::SetTextAlign(c.w(0) as u32, c.w(1) as u32)
}

// ---- palettes ----------------------------------------------------------------------------------

unsafe fn read_entries(p: u32, n: usize) -> Vec<palette::Entry> {
    if p == 0 {
        return Vec::new();
    }
    unsafe { (0..n).map(|i| std::ptr::read_unaligned((p as usize + i * 4) as *const palette::Entry)).collect() }
}

unsafe fn write_entries(p: u32, entries: &[palette::Entry]) -> u32 {
    if p != 0 {
        unsafe { std::ptr::copy_nonoverlapping(entries.as_ptr(), p as usize as *mut palette::Entry, entries.len()) };
    }
    entries.len() as u32
}

/// LOGPALETTE: version, number of entries and the entries.
fn create_palette(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    if p == 0 {
        return 0;
    }
    unsafe { palette::create(read_entries(p + 4, rd16(p + 2).max(0) as usize)) }
}

fn animate_palette(c: &mut Call) -> u32 {
    // some programs ask for more colors than there are
    let count = (c.w(2) as usize).min(256usize.saturating_sub(c.w(1) as usize));
    let new = unsafe { read_entries(c.ptr(3), count) };
    if palette::enabled() { gdi32::animate_palette(c.w(0) as u32, c.w(1) as usize, &new) } else { 0 }
}

fn set_palette_entries(c: &mut Call) -> u32 {
    let new = unsafe { read_entries(c.ptr(3), c.w(2) as usize) };
    palette::set_entries(c.w(0) as u32, c.w(1) as usize, &new, false).0
}

fn get_palette_entries(c: &mut Call) -> u32 {
    unsafe { write_entries(c.ptr(3), &palette::entries(c.w(0) as u32, c.w(1) as usize, c.w(2) as usize)) }
}

fn get_system_palette_entries(c: &mut Call) -> u32 {
    if !palette::enabled() {
        return 0;
    }
    unsafe { write_entries(c.ptr(3), &palette::screen_entries(c.w(1) as usize, c.w(2) as usize)) }
}

/// The color of a COLORREF as 0xRRGGBB.
fn rgb_of(color: u32) -> u32 {
    gdi32::colorref_to_px(color) & 0xFF_FFFF
}

fn get_nearest_palette_index(c: &mut Call) -> u32 {
    palette::nearest(c.w(0) as u32, rgb_of(c.l(1)))
}

fn get_nearest_color(c: &mut Call) -> u32 {
    let mut p = rgb_of(c.l(1));
    if palette::enabled() {
        p = palette::pixel(palette::nearest(0, p)) & 0xFF_FFFF;
    }
    (p & 0xFF) << 16 | (p & 0xFF00) | p >> 16
}

/// USER's SelectPalette(hdc, palette, background) and RealizePalette(hdc).
fn select_palette(c: &mut Call) -> u32 {
    gdi32::select_palette(c.w(0) as u32, c.w(1) as u32)
}

fn realize_palette(c: &mut Call) -> u32 {
    if palette::enabled() { palette::realize(gdi32::palette_of(c.w(0) as u32)) } else { 0 }
}

// ---- state of a DC, regions, shapes ------------------------------------------------------------

fn save_dc(c: &mut Call) -> u32 {
    gdi32::save_dc(c.w(0) as u32)
}

fn restore_dc(c: &mut Call) -> u32 {
    gdi32::restore_dc(c.w(0) as u32, c.s(1) as i32) as u32
}

fn create_rect_rgn_indirect(c: &mut Call) -> u32 {
    if c.ptr(0) == 0 { 0 } else { gdi32::new_region(vec![unsafe { rect16(c.ptr(0)) }]) }
}

fn select_clip_rgn(c: &mut Call) -> u32 {
    gdi32::select_clip(c.w(0) as u32, c.w(1) as u32)
}

fn rectangle(c: &mut Call) -> u32 {
    let hdc = c.w(0) as u32;
    gdi32::rectangle(hdc, sides(c, hdc, 1))
}

pub(super) fn get_current_position(c: &mut Call) -> u32 {
    let (x, y) = gdi32::map_of(c.w(0) as u32).to_logical(gdi32::position(c.w(0) as u32));
    pack(x as u16, y as u16)
}

fn get_text_align(c: &mut Call) -> u32 {
    gdi32::GetTextAlign(c.w(0) as u32)
}

/// GetRasterizerCaps(lpRasterizerStatus, cb): available and enabled, which some programs demand (their fonts are replaced).
fn get_rasterizer_caps(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    if p != 0 && c.w(1) >= 6 {
        unsafe {
            wr16(p, 6);
            wr16(p + 2, 3);
            wr16(p + 4, 0x409);
        }
    }
    1
}

fn set_dibits_to_device(c: &mut Call) -> u32 {
    let s = |i: usize| c.s(i) as i32;
    let (bits, header) = (c.ptr(9), c.ptr(10));
    if bits == 0 || header == 0 {
        return 0;
    }
    let (x, y) = point(c, c.w(0) as u32, 1);
    let to = (x, y, s(3), s(4));
    unsafe { gdi32::set_dib_bits(c.w(0) as u32, to, (s(5), s(6)), (s(7), s(8)), bits, header, c.w(11) == 1) }
}

// ---- WinG: pictures the program draws in its own memory ----------------------------------------

/// The memory block of each bitmap of WinGCreateBitmap.
static DIB_BLOCKS: Mutex<BTreeMap<u16, u16>> = Mutex::new(BTreeMap::new());

fn wing_create_dc(_c: &mut Call) -> u32 {
    gdi32::CreateCompatibleDC(0)
}

/// Fills a BITMAPINFOHEADER with the fastest format: 8 bits per pixel, first line on top (negative height).
fn wing_recommend_dib_format(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    if p == 0 {
        return 0;
    }
    let words: [u32; 10] = [40, 320, -1i32 as u32, 1 | 8 << 16, 0, 0, 0, 0, 0, 0];
    unsafe { std::ptr::copy_nonoverlapping(words.as_ptr() as *const u8, p as usize as *mut u8, 40) };
    1
}

unsafe fn read_quads(p: u32, n: usize) -> Vec<u32> {
    unsafe {
        (0..n).map(|i| 0xFF00_0000 | std::ptr::read_unaligned((p as usize + i * 4) as *const u32) & 0xFF_FFFF).collect()
    }
}

/// WinGCreateBitmap(hdc, lpBitmapInfo, lplpBits)
fn wing_create_bitmap(c: &mut Call) -> u32 {
    let (info, out) = (c.ptr(1), c.ptr(2));
    if info == 0 {
        return 0;
    }
    let rd = |o: u32| unsafe { std::ptr::read_unaligned((info + o) as usize as *const i32) };
    let (w, height, bpp, used) = (rd(4), rd(8), rd(12) as u32 >> 16, rd(32) as usize);
    let h = height.abs();
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) || bpp != 8 {
        return 0; // WinG has no other format
    }
    let colors = unsafe { read_quads(info + rd(0) as u32, if used == 0 { 256 } else { used.min(256) }) };
    let Some(block) = super::kernel::global_alloc((gdi32::dib_stride(w, bpp) * h as usize) as u32) else { return 0 };
    let Some((bits, _)) = super::kernel::global_info(block) else { return 0 };
    let hbmp = gdi32::new_dib(&gdi32::NewDib { w, h, bpp, top_down: height < 0, bits, colors: &colors });
    DIB_BLOCKS.lock().unwrap().insert(hbmp as u16, block);
    if out != 0 {
        unsafe { std::ptr::write_unaligned(out as usize as *mut u32, super::api::far(block, 0)) };
    }
    hbmp
}

/// WinGGetDIBPointer(hbitmap, lpBitmapInfo): the header is optional.
fn wing_get_dib_pointer(c: &mut Call) -> u32 {
    let Some(block) = DIB_BLOCKS.lock().unwrap().get(&c.w(0)).copied() else { return 0 };
    if let (p, Some((w, h, _))) = (c.ptr(1), gdi32::bitmap_size(c.w(0) as u32))
        && p != 0
    {
        let words: [u32; 10] = [40, w as u32, h as u32, 1 | 8 << 16, 0, 0, 0, 0, 0, 0];
        unsafe { std::ptr::copy_nonoverlapping(words.as_ptr() as *const u8, p as usize as *mut u8, 40) };
    }
    super::api::far(block, 0)
}

fn wing_get_color_table(c: &mut Call) -> u32 {
    let table = gdi32::dib_colors(c.w(0) as u32);
    let part: Vec<u32> = table.iter().skip(c.w(1) as usize).take(c.w(2) as usize).map(|p| p & 0xFF_FFFF).collect();
    if c.ptr(3) != 0 {
        unsafe {
            std::ptr::copy_nonoverlapping(part.as_ptr() as *const u8, c.ptr(3) as usize as *mut u8, part.len() * 4)
        };
    }
    part.len() as u32
}

fn wing_set_color_table(c: &mut Call) -> u32 {
    if c.ptr(3) == 0 {
        return 0;
    }
    let colors = unsafe { read_quads(c.ptr(3), c.w(2) as usize) };
    gdi32::set_dib_colors(c.w(0) as u32, c.w(1) as usize, &colors)
}

const SRCCOPY: u32 = 0x00CC_0020;

fn wing_bitblt(c: &mut Call) -> u32 {
    let s = |i: usize| c.s(i) as i32;
    gdi32::BitBlt(c.w(0) as u32, s(1), s(2), s(3), s(4), c.w(5) as u32, s(6), s(7), SRCCOPY) as u32
}

fn wing_stretchblt(c: &mut Call) -> u32 {
    let s = |i: usize| c.s(i) as i32;
    let (dst, src) = (c.w(0) as u32, c.w(5) as u32);
    gdi32::StretchBlt(dst, s(1), s(2), s(3), s(4), src, s(6), s(7), s(8), s(9), SRCCOPY) as u32
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "GDI", name: "SELECTOBJECT", sig: "ww", f: select_object },
    Impl { module: "GDI", name: "DELETEOBJECT", sig: "w", f: delete_object },
    Impl { module: "GDI", name: "GETSTOCKOBJECT", sig: "w", f: get_stock_object },
    Impl { module: "GDI", name: "CREATEPEN", sig: "wwl", f: create_pen },
    Impl { module: "GDI", name: "CREATESOLIDBRUSH", sig: "l", f: create_solid_brush },
    Impl { module: "GDI", name: "CREATEPATTERNBRUSH", sig: "w", f: create_pattern_brush },
    Impl { module: "GDI", name: "CREATEFONT", sig: "wwwwwwwwwwwwwp", f: create_font },
    Impl { module: "GDI", name: "CREATEFONTINDIRECT", sig: "p", f: create_font_indirect },
    Impl { module: "GDI", name: "CREATECOMPATIBLEDC", sig: "w", f: create_compatible_dc },
    Impl { module: "GDI", name: "DELETEDC", sig: "w", f: delete_dc },
    Impl { module: "GDI", name: "CREATEBITMAP", sig: "wwwwp", f: create_bitmap },
    Impl { module: "GDI", name: "CREATEDIBITMAP", sig: "wplppw", f: create_dibitmap },
    Impl { module: "GDI", name: "BITBLT", sig: "wwwwwwwwl", f: bitblt },
    Impl { module: "GDI", name: "SETBKCOLOR", sig: "wl", f: set_bk_color },
    Impl { module: "GDI", name: "SETTEXTCOLOR", sig: "wl", f: set_text_color },
    Impl { module: "GDI", name: "SETBKMODE", sig: "ww", f: set_bk_mode },
    Impl { module: "GDI", name: "GETTEXTCOLOR", sig: "w", f: get_text_color },
    Impl { module: "GDI", name: "GETBKMODE", sig: "w", f: get_bk_mode },
    Impl { module: "GDI", name: "GETBKCOLOR", sig: "w", f: get_bk_color },
    Impl { module: "GDI", name: "TEXTOUT", sig: "wwwpw", f: text_out },
    Impl { module: "GDI", name: "EXTTEXTOUT", sig: "wwwwppwp", f: ext_text_out },
    Impl { module: "GDI", name: "PATBLT", sig: "wwwwwl", f: pat_blt },
    Impl { module: "GDI", name: "CREATECOMPATIBLEBITMAP", sig: "www", f: create_compatible_bitmap },
    Impl { module: "GDI", name: "GETOBJECT", sig: "wwp", f: get_object },
    Impl { module: "GDI", name: "GETTEXTEXTENT", sig: "wpw", f: get_text_extent },
    Impl { module: "GDI", name: "GETTEXTMETRICS", sig: "wp", f: get_text_metrics },
    Impl { module: "GDI", name: "GETDEVICECAPS", sig: "ww", f: get_device_caps },
    Impl { module: "GDI", name: "MOVETO", sig: "www", f: move_to },
    Impl { module: "GDI", name: "LINETO", sig: "www", f: line_to },
    Impl { module: "GDI", name: "POLYGON", sig: "wpw", f: polygon },
    Impl { module: "GDI", name: "POLYLINE", sig: "wpw", f: polyline },
    Impl { module: "GDI", name: "GETPIXEL", sig: "www", f: get_pixel },
    Impl { module: "GDI", name: "SETPIXEL", sig: "wwwl", f: set_pixel },
    Impl { module: "GDI", name: "SETPOLYFILLMODE", sig: "ww", f: one },
    Impl { module: "GDI", name: "SETTEXTALIGN", sig: "ww", f: set_text_align },
    Impl { module: "GDI", name: "UNREALIZEOBJECT", sig: "w", f: one },
    Impl { module: "GDI", name: "ADDFONTRESOURCE", sig: "p", f: add_font_resource },
    Impl { module: "GDI", name: "REMOVEFONTRESOURCE", sig: "p", f: one },
    Impl { module: "GDI", name: "ENUMFONTFAMILIES", sig: "wpll", f: enum_font_families },
    Impl { module: "GDI", name: "ENUMFONTS", sig: "wpll", f: enum_font_families },
    Impl { module: "GDI", name: "GETBITMAPBITS", sig: "wlp", f: get_bitmap_bits },
    Impl { module: "GDI", name: "SETBITMAPBITS", sig: "wlp", f: set_bitmap_bits },
    Impl { module: "GDI", name: "GETBITMAPDIMENSION", sig: "w", f: get_bitmap_dimension },
    Impl { module: "GDI", name: "SETBITMAPDIMENSION", sig: "www", f: set_bitmap_dimension },
    Impl { module: "GDI", name: "CREATEPALETTE", sig: "p", f: create_palette },
    Impl { module: "GDI", name: "ANIMATEPALETTE", sig: "wwwp", f: animate_palette },
    Impl { module: "GDI", name: "SETPALETTEENTRIES", sig: "wwwp", f: set_palette_entries },
    Impl { module: "GDI", name: "GETSYSTEMPALETTEENTRIES", sig: "wwwp", f: get_system_palette_entries },
    Impl { module: "GDI", name: "GETPALETTEENTRIES", sig: "wwwp", f: get_palette_entries },
    Impl { module: "GDI", name: "GETNEARESTPALETTEINDEX", sig: "wl", f: get_nearest_palette_index },
    Impl { module: "GDI", name: "GETNEARESTCOLOR", sig: "wl", f: get_nearest_color },
    Impl { module: "GDI", name: "UPDATECOLORS", sig: "w", f: zero }, // the colors on the windows are always right
    Impl { module: "USER", name: "SELECTPALETTE", sig: "www", f: select_palette },
    Impl { module: "USER", name: "REALIZEPALETTE", sig: "w", f: realize_palette },
    Impl { module: "GDI", name: "SAVEDC", sig: "w", f: save_dc },
    Impl { module: "GDI", name: "RESTOREDC", sig: "ww", f: restore_dc },
    Impl { module: "GDI", name: "CREATERECTRGNINDIRECT", sig: "p", f: create_rect_rgn_indirect },
    Impl { module: "GDI", name: "SELECTCLIPRGN", sig: "ww", f: select_clip_rgn },
    Impl { module: "GDI", name: "RECTANGLE", sig: "wwwww", f: rectangle },
    Impl { module: "GDI", name: "GETCURRENTPOSITION", sig: "w", f: get_current_position },
    Impl { module: "GDI", name: "GETTEXTALIGN", sig: "w", f: get_text_align },
    Impl { module: "GDI", name: "GETRASTERIZERCAPS", sig: "pw", f: get_rasterizer_caps },
    Impl { module: "GDI", name: "SETDIBITSTODEVICE", sig: "wwwwwwwwwppw", f: set_dibits_to_device },
    Impl { module: "WING", name: "WINGCREATEDC", sig: "", f: wing_create_dc },
    Impl { module: "WING", name: "WINGRECOMMENDDIBFORMAT", sig: "p", f: wing_recommend_dib_format },
    Impl { module: "WING", name: "WINGCREATEBITMAP", sig: "wpp", f: wing_create_bitmap },
    Impl { module: "WING", name: "WINGGETDIBPOINTER", sig: "wp", f: wing_get_dib_pointer },
    Impl { module: "WING", name: "WINGGETDIBCOLORTABLE", sig: "wwwp", f: wing_get_color_table },
    Impl { module: "WING", name: "WINGSETDIBCOLORTABLE", sig: "wwwp", f: wing_set_color_table },
    Impl { module: "WING", name: "WINGSTRETCHBLT", sig: "wwwwwwwwww", f: wing_stretchblt },
    Impl { module: "WING", name: "WINGBITBLT", sig: "wwwwwwww", f: wing_bitblt },
];
