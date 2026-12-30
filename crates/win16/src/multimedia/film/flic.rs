//! Animations of Autodesk Animator (`.fli` and `.flc`): frames of 256 colors that say only what changed since the one
//! before, without sound. Written here: WinTux Layer does not have it, so it goes there with this layer.

use std::ops::Range;
use wintux_core::bytes::{u16_at, u32_at};

/// `.fli`, whose speed is in parts of 1/70 of a second, and `.flc`, in milliseconds.
const FLI: u16 = 0xAF11;
const FLC: u16 = 0xAF12;
const FRAME: u16 = 0xF1FA;

pub struct Animation {
    pub width: usize,
    pub height: usize,
    /// So many frames (the second one) in so many seconds (the first one).
    pub rate: [u32; 2],
    /// Where the pieces of each frame are in the file.
    frames: Vec<Range<usize>>,
}

pub fn is_one(file: &[u8]) -> bool {
    matches!(u16_at(file, 4), Ok(FLI | FLC))
}

/// The blocks of a list, each with its size, its kind and its data. It ends at the first one that is damaged.
fn blocks(data: &[u8], header: usize) -> impl Iterator<Item = (u16, Range<usize>)> {
    let mut at = 0usize;
    std::iter::from_fn(move || {
        let place = u32::try_from(at).ok()?;
        let size = u32_at(data, place).ok()? as usize;
        let kind = u16_at(data, place + 4).ok()?;
        let end = at.checked_add(size)?.min(data.len());
        let start = at + header;
        if size < header || start > end {
            return None;
        }
        at = end;
        Some((kind, start..end))
    })
}

impl Animation {
    pub fn read(file: &[u8]) -> Option<Self> {
        const HEADER: usize = 128;
        const FRAME_HEADER: usize = 16;
        let kind = u16_at(file, 4).ok().filter(|kind| matches!(*kind, FLI | FLC))?;
        let count = usize::from(u16_at(file, 6).ok()?);
        let [width, height] = [8, 10].map(|place| u16_at(file, place).map_or(0, usize::from));
        let rate = if kind == FLI { [u16_at(file, 16).ok()?.into(), 70] } else { [u32_at(file, 16).ok()?, 1000] };
        let frames = blocks(file.get(HEADER..)?, FRAME_HEADER)
            .filter(|(kind, _)| *kind == FRAME)
            .map(|(_, place)| place.start + HEADER..place.end + HEADER)
            // after the last one there is another, from it back to the first
            .take(count)
            .collect();
        Some(Self { width, height, rate: rate.map(|number| number.max(1)), frames })
    }

    pub fn length(&self) -> u32 {
        self.frames.len() as u32
    }

    pub fn frame<'a>(&self, file: &'a [u8], number: u32) -> &'a [u8] {
        self.frames.get(number as usize).and_then(|place| file.get(place.clone())).unwrap_or_default()
    }
}

pub struct Decoder {
    width: usize,
    /// A number for each point, from the top row, and the colors of the numbers.
    points: Vec<u8>,
    colors: Vec<u32>,
}

impl Decoder {
    pub fn new(width: usize, height: usize) -> Self {
        Self { width, points: vec![0; width * height], colors: vec![0xFF00_0000; 256] }
    }

    /// Decodes a frame over the one before it. Data that ends early leaves the rest as it was.
    pub fn decode(&mut self, frame: &[u8]) {
        for (kind, place) in blocks(frame, 6) {
            let mut data = Reader(&frame[place]);
            // what each one gives is only whether it was whole
            let _ = match kind {
                4 => self.palette(&mut data, |level| level),
                11 => self.palette(&mut data, |level| level << 2 | level >> 4 & 3),
                7 => self.words(&mut data),
                12 => self.bytes(&mut data),
                13 => {
                    self.points.fill(0);
                    Some(())
                }
                15 => self.whole(&mut data),
                16 => {
                    let size = self.points.len().min(data.0.len());
                    self.points[..size].copy_from_slice(&data.0[..size]);
                    Some(())
                }
                _ => Some(()), // a small picture of the film, and marks of the editor
            };
        }
    }

