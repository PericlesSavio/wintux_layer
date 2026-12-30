//! Device independent bitmaps that programs pack, unpack and stretch.

use super::*;

/// Expands the two run-length formats (8 bits, or 4 with two pixels in each byte) to color numbers, first line on top.
pub(super) fn unpack_rle(mut next: impl Iterator<Item = u8>, four: bool, w: i32, h: i32) -> Vec<u8> {
    let mut out = vec![0u8; (w * h) as usize];
    let (mut x, mut y) = (0i32, h - 1);
    let mut put = |x: i32, y: i32, v: u8| {
        if x < w && y >= 0 {
            out[(y * w + x) as usize] = v;
        }
    };
    while y >= 0 {
        let (Some(n), Some(v)) = (next.next(), next.next()) else { break };
        let nibble = |v: u8, i: i32| if !four { v } else { v >> (4 * (1 - i % 2)) & 0xF };
        match (n, v) {
            (0, 0) => (x, y) = (0, y - 1),
            (0, 1) => break,
            (0, 2) => {
                let (Some(dx), Some(dy)) = (next.next(), next.next()) else { break };
                (x, y) = (x + dx as i32, y - dy as i32);
            }
            (0, n) => {
                // pixels as they are, in an even number of bytes
                let bytes = if four { (n as usize).div_ceil(2) } else { n as usize };
                let data: Vec<u8> = next.by_ref().take(bytes.next_multiple_of(2)).collect();
                if data.len() < bytes {
                    break;
                }
                for i in 0..n as i32 {
                    put(x + i, y, nibble(data[if four { i / 2 } else { i } as usize], i));
                }
                x += n as i32;
            }
            _ => {
                (0..n as i32).for_each(|i| put(x + i, y, nibble(v, i)));
                x += n as i32;
            }
        }
    }
    out
}

/// StretchDIBits. The source rectangle is measured from the bottom of the picture.
pub unsafe fn stretch_dib(
    hdc: u32,
    [mut dx, mut dy, mut dw, mut dh]: [i32; 4],
    [mut sx, mut sy, mut sw, mut sh]: [i32; 4],
    (bits, header, indices): (u32, u32, bool),
    rop: u32,
) -> u32 {
    let Some((w, h, px)) = (unsafe { decode_dib_rows(header, Some(bits), indices.then(|| palette_of(hdc)), None) })
    else {
        return 0;
    };
    // a negative size starts from the other side
    let turn = |at: &mut i32, size: &mut i32| {
        let negative = *size < 0;
        if negative {
            (*at, *size) = (*at + *size, -*size);
        }
        negative
    };
    let across = turn(&mut dx, &mut dw) != turn(&mut sx, &mut sw);
    let down = turn(&mut dy, &mut dh) != turn(&mut sy, &mut sh);
    if sw == 0 || sh == 0 || sw > 0x4000 || sh > 0x4000 {
        return 0;
    }
    let top = h - sy - sh;
    let mut source: Vec<u32> = (0..sw * sh)
        .map(|i| {
            let (x, y) = (sx + i % sw, top + i / sw);
            if x >= 0 && y >= 0 && x < w && y < h { px[(y * w + x) as usize] } else { 0xFF00_0000 }
        })
        .collect();
    mirror_pixels(&mut source, sw, (across, down));
    blit_pixels(hdc, dx, dy, dw, dh, Some(&source), sw, sh, rop);
    h as u32
}

/// SetDIBits: `lines` lines of the picture, the first of them `first` lines from the bottom.
pub unsafe fn set_dib_lines(bitmap: u32, first: i32, lines: i32, bits: u32, header: u32, indices: bool) -> u32 {
    let Some((w, h, _)) = bitmap_size(bitmap) else { return 0 };
    let hdc = CreateCompatibleDC(0);
    SelectObject(hdc, bitmap);
    let n = unsafe { set_dib_bits(hdc, (0, 0, w, h), (0, 0), (first, lines), bits, header, indices) };
    DeleteDC(hdc);
    n
}

/// The 16 colors of a VGA screen, 0xRRGGBB.
pub const VGA: [u32; 16] = [
    0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0x808080, 0xC0C0C0, 0xFF0000, 0x00FF00,
    0xFFFF00, 0x0000FF, 0xFF00FF, 0x00FFFF, 0xFFFFFF,
];

/// Color table for a picture: its own colors when they fit, or a general one.
fn color_table(px: &[u32], bpp: u32) -> Vec<u32> {
    let n = 1usize << bpp;
    if bpp == 8 && palette::enabled() {
        let rgb = |[r, g, b, _]: palette::Entry| (r as u32) << 16 | (g as u32) << 8 | b as u32;
        return palette::screen_entries(0, n).into_iter().map(rgb).collect();
    }
    let mut own = std::collections::BTreeSet::new();
    let fits = px.iter().all(|p| {
        own.insert(p & 0xFF_FFFF);
        own.len() <= n
    });
    let mut table: Vec<u32> = match bpp {
        1 => vec![0, 0xFF_FFFF],
        _ if fits => own.into_iter().collect(),
        4 => VGA.to_vec(),
        _ => (0..256u32)
            .map(|i| ((i >> 5) * 255 / 7) << 16 | ((i >> 2 & 7) * 255 / 7) << 8 | ((i & 3) * 255 / 3))
            .collect(),
    };
    table.resize(n, 0);
    table
}

fn nearest(table: &[u32], p: u32) -> u32 {
    let far =
        |c: u32| (0..3).map(|s| ((c >> (s * 8) & 0xFF) as i32 - (p >> (s * 8) & 0xFF) as i32).pow(2)).sum::<i32>();
    (0..table.len()).min_by_key(|&i| far(table[i])).unwrap_or(0) as u32
}

