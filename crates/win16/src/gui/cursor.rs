//! Mouse cursors and the program's icon, decoded from its resources.

use super::draw::Buf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

/// Handles of the system cursors are these plus the low byte of the IDC_ number; the program's own come after.
const SYSTEM: u32 = 0x7000;
const CUSTOM: u32 = 0x7100;
pub const ARROW: u32 = SYSTEM;
pub const HAND: u32 = SYSTEM + 0x89;

#[derive(Clone, PartialEq)]
pub enum Shape {
    Arrow,
    /// Glyph of the X11 "cursor" font.
    Font(u16),
    /// `black` and `mask` (opaque pixels), one entry per pixel, top to bottom.
    Bitmap {
        w: usize,
        h: usize,
        hot: (usize, usize),
        black: Vec<bool>,
        mask: Vec<bool>,
    },
}

static CUSTOM_CURSORS: Mutex<Vec<Shape>> = Mutex::new(Vec::new());
/// Cursor the program chose, and the one of the window frame under the pointer (0 = none).
static CHOSEN: AtomicU32 = AtomicU32::new(ARROW);
static FRAME: AtomicU32 = AtomicU32::new(0);
/// Count of ShowCursor.
static SHOWN: AtomicI32 = AtomicI32::new(0);
static ICON: Mutex<Option<Vec<u32>>> = Mutex::new(None);

/// LoadCursor of a system cursor (IDC_ARROW = 32512...).
pub fn system(idc: u32) -> u32 {
    SYSTEM + (idc & 0xFF)
}

/// Horizontal, vertical and the two diagonal arrows of the window frame.
pub const SIZE_WE: u32 = SYSTEM + 0x84;
pub const SIZE_NS: u32 = SYSTEM + 0x85;
pub const SIZE_NWSE: u32 = SYSTEM + 0x82;
pub const SIZE_NESW: u32 = SYSTEM + 0x83;

pub fn add(shape: Shape) -> u32 {
    let mut all = CUSTOM_CURSORS.lock().unwrap();
    // the same cursor loaded again keeps its handle
    let i = all.iter().position(|s| *s == shape).unwrap_or_else(|| {
        all.push(shape);
        all.len() - 1
    });
    CUSTOM + i as u32
}

/// Whether it is a cursor that the program loaded.
pub fn is_custom(h: u32) -> bool {
    h.checked_sub(CUSTOM).is_some_and(|i| (i as usize) < CUSTOM_CURSORS.lock().unwrap().len())
}

/// SetCursor: returns the previous one. 0 hides the pointer.
pub fn set(h: u32) -> u32 {
    CHOSEN.swap(h, Ordering::Relaxed)
}

/// GetCursor.
pub fn chosen() -> u32 {
    CHOSEN.load(Ordering::Relaxed)
}

pub fn set_frame(h: u32) {
    FRAME.store(h, Ordering::Relaxed);
}

/// The cursor to show now.
pub fn current() -> u32 {
    if SHOWN.load(Ordering::Relaxed) < 0 {
        return 0;
    }
    match FRAME.load(Ordering::Relaxed) {
        0 => CHOSEN.load(Ordering::Relaxed),
        h => h,
    }
}

/// ShowCursor: the pointer shows while the count is 0 or more. Returns the new count.
pub fn show(on: bool) -> i32 {
    let step = if on { 1 } else { -1 };
    SHOWN.fetch_add(step, Ordering::Relaxed) + step
}

/// The image of a cursor of the program as Windows keeps it: the hot spot, the size, the bytes of a line, planes, bits
/// per pixel and the masks of transparency (AND) and of white (XOR). Programs change it to make their own cursors.
pub fn image(h: u32) -> Option<Vec<u8>> {
    let Shape::Bitmap { w, h: lines, hot, black, mask } = shape(h) else { return None };
    let stride = w.div_ceil(16) * 2;
    let mut out: Vec<u8> =
        [hot.0, hot.1, w, lines, stride, 0x101].iter().flat_map(|v| (*v as u16).to_le_bytes()).collect();
    let bits = |on: &dyn Fn(usize) -> bool| {
        let mut m = vec![0u8; stride * lines];
        (0..w * lines).filter(|&i| on(i)).for_each(|i| m[i / w * stride + i % w / 8] |= 0x80 >> (i % w % 8));
        m
    };
    out.extend(bits(&|i| !mask[i]));
    out.extend(bits(&|i| mask[i] && !black[i]));
    Some(out)
}

