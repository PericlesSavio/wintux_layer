//! Cinepak, `cvid`: the codec of most videos of the time in more than 256 colors. A frame is cut in strips, and a
//! strip in blocks of 4 by 4 points. Each strip has two books of small squares of 2 by 2 points: a block is one
//! square of the first book, twice as large, or four of the second. Books and blocks may only tell what changed.

/// Red, green and blue.
pub type Color = [u8; 3];

/// Four points: the two of the row above, then the two of the row below.
type Square = [Color; 4];

#[derive(Clone)]
struct Books {
    large: [Square; 256],
    small: [Square; 256],
}

const EMPTY: Books = Books { large: [[[0; 3]; 4]; 256], small: [[[0; 3]; 4]; 256] };

/// More strips than any encoder makes.
const MAX_STRIPS: usize = 32;

pub struct Decoder {
    width: usize,
    height: usize,
    /// The last frame, from the top row.
    points: Vec<Color>,
    strips: Vec<Books>,
}

/// Where the points of a strip go in the frame.
struct Place {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}

impl Decoder {
    pub fn new(width: usize, height: usize) -> Self {
        Self { width, height, points: vec![[0; 3]; width * height], strips: Vec::new() }
    }

    /// Decodes a frame over the one before it. Data that ends early leaves the rest as it was.
    pub fn decode(&mut self, data: &[u8]) {
        // The flags, three bytes of size, the width, the height and the count of strips.
        let (Some(&flags), Some(count)) = (data.first(), word(data, 8)) else { return };
        let mut rest = data.get(10..).unwrap_or_default();
        let mut top = 0;
        for index in 0..count.min(MAX_STRIPS) {
            // The kind, the size with this header, and the rectangle: top, left, bottom and right.
            let [Some(_), Some(size), Some(y1), Some(x1), Some(y2), Some(x2)] =
                [0, 2, 4, 6, 8, 10].map(|at| word(rest, at))
            else {
                return;
            };
            // A strip that starts at zero comes after the one before it, and its bottom is its height.
            let (start, end) = if y1 == 0 { (top, top + y2) } else { (y1, y2) };
            top = end;
            if self.strips.len() <= index {
                self.strips.push(EMPTY);
            }
            if index > 0 && flags & 1 == 0 {
                self.strips[index] = self.strips[index - 1].clone();
            }
            let end = size.clamp(12, rest.len());
            let place = Place { left: x1, top: start, right: x2.min(self.width), bottom: top.min(self.height) };
            self.decode_strip(index, &rest[12..end], &place);
            rest = &rest[end..];
        }
    }

    fn decode_strip(&mut self, index: usize, mut data: &[u8], place: &Place) {
        while let &[kind, a, b, c, ..] = data {
            let end = (u32::from_be_bytes([0, a, b, c]) as usize).clamp(4, data.len());
            let content = &data[4..end];
            let books = &mut self.strips[index];
            match kind {
                0x20 | 0x21 | 0x24 | 0x25 => read_book(&mut books.small, kind, content),
                0x22 | 0x23 | 0x26 | 0x27 => read_book(&mut books.large, kind, content),
                0x30..=0x32 => self.draw_blocks(index, kind, content, place),
                _ => {}
            }
            data = &data[end..];
        }
    }

    /// With the first bit of the kind, a bit tells whether each block changed; without the second one, a bit tells
    /// whether it is made of four squares.
    fn draw_blocks(&mut self, index: usize, kind: u8, data: &[u8], place: &Place) {
        let mut bits = Bits::new(data);
        for y in (place.top..place.bottom).step_by(4) {
            for x in (place.left..place.right).step_by(4) {
                if kind & 1 != 0 {
                    match bits.next() {
                        Some(true) => {}
                        Some(false) => continue,
                        None => return,
                    }
                }
                let is_four = if kind & 2 != 0 { Some(false) } else { bits.next() };
                let Some(is_four) = is_four else { return };
                if is_four {
                    for (right, down) in [(0, 0), (2, 0), (0, 2), (2, 2)] {
                        let Some(number) = bits.byte() else { return };
                        let square = self.strips[index].small[usize::from(number)];
                        self.draw_square(x + right, y + down, 1, &square);
                    }
                } else {
                    let Some(number) = bits.byte() else { return };
                    let square = self.strips[index].large[usize::from(number)];
                    self.draw_square(x, y, 2, &square);
                }
            }
        }
    }