/// GetDIBits. Without `bits`, only fills the header: all of it when the program left the bits per pixel at 0.
pub unsafe fn get_dib_lines(bitmap: u32, first: i32, lines: i32, bits: u32, header: u32, indices: bool) -> u32 {
    let hdc = CreateCompatibleDC(0);
    SelectObject(hdc, bitmap);
    let picture = bitmap_size(bitmap).and_then(|(w, h, mono)| Some((w, h, mono, read_region(hdc, 0, 0, w, h)?)));
    DeleteDC(hdc);
    let Some((w, h, mono, px)) = picture else { return 0 };
    let rd = |o: u32| unsafe { std::ptr::read_unaligned((header + o) as usize as *const u32) };
    let wr = |o: u32, v: u32| unsafe { std::ptr::write_unaligned((header + o) as usize as *mut u32, v) };
    if rd(0) < 40 {
        return 0;
    }
    if rd(12) >> 16 == 0 {
        let bpp = if mono {
            1
        } else if palette::enabled() {
            8
        } else {
            24
        };
        [w as u32, h as u32, 1 | bpp << 16, 0].iter().zip([4, 8, 12, 16]).for_each(|(v, o)| wr(o, *v));
        wr(20, (dib_stride(w, bpp) * h as usize) as u32);
        return h as u32;
    }
    let (out_w, bpp) = (rd(4) as i32, rd(12) >> 16);
    if !(1..=0x4000).contains(&out_w) || !matches!(bpp, 1 | 4 | 8 | 24 | 32) {
        return 0;
    }
    let stride = dib_stride(out_w, bpp);
    wr(16, 0); // BI_RGB
    wr(20, (stride * (rd(8) as i32).unsigned_abs() as usize) as u32);
    let table = if bpp <= 8 { color_table(&px, bpp) } else { Vec::new() };
    let colors = header + rd(0);
    for (i, c) in (0..).zip(&table) {
        if indices {
            unsafe { std::ptr::write_unaligned((colors + i * 2) as usize as *mut u16, i as u16) };
        } else {
            unsafe { std::ptr::write_unaligned((colors + i * 4) as usize as *mut u32, *c) };
        }
    }
    let lines = lines.min(h - first);
    if bits == 0 || lines <= 0 {
        return lines.max(0) as u32;
    }
    let mut known = std::collections::HashMap::new();
    for i in 0..lines {
        let row = &px[((h - 1 - first - i) * w) as usize..][..w as usize];
        let mut line = vec![0u8; stride];
        for (x, &p) in row.iter().take(out_w as usize).enumerate() {
            let tag = p >> 24;
            let own_index = bpp == 8 && palette::enabled() && (1..=254).contains(&tag);
            let mut index = || if own_index { tag } else { *known.entry(p).or_insert_with(|| nearest(&table, p)) };
            match bpp {
                24 | 32 => {
                    let n = bpp as usize / 8;
                    line[x * n..x * n + 3].copy_from_slice(&p.to_le_bytes()[..3]);
                }
                _ => {
                    let b = bpp as usize;
                    line[x * b / 8] |= (index() as u8) << (8 - b - x * b % 8);
                }
            }
        }
        let to = (bits as usize + i as usize * stride) as *mut u8;
        unsafe { std::ptr::copy_nonoverlapping(line.as_ptr(), to, stride) };
    }
    lines as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_lengths_of_4_bits() {
        // bottom line: 5 pixels alternating 1 and 2; top line: 3 pixels as they are, skipping one
        let data = [5, 0x12, 0, 0, 0, 2, 1, 0, 0, 3, 0x34, 0x50, 0, 1, 9, 9];
        let px = unpack_rle(data.into_iter(), true, 5, 2);
        assert_eq!(px, [0, 3, 4, 5, 0, 1, 2, 1, 2, 1]);
    }

    #[test]
    fn run_lengths_of_8_bits_stay_in_the_picture() {
        let data = [200, 7, 0, 0, 0, 3, 1, 2, 3, 0, 1, 9, 0, 0, 4, 4];
        assert_eq!(unpack_rle(data.into_iter(), false, 2, 2), [1, 2, 7, 7]);
        assert_eq!(unpack_rle([4, 1].into_iter(), false, 2, 2), [0, 0, 1, 1]); // cut short
    }

    #[test]
    fn pictures_survive_a_trip_through_every_format() {
        let (w, h) = (5, 3);
        let bmp = new_bitmap(w, h);
        let px: Vec<u32> = (0..15).map(|i| if i % 4 == 0 { 0xFFFF_FFFF } else { 0xFF00_0000 }).collect();
        if let Some(Obj::Bitmap { px: p, .. }) = GDI.lock().unwrap().objs.get_mut(&bmp) {
            *p = px.clone();
        }
        for bpp in [1u32, 4, 8, 24, 32] {
            let mut header = vec![0u32; 10 + 256];
            (header[0], header[1], header[2], header[3]) = (40, w as u32, h as u32, 1 | bpp << 16);
            let mut bits = vec![0u8; dib_stride(w, bpp) * h as usize];
            let (b, i) = (bits.as_mut_ptr() as usize as u32, header.as_mut_ptr() as usize as u32);
            assert_eq!(unsafe { get_dib_lines(bmp, 0, h, b, i, false) }, 3);
            let copy = new_bitmap(w, h);
            // in two parts, as programs with little memory do
            unsafe {
                set_dib_lines(copy, 0, 2, b, i, false);
                set_dib_lines(copy, 2, 1, b + 2 * dib_stride(w, bpp) as u32, i, false);
            }
            let Some(Obj::Bitmap { px: got, .. }) = lookup(&GDI.lock().unwrap(), copy) else { panic!() };
            assert_eq!(got, px, "{bpp} bits per pixel");
        }
    }
}
