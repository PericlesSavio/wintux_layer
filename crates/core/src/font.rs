//! The letters: Spleen 8x16, for the menu of the program and for the fonts of Windows with letters of one width, and
//! Liberation Sans, which has the sizes of Arial, for its TrueType fonts.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::text;
use crate::truetype::{Bitmap, Face, draw};

pub const LETTER_WIDTH: u32 = 8;
pub const LETTER_HEIGHT: u32 = 16;
/// The rows above the line on which letters stand.
const ASCENT: u32 = 13;

/// A letter for each byte of Windows-1252: one byte per row, the highest bit on the left.
const LETTERS: &[[u8; LETTER_HEIGHT as usize]] = include_bytes!("../../../assets/fonts/spleen-8x16.bin").as_chunks().0;

/// Whether a dot of a letter is set, at the size of Spleen.
#[must_use]
pub fn is_set(letter: u8, x: u32, y: u32) -> bool {
    let row = LETTERS[usize::from(letter)].get(y as usize).copied().unwrap_or(0);
    x < LETTER_WIDTH && row & 0x80 >> x != 0
}

const SANS: &[u8] = include_bytes!("../../../assets/fonts/LiberationSans-Regular.ttf");
const SANS_BOLD: &[u8] = include_bytes!("../../../assets/fonts/LiberationSans-Bold.ttf");

/// Which letters a font draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    /// Spleen, stretched to the size of the font.
    Spleen,
    /// Liberation Sans.
    Sans,
}

/// A font that a game asked for. Its height is the one of its whole letters, with the space above them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Font {
    /// The width of a letter of Spleen, or the average width asked for a letter of Liberation Sans, or zero.
    pub width: u32,
    pub height: u32,
    pub is_bold: bool,
    pub family: Family,
}

impl Default for Font {
    fn default() -> Self {
        Self { width: LETTER_WIDTH, height: LETTER_HEIGHT, is_bold: false, family: Family::Spleen }
    }
}

/// A letter drawn: how far the next one is, and its dots from the top left corner of its place.
#[derive(Debug, PartialEq, Eq)]
pub struct Letter {
    pub advance: u32,
    pub dots: Vec<(i32, i32)>,
}

/// The fonts of Windows whose letters all have one width, or that are not TrueType, which Spleen draws.
const ONE_WIDTH: [&str; 6] = ["", "System", "Fixedsys", "Terminal", "Courier", "Courier New"];

