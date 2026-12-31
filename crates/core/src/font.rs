//! The letters: Spleen 8x16 and 6x12, for the menu of the program and for the fonts of Windows with letters of one
//! width, Helvetica for "MS Sans Serif", which was made of dots too, and Liberation Sans, which has the sizes of Arial,
//! for its TrueType fonts. A game may also bring fonts of its own, TrueType or made of dots.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use crate::fnt::{self, DotFont};
use crate::text;
use crate::truetype::{Bitmap, Face, draw};

pub const LETTER_WIDTH: u32 = 8;
pub const LETTER_HEIGHT: u32 = 16;
/// The rows above the line on which letters stand.
const ASCENT: u32 = 13;

/// A letter for each byte of Windows-1252: one byte per row, the highest bit on the left.
const LETTERS: &[[u8; LETTER_HEIGHT as usize]] = include_bytes!("../../../assets/fonts/spleen-8x16.bin").as_chunks().0;

const SMALL_WIDTH: u32 = 6;
const SMALL_HEIGHT: u32 = 12;

/// The same in the size of the small letters of games, where the ones above would lose some of their lines.
const SMALL_LETTERS: &[[u8; SMALL_HEIGHT as usize]] =
    include_bytes!("../../../assets/fonts/spleen-6x12.bin").as_chunks().0;

fn is_set_in_small(letter: u8, x: u32, y: u32) -> bool {
    SMALL_LETTERS[usize::from(letter)][y as usize] & 0x80 >> x != 0
}

/// Whether a dot of a letter is set, at the size of Spleen.
#[must_use]
pub fn is_set(letter: u8, x: u32, y: u32) -> bool {
    let row = LETTERS[usize::from(letter)].get(y as usize).copied().unwrap_or(0);
    x < LETTER_WIDTH && row & 0x80 >> x != 0
}

const SANS: &[u8] = include_bytes!("../../../assets/fonts/LiberationSans-Regular.ttf");
const SANS_BOLD: &[u8] = include_bytes!("../../../assets/fonts/LiberationSans-Bold.ttf");

/// The names of the font of the boxes of Windows.
const OF_BOXES: [&str; 3] = ["MS Sans Serif", "MS Shell Dlg", "Helv"];

/// Its sizes, usual and bold, made of dots.
fn of_boxes(is_bold: bool) -> &'static [DotFont] {
    const USUAL: [(u32, &[u8]); 6] = [
        (8, include_bytes!("../../../assets/fonts/helvetica-12.bin")),
        (10, include_bytes!("../../../assets/fonts/helvetica-16.bin")),
        (12, include_bytes!("../../../assets/fonts/helvetica-18.bin")),
        (14, include_bytes!("../../../assets/fonts/helvetica-20.bin")),
        (18, include_bytes!("../../../assets/fonts/helvetica-27.bin")),
        (24, include_bytes!("../../../assets/fonts/helvetica-35.bin")),
    ];
    const BOLD: [(u32, &[u8]); 6] = [
        (8, include_bytes!("../../../assets/fonts/helvetica-bold-13.bin")),
        (10, include_bytes!("../../../assets/fonts/helvetica-bold-16.bin")),
        (12, include_bytes!("../../../assets/fonts/helvetica-bold-18.bin")),
        (14, include_bytes!("../../../assets/fonts/helvetica-bold-21.bin")),
        (18, include_bytes!("../../../assets/fonts/helvetica-bold-27.bin")),
        (24, include_bytes!("../../../assets/fonts/helvetica-bold-35.bin")),
    ];
    static FONTS: OnceLock<[Vec<DotFont>; 2]> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        [(USUAL, false), (BOLD, true)].map(|(sizes, is_bold)| {
            sizes.iter().map(|(points, data)| DotFont::of_program(OF_BOXES[0], *points, is_bold, data)).collect()
        })
    });
    &fonts[usize::from(is_bold)]
}

/// Which letters a font draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    /// Spleen, stretched to the size of the font.
    Spleen,
    /// Liberation Sans.
    Sans,
    /// A TrueType font that the game brought, by its place in the list of them.
    File(usize),
    /// A font of dots that the game brought: its place in the list, and which of the sizes that it has.
    Dots(usize, usize),
    /// The font of the boxes of Windows: which of its sizes.
    Boxes(usize),
}