    /// The points out of the frame are left out: its sides may not be multiples of 4.
    fn draw_square(&mut self, x: usize, y: usize, scale: usize, square: &Square) {
        for down in 0..2 * scale {
            for right in 0..2 * scale {
                if x + right < self.width && y + down < self.height {
                    let color = square[down / scale * 2 + right / scale];
                    self.points[(y + down) * self.width + x + right] = color;
                }
            }
        }
    }

    /// The points of the frame, from the top row.
    pub fn points(&self) -> &[Color] {
        &self.points
    }
}

/// The rows of a frame, from the top one, for a bitmap of `bytes` bytes for each point, with the bits of each color
/// where the masks of red, green and blue say.
pub fn rows(points: &[Color], width: usize, bytes: usize, masks: [u32; 3]) -> impl DoubleEndedIterator<Item = Vec<u8>> {
    points.chunks(width).map(move |points| {
        let mut row = Vec::with_capacity(row_size(width, bytes));
        for color in points {
            let point = color.iter().zip(masks).fold(0, |point, (&level, mask)| point | place_level(level, mask));
            row.extend(point.to_le_bytes().iter().take(bytes));
        }
        row.resize(row_size(width, bytes), 0);
        row
    })
}

/// Bytes in a row of a bitmap, a multiple of 4.
pub fn row_size(width: usize, bytes: usize) -> usize {
    (width * bytes).next_multiple_of(4)
}

/// The highest bits of a level from 0 to 255, in the bits of the mask.
fn place_level(level: u8, mask: u32) -> u32 {
    if mask == 0 {
        return 0;
    }
    let highest = u32::from(level) << 24;
    highest >> mask.leading_zeros() & mask
}

fn word(data: &[u8], at: usize) -> Option<usize> {
    let bytes = data.get(at..at + 2)?;
    Some(usize::from(u16::from_be_bytes([bytes[0], bytes[1]])))
}

/// The squares of a book: four levels of light, and the two of color unless the third bit of the kind says there are
/// none. With the first bit, a bit tells whether each square changed.
fn read_book(book: &mut [Square; 256], kind: u8, data: &[u8]) {
    let mut bits = Bits::new(data);
    for square in book {
        if kind & 1 != 0 {
            match bits.next() {
                Some(true) => {}
                Some(false) => continue,
                None => return,
            }
        }
        let mut lights = [0; 4];
        for light in &mut lights {
            let Some(byte) = bits.byte() else { return };
            *light = i32::from(byte);
        }
        let mut colors = [0; 2];
        if kind & 4 == 0 {
            for color in &mut colors {
                let Some(byte) = bits.byte() else { return };
                *color = i32::from(byte.cast_signed());
            }
        }
        let [u, v] = colors;
        *square = lights.map(|light| {
            [light + v * 2, light - u / 2 - v, light + u * 2]
                .map(|level| u8::try_from(level.clamp(0, 255)).unwrap_or(0))
        });
    }
}

