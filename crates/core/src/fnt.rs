//! Fonts of dots, as in the files `.fon` of Windows: a program of 16 bits (NE) without code, which carries one font
//! (FNT) for each size.

use crate::bytes::{OutOfBounds, slice, u16_at, u32_at};

/// A font of one size.
#[derive(Debug, PartialEq, Eq)]
pub struct DotFont {
    pub name: String,
    pub height: u32,
    /// The rows above the line on which letters stand.
    pub ascent: u32,
    /// The rows of the space above the letters, inside the height.
    pub leading: u32,
    pub average_width: u32,
    pub widest: u32,
    pub is_bold: bool,
    first: u8,
    /// What is drawn for a letter that is not there, counted from the first one.
    other: u8,
    letters: Vec<Letter>,
}

/// The width of a letter, and its dots from the top left corner.
#[derive(Debug, PartialEq, Eq)]
pub struct Letter {
    pub width: u32,
    pub dots: Vec<(u32, u32)>,
}

impl DotFont {
    #[must_use]
    pub fn letter(&self, letter: u8) -> &Letter {
        let own = letter.checked_sub(self.first).and_then(|place| self.letters.get(usize::from(place)));
        // `read` leaves no font without letters, and with the other one among them.
        own.unwrap_or(&self.letters[usize::from(self.other)])
    }

    /// One of the fonts inside the program, whose letters are the ones of Windows-1252 from the space on. Its file has the
    /// rows above the line on which letters stand and the ones below it. Then each letter has its advance, its left,
    /// its width, its height, its top, one byte of nothing, and where its dots start after all of these.
    #[must_use]
    pub(crate) fn of_program(name: &str, points: u32, is_bold: bool, data: &[u8]) -> Self {
        const FIRST: u8 = 32;
        const DETAILS: usize = 8;
        let count = 256 - usize::from(FIRST);
        let (sizes, dots) = data[2..].split_at(count * DETAILS);
        let (ascent, height) = (u32::from(data[0]), u32::from(data[0]) + u32::from(data[1]));
        let letters = sizes.as_chunks::<DETAILS>().0.iter().map(|&[advance, left, width, rows, top, _, low, high]| {
            let bytes_in_row = usize::from(width).div_ceil(8);
            let start = usize::from(u16::from_le_bytes([low, high]));
            let first_row = ascent.cast_signed() - i32::from(top.cast_signed());
            let is_set = |row: u8, column: u8| {
                let byte = start + usize::from(row) * bytes_in_row + usize::from(column / 8);
                dots.get(byte).is_some_and(|byte| byte & 0x80 >> (column % 8) != 0)
            };
            let set = (0..rows).flat_map(|row| (0..width).map(move |column| (row, column)));
            let place = |(row, column)| {
                let x = i32::from(left.cast_signed()) + i32::from(column);
                (x.max(0).cast_unsigned(), (first_row + i32::from(row)).max(0).cast_unsigned())
            };
            Letter {
                width: advance.into(),
                dots: set.filter(|&(row, column)| is_set(row, column)).map(place).collect(),
            }
        });
        let letters: Vec<Letter> = letters.collect();
        let width = |letter: u8| letters[usize::from(letter - FIRST)].width;
        Self {
            name: name.to_owned(),
            height,
            ascent,
            leading: height.saturating_sub((points * 96 + 36) / 72),
            average_width: width(b'x'),
            widest: letters.iter().map(|letter| letter.width).max().unwrap_or(0),
            is_bold,
            first: FIRST,
            other: b'?' - FIRST,
            letters,
        }
    }

    /// Reads one font (FNT). Those of lines instead of dots are not known.
    #[must_use]
    pub fn read(data: &[u8]) -> Option<Self> {
        Self::read_font(data).ok().flatten()
    }

    fn read_font(data: &[u8]) -> Result<Option<Self>, OutOfBounds> {
        const VERSION_2: u16 = 0x200;
        const VERSION_3: u16 = 0x300;
        const VECTOR: u16 = 1;
        const LARGEST: u16 = 256;
        const BOLD: u16 = 600;
        let byte = |at: u32| slice(data, at, 1).map(|byte| byte[0]);
        let (version, kind) = (u16_at(data, 0)?, u16_at(data, 66)?);
        // Each letter has its width and where its dots are, in 2 bytes or, in the third version, in 4.
        let (letters_at, entry_size) = match version {
            VERSION_2 => (118, 4),
            VERSION_3 => (148, 6),
            _ => return Ok(None),
        };
        let height = u16_at(data, 88)?;
        let (first, last, other) = (byte(95)?, byte(96)?, byte(97)?);
        if kind & VECTOR != 0 || height == 0 || height > LARGEST || first > last || other > last - first {
            return Ok(None);
        }
        let read_letter = |place: u32| {
            let entry = letters_at + place * entry_size;
            let width = u16_at(data, entry)?.min(LARGEST);
            let at = if version == VERSION_2 { u16_at(data, entry + 2)?.into() } else { u32_at(data, entry + 2)? };
            // All the rows of the first 8 columns come first, and then the ones of the next.
            let (width, height) = (u32::from(width), u32::from(height));
            let rows = slice(data, at, width.div_ceil(8) * height)?;
            let is_set = |x: u32, y: u32| rows[(x / 8 * height + y) as usize] & 0x80 >> (x % 8) != 0;
            let dots = (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).filter(|&(x, y)| is_set(x, y));
            Ok(Letter { width, dots: dots.collect() })
        };
        let letters = (0..=u32::from(last - first)).map(read_letter).collect::<Result<_, _>>()?;
        let name_at = u32_at(data, 105)?;
        let name = data.get(name_at as usize..).unwrap_or_default();
        let name = name.split(|&byte| byte == 0).next().unwrap_or_default();
        let height = u32::from(height);
        Ok(Some(Self {
            name: crate::text::decode(name),
            height,
            ascent: u32::from(u16_at(data, 74)?).min(height),
            leading: u32::from(u16_at(data, 76)?).min(height),
            average_width: u16_at(data, 91)?.into(),
            widest: u16_at(data, 93)?.into(),
            is_bold: u16_at(data, 83)? >= BOLD,
            first,
            other,
            letters,
        }))
    }
}