/// A font that a game asked for. Its height is the one of its whole letters, with the space above them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Font {
    /// The width of a letter of Spleen, or the average width asked for a letter of the others, or zero.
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

/// Fonts of Japanese Windows, and the ones that RPG Maker installs for its games, which count on their sizes. Their
/// letters have one width, half of their height, and no space above them, so a height without it is the whole one.
const JAPANESE: [&str; 4] = ["MS Gothic", "MS Mincho", "RM2000", "RMG2000"];

/// The other fonts that Windows 98 always has, which Liberation Sans draws.
const OTHERS: [&str; 7] =
    ["Arial", "Comic Sans MS", "MS Sans Serif", "MS Serif", "Tahoma", "Times New Roman", "Verdana"];

/// A font that the game brought. It stays in memory after the game takes it away, for what is still using it.
struct FontFile {
    data: &'static [u8],
    kind: FileKind,
    names: Vec<String>,
    /// How many times the game added it, less the times that it took it away.
    users: u32,
}

#[derive(Clone, Copy)]
enum FileKind {
    TrueType(Face<'static>),
    /// One for each size, and at least one.
    Dots(&'static [DotFont]),
}

static FILES: Mutex<Vec<FontFile>> = Mutex::new(Vec::new());

fn files() -> MutexGuard<'static, Vec<FontFile>> {
    FILES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Adds a font, TrueType or of dots, given as its file, to the ones that `Font::named` finds. Returns its place in
/// the list, or nothing when it cannot be read.
pub fn add_file(data: Vec<u8>) -> Option<usize> {
    let mut files = files();
    if let Some(place) = files.iter().position(|file| file.data == data) {
        files[place].users += 1;
        return Some(place);
    }
    let sizes = fnt::read_file(&data);
    if sizes.is_empty() {
        Face::read(&data).ok()?;
    }
    let data: &'static [u8] = data.leak();
    let (kind, names) = if let Some(font) = sizes.first() {
        let names = vec![font.name.clone()];
        (FileKind::Dots(sizes.leak()), names)
    } else {
        let face = Face::read(data).ok()?;
        (FileKind::TrueType(face), face.names())
    };
    files.push(FontFile { data, kind, names, users: 1 });
    Some(files.len() - 1)
}

/// Takes away a font that `add_file` added.
pub fn remove_file(place: usize) {
    if let Some(file) = files().get_mut(place) {
        file.users = file.users.saturating_sub(1);
    }
}

/// The font of the game with this name, and as bold as this if there are two.
fn find_file(name: &str, is_bold: bool) -> Option<(usize, FileKind)> {
    let files = files();
    let has_name =
        |file: &FontFile| file.users > 0 && file.names.iter().any(|candidate| text::same_name(candidate, name));
    let found = files.iter().enumerate().filter(|(_, file)| has_name(file));
    let is_as_bold = |kind: FileKind| match kind {
        FileKind::TrueType(face) => face.is_bold == is_bold,
        FileKind::Dots(sizes) => sizes.iter().any(|font| font.is_bold == is_bold),
    };
    found.min_by_key(|(_, file)| !is_as_bold(file.kind)).map(|(place, file)| (place, file.kind))
}

/// The names of the fonts that there are: all of them, or only the one with this name.
#[must_use]
pub fn installed(name: Option<&str>) -> Vec<String> {
    let mut names: Vec<String> = ONE_WIDTH.iter().skip(1).chain(&OTHERS).map(ToString::to_string).collect();
    names.extend(files().iter().filter(|file| file.users > 0).filter_map(|file| file.names.first().cloned()));
    match name {
        Some(name) if find_file(name, false).is_some() => vec![name.to_owned()],
        Some(name) => names.into_iter().filter(|candidate| text::same_name(candidate, name)).collect(),
        None => names,
    }
}

fn sans(is_bold: bool) -> &'static Face<'static> {
    static FACES: OnceLock<[Face<'static>; 2]> = OnceLock::new();
    let faces = FACES.get_or_init(|| [SANS, SANS_BOLD].map(|data| Face::read(data).expect("the font in the program")));
    &faces[usize::from(is_bold)]
}

/// The TrueType font of a family.
fn face(family: Family, is_bold: bool) -> Face<'static> {
    let brought = if let Family::File(place) = family { files().get(place).map(|file| file.kind) } else { None };
    if let Some(FileKind::TrueType(face)) = brought { face } else { *sans(is_bold) }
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

    /// From a `LOGFONT` with the name of its face: TrueType fonts that the game did not bring are drawn with Liberation
    /// Sans. A negative height is the size of the letters without the space above them, as with TrueType.
    #[must_use]
    pub fn named(name: &str, height: i32, width: i32, weight: i32) -> Self {
        const BOLD: i32 = 600;
        let is_bold = weight >= BOLD;
        let file = find_file(name, is_bold);
        if file.is_none() && ONE_WIDTH.iter().any(|one| text::same_name(one, name)) {
            return Self::asked(height, width, weight);
        }
        if file.is_none() && JAPANESE.iter().any(|one| text::same_name(one, name)) {
            return Self::asked(height.saturating_abs(), width, weight);
        }
        if file.is_none() && OF_BOXES.iter().any(|one| text::same_name(one, name)) {
            return Self::of_dots(Family::Boxes, of_boxes(is_bold), height, is_bold);
        }
        let family = match file {
            Some((place, FileKind::Dots(sizes))) => {
                return Self::of_dots(|size| Family::Dots(place, size), sizes, height, is_bold);
            }
            Some((place, FileKind::TrueType(_))) => Family::File(place),
            None => Family::Sans,
        };
        let face = face(family, is_bold);
        let whole = u32::from(face.ascent) + u32::from(face.descent);
        let height = match height {
            0 => LETTER_HEIGHT,
            1.. => height.unsigned_abs(),
            _ => dots_of(float(height.unsigned_abs()) * float(whole) / f32::from(face.units_per_em)),
        };
        Self { width: width.unsigned_abs().min(64), height: height.clamp(4, 128), is_bold, family }
    }

    /// The largest size that fits in the height, or the smallest one. Windows makes it larger only by whole times.
    fn of_dots(family: impl Fn(usize) -> Family, sizes: &[DotFont], height: i32, is_bold: bool) -> Self {
        const LARGEST: u32 = 128;
        let wanted = |font: &DotFont| match height {
            0 => LETTER_HEIGHT,
            1.. => height.unsigned_abs(),
            _ => height.unsigned_abs().saturating_add(font.leading),
        };
        let times = |font: &DotFont| (wanted(font).min(LARGEST) / font.height).max(1);
        let best = sizes.iter().enumerate().min_by_key(|(_, font)| {
            let given = font.height * times(font);
            (given > wanted(font), given.abs_diff(wanted(font)), times(font))
        });
        // There is at least one.
        let (size, height) = best.map_or((0, LETTER_HEIGHT), |(size, font)| (size, font.height * times(font)));
        Self { width: 0, height, is_bold, family: family(size) }
    }

    /// The font of dots, and how many times larger it is drawn.
    fn dot_font(&self) -> Option<(&'static DotFont, u32)> {
        let (sizes, size) = match self.family {
            Family::Boxes(size) => (of_boxes(self.is_bold), size),
            Family::Dots(place, size) => {
                let kind = files().get(place)?.kind;
                let FileKind::Dots(sizes) = kind else { return None };
                (sizes, size)
            }
            _ => return None,
        };
        sizes.get(size).map(|font| (font, (self.height / font.height).max(1)))
    }

    #[must_use]
    pub fn is_truetype(&self) -> bool {
        matches!(self.family, Family::Sans | Family::File(_))
    }

    /// Whether every letter has the same width.
    #[must_use]
    pub fn has_one_width(&self) -> bool {
        self.family == Family::Spleen
    }

    /// The dots of a unit of the font, across and down.
    fn scale(&self) -> (f32, f32) {
        let face = face(self.family, self.is_bold);
        let down = float(self.height) / (f32::from(face.ascent) + f32::from(face.descent));
        let across = match self.width {
            0 => down,
            width => float(width) / f32::from(face.average_width.max(1)),
        };
        (across, down)
    }

    /// A letter of Windows-1252, drawn. Letters of TrueType fonts are drawn once, and kept.
    #[must_use]
    pub fn letter(&self, letter: u8) -> Arc<Letter> {
        type Kept = BTreeMap<(Family, u32, u32, bool, u8), Arc<Letter>>;
        const MOST_KEPT: usize = 4096;
        static KEPT: Mutex<Kept> = Mutex::new(BTreeMap::new());
        if self.family == Family::Spleen {
            let dots = self.dots(letter).map(|(x, y)| (x.cast_signed(), y.cast_signed())).collect();
            return Arc::new(Letter { advance: self.advance(), dots });
        }
        if let Some((font, times)) = self.dot_font() {
            let drawn = font.letter(letter);
            let bold = u32::from(self.is_bold && !font.is_bold);
            let mut dots = Vec::with_capacity(drawn.dots.len());
            for &(x, y) in &drawn.dots {
                for (right, down) in (0..times).flat_map(|down| (0..times + bold).map(move |right| (right, down))) {
                    dots.push(((x * times + right).cast_signed(), (y * times + down).cast_signed()));
                }
            }
            if bold > 0 {
                dots.sort_unstable();
                dots.dedup();
            }
            return Arc::new(Letter { advance: drawn.width * times + bold, dots });
        }
        let key = (self.family, self.width, self.height, self.is_bold, letter);
        if let Some(found) = KEPT.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return Arc::clone(found);
        }
        let face = face(self.family, self.is_bold);
        let glyph = text::decode(&[letter]).chars().next().map_or(0, |character| face.glyph(character));
        let scale = self.scale();
        let (ascent, _) = self.ascent_and_descent();
        // The programs of a font fit letters that are as wide as they were made. Wider or thinner ones are only drawn.
        let size = dots_of(scale.1 * f32::from(face.units_per_em));
        let fitted = if self.width == 0 { face.fitted(glyph, u16::try_from(size).unwrap_or(0)) } else { None };
        let (bitmap, mut advance): (Bitmap, u32) = if let Some((contours, advance)) = fitted {
            const PART: f32 = 1.0 / 64.0;
            (draw(&contours, (PART, PART), float(ascent)), advance)
        } else {
            let advance = dots_of(f32::from(face.advance(glyph)) * scale.0);
            (draw(&face.contours(glyph), scale, float(ascent)), advance)
        };
        let mut dots: Vec<_> = bitmap.set_dots().collect();
        if self.is_bold && !face.is_bold {
            // Windows makes the bold letters of a font without them one dot wider.
            dots.extend(bitmap.set_dots().map(|(x, y)| (x + 1, y)));
            dots.sort_unstable();
            dots.dedup();
            advance += 1;
        }
        let made = Arc::new(Letter { advance, dots });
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
            Family::Sans | Family::File(_) | Family::Dots(..) | Family::Boxes(_) => {
                text.iter().map(|&letter| self.letter(letter).advance).sum()
            }
        }
    }