    /// The last frame, from the top row, as `0xFFRRGGBB`.
    pub fn pixels(&self) -> Vec<u32> {
        self.points.iter().map(|number| self.colors[usize::from(*number)]).collect()
    }

    fn palette(&mut self, data: &mut Reader, level: impl Fn(u8) -> u8) -> Option<()> {
        let mut at = 0;
        for _ in 0..data.word()? {
            at += usize::from(data.byte()?);
            let count = data.byte()?;
            for _ in 0..if count == 0 { 256 } else { usize::from(count) } {
                let [red, green, blue] = [data.byte()?, data.byte()?, data.byte()?].map(&level);
                if let Some(color) = self.colors.get_mut(at) {
                    *color = u32::from_be_bytes([0xFF, red, green, blue]);
                }
                at += 1;
            }
        }
        Some(())
    }

    fn row(&mut self, y: usize) -> &mut [u8] {
        self.points.chunks_exact_mut(self.width).nth(y).unwrap_or_default()
    }

    /// Every row, from the first: runs of one color, or points as they are when the count is negative.
    fn whole(&mut self, data: &mut Reader) -> Option<()> {
        for row in self.points.chunks_exact_mut(self.width) {
            data.byte()?; // how many runs, which does not fit in a byte in the wide ones
            let mut x = 0;
            while x < row.len() {
                let count = data.byte()?.cast_signed();
                let size = usize::from(count.unsigned_abs());
                if count == 0 {
                    return None;
                }
                if count > 0 {
                    fill(row, x, size, &[data.byte()?]);
                } else {
                    put(row, x, data.take(size)?);
                }
                x += size;
            }
        }
        Some(())
    }

    /// The rows that changed, with jumps and runs of single points, as in `.fli`.
    fn bytes(&mut self, data: &mut Reader) -> Option<()> {
        let first = usize::from(data.word()?);
        for y in first..first + usize::from(data.word()?) {
            let mut x = 0;
            for _ in 0..data.byte()? {
                x += usize::from(data.byte()?);
                let count = data.byte()?.cast_signed();
                let size = usize::from(count.unsigned_abs());
                if count >= 0 {
                    put(self.row(y), x, data.take(size)?);
                } else {
                    fill(self.row(y), x, size, &[data.byte()?]);
                }
                x += size;
            }
        }
        Some(())
    }

    /// The same with pairs of points, as in `.flc`.
    fn words(&mut self, data: &mut Reader) -> Option<()> {
        let mut y = 0;
        for _ in 0..data.word()? {
            let runs = loop {
                let word = data.word()?;
                match word >> 14 {
                    0 => break word,
                    3 => y += usize::from(word.wrapping_neg()), // rows that stay
                    2 => {
                        // the last point of a row of an odd width
                        if let Some(point) = self.row(y).last_mut() {
                            *point = word.to_le_bytes()[0];
                        }
                    }
                    _ => return None,
                }
            };
            let mut x = 0;
            for _ in 0..runs {
                x += usize::from(data.byte()?);
                let count = data.byte()?.cast_signed();
                let size = usize::from(count.unsigned_abs()) * 2;
                if count >= 0 {
                    put(self.row(y), x, data.take(size)?);
                } else {
                    fill(self.row(y), x, size, data.take(2)?);
                }
                x += size;
            }
            y += 1;
        }
        Some(())
    }
}

/// What does not fit in the row is left out.
fn put(row: &mut [u8], x: usize, points: &[u8]) {
    row.iter_mut().skip(x).zip(points).for_each(|(to, from)| *to = *from);
}

