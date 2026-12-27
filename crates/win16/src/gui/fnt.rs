//! Windows 2.x/3.x bitmap fonts (FNT format, inside NE `.FON` files): reading and drawing.

use super::text::{self, Face};
use std::sync::{Arc, Mutex};

pub struct Fnt {
    pub face: String,
    pub height: i32,
    pub ascent: i32,
    pub internal_leading: i32,
    pub external_leading: i32,
    pub avg_width: i32,
    pub max_width: i32,
    first: u8,
    last: u8,
    default: u8,
    /// (width, file offset) per character from `first` to `last`.
    glyphs: Vec<(u16, u32)>,
    data: Vec<u8>,
}

static FONTS: Mutex<Vec<Arc<Fnt>>> = Mutex::new(Vec::new());

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Parses a FNT file (versions 0x200 and 0x300), proportional or fixed bitmap.
fn parse_fnt(d: &[u8]) -> Option<Fnt> {
    let ver = u16_at(d, 0)?;
    if (d.len() < 118) || (ver != 0x200 && ver != 0x300) || u16_at(d, 66)? & 1 != 0 {
        return None; // dfType bit 0 = vector
    }
    let (first, last, default) = (*d.get(95)?, *d.get(96)?, *d.get(97)?);
    let n = (last as usize + 1).checked_sub(first as usize)?;
    let height = u16_at(d, 88)? as i32;
    let table = if ver == 0x300 { 148 } else { 118 };
    let entry = if ver == 0x300 { 6 } else { 4 };
    let mut glyphs = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let o = table + i * entry;
        let w = u16_at(d, o)?;
        let off = if ver == 0x300 { u32_at(d, o + 2)? } else { u16_at(d, o + 2)? as u32 };
        glyphs.push((w, off));
    }
    let face_off = u32_at(d, 105)? as usize;
    let face_end = d.get(face_off..)?.iter().position(|&c| c == 0)? + face_off;
    Some(Fnt {
        face: String::from_utf8_lossy(&d[face_off..face_end]).into_owned(),
        height,
        ascent: u16_at(d, 74)? as i32,
        internal_leading: u16_at(d, 76)? as i32,
        external_leading: u16_at(d, 78)? as i32,
        avg_width: u16_at(d, 91)? as i32,
        max_width: u16_at(d, 93)? as i32,
        first,
        last,
        default,
        glyphs,
        data: d.to_vec(),
    })
}

/// Loads all fonts (RT_FONT = 8 resource) of a NE `.FON` module; returns how many were added.
pub fn load_fon(d: &[u8]) -> usize {
    let Some(h) = u32_at(d, 0x3C).map(|v| v as usize) else { return 0 };
    if d.get(h..h + 2) != Some(b"NE") {
        return parse_fnt(d).map_or(0, add);
    }
    let (Some(rs), Some(restab)) = (u16_at(d, h + 0x24), u16_at(d, h + 0x26)) else { return 0 };
    if rs == restab {
        return 0;
    }
    let base = h + rs as usize;
    let Some(shift) = u16_at(d, base) else { return 0 };
    let (mut p, mut count) = (base + 2, 0);
    while let Some(tid) = u16_at(d, p) {
        if tid == 0 {
            break;
        }
        let n = u16_at(d, p + 2).unwrap_or(0);
        p += 8;
        for _ in 0..n {
            let (o, l) =
                ((u16_at(d, p).unwrap_or(0) as usize) << shift, (u16_at(d, p + 2).unwrap_or(0) as usize) << shift);
            p += 12;
            if tid & 0x7FFF == 8
                && let Some(f) = d.get(o..o + l).and_then(parse_fnt)
            {
                count += add(f);
            }
        }
    }
    count
}

fn add(f: Fnt) -> usize {
    let mut all = FONTS.lock().unwrap();
    if all.iter().any(|x| x.face.eq_ignore_ascii_case(&f.face) && x.height == f.height) {
        return 0;
    }
    all.push(Arc::new(f));
    1
}

/// Picks the loaded font with the given name and the cell height closest to `want_h`
/// (`want_h` < 0: character height, without internal leading; 0: any). Returns index+1.
pub fn find(face: &str, want_h: i32) -> u32 {
    let all = FONTS.lock().unwrap();
    all.iter()
        .enumerate()
        .filter(|(_, f)| f.face.eq_ignore_ascii_case(face))
        .min_by_key(|(_, f)| {
            let h = if want_h < 0 { f.height - f.internal_leading } else { f.height };
            (h - want_h.abs()).abs()
        })
        .map_or(0, |(i, _)| i as u32 + 1)
}