/// Bytes with groups of 32 bits among them, each read when the first of its bits is needed.
struct Bits<'a> {
    data: &'a [u8],
    group: u32,
    left: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, group: 0, left: 0 }
    }

    fn byte(&mut self) -> Option<u8> {
        let (&first, rest) = self.data.split_first()?;
        self.data = rest;
        Some(first)
    }

    fn next(&mut self) -> Option<bool> {
        if self.left == 0 {
            let (group, rest) = self.data.split_first_chunk()?;
            (self.group, self.left, self.data) = (u32::from_be_bytes(*group), 32, rest);
        }
        self.left -= 1;
        Some(self.group >> self.left & 1 != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: [u32; 3] = [0xFF_0000, 0xFF00, 0xFF];

    fn chunk(kind: u8, content: &[u8]) -> Vec<u8> {
        let size = u8::try_from(content.len() + 4).unwrap();
        [&[kind, 0, 0, size], content].concat()
    }

    /// A frame of 8 by 4 points in one strip.
    fn frame(chunks: &[Vec<u8>]) -> Vec<u8> {
        let content = chunks.concat();
        let size = u8::try_from(content.len() + 12).unwrap();
        [&[0, 0, 0, 0, 0, 8, 0, 4, 0, 1, 0x10, 0, 0, size, 0, 0, 0, 0, 0, 4, 0, 8][..], &content].concat()
    }

    #[test]
    fn blocks_are_one_square_or_four_and_may_stay() {
        let mut decoder = Decoder::new(8, 4);
        let small = chunk(0x24, &[1, 2, 3, 4, 5, 6, 7, 8]);
        let large = chunk(0x22, &[10, 20, 30, 40, 4, 0xFE]);
        // The first block is one square, the second one four.
        let blocks = chunk(0x30, &[0x40, 0, 0, 0, 0, 0, 1, 1, 0]);
        decoder.decode(&frame(&[small, large, blocks]));
        let light = |decoder: &Decoder, x: usize, y: usize| decoder.points[y * 8 + x];
        assert_eq!(light(&decoder, 0, 0), [6, 10, 18], "light 10, blue 4 and red -2");
        assert_eq!([light(&decoder, 1, 1), light(&decoder, 2, 0)], [[6, 10, 18], [16, 20, 28]]);
        assert_eq!([light(&decoder, 4, 0), light(&decoder, 7, 1), light(&decoder, 5, 2)], [[1; 3], [8; 3], [6; 3]]);

        // Only the second square of the book changes, and only the second block, to that square.
        let large = chunk(0x27, &[0x40, 0, 0, 0, 90, 91, 92, 93]);
        let blocks = chunk(0x31, &[0x40, 0, 0, 0, 1]);
        decoder.decode(&frame(&[large, blocks]));
        assert_eq!(light(&decoder, 0, 0), [6, 10, 18], "it stayed");
        assert_eq!([light(&decoder, 4, 0), light(&decoder, 7, 3)], [[90; 3], [93; 3]]);
    }

    #[test]
    fn rows_are_made_for_the_bitmap() {
        let mut decoder = Decoder::new(3, 1);
        decoder.points = vec![[255, 0, 0], [0, 255, 0], [8, 4, 255]];
        let made = |bytes, masks| rows(decoder.points(), 3, bytes, masks).collect::<Vec<_>>();
        assert_eq!(made(2, [0xF800, 0x7E0, 0x1F]), [[0, 0xF8, 0xE0, 7, 0x3F, 8, 0, 0]]);
        assert_eq!(made(3, PLAIN), [[0, 0, 255, 0, 255, 0, 255, 4, 8, 0, 0, 0]]);
    }

    #[test]
    fn damaged_frames_never_panic() {
        let mut decoder = Decoder::new(10, 6);
        for seed in 0..2000u32 {
            let mut data: Vec<u8> =
                (0..96).map(|index: u32| (seed.wrapping_mul(2_654_435_761) ^ (index * 97)).to_le_bytes()[1]).collect();
            if seed % 2 == 0 {
                data[..26].copy_from_slice(&[
                    0, 0, 0, 96, 0, 10, 0, 6, 0, 2, 0x10, 0, 0, 60, 0, 0, 0, 0, 0, 6, 0, 10, 0x20, 0, 0, 30,
                ]);
                data[22] = 0x20 | data[30] & 0x17;
            }
            decoder.decode(&data);
        }
    }
}