fn face(is_bold: bool) -> &'static Face<'static> {
    static FACES: OnceLock<[Face<'static>; 2]> = OnceLock::new();
    let faces = FACES.get_or_init(|| [SANS, SANS_BOLD].map(|data| Face::read(data).expect("the font in the program")));
    &faces[usize::from(is_bold)]
}

#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "sizes of letters are small and positive")]
fn dots_of(value: f32) -> u32 {
    value.round().max(0.0) as u32
}

#[expect(clippy::cast_precision_loss, reason = "sizes of letters are small")]
fn float(value: u32) -> f32 {
    value as f32
}

impl Font {
    /// From a `LOGFONT`. A height is of the whole letter, with the space above it; a negative one is without that
    /// space, the part above the line on which letters stand here, so that -13 is the size that Spleen has. Zero
    /// means the usual size. A width of zero follows the height.
    #[must_use]
    pub fn asked(height: i32, width: i32, weight: i32) -> Self {
        const BOLD: i32 = 600;
        let height = match height {
            0 => LETTER_HEIGHT,
            1.. => height.unsigned_abs(),
            _ => (height.unsigned_abs().saturating_mul(LETTER_HEIGHT)).div_ceil(ASCENT),
        };
        let height = height.clamp(4, 128);
        let width = if width == 0 { (height / 2).max(3) } else { width.unsigned_abs().clamp(2, 64) };
        Self { width, height, is_bold: weight >= BOLD, family: Family::Spleen }
    }

    /// From a `LOGFONT` with the name of its face: TrueType fonts are drawn with Liberation Sans. A negative height is
    /// the size of the letters without the space above them, as with TrueType.
    #[must_use]
    pub fn named(name: &str, height: i32, width: i32, weight: i32) -> Self {
        const BOLD: i32 = 600;
        if ONE_WIDTH.iter().any(|one| text::same_name(one, name)) {
            return Self::asked(height, width, weight);
        }
        let is_bold = weight >= BOLD;
        let face = face(is_bold);
        let whole = u32::from(face.ascent) + u32::from(face.descent);
        let height = match height {
            0 => LETTER_HEIGHT,
            1.. => height.unsigned_abs(),
            _ => dots_of(float(height.unsigned_abs()) * float(whole) / f32::from(face.units_per_em)),
        };
        Self { width: width.unsigned_abs().min(64), height: height.clamp(4, 128), is_bold, family: Family::Sans }
    }

    /// The dots of a unit of the font, across and down.
    fn scale(&self) -> (f32, f32) {
        let face = face(self.is_bold);
        let down = float(self.height) / (f32::from(face.ascent) + f32::from(face.descent));
        let across = match self.width {
            0 => down,
            width => float(width) / f32::from(face.average_width.max(1)),
        };
        (across, down)
    }

    /// A letter of Windows-1252, drawn. Letters of Liberation Sans are drawn once, and kept.
    #[must_use]
    pub fn letter(&self, letter: u8) -> Arc<Letter> {
        type Kept = BTreeMap<(u32, u32, bool, u8), Arc<Letter>>;
        const MOST_KEPT: usize = 4096;
        static KEPT: Mutex<Kept> = Mutex::new(BTreeMap::new());
        if self.family == Family::Spleen {
            let dots = self.dots(letter).map(|(x, y)| (x.cast_signed(), y.cast_signed())).collect();
            return Arc::new(Letter { advance: self.advance(), dots });
        }
        let key = (self.width, self.height, self.is_bold, letter);
        if let Some(found) = KEPT.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return Arc::clone(found);
        }
        let face = face(self.is_bold);
        let glyph = text::decode(&[letter]).chars().next().map_or(0, |character| face.glyph(character));
        let scale = self.scale();
        let (ascent, _) = self.ascent_and_descent();
        let bitmap: Bitmap = draw(&face.contours(glyph), scale, float(ascent));
        let advance = dots_of(f32::from(face.advance(glyph)) * scale.0);
        let made = Arc::new(Letter { advance, dots: bitmap.set_dots().collect() });
        let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.len() >= MOST_KEPT {
            kept.clear();
        }
        kept.insert(key, Arc::clone(&made));
        made
    }

    /// The width of a line of text.
    #[must_use]
    pub fn width_of(&self, text: &[u8]) -> u32 {
        match self.family {
            Family::Spleen => self.advance().saturating_mul(u32::try_from(text.len()).unwrap_or(u32::MAX)),
            Family::Sans => text.iter().map(|&letter| self.letter(letter).advance).sum(),
        }
    }

    /// The rows of the space above the letters, inside the height (`tmInternalLeading`).
    #[must_use]
    pub fn leading(&self) -> u32 {
        match self.family {
            Family::Spleen => 0,
            Family::Sans => {
                let face = face(self.is_bold);
                let whole = f32::from(face.ascent) + f32::from(face.descent);
                self.height.saturating_sub(dots_of(float(self.height) * f32::from(face.units_per_em) / whole))
            }
        }
    }

    /// The average width of a letter, and the widest one, as `TEXTMETRIC` gives them.
    #[must_use]
    pub fn widths(&self) -> (u32, u32) {
        match self.family {
            Family::Spleen => (self.advance(), self.advance()),
            Family::Sans => {
                let face = face(self.is_bold);
                let average = dots_of(f32::from(face.average_width) * self.scale().0);
                (average, (b' '..=b'~').map(|letter| self.letter(letter).advance).max().unwrap_or(average))
            }
        }
    }

    /// How far the next letter is. Bold letters are one dot wider.
    #[must_use]
    pub fn advance(&self) -> u32 {
        self.width + u32::from(self.is_bold)
    }

    /// The rows above the line on which letters stand, and the ones below it.
    #[must_use]
    pub fn ascent_and_descent(&self) -> (u32, u32) {
        let ascent = match self.family {
            Family::Spleen => (self.height * ASCENT).div_ceil(LETTER_HEIGHT),
            Family::Sans => {
                let face = face(self.is_bold);
                let whole = f32::from(face.ascent) + f32::from(face.descent);
                dots_of(float(self.height) * f32::from(face.ascent) / whole).min(self.height)
            }
        };
        (ascent, self.height - ascent)
    }

    /// The dots of a letter of Spleen, from its top left corner.
    pub fn dots(self, letter: u8) -> impl Iterator<Item = (u32, u32)> {
        let is_set_here =
            move |x: u32, y: u32| is_set(letter, x * LETTER_WIDTH / self.width, y * LETTER_HEIGHT / self.height);
        let bold = u32::from(self.is_bold);
        (0..self.height).flat_map(move |y| {
            (0..self.width + bold)
                .filter(move |&x| {
                    (x < self.width && is_set_here(x, y)) || (bold == 1 && x > 0 && is_set_here(x - 1, y))
                })
                .map(move |x| (x, y))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(font: Font, letter: u8) -> Vec<String> {
        let mut rows = vec![".".repeat(font.advance() as usize); font.height as usize];
        for (x, y) in font.dots(letter) {
            rows[y as usize].replace_range(x as usize..=x as usize, "#");
        }
        rows
    }

    #[test]
    fn letters_take_the_size_that_is_asked() {
        let usual = Font::asked(0, 0, 400);
        assert_eq!(usual, Font::default());
        assert_eq!(
            picture(usual, b'I'),
            (0..16)
                .map(|y| (0..8).map(|x| if is_set(b'I', x, y) { '#' } else { '.' }).collect::<String>())
                .collect::<Vec<_>>()
        );
        assert_eq!(Font::asked(-13, 0, 400), usual);
        assert_eq!(Font::asked(-16, 0, 400).height, 20);
        let small = Font::asked(8, 0, 400);
        assert_eq!((small.width, small.height, small.advance()), (4, 8, 4));
        // Half of the rows and of the columns of the big one.
        let big = picture(usual, b'H');
        let expected: Vec<String> = big.iter().step_by(2).map(|row| row.chars().step_by(2).collect()).collect();
        assert_eq!(picture(small, b'H'), expected);
        assert_eq!(usual.ascent_and_descent(), (13, 3));
    }

    #[test]
    fn truetype_fonts_are_drawn_with_liberation_sans() {
        let arial = Font::named("Arial", -13, 0, 400);
        assert_eq!((arial.family, arial.height, arial.ascent_and_descent()), (Family::Sans, 15, (12, 3)));
        assert_eq!(Font::named("courier", -13, 0, 400), Font::default());
        // Letters of different widths, as in Arial: 7 dots for `A` and 3 for `l` at 13 dots of letter.
        let (a, l) = (arial.letter(b'A'), arial.letter(b'l'));
        assert_eq!((a.advance, l.advance), (9, 3));
        assert_eq!(arial.width_of(b"Al"), 12);
        // `l` stands on the line, one dot wide.
        let bottom = l.dots.iter().map(|&(_, y)| y).max();
        assert_eq!(bottom, Some(11));
        assert!(l.dots.iter().all(|&(x, _)| x == l.dots[0].0));
        // Bold letters come from the bold font, and are kept between calls.
        let bold = Font::named("Arial", -13, 0, 700);
        assert_ne!(bold.letter(b'l'), l);
        assert!(Arc::ptr_eq(&arial.letter(b'l'), &l));
        // `é` of Windows-1252 has its accent above the `e`.
        let top = |letter: &Letter| letter.dots.iter().map(|&(_, y)| y).min();
        assert!(top(&arial.letter(0xE9)) < top(&arial.letter(b'e')));
        assert_eq!(Font::named("Arial", 20, 10, 400).widths().0, 10);
    }

    #[test]
    fn bold_letters_are_one_dot_wider() {
        let normal = picture(Font::default(), b'l');
        let bold = picture(Font::asked(16, 0, 700), b'l');
        for (normal, bold) in normal.iter().zip(&bold) {
            let widened: String = (0..9)
                .map(|x| {
                    let at = |x: usize| normal.as_bytes().get(x) == Some(&b'#');
                    if at(x) || (x > 0 && at(x - 1)) { '#' } else { '.' }
                })
                .collect();
            assert_eq!(bold, &widened);
        }
        assert!(bold.iter().any(|row| row.contains("##")));
    }
}