/// The built-in letters nearest to what a program asks for: `want_h` as in `find`, enlarged a whole number of times when
/// there are none so tall, as Windows did with its own bitmap fonts. Returns index+1, or 0 for the font of the system.
pub fn built_in(face: &str, want_h: i32, bold: bool) -> u32 {
    let want = want_h.abs().min(400);
    if want == 0 || face.eq_ignore_ascii_case("System") {
        return 0;
    }
    let sizes = [8u8, 10, 12, 14, 18, 24].map(|points| Face::Sized { points, bold, italic: false });
    let tall = |f: Face| if want_h < 0 { f.letter_h() } else { f.line_h() };
    let options = (1..=16).flat_map(|scale| sizes.map(|f| (tall(f) * scale, scale, f))).filter(|o| o.0 <= want);
    // the least enlarged of those that are nearly as tall as asked, or the smallest there is
    let tallest = options.clone().map(|o| o.0).max().unwrap_or(0);
    let (_, scale, letters) = options
        .filter(|o| o.0 >= tallest.min(want * 4 / 5))
        .min_by_key(|&(h, scale, _)| (scale, -h))
        .unwrap_or((0, 1, sizes[0]));
    let symbol = face.eq_ignore_ascii_case("Symbol");
    let name = format!("\0{} {bold} {symbol}", letters.line_h() * scale); // no program can ask for it by name
    if find(&name, 0) == 0 {
        add(enlarge(letters, scale, name.clone(), symbol));
    }
    find(&name, 0)
}

/// An arrow of the font Symbol (0xAC to 0xAF: left, up, right and down) in a square of `n` pixels.
fn arrow(c: u8, n: i32) -> Vec<(i32, i32)> {
    let middle = n / 2;
    let line = (1..n - 1).map(|along| (along, middle));
    let head = (0..=n / 4).flat_map(|i| [(1 + i, middle - i), (1 + i, middle + i)]);
    let turn = |(along, across): (i32, i32)| match c {
        0xAC => (along, across),
        0xAD => (across, along),
        0xAE => (n - 1 - along, across),
        _ => (across, n - 1 - along),
    };
    line.chain(head).map(turn).collect()
}

fn enlarge(face: Face, scale: i32, name: String, symbol: bool) -> Fnt {
    let (height, chars) = (face.line_h() * scale, 32..=255u8);
    let (mut glyphs, mut data) = (Vec::new(), Vec::new());
    for c in chars {
        let is_arrow = symbol && (0xAC..=0xAF).contains(&c);
        let (w, h) = (if is_arrow { face.letter_h() } else { face.width(&[c]) }, face.line_h());
        let mut px = vec![0u32; (w * h) as usize];
        if is_arrow {
            arrow(c, w).into_iter().for_each(|(x, y)| px[(y * w + x) as usize] = 1);
        } else {
            text::draw(&mut px, w, h, 0, 0, &[c], 1, face);
        }
        glyphs.push(((w * scale) as u16, data.len() as u32));
        for column in 0..(w * scale).div_euclid(8) + 1 {
            for y in 0..height {
                let lit = |x: i32| x < w * scale && px[(y / scale * w + x / scale) as usize] != 0;
                data.push((0..8).fold(0u8, |byte, bit| byte << 1 | lit(column * 8 + bit) as u8));
            }
        }
    }
    let widths = || glyphs.iter().map(|g| g.0 as i32);
    Fnt {
        face: name,
        height,
        ascent: face.ascent() * scale,
        internal_leading: (face.line_h() - face.letter_h()) * scale,
        external_leading: 0,
        avg_width: face.width(b"abcdefghijklmnopqrstuvwxyz") * scale / 26,
        max_width: widths().max().unwrap_or(0),
        first: 32,
        last: 255,
        default: b'.' - 32,
        glyphs,
        data,
    }
}

pub fn get(idx: u32) -> Option<Arc<Fnt>> {
    if idx == 0 { None } else { FONTS.lock().unwrap().get(idx as usize - 1).cloned() }
}