    /// The rows of the space above the letters, inside the height (`tmInternalLeading`).
    #[must_use]
    pub fn leading(&self) -> u32 {
        if let Some((font, times)) = self.dot_font() {
            return font.leading * times;
        }
        match self.family {
            Family::Spleen => 0,
            Family::Sans | Family::File(_) | Family::Dots(..) | Family::Boxes(_) => {
                let face = face(self.family, self.is_bold);
                let whole = f32::from(face.ascent) + f32::from(face.descent);
                self.height.saturating_sub(dots_of(float(self.height) * f32::from(face.units_per_em) / whole))
            }
        }
    }

    /// The average width of a letter, and the widest one, as `TEXTMETRIC` gives them.
    #[must_use]
    pub fn widths(&self) -> (u32, u32) {
        if let Some((font, times)) = self.dot_font() {
            return (font.average_width * times, font.widest * times);
        }
        match self.family {
            Family::Spleen => (self.advance(), self.advance()),
            Family::Sans | Family::File(_) | Family::Dots(..) | Family::Boxes(_) => {
                let face = face(self.family, self.is_bold);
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
        if let Some((font, times)) = self.dot_font() {
            return (font.ascent * times, (font.height - font.ascent) * times);
        }
        let ascent = match self.family {
            Family::Spleen => (self.height * ASCENT).div_ceil(LETTER_HEIGHT),
            Family::Sans | Family::File(_) | Family::Dots(..) | Family::Boxes(_) => {
                let face = face(self.family, self.is_bold);
                let whole = f32::from(face.ascent) + f32::from(face.descent);
                dots_of(float(self.height) * f32::from(face.ascent) / whole).min(self.height)
            }
        };
        (ascent, self.height - ascent)
    }

    /// The dots of a letter of Spleen, from its top left corner.
    pub fn dots(self, letter: u8) -> impl Iterator<Item = (u32, u32)> {
        let is_small = (self.width, self.height) == (SMALL_WIDTH, SMALL_HEIGHT);
        let is_set_here = move |x: u32, y: u32| {
            if is_small {
                is_set_in_small(letter, x, y)
            } else {
                is_set(letter, x * LETTER_WIDTH / self.width, y * LETTER_HEIGHT / self.height)
            }
        };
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
    fn small_letters_keep_all_their_lines() {
        let small = Font::named("RM2000", 12, 0, 400);
        assert_eq!(small, Font::named("MS Gothic", -12, 0, 400));
        assert_eq!((small.width, small.height), (6, 12));
        let middle = &picture(small, b'm')[3..7];
        assert_eq!(middle, ["####..", "#.#.#.", "#.#.#.", "#.#.#."]);
        assert!(picture(small, b',').iter().any(|row| row.contains('#')), "the comma is not lost");
    }

    #[test]
    fn fonts_of_dots_grow_by_whole_times() {
        let place = add_file(crate::fnt::tests::sample()).expect("a font");
        for (asked, given) in [(2, 2), (-2, 2), (1, 2), (5, 4), (6, 6)] {
            assert_eq!(Font::named("dots", asked, 0, 400).height, given, "{asked}");
        }
        let double = Font::named("Dots", 4, 0, 400);
        assert_eq!((double.width_of(b"AB"), double.widths(), double.ascent_and_descent()), (24, (12, 18), (2, 2)));
        assert_eq!(double.letter(b'A').dots.len(), 16);
        let bold = Font::named("Dots", 2, 0, 700).letter(b'A');
        assert_eq!((bold.advance, &bold.dots[..2]), (10, &[(0, 0), (0, 1)][..]));
        assert!(!double.is_truetype() && !double.has_one_width());
        remove_file(place);
        assert_eq!(Font::named("Dots", 4, 0, 400).family, Family::Sans);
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
    fn fonts_that_the_game_brings_are_found_by_their_name() {
        // Liberation Sans itself, with other names of the same length.
        let mut data = SANS.to_vec();
        for place in 0..data.len() - 20 {
            if data[place..].starts_with(b"\0L\0i\0b\0e\0r\0a\0t\0i\0o\0n") {
                data[place + 1] = b'K';
            }
        }
        let name = "kiberation sans";
        assert!(installed(Some(name)).is_empty());
        assert_eq!(add_file(b"not a font".to_vec()), None);
        let place = add_file(data.clone()).expect("a font");
        assert_eq!(add_file(data), Some(place));
        remove_file(place);
        assert_eq!(installed(Some(name)), [name]);
        assert!(installed(None).iter().any(|name| name == "Kiberation Sans"));
        let (font, arial) = (Font::named(name, -13, 0, 400), Font::named("Arial", -13, 0, 400));
        assert_eq!((font.family, font.height), (Family::File(place), arial.height));
        assert_eq!(font.letter(b'g'), arial.letter(b'g'));
        // It has no bold letters, so these are made from the others.
        let bold = Font::named(name, -13, 0, 700);
        assert_eq!(bold.letter(b'l').advance, font.letter(b'l').advance + 1);
        assert_eq!(bold.letter(b'l').dots.len(), 2 * font.letter(b'l').dots.len());
        remove_file(place);
        assert_eq!(Font::named(name, -13, 0, 400).family, Family::Sans);
        assert_eq!(font.letter(b'g'), arial.letter(b'g'));
        assert_eq!(installed(Some("ARIAL")), ["Arial"]);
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
