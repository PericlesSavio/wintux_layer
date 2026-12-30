//! Bitmaps: made from the pictures of a program, and their bits as it reads and writes them.

use super::*;

/// Bitmap dimension (SetBitmapDimension/GetBitmapDimension): just a value stored per handle.
pub(super) static BMP_DIM: Mutex<BTreeMap<u32, (i32, i32)>> = Mutex::new(BTreeMap::new());

pub fn set_bitmap_dim(h: u32, x: i32, y: i32) -> (i32, i32) {
    BMP_DIM.lock().unwrap().insert(h, (x, y)).unwrap_or((0, 0))
}

pub fn get_bitmap_dim(h: u32) -> (i32, i32) {
    BMP_DIM.lock().unwrap().get(&h).copied().unwrap_or((0, 0))
}

/// Decodes a DIB (BITMAPINFOHEADER + palette + pixels) to (w, h, top-down pixels).
pub unsafe fn decode_dib(hdr: u32, bits_at: Option<u32>) -> Option<(i32, i32, Vec<u32>)> {
    unsafe { decode_dib_rows(hdr, bits_at, None, None) }
}

/// Whether a picture may have this size; damaged headers have any.
fn is_size(w: i32, h: i32) -> bool {
    const PIXELS: i32 = 1 << 26;
    w > 0 && h > 0 && w.checked_mul(h).is_some_and(|n| n <= PIXELS)
}

/// `indices`: the color table has the numbers of entries of this palette (DIB_PAL_COLORS). `rows`: only this many lines are in
/// memory.
pub(super) unsafe fn decode_dib_rows(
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
        let h = h_raw.checked_abs()?;
        let h = rows.map_or(h, |rows| rows.min(h));
        if !is_size(w, h) {
            return None;
        }
        let top_down = h_raw < 0;
        let ncolors = if bpp <= 8 {
            match if is_core { 0 } else { rd32(32) } {
                0 => 1 << bpp,
                n => n.min(1 << bpp),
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

/// `usage` 1 (DIB_PAL_COLORS): the color table has numbers of entries of the palette of the DC.
#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn CreateDIBitmap(hdc: u32, bih: u32, init: u32, bits: u32, bmi: u32, usage: u32) -> u32 {
    unsafe {
        // CBM_INIT (4): initializes with the pixels; otherwise, a blank bitmap of the header's size.
        if init & 4 != 0
            && bits != 0
            && bmi != 0
            && let Some((w, h, px)) = decode_dib_rows(bmi, Some(bits), (usage == 1).then(|| palette_of(hdc)), None)
        {
            return add(Obj::Bitmap { w, h, px, mono: false });
        }
        let rd = |o: u32| std::ptr::read_unaligned((bih + o) as usize as *const i32);
        let (w, h) = (rd(4).max(1), rd(8).saturating_abs().max(1));
        if !is_size(w, h) {
            return 0;
        }
        add(Obj::Bitmap { w, h, px: vec![0xFF00_0000; (w * h) as usize], mono: false })
    }
}

/// LoadBitmap: a bitmap from a DIB resource (header, palette and pixels together).
pub unsafe fn bitmap_from_dib(dib: &[u8]) -> u32 {
    unsafe {
        decode_dib(dib.as_ptr() as usize as u32, None)
            .map_or(0, |(w, h, px)| add(Obj::Bitmap { w, h, px, mono: false }))
    }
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
    fn the_background_color_makes_the_mask_of_a_sprite() {
        const SRCCOPY: u32 = 0x00CC_0020;
        const PURPLE: u32 = 0x80_0080;
        let picture = |bpp: u32| {
            let hdc = CreateCompatibleDC(0);
            SelectObject(hdc, unsafe { CreateBitmap(2, 1, 1, bpp, std::ptr::null()) });
            hdc
        };
        let row = |hdc: u32| read_region(hdc, 0, 0, 2, 1).unwrap().iter().map(|c| c & 0xFF_FFFF).collect::<Vec<_>>();
        let (sprite, mask, screen) = (picture(32), picture(1), picture(32));
        fill(sprite, [0, 0, 1, 1], PURPLE);
        fill(sprite, [1, 0, 2, 1], 0x00_FF00);
        SetBkColor(sprite, PURPLE);
        BitBlt(mask, 0, 0, 2, 1, sprite, 0, 0, SRCCOPY);
        assert_eq!(row(mask), [0xFF_FFFF, 0]);
        SetTextColor(screen, 0x00_00FF);
        SetBkColor(screen, 0xFF_0000);
        BitBlt(screen, 0, 0, 2, 1, mask, 0, 0, SRCCOPY);
        assert_eq!(row(screen), [0x00_00FF, 0xFF_0000]); // COLORREF has red and blue the other way round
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
