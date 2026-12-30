//! Built-in bitmap font (X.Org Helvetica; its license is beside it) and text drawing on pixel buffers.

use super::fnt::{self, Fnt};
use std::sync::Arc;

/// Stand-in for the Windows 3.1 "System" font: bold sans serif, height 16 and ascent 13 like the original. Programs
/// measure text with it before choosing their own font.
static SYSTEM: &[u8] = include_bytes!("../../../../assets/fonts/helvetica-bold-16.bin");
/// Stand-in for "MS Sans Serif" of 8 points in bold, the font of most dialog boxes: height 13 and ascent 11.
static SMALL: &[u8] = include_bytes!("../../../../assets/fonts/helvetica-bold-13.bin");

/// The other sizes, in points, plain and bold: the texts of the help window.
static SIZES: [(u8, &[u8], &[u8]); 6] = [
    (8, include_bytes!("../../../../assets/fonts/helvetica-12.bin"), SMALL),
    (10, include_bytes!("../../../../assets/fonts/helvetica-16.bin"), SYSTEM),
    (
        12,
        include_bytes!("../../../../assets/fonts/helvetica-18.bin"),
        include_bytes!("../../../../assets/fonts/helvetica-bold-18.bin"),
    ),
    (
        14,
        include_bytes!("../../../../assets/fonts/helvetica-20.bin"),
        include_bytes!("../../../../assets/fonts/helvetica-bold-21.bin"),
    ),
    (
        18,
        include_bytes!("../../../../assets/fonts/helvetica-27.bin"),
        include_bytes!("../../../../assets/fonts/helvetica-bold-27.bin"),
    ),
    (
        24,
        include_bytes!("../../../../assets/fonts/helvetica-35.bin"),
        include_bytes!("../../../../assets/fonts/helvetica-bold-35.bin"),
    ),
];

/// The built-in fonts.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Face {
    #[default]
    System,
    Small,
    /// The nearest size there is; the italic is the same letters leaning.
    Sized {
        points: u8,
        bold: bool,
        italic: bool,
    },
    /// A font that the program created: its number in `fnt`.
    Own(u32),
}

impl Face {
    fn own(self) -> Option<Arc<Fnt>> {
        if let Face::Own(number) = self { fnt::get(number) } else { None }
    }

    /// The one nearest to the font of a dialog box.
    pub fn of_dialog(points: i32, name: &str) -> Face {
        if points < 10 && !name.eq_ignore_ascii_case("System") { Face::Small } else { Face::System }
    }

    fn data(self) -> &'static [u8] {
        match self {
            Face::System | Face::Own(_) => SYSTEM,
            Face::Small => SMALL,
            Face::Sized { points, bold, .. } => {
                let (_, plain, heavy) = SIZES.iter().min_by_key(|s| s.0.abs_diff(points)).unwrap_or(&SIZES[0]);
                if bold { heavy } else { plain }
            }
        }
    }

    pub fn line_h(self) -> i32 {
        self.own().map_or_else(|| (self.data()[0] + self.data()[1]) as i32, |f| f.height)
    }

    pub fn ascent(self) -> i32 {
        self.own().map_or_else(|| self.data()[0] as i32, |f| f.ascent)
    }

    /// Height of the letters without the space for accents, which is what a size in points means: 96 pixels for 72 points.
    pub fn letter_h(self) -> i32 {
        match self {
            Face::System => 13,
            Face::Small => 11,
            Face::Own(_) => self.own().map_or(13, |f| f.height - f.internal_leading),
            Face::Sized { points, .. } => (points as i32 * 96 + 36) / 72,
        }
    }

    /// Height with which the labels of our own controls are centered in them.
    pub fn label_h(self) -> i32 {
        self.ascent()
    }

    /// Dialog base units: the average width of a character and the height of a line.
    pub fn units(self) -> (i32, i32) {
        match self {
            Face::System => (8, 16),
            Face::Small => (7, 13),
            Face::Sized { .. } | Face::Own(_) => (self.line_h() / 2, self.line_h()),
        }
    }

    pub fn width(self, s: &[u8]) -> i32 {
        if let Some(f) = self.own() {
            return f.width(s);
        }
        s.iter().filter_map(|&c| glyph(self.data(), c)).map(|g| g.adv).sum()
    }
}

const FIRST: u8 = 32;
const NGLYPHS: usize = 224;
const HEADER: usize = 2;
const ENTRY: usize = 8;

/// Line height of the font (`tmHeight`) and height of its letters above the base line.
pub const LINE_H: i32 = 16;
pub const ASCENT: i32 = 13;

struct Glyph<'a> {
    adv: i32,
    left: i32,
    w: i32,
    h: i32,
    top: i32,
    bits: &'a [u8],
}