/// The fonts of a file `.fon`, or of a file with a single FNT. Empty when it has none that can be read.
#[must_use]
pub fn read_file(data: &[u8]) -> Vec<DotFont> {
    if !data.starts_with(b"MZ") {
        return DotFont::read(data).into_iter().collect();
    }
    fonts_of_program(data).unwrap_or_default()
}

fn fonts_of_program(data: &[u8]) -> Result<Vec<DotFont>, OutOfBounds> {
    const FONT: u16 = 0x8008;
    let mut fonts = Vec::new();
    let header = u32_at(data, 0x3C)?;
    if slice(data, header, 2)? != b"NE" {
        return Ok(fonts);
    }
    // The list of what it carries: how many times the places are doubled, and then each kind with how many there are.
    let list = header.saturating_add(u16_at(data, header.saturating_add(0x24))?.into());
    let doubled = u32::from(u16_at(data, list)?);
    let real = |place: u16| u32::from(place).checked_shl(doubled).unwrap_or(u32::MAX);
    let mut at = list.saturating_add(2);
    loop {
        let kind = u16_at(data, at)?;
        if kind == 0 {
            return Ok(fonts);
        }
        let count = u32::from(u16_at(data, at + 2)?);
        at += 8;
        for entry in (0..count).map(|index| at + index * 12).filter(|_| kind == FONT) {
            let (start, size) = (real(u16_at(data, entry)?), real(u16_at(data, entry + 2)?));
            fonts.extend(DotFont::read(slice(data, start, size)?));
        }
        at += count * 12;
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::random::for_each_seed;

    /// A font of 9 by 2 dots, with an `A` whose corners are set and a `B` of 3 dots without any.
    #[must_use]
    pub fn sample() -> Vec<u8> {
        let mut font = vec![0; 118];
        let mut put = |at: usize, number: u16| font[at..at + 2].copy_from_slice(&number.to_le_bytes());
        for (at, number) in [(0, 0x200), (74, 1), (83, 400), (88, 2), (91, 6), (93, 9), (105, 138)] {
            put(at, number);
        }
        font[95..98].copy_from_slice(&[b'A', b'B', 1]);
        // The two letters, a space for the end, the name, and the dots.
        for number in [9u16, 132, 3, 136, 0, 0] {
            font.extend(number.to_le_bytes());
        }
        font.extend([0, 0]);
        font.extend([0x80, 0x80, 0x80, 0x80, 0, 0]);
        font.extend(b"Dots\0");
        font
    }

    /// The same, in a program, with the places counted by 16.
    fn sample_program() -> Vec<u8> {
        let font = sample();
        let mut program = vec![0; 0xA0];
        program[..2].copy_from_slice(b"MZ");
        program[0x3C] = 0x40;
        program[0x40..0x42].copy_from_slice(b"NE");
        program[0x64] = 0x28;
        let list = [4u16, 0x8007, 1, 0, 0, 1, 1, 0, 0, 0, 0, 0x8008, 1, 0, 0, 10, 10, 0, 0, 0, 0, 0];
        let list: Vec<u8> = list.iter().flat_map(|number| number.to_le_bytes()).collect();
        program[0x68..0x68 + list.len()].copy_from_slice(&list);
        program.extend(font);
        program.resize(0xA0 + 10 * 16, 0);
        program
    }

    #[test]
    fn letters_have_their_width_and_their_dots() {
        let font = DotFont::read(&sample()).expect("a font");
        assert_eq!((font.name.as_str(), font.height, font.ascent, font.widest), ("Dots", 2, 1, 9));
        assert_eq!(*font.letter(b'A'), Letter { width: 9, dots: vec![(0, 0), (8, 0), (0, 1), (8, 1)] });
        assert_eq!(font.letter(b'?'), font.letter(b'B'));
        assert_eq!(*font.letter(b'B'), Letter { width: 3, dots: Vec::new() });
    }

    #[test]
    fn fonts_are_found_in_a_program() {
        assert_eq!(read_file(&sample_program()), [DotFont::read(&sample()).expect("a font")]);
        assert_eq!(read_file(b"MZ"), []);
        assert_eq!(read_file(b"nothing"), []);
    }

    #[test]
    fn damaged_fonts_do_no_harm() {
        for_each_seed(200, |random| {
            let mut data = sample_program();
            for _ in 0..4 {
                let at = random.below(u32::try_from(data.len()).expect("small"));
                data[at as usize] = random.byte();
            }
            for font in read_file(&data) {
                (0..=u8::MAX).for_each(|letter| _ = font.letter(letter));
            }
        });
    }
}
