//! Copies of pixels, mixed with what is below as the program asks.

use super::*;

pub(super) const SRCCOPY: u32 = 0x00CC_0020;

const NOTSRCCOPY: u32 = 0x0033_0008;

const SRCPAINT: u32 = 0x00EE_0086;

const SRCAND: u32 = 0x0088_00C6;

const SRCINVERT: u32 = 0x0066_0046;

const PATCOPY: u32 = 0x00F0_0021;

const PATINVERT: u32 = 0x005A_0049;

const DSTINVERT: u32 = 0x0055_0009;

pub(super) const BLACKNESS: u32 = 0x0000_0042;

pub(super) const WHITENESS: u32 = 0x00FF_0062;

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
                convert_mono(&mut v, src, dst);
                Some(v)
            }
            _ => return 0,
        }
    } else {
        None
    };
    let done = blit_pixels(dst, dx, dy, dw, dh, source.as_deref(), sw, sh, rop);
    let is_window = || GDI.lock().unwrap().dcs.get(&dst).is_some_and(|d| d.hwnd != 0);
    if let Some(picture) = source.filter(|_| is_window()) {
        crate::gui::user::title::has_shown(dw, dh, &picture);
    }
    done
}

/// Between a picture in color and a monochrome one the colors change. To monochrome: the background color of the source
/// becomes white and all the others black, which is how programs make the mask of a sprite. To color: black and white
/// become the text and the background colors of the destination.
fn convert_mono(px: &mut [u32], src: u32, dst: u32) {
    const RGB: u32 = 0xFF_FFFF;
    let g = GDI.lock().unwrap();
    let (Some(from), Some(to)) = (g.dcs.get(&src), g.dcs.get(&dst)) else { return };
    let is_mono = |h: u32| matches!(g.objs.get(&h), Some(Obj::Bitmap { mono: true, .. }));
    match (is_mono(from.bitmap), is_mono(to.bitmap)) {
        (false, true) => {
            let back = colorref_to_px(from.bk_color) & RGB;
            px.iter_mut().for_each(|p| *p = if *p & RGB == back { 0xFFFF_FFFF } else { 0xFF00_0000 });
        }
        (true, false) => {
            let (ink, back) = (colorref_to_px(to.text_color), colorref_to_px(to.bk_color));
            px.iter_mut().for_each(|p| *p = if *p & RGB == 0 { ink } else { back });
        }
        _ => {}
    }
}

/// Swaps left and right, top and bottom.
pub(super) fn mirror_pixels(px: &mut [u32], w: i32, (across, down): (bool, bool)) {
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
pub fn blit_pixels(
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
    with_dc_lines(dst, (dy, dy.saturating_add(dh)), |px, bw, bh| {
        // only what is inside the target: programs clear all of it with sizes of 32767
        for y in dy.saturating_neg().max(0)..dh.min(bh.saturating_sub(dy)) {
            for x in dx.saturating_neg().max(0)..dw.min(bw.saturating_sub(dx)) {
                let (tx, ty) = (dx + x, dy + y);
                let s = source.map_or(0, |v| v[((y * sh / dh) * sw + x * sw / dw) as usize]);
                let i = (ty * bw + tx) as usize;
                px[i] = apply_rop(rop, s, px[i], brush.at(tx, ty));
            }
        }
    })
    .is_some() as i32
}
