//! The ways of the time to keep the frames of a video of 256 colors, as Windows' own codecs decode them. A frame is
//! one byte for each point, a row after another from the bottom, each row a multiple of 4 bytes long, as in a
//! bitmap of Windows. A frame may only tell what changed since the one before it.

use crate::cinepak::Color;

const fn name(text: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*text)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `BI_RGB`: the points as they are.
    Plain,
    /// `BI_RLE8`: runs of one color.
    Runs,
    /// Microsoft Video 1, `CRAM` or `MSVC`: blocks of 4 by 4 points of one, two or eight colors.
    Video1,
}

impl Kind {
    /// From `biCompression`, for frames of 8 bits.
    pub fn of(compression: u32) -> Option<Self> {
        let lower = u32::from_le_bytes(compression.to_le_bytes().map(|byte| byte.to_ascii_lowercase()));
        match lower {
            0 => Some(Self::Plain),
            1 => Some(Self::Runs),
            _ if lower == name(b"cram") || lower == name(b"msvc") || lower == name(b"wham") => Some(Self::Video1),
            _ => None,
        }
    }
}

/// Bytes in a row of a frame of 8 bits.
pub fn row_size(width: usize) -> usize {
    width.div_ceil(4) * 4
}

/// Decodes a frame over the one before it, in `frame`. Data that ends early leaves the rest as it was.
pub fn decode(kind: Kind, data: &[u8], width: usize, height: usize, frame: &mut [u8]) {
    let row = row_size(width);
    if frame.len() < row * height {
        return;
    }
    match kind {
        Kind::Plain => {
            let size = frame.len().min(data.len());
            frame[..size].copy_from_slice(&data[..size]);
        }
        Kind::Runs => runs(data, width, height, frame),
        Kind::Video1 => video1(data, width, height, frame),
    }
}

/// Pairs of bytes: a count and a color, or zero and then the end of a row, of the frame, a jump, or points as they
/// are, kept to a multiple of two bytes.
fn runs(data: &[u8], width: usize, height: usize, frame: &mut [u8]) {
    let row = row_size(width);
    let (mut x, mut y, mut at) = (0, 0, 0);
    let mut put = |x: usize, y: usize, color: u8| {
        if x < width && y < height {
            frame[y * row + x] = color;
        }
    };
    while let (Some(&first), Some(&second)) = (data.get(at), data.get(at + 1)) {
        at += 2;
        match (first, second) {
            (0, 0) => (x, y) = (0, y + 1),
            (0, 1) => return,
            (0, 2) => {
                let (Some(&right), Some(&up)) = (data.get(at), data.get(at + 1)) else { return };
                at += 2;
                (x, y) = (x + usize::from(right), y + usize::from(up));
            }
            (0, count) => {
                let count = usize::from(count);
                for &color in data.iter().skip(at).take(count) {
                    put(x, y, color);
                    x += 1;
                }
                at += count + count % 2;
            }
            (count, color) => {
                for _ in 0..count {
                    put(x, y, color);
                    x += 1;
                }
            }
        }
    }
}

/// The blocks go from left to right, from the bottom row of blocks up; the rows of a block too, and the bits of a
/// block say, from its first point, which of its two colors each one has.
fn video1(data: &[u8], width: usize, height: usize, frame: &mut [u8]) {
    let row = row_size(width);
    let (across, up) = (width / 4, height / 4);
    let mut skipped = 0usize;
    let mut at = 0;
    for block_y in 0..up {
        for block_x in 0..across {
            if skipped > 0 {
                skipped -= 1;
                continue;
            }
            let (Some(&low), Some(&high)) = (data.get(at), data.get(at + 1)) else { return };
            at += 2;
            let flags = u16::from_le_bytes([low, high]);
            let mut paint = |color: &dyn Fn(usize, usize, bool) -> u8| {
                for y in 0..4 {
                    for x in 0..4 {
                        let is_set = flags >> (y * 4 + x) & 1 != 0;
                        frame[(block_y * 4 + y) * row + block_x * 4 + x] = color(x, y, is_set);
                    }
                }
            };
            match high {
                0x84..=0x87 => skipped = (usize::from(high - 0x84) << 8 | usize::from(low)).saturating_sub(1),
                0..0x80 => {
                    let (Some(&set), Some(&clear)) = (data.get(at), data.get(at + 1)) else { return };
                    at += 2;
                    paint(&|_, _, is_set| if is_set { set } else { clear });
                }
                0x90.. => {
                    let Some(colors) = data.get(at..at + 8) else { return };
                    at += 8;
                    // A pair of colors for each quarter of the block.
                    paint(&|x, y, is_set| colors[(y & 2) * 2 + (x & 2) + usize::from(!is_set)]);
                }
                _ => paint(&|_, _, _| low),
            }
        }
    }
}