/// Changes a cursor to an `image`.
pub fn set_image(handle: u32, d: &[u8]) {
    let word = |i: usize| u16::from_le_bytes([d[i * 2], d[i * 2 + 1]]) as usize;
    if d.len() < 12 {
        return;
    }
    let (hot, w, h, stride) = ((word(0), word(1)), word(2), word(3), word(4));
    if w == 0 || h == 0 || w > 64 || h > 64 || d.len() < 12 + 2 * stride * h || stride * 8 < w {
        return;
    }
    let bit = |at: usize, i: usize| d[12 + at + i / w * stride + i % w / 8] & (0x80 >> (i % w % 8)) != 0;
    let (clear, white): (Vec<bool>, Vec<bool>) = (0..w * h).map(|i| (bit(0, i), bit(stride * h, i))).unzip();
    // transparent and white inverts what is below: shown as black, as in `shape_of`
    let mask = clear.iter().zip(&white).map(|(&c, &x)| !c || x).collect();
    let black = clear.iter().zip(&white).map(|(&c, &x)| c == x).collect();
    let mut all = CUSTOM_CURSORS.lock().unwrap();
    if let Some(s) = handle.checked_sub(CUSTOM).and_then(|i| all.get_mut(i as usize)) {
        *s = Shape::Bitmap { w, h, hot, black, mask };
    }
}

pub fn shape(h: u32) -> Shape {
    if h == 0 {
        return Shape::Bitmap { w: 8, h: 8, hot: (0, 0), black: vec![false; 64], mask: vec![false; 64] };
    }
    if h >= CUSTOM {
        return CUSTOM_CURSORS.lock().unwrap().get((h - CUSTOM) as usize).cloned().unwrap_or(Shape::Arrow);
    }
    match h - SYSTEM.min(h) {
        1 => Shape::Font(152),    // IDC_IBEAM
        2 => Shape::Font(150),    // IDC_WAIT
        3 => Shape::Font(34),     // IDC_CROSS
        4 => Shape::Font(114),    // IDC_UPARROW
        0x80 => Shape::Font(52),  // IDC_SIZE
        0x82 => Shape::Font(14),  // IDC_SIZENWSE
        0x83 => Shape::Font(12),  // IDC_SIZENESW
        0x84 => Shape::Font(108), // IDC_SIZEWE
        0x85 => Shape::Font(116), // IDC_SIZENS
        0x89 => Shape::Font(60),  // IDC_HAND
        _ => Shape::Arrow,
    }
}

/// Icon in the _NET_WM_ICON format: width, height and 0xAARRGGBB pixels.
pub fn icon() -> Option<Vec<u32>> {
    ICON.lock().unwrap().clone()
}

/// Keeps the program's icon (an RT_ICON resource).
pub fn set_icon(dib: &[u8]) {
    if let Some((w, h, px, mask)) = decode(dib) {
        let mut out = vec![w as u32, h as u32];
        out.extend(px.iter().zip(&mask).map(|(&p, &on)| if on { p } else { 0 }));
        *ICON.lock().unwrap() = Some(out);
    }
}

/// Icon a program draws: the colors, and which pixels they replace. In the others the colors invert what is below.
#[derive(Clone, PartialEq)]
pub struct Icon {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
    pub opaque: Vec<bool>,
}

impl Icon {
    pub fn paint(&self, b: &mut Buf, x: i32, y: i32) {
        for (i, (&p, &opaque)) in self.px.iter().zip(&self.opaque).enumerate() {
            let (x, y) = (x + (i % self.w) as i32, y + (i / self.w) as i32);
            if x < 0 || y < 0 || x >= b.w || y >= b.h {
                continue;
            }
            let below = &mut b.px[(y * b.w + x) as usize];
            if opaque {
                *below = p | 0xFF00_0000;
            } else if p & 0xFF_FFFF != 0 {
                *below = (*below ^ p) | 0xFF00_0000;
            }
        }
    }
}

static ICONS: Mutex<Vec<Icon>> = Mutex::new(Vec::new());
/// Handles of the program's icons are this plus their position; those of the system come right before.
const ICONS_AT: u32 = 0x6100;
pub const SYSTEM_ICON: u32 = 0x6002;

/// Handle of an icon; the same one loaded again keeps its handle, so that programs may load them all the time.
pub fn add_icon(icon: Icon) -> u32 {
    let mut all = ICONS.lock().unwrap();
    let i = all.iter().position(|x| *x == icon).unwrap_or_else(|| {
        all.push(icon);
        all.len() - 1
    });
    if i as u32 >= SYSTEM - ICONS_AT { 0 } else { ICONS_AT + i as u32 }
}

/// An RT_ICON resource.
pub fn icon_from_resource(d: &[u8]) -> Option<Icon> {
    decode(d).map(|(w, h, px, opaque)| Icon { w, h, px, opaque })
}

/// The icons of the system show as the program's own.
pub fn icon_of(handle: u32) -> Option<Icon> {
    if handle == SYSTEM_ICON {
        let i = icon()?;
        let opaque = i[2..].iter().map(|p| p >> 24 != 0).collect();
        return Some(Icon { w: i[0] as usize, h: i[1] as usize, px: i[2..].to_vec(), opaque });
    }
    ICONS.lock().unwrap().get(handle.checked_sub(ICONS_AT)? as usize).cloned()
}