impl Fnt {
    fn index(&self, c: u8) -> usize {
        // dfDefaultChar is relative to dfFirstChar
        let c = if c < self.first || c > self.last { self.default.wrapping_add(self.first) } else { c };
        c.wrapping_sub(self.first) as usize
    }

    pub fn char_width(&self, c: u8) -> i32 {
        self.glyphs.get(self.index(c)).map_or(0, |g| g.0 as i32)
    }

    pub fn width(&self, s: &[u8]) -> i32 {
        s.iter().map(|&c| self.char_width(c)).sum()
    }

    /// Draws `s` with the top-left corner at (x, y); returns the width.
    #[expect(clippy::too_many_arguments, reason = "the same as `text::draw`, for the other kind of font")]
    pub fn draw(&self, px: &mut [u32], bw: i32, bh: i32, x: i32, y: i32, s: &[u8], color: u32) -> i32 {
        let mut pen = x;
        for &c in s {
            let Some(&(w, off)) = self.glyphs.get(self.index(c)) else { continue };
            // bitmap in 8-pixel columns: for each column, `height` bytes top to bottom
            for col in 0..(w as usize).div_ceil(8) {
                for row in 0..self.height as usize {
                    let Some(&byte) = self.data.get(off as usize + col * self.height as usize + row) else { continue };
                    for bit in 0..8 {
                        let cx = col * 8 + bit;
                        if cx >= w as usize || byte & (0x80 >> bit) == 0 {
                            continue;
                        }
                        let (gx, gy) = (pen + cx as i32, y + row as i32);
                        if gx >= 0 && gy >= 0 && gx < bw && gy < bh {
                            px[(gy * bw + gx) as usize] = color;
                        }
                    }
                }
            }
            pen += w as i32;
        }
        pen - x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put16(d: &mut [u8], o: usize, v: u16) {
        d[o..o + 2].copy_from_slice(&v.to_le_bytes());
    }

    #[test]
    fn small_letters_have_the_size_asked_for() {
        // the sizes of MS Sans Serif, by the height of the letters: programs read them back to know the size in points
        for (asked, height, letters) in
            [(-11, 13, 11), (-13, 16, 13), (-16, 18, 16), (13, 13, 11), (16, 16, 13), (-5, 13, 11)]
        {
            let f = get(built_in("MS Sans Serif", asked, false)).unwrap();
            assert_eq!((f.height, f.height - f.internal_leading), (height, letters), "{asked}");
        }
        let width = |bold| get(built_in("Arial", -11, bold)).unwrap().width(b"Bronze Dagger");
        assert!(width(false) < width(true));
        assert_eq!([built_in("System", -11, true), built_in("Arial", 0, false)], [0, 0]);
    }

    #[test]
    fn the_font_symbol_has_arrows() {
        let f = get(built_in("Symbol", -11, false)).unwrap();
        let drawn = |c| {
            let mut px = vec![0u32; 11 * 13];
            f.draw(&mut px, 11, 13, 0, 0, &[c], 1);
            px
        };
        let (left, right) = (drawn(0xAC), drawn(0xAE));
        assert!((0..143).all(|i| left[i] == right[i / 11 * 11 + 10 - i % 11]));
        assert!(left[5 * 11 + 1] == 1 && left[5 * 11] == 0 && drawn(0xAD) != drawn(0xAF));
    }

    #[test]
    fn large_letters_are_the_built_in_ones_enlarged() {
        let large = |want, bold| built_in("Arial", want, bold);
        for want in [24, 46, 60, 120, -48] {
            let f = get(large(want, true)).unwrap();
            let tall = if want < 0 { f.height - f.internal_leading } else { f.height };
            assert!(tall <= want.abs() && tall * 4 >= want.abs() * 3, "{want}: {tall}");
            assert!(f.width(b"WWW") > f.width(b"iii"));
        }
        let (f, face) = (get(large(120, true)).unwrap(), Face::Sized { points: 24, bold: true, italic: false });
        assert_eq!((f.height, f.width(b"Comet")), (face.line_h() * 3, face.width(b"Comet") * 3));
        let (w, h) = (f.width(b"H"), f.height);
        let mut px = vec![0u32; (w * h) as usize];
        f.draw(&mut px, w, h, 0, 0, b"H", 7);
        let lit = px.iter().filter(|p| **p == 7).count();
        let mut small = vec![0u32; (w / 3 * (h / 3)) as usize];
        text::draw(&mut small, w / 3, h / 3, 0, 0, b"H", 7, face);
        assert_eq!(lit, small.iter().filter(|p| **p == 7).count() * 9);
    }

    /// A version 2.0 bitmap font with the characters 'A'..='C' (8, 4 and 8 pixels wide), 2 pixels tall.
    /// The default character is the second one ('B'), as dfDefaultChar counts from the first.
    fn sample() -> Vec<u8> {
        let mut d = vec![0u8; 0x100];
        put16(&mut d, 0, 0x200);
        put16(&mut d, 66, 0); // bitmap font
        put16(&mut d, 74, 2); // ascent
        put16(&mut d, 88, 2); // height
        put16(&mut d, 91, 6); // average width
        put16(&mut d, 93, 8); // maximum width
        d[95..98].copy_from_slice(&[b'A', b'C', 1]);
        d[105..109].copy_from_slice(&0xE0u32.to_le_bytes()); // face name offset
        // glyph table: (width, offset) for A, B, C and the end marker
        for (i, (w, off)) in [(8u16, 0x90u16), (4, 0x92), (8, 0x94), (0, 0x96)].into_iter().enumerate() {
            put16(&mut d, 118 + i * 4, w);
            put16(&mut d, 118 + i * 4 + 2, off);
        }
        d[0x90..0x94].copy_from_slice(&[0x80, 0x01, 0xF0, 0x0F]); // A: pixels (0,0) and (7,1); B: row 0 = 1111
        d[0xE0..0xE6].copy_from_slice(b"Tiny\0\0");
        d
    }

    #[test]
    fn parses_metrics_and_face() {
        let f = parse_fnt(&sample()).expect("valid FNT");
        assert_eq!((f.face.as_str(), f.height, f.ascent), ("Tiny", 2, 2));
        assert_eq!((f.avg_width, f.max_width), (6, 8));
    }

    #[test]
    fn measures_text_and_substitutes_the_default_character() {
        let f = parse_fnt(&sample()).unwrap();
        assert_eq!((f.char_width(b'A'), f.char_width(b'B'), f.char_width(b'C')), (8, 4, 8));
        assert_eq!(f.width(b"ABC"), 20);
        // outside A..C: the default character, B
        assert_eq!(f.char_width(b'z'), 4);
        assert_eq!(f.char_width(0), 4);
    }

    #[test]
    fn draws_glyph_bitmaps() {
        let f = parse_fnt(&sample()).unwrap();
        let mut px = vec![0u32; 16 * 4];
        assert_eq!(f.draw(&mut px, 16, 4, 2, 1, b"AB", 0xFFFF_FFFF), 12);
        let on = |x: usize, y: usize| px[y * 16 + x] != 0;
        assert!(on(2, 1) && on(9, 2)); // A: (0,0) and (7,1), moved by the origin (2,1)
        assert!(on(10, 1) && on(13, 1) && !on(14, 1)); // B starts at x = 10: row 0 has 4 pixels
        assert_eq!(px.iter().filter(|&&p| p != 0).count(), 2 + 4);
        // drawing near the edges clips instead of panicking
        let mut small = vec![0u32; 4];
        f.draw(&mut small, 2, 2, -3, -1, b"ABC", 1);
    }

    #[test]
    fn rejects_vector_fonts_and_short_data() {
        let mut d = sample();
        put16(&mut d, 66, 1); // vector font
        assert!(parse_fnt(&d).is_none());
        assert!(parse_fnt(&sample()[..100]).is_none());
        assert!(parse_fnt(&[]).is_none());
        let mut d = sample();
        put16(&mut d, 0, 0x100); // unknown version
        assert!(parse_fnt(&d).is_none());
    }

    #[test]
    fn every_truncation_and_header_mutation_fails_cleanly() {
        let d = sample();
        for n in 0..d.len() {
            if let Some(f) = parse_fnt(&d[..n]) {
                f.width(b"ABC z");
            }
        }
        for at in 0..0x100 {
            for v in [0u8, 0x7F, 0xFF] {
                let mut m = d.clone();
                m[at] = v;
                if let Some(f) = parse_fnt(&m) {
                    let mut px = vec![0u32; 64];
                    f.draw(&mut px, 8, 8, 0, 0, b"ABC z", 1);
                }
            }
        }
    }
}