/// Microsoft Video 1 of 16 bits, over the frame before it, whose points are from the top row. The blocks are the same,
/// with colors of two bytes, five bits for each part: the highest bit of the first one says that there are eight.
pub fn video1_of_16_bits(data: &[u8], width: usize, height: usize, points: &mut [Color]) {
    if points.len() < width * height {
        return;
    }
    let word = |index: usize| Some(u16::from_le_bytes([*data.get(index * 2)?, *data.get(index * 2 + 1)?]));
    let mut skipped = 0usize;
    let mut at = 0;
    for block_y in 0..height / 4 {
        for block_x in 0..width / 4 {
            if skipped > 0 {
                skipped -= 1;
                continue;
            }
            let Some(flags) = word(at) else { return };
            at += 1;
            if (0x8400..0x8800).contains(&flags) {
                skipped = usize::from(flags - 0x8400).saturating_sub(1);
                continue;
            }
            let mut colors = [flags; 8];
            if flags < 0x8000 {
                const HAS_EIGHT: u16 = 0x8000;
                let Some(first) = word(at) else { return };
                let count = if first & HAS_EIGHT != 0 { 8 } else { 2 };
                for (index, color) in colors.iter_mut().enumerate() {
                    let Some(read) = word(at + index % count) else { return };
                    *color = read;
                }
                at += count;
            }
            for y in 0..4 {
                for x in 0..4 {
                    let is_set = flags >> (y * 4 + x) & 1 != 0;
                    // Two colors for each quarter, which are always the same two when there are no more.
                    let color = colors[(y & 2) * 2 + (x & 2) + usize::from(!is_set)];
                    points[(height - 1 - block_y * 4 - y) * width + block_x * 4 + x] = levels(color);
                }
            }
        }
    }
}

/// The parts of a color of 15 bits, from 0 to 255.
pub fn levels(color: u16) -> Color {
    [10, 5, 0].map(|shift| {
        let level = color.wrapping_shr(shift).to_le_bytes()[0] & 0x1F;
        level << 3 | level >> 2
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_of_16_bits_have_blocks_of_one_two_and_eight_colors() {
        const RED: u16 = 0x7C00;
        const BLUE: u16 = 0x001F;
        let bytes = |words: &[u16]| words.iter().flat_map(|word| word.to_le_bytes()).collect::<Vec<u8>>();
        let mut points = vec![[1, 2, 3]; 4 * 12];
        // From the bottom: two colors, the first row red; one that stays; and one color.
        video1_of_16_bits(&bytes(&[0x000F, RED, BLUE, 0x8401, 0x8000 | RED]), 4, 12, &mut points);
        assert!(points[11 * 4..].iter().all(|point| *point == [255, 0, 0]));
        assert!(points[8 * 4..11 * 4].iter().all(|point| *point == [0, 0, 255]));
        assert!(points[4 * 4..8 * 4].iter().all(|point| *point == [1, 2, 3]));
        assert!(points[..4 * 4].iter().all(|point| *point == [255, 0, 0]));
        // Eight colors: the ones of a quarter that is not set are the second of each pair.
        let colors = [0x8000, RED, 0, BLUE, 0, RED, 0, BLUE];
        video1_of_16_bits(&bytes(&[&[0u16][..], &colors].concat()), 4, 4, &mut points);
        assert_eq!(points[..4], [[255, 0, 0], [255, 0, 0], [0, 0, 255], [0, 0, 255]]);
        // Data that ends early does nothing more.
        video1_of_16_bits(&[0, 0, 1], 4, 4, &mut points);
    }

    #[test]
    fn kinds_are_known_by_their_names() {
        assert_eq!(Kind::of(0), Some(Kind::Plain));
        assert_eq!(Kind::of(1), Some(Kind::Runs));
        assert_eq!(Kind::of(name(b"CRAM")), Some(Kind::Video1));
        assert_eq!(Kind::of(name(b"msvc")), Some(Kind::Video1));
        assert_eq!(Kind::of(name(b"cvid")), None);
        assert_eq!(row_size(5), 8);
    }

    #[test]
    fn runs_paint_and_jump() {
        let mut frame = vec![9; 8 * 3];
        // Three of color 1, three points as they are and a filler, end of the row; a jump, one of color 4, the end.
        let data = [3, 1, 0, 3, 7, 8, 6, 0, 0, 0, 0, 2, 2, 1, 1, 4, 0, 1, 5, 5];
        decode(Kind::Runs, &data, 6, 3, &mut frame);
        assert_eq!(&frame[..8], &[1, 1, 1, 7, 8, 6, 9, 9]);
        assert_eq!(&frame[8..16], &[9; 8], "the jump left the row as it was");
        assert_eq!(&frame[16..], &[9, 9, 4, 9, 9, 9, 9, 9]);
    }

    #[test]
    fn video1_has_blocks_of_one_two_and_eight_colors() {
        let mut frame = vec![0; 8 * 8];
        let data = [
            // One color, at the bottom left.
            5, 0x80, //
            // Two colors: the first point and three of the last row have the first one.
            0x01, 0x70, 6, 7, //
            // Skip one block, at the top left.
            0x01, 0x84, //
            // Eight colors: a pair for each quarter, the first of each where the bit is set.
            0xFF, 0xFF, 10, 11, 12, 13, 14, 15, 16, 17,
        ];
        decode(Kind::Video1, &data, 8, 8, &mut frame);
        let point = |x: usize, y: usize| frame[y * 8 + x];
        assert!((0..4).all(|y| (0..4).all(|x| point(x, y) == 5)));
        assert_eq!([point(4, 0), point(5, 0), point(4, 3), point(7, 3)], [6, 7, 6, 7]);
        assert_eq!(point(0, 4), 0, "skipped");
        assert_eq!([point(4, 4), point(6, 4), point(4, 6), point(7, 7)], [10, 12, 14, 16]);
    }

    #[test]
    fn damaged_frames_never_panic() {
        let mut frame = vec![0; 16 * 16];
        for seed in 0..500u32 {
            let data: Vec<u8> =
                (0..64).map(|index: u32| (seed.wrapping_mul(2_654_435_761) ^ (index * 97)).to_le_bytes()[1]).collect();
            for kind in [Kind::Plain, Kind::Runs, Kind::Video1] {
                decode(kind, &data, 16, 16, &mut frame);
            }
        }
    }
}