/// RT_CURSOR resource: the hot spot followed by a bitmap like an icon's.
pub fn from_resource(d: &[u8]) -> Option<Shape> {
    let hot =
        (u16::from_le_bytes([*d.first()?, *d.get(1)?]) as usize, u16::from_le_bytes([*d.get(2)?, *d.get(3)?]) as usize);
    Some(shape_of(icon_from_resource(d.get(4..)?)?, hot))
}

/// The cursor with the image of an icon, in black and white.
pub fn shape_of(Icon { w, h, px, opaque }: Icon, hot: (usize, usize)) -> Shape {
    let mut mask = opaque.clone();
    let mut black: Vec<bool> = px.iter().map(|p| p & 0xFF_FFFF == 0).collect();
    // transparent and white means "invert what is below": shown as black
    for i in 0..w * h {
        if !opaque[i] && !black[i] {
            (mask[i], black[i]) = (true, true);
        }
    }
    Shape::Bitmap { w, h, hot, black, mask }
}

/// Icon or cursor bitmap: a DIB with twice the height, the colors and then the transparency mask, bottom to top.
/// Returns width, height, colors and which pixels are opaque.
fn decode(d: &[u8]) -> Option<(usize, usize, Vec<u32>, Vec<bool>)> {
    let u32_at = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (head, w, h) = (u32_at(0)? as usize, u32_at(4)? as usize, u32_at(8)? as usize / 2);
    let bpp = u16::from_le_bytes([*d.get(14)?, *d.get(15)?]) as usize;
    if head != 40 || !matches!(bpp, 1 | 4 | 8) || w == 0 || h == 0 || w > 256 || h > 256 {
        return None;
    }
    let palette = 40;
    let bits = palette + 4 * (1 << bpp);
    let stride = (w * bpp).div_ceil(32) * 4;
    let mask_stride = w.div_ceil(32) * 4;
    let mask_at = bits + stride * h;
    if d.len() < mask_at + mask_stride * h {
        return None;
    }
    let (mut px, mut opaque) = (Vec::with_capacity(w * h), Vec::with_capacity(w * h));
    for y in (0..h).rev() {
        for x in 0..w {
            let byte = d[bits + y * stride + x * bpp / 8] as usize;
            let index = (byte >> (8 - bpp - x * bpp % 8)) & ((1 << bpp) - 1);
            px.push(0xFF00_0000 | (u32_at(palette + 4 * index)? & 0xFF_FFFF));
            opaque.push(d[mask_at + y * mask_stride + x / 8] & (0x80 >> (x % 8)) == 0);
        }
    }
    Some((w, h, px, opaque))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An 8x2 monochrome cursor with the hot spot at (3, 1).
    fn sample() -> Vec<u8> {
        let mut d = vec![3, 0, 1, 0];
        for v in [40u32, 8, 4, 0x1_0001, 0, 0, 0, 0, 0, 0, 0, 0xFF_FFFF] {
            d.extend_from_slice(&v.to_le_bytes()); // header, then black and white
        }
        for row in [[0x0Fu8, 0], [0xFF, 0xFF], [0x00, 0], [0xF0, 0]] {
            d.extend_from_slice(&[row[0], 0, 0, 0]);
        }
        d
    }

    #[test]
    fn cursor_colors_mask_and_hot_spot() {
        let Some(Shape::Bitmap { w, h, hot, black, mask }) = from_resource(&sample()) else { panic!("not decoded") };
        assert_eq!((w, h, hot), (8, 2, (3, 1)));
        // top row (stored last): white, left half transparent and so inverted (black)
        assert_eq!(&black[..8], [true, true, true, true, false, false, false, false]);
        assert!(mask[..8].iter().all(|&m| m));
        // bottom row: black on the left, white on the right, all opaque
        assert_eq!(&black[8..], [true, true, true, true, false, false, false, false]);
    }

    #[test]
    fn icons_replace_or_invert_what_is_below() {
        let white = 0xFF_FFFF;
        let icon = Icon { w: 3, h: 1, px: vec![0xFF, white, 0], opaque: vec![true, false, false] };
        let mut px = [0xFF12_3456; 4];
        icon.paint(&mut Buf { px: &mut px, w: 4, h: 1 }, 1, 0);
        assert_eq!(px, [0xFF12_3456, 0xFF00_00FF, 0xFFED_CBA9, 0xFF12_3456]);
        assert_eq!(add_icon(icon.clone()), add_icon(icon));
    }

    #[test]
    fn short_resources_are_refused() {
        let d = sample();
        for n in 0..d.len() {
            assert!(from_resource(&d[..n]).is_none());
        }
    }
}
