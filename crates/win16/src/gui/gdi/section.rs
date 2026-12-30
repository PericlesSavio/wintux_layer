//! Pictures in the memory of the program, where it draws by itself too.

use super::*;

/// The memory of a DIB section, where the program reads and writes the pixels in the DIB's own format.
/// GDI draws on the bitmap's pixels: `with_dc_target` keeps the two in step.
#[derive(Clone)]
pub(super) struct Dib {
    pub(super) bits: usize,
    pub(super) stride: usize,
    pub(super) bpp: u32,
    pub(super) top_down: bool,
    /// Color table (0xFFRRGGBB) of up to 8 bits per pixel.
    pub(super) pal: Vec<u32>,
    /// Red, green and blue masks of 16 and 32 bits per pixel.
    pub(super) masks: [u32; 3],
}

pub(super) static DIBS: Mutex<BTreeMap<u32, Dib>> = Mutex::new(BTreeMap::new());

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
    pub(super) fn row(&self, y: i32, h: i32) -> *mut u8 {
        let r = if self.top_down { y } else { h - 1 - y };
        (self.bits + r as usize * self.stride) as *mut u8
    }

    /// Memory -> pixels.
    pub(super) unsafe fn load(&self, px: &mut [u32], w: i32, h: i32) {
        for y in 0..h {
            unsafe { self.load_row(&mut px[(y * w) as usize..((y + 1) * w) as usize], 0, y, h) };
        }
    }

    /// Part of a line, from pixel `left`.
    pub(super) unsafe fn load_row(&self, out: &mut [u32], left: usize, y: i32, h: i32) {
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
    pub(super) unsafe fn store(&self, px: &[u32], before: &[u32], w: i32, h: i32) {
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