fn fill(row: &mut [u8], x: usize, size: usize, pattern: &[u8]) {
    row.iter_mut().skip(x).take(size).zip(pattern.iter().cycle()).for_each(|(to, from)| *to = *from);
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, size: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(size)?;
        self.0 = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|taken| taken[0])
    }

    fn word(&mut self) -> Option<u16> {
        self.take(2).map(|taken| u16::from_le_bytes([taken[0], taken[1]]))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn block(kind: u16, header: usize, data: &[u8]) -> Vec<u8> {
        let mut all = ((header + data.len()) as u32).to_le_bytes().to_vec();
        all.extend(kind.to_le_bytes());
        all.resize(header, 0);
        all.extend(data);
        all
    }

    fn frame(pieces: &[Vec<u8>]) -> Vec<u8> {
        block(FRAME, 16, &pieces.concat())
    }

    /// Of 5 by 2 points, with two frames of 100 ms and the one that goes back to the first.
    pub fn animation() -> Vec<u8> {
        let colors = [1, 0, 0, 3, 0, 0, 0, 255, 0, 0, 0, 0, 255];
        let first = frame(&[block(4, 6, &colors), block(15, 6, &[1, 5, 1, 2, 0xFE, 1, 2, 3, 0])]);
        // a row that stays; the last point; and a pair of points twice
        let second = frame(&[block(7, 6, &[1, 0, 0xFF, 0xFF, 1, 0x80, 1, 0, 0, 0xFE, 2, 1])]);
        let mut file = vec![0; 128];
        file[4..6].copy_from_slice(&FLC.to_le_bytes());
        (file[6], file[8], file[10], file[12], file[16]) = (2, 5, 2, 8, 100);
        [file, first, second, frame(&[])].concat()
    }

    #[test]
    fn frames_say_what_changed() {
        let file = animation();
        assert!(is_one(&file) && !is_one(b"RIFF"));
        let read = Animation::read(&file).expect("an animation");
        assert_eq!((read.width, read.height, read.length(), read.rate), (5, 2, 2, [100, 1000]));
        let mut decoder = Decoder::new(5, 2);
        decoder.decode(read.frame(&file, 0));
        assert_eq!(decoder.points, [1, 1, 1, 1, 1, 1, 2, 0, 0, 0]);
        assert_eq!(decoder.pixels()[5..8], [0xFFFF_0000, 0xFF00_00FF, 0xFF00_0000]);
        decoder.decode(read.frame(&file, 1));
        assert_eq!(decoder.points, [1, 1, 1, 1, 1, 2, 1, 2, 1, 1]);
    }

    #[test]
    fn frames_of_fli_have_single_points_and_64_levels() {
        let mut decoder = Decoder::new(4, 3);
        decoder.decode(&[block(11, 6, &[1, 0, 1, 1, 63, 32, 0]), block(12, 6, &[1, 0, 1, 0, 1, 1, 2, 7, 1])].concat());
        assert_eq!(decoder.points, [0, 0, 0, 0, 0, 7, 1, 0, 0, 0, 0, 0]);
        assert_eq!(decoder.colors[1], 0xFFFF_8200);
        decoder.decode(&block(13, 6, &[]));
        assert_eq!(decoder.points, [0; 12]);
    }

    #[test]
    fn damaged_frames_never_panic() {
        crate::random::for_each_seed(3_000, |random| {
            let mut decoder = Decoder::new(16, 9);
            for kind in [4, 7, 11, 12, 15, 16] {
                let data: Vec<u8> = (0..random.below(80)).map(|_| random.byte()).collect();
                decoder.decode(&block(kind, 6, &data));
            }
            let mut file = animation();
            let place = random.below(file.len() as u32) as usize;
            file[place] = random.byte();
            if let Some(read) =
                Animation::read(&file).filter(|read| read.width * read.height < 1 << 16 && read.width > 0)
            {
                let mut decoder = Decoder::new(read.width, read.height);
                (0..read.length()).for_each(|number| decoder.decode(read.frame(&file, number)));
            }
        });
    }
}