fn glyph(f: &'static [u8], ch: u8) -> Option<Glyph<'static>> {
    if ch < FIRST || (ch - FIRST) as usize >= NGLYPHS {
        return None;
    }
    let e = HEADER + (ch - FIRST) as usize * ENTRY;
    let (adv, left, w, h, top) =
        (f[e] as i32, f[e + 1] as i8 as i32, f[e + 2] as i32, f[e + 3] as i32, f[e + 4] as i8 as i32);
    let off = u16::from_le_bytes([f[e + 6], f[e + 7]]) as usize;
    let start = HEADER + NGLYPHS * ENTRY + off;
    let len = (w as usize).div_ceil(8) * h as usize;
    Some(Glyph { adv, left, w, h, top, bits: &f[start..start + len] })
}

/// Width in the system font.
pub fn width(s: &[u8]) -> i32 {
    Face::System.width(s)
}

/// Draws `s` with the top-left corner at (x, y). Returns the drawn width.
#[expect(clippy::too_many_arguments, reason = "the target, the place, and what to write there")]
pub fn draw(px: &mut [u32], bw: i32, bh: i32, x: i32, y: i32, s: &[u8], color: u32, face: Face) -> i32 {
    if let Some(f) = face.own() {
        return f.draw(px, bw, bh, x, y, s, color);
    }
    let mut pen = x;
    let leaning = matches!(face, Face::Sized { italic: true, .. });
    for &c in s {
        let Some(g) = glyph(face.data(), c) else { continue };
        let stride = (g.w as usize).div_ceil(8);
        for row in 0..g.h {
            let lean = if leaning { (g.top - row) / 4 } else { 0 };
            for col in 0..g.w {
                if g.bits[row as usize * stride + col as usize / 8] & (0x80 >> (col % 8)) != 0 {
                    let (gx, gy) = (pen + g.left + col + lean, y + face.ascent() - g.top + row);
                    if gx >= 0 && gy >= 0 && gx < bw && gy < bh {
                        px[(gy * bw + gx) as usize] = color;
                    }
                }
            }
        }
        pen += g.adv;
    }
    pen - x
}

/// Text of a program (Windows character set) as a `String`: each byte is the character of the same number.
pub fn from_ansi(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

/// A string in the Windows character set; what it does not have becomes `?`.
pub fn to_ansi(s: &str) -> Vec<u8> {
    s.chars().map(|c| u8::try_from(c as u32).unwrap_or(b'?')).collect()
}

/// Breaks a text in lines not wider than `max`, at the spaces and at the line breaks it already has. Visual Basic
/// programs often use only a carriage return.
pub fn wrap(s: &[u8], max: i32, width: impl Fn(&[u8]) -> i32) -> Vec<Vec<u8>> {
    let mut lines = Vec::new();
    let mut before = 0;
    let parts = s.split(|&c| {
        let is_second = c == b'\n' && before == b'\r';
        before = c;
        matches!(c, b'\r' | b'\n') && !is_second
    });
    for (i, part) in parts.enumerate() {
        // the second half of a break of two letters
        let part = if i > 0 { part.strip_prefix(b"\n").unwrap_or(part) } else { part };
        let mut line: Vec<u8> = Vec::new();
        for word in part.split(|&c| c == b' ') {
            let longer = [&line[..], b" ", word].concat();
            if line.is_empty() {
                line = word.to_vec();
            } else if width(&longer) <= max {
                line = longer;
            } else {
                lines.push(std::mem::replace(&mut line, word.to_vec()));
            }
        }
        lines.push(line);
    }
    lines
}

/// Removes mnemonic `&` ("&OK" -> "OK"; "&&" -> "&").
pub fn strip_mnemonic(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let b = to_ansi(s);
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'&' {
            if b.get(i + 1) == Some(&b'&') {
                out.push(b'&');
                i += 1
            }
        } else {
            out.push(b[i]);
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_wraps_at_spaces() {
        let max = width(b"one two");
        assert_eq!(wrap(b"one two three\r\n4", max, width), [&b"one two"[..], b"three", b"4"]);
        assert_eq!(wrap(b"1\r2\r\r3\n\n4\r\n\r\n5", max, width), [&b"1"[..], b"2", b"", b"3", b"", b"4", b"", b"5"]);
    }

    #[test]
    fn dialog_boxes_choose_the_nearest_font() {
        assert_eq!(Face::of_dialog(8, "MS Sans Serif").line_h(), 13);
        assert_eq!(Face::of_dialog(10, "Helv").line_h(), LINE_H);
        assert_eq!(Face::of_dialog(8, "system"), Face::System);
        assert!(Face::Small.width(b"Cancel") < width(b"Cancel"));
        let sized = |points| Face::Sized { points, bold: false, italic: false };
        assert_eq!([8, 9, 11, 13, 40].map(|p| sized(p).line_h()), [13, 13, 16, 18, 35]);
    }

    #[test]
    fn accented_text_survives_the_round_trip() {
        assert_eq!(to_ansi(&from_ansi(b"\xA9 1992")), b"\xA9 1992");
    }
}
