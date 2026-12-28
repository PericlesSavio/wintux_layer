//! Duck TrueMotion 1, `DUCK` and `PVEZ`: a codec of videos of 1995 to 1998, that games brought with them.
//!
//! A frame is read point by point, two at a time. Each pair is the one above plus a sum that grows along the row, and
//! every byte names up to four changes for that sum: of light or of color, by turns that depend on the row and on the
//! kind of the frame. In a frame made over the last one, a bit for each block of 4 by 4 points says that it stays.
//!
//! The decoder of FFmpeg showed how the parts fit together, and `tables` comes from it: see there. The kinds of 24
//! bits are not decoded: no game seen so far has them.

mod tables;

use crate::bytes::u16_at;
use crate::cinepak::Color;
use crate::video::levels;

/// The sides of the points that share a color, for the kinds of 16 bits, from the first one.
const COLOR_SIZES: [(u8, u8); 4] = [(4, 4), (4, 2), (2, 4), (2, 2)];

/// Data that breaks the rules of the format: the rest of the frame stays as it was.
struct Damaged;

pub struct Decoder {
    width: usize,
    height: usize,
    /// Two points of 15 bits in each number, the left one in the low half, from the top row.
    pairs: Vec<u32>,
}

/// The changes that each byte names.
struct Changes {
    light: Vec<Change>,
    color: Vec<Change>,
}

#[derive(Clone, Copy, Default)]
struct Change {
    /// For both points at once, as one number.
    amount: u32,
    /// The next change is named by the next byte.
    is_last: bool,
}

/// How many changes a byte has room for.
const ROOM: usize = 4;

impl Changes {
    fn new(detail: usize, book: usize) -> Option<Self> {
        let (light, color) = (tables::LIGHT.get(detail)?, tables::COLOR.get(detail)?);
        let mut changes =
            Self { light: vec![Change::default(); 256 * ROOM], color: vec![Change::default(); 256 * ROOM] };
        let mut rest = *tables::BOOKS.get(book)?;
        for byte in 0..256 {
            let (&size, after) = rest.split_first()?;
            let (names, after) = after.split_at_checked(usize::from(size / 2))?;
            rest = after;
            for (index, &name) in names.iter().enumerate() {
                let (first, second) = (usize::from(name >> 4) & 7, usize::from(name) & 7);
                let is_last = index + 1 == names.len();
                // The same change in the three parts of a point.
                let whole = |change: i16| i32::from(change >> 1) * (1 + 32 + 1024);
                let both = whole(light[first]).wrapping_add(whole(light[second]) << 16);
                changes.light[byte * ROOM + index] = Change { amount: without_top(both), is_last };
                // Blue and red, the same in both points.
                let point = i32::from(color[second]) + i32::from(color[first]) * 1024;
                changes.color[byte * ROOM + index] =
                    Change { amount: without_top(point.wrapping_add(point << 16)), is_last };
            }
        }
        Some(changes)
    }
}

/// The format has no place for the highest bit.
fn without_top(amount: i32) -> u32 {
    amount.cast_unsigned() & 0x7FFF_FFFF
}

/// The bytes that name the changes, and the sum along the row.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    /// The place of the next change.
    index: usize,
    sum: u32,
}

impl Reader<'_> {
    fn next_byte(&mut self) -> Result<(), Damaged> {
        self.index = usize::from(*self.data.get(self.at).ok_or(Damaged)?) * ROOM;
        self.at += 1;
        Ok(())
    }

    fn add(&mut self, changes: &[Change], times: u32) -> Result<bool, Damaged> {
        let change = changes.get(self.index).ok_or(Damaged)?;
        self.sum = self.sum.wrapping_add(change.amount.wrapping_mul(times));
        if change.is_last {
            self.next_byte()?
        } else {
            self.index += 1
        }
        Ok(change.is_last)
    }

    /// The byte zero, after a change, asks for one more that is five times larger.
    fn change(&mut self, changes: &[Change]) -> Result<(), Damaged> {
        if self.add(changes, 1)? && self.index == 0 {
            self.next_byte()?;
            self.add(changes, 5)?;
        }
        Ok(())
    }
}

impl Decoder {
    /// `None` when the format has no frames of this size.
    pub fn new(width: usize, height: usize) -> Option<Self> {
        let fits = |side: usize| (4..=4096).contains(&side) && side.is_multiple_of(4);
        (fits(width) && fits(height)).then(|| Self { width, height, pairs: vec![0; width / 2 * height] })
    }

    /// Decodes a frame over the last one. What is damaged stays as it was.
    pub fn decode(&mut self, data: &[u8]) {
        let _ = self.decode_frame(data);
    }

    fn decode_frame(&mut self, data: &[u8]) -> Result<(), Damaged> {
        let size = usize::from(data.first().ok_or(Damaged)?.rotate_left(3) & 0x7F);
        // Each byte of the header is mixed with the one after it.
        let mixed = data.get(1..=size).filter(|mixed| mixed.len() > 11).ok_or(Damaged)?;
        let header: Vec<u8> = mixed.windows(2).map(|pair| pair[0] ^ pair[1]).collect();
        let [kind, detail, book] = [header[0], header[1], header[2]].map(usize::from);
        let [height, width] = [3, 5].map(|at| u16_at(&header, at).map_or(0, usize::from));
        if [width, height] != [self.width, self.height] {
            return Err(Damaged);
        }
        let (version, header_kind, flags) = (header[9], header[10], header.get(11).copied().unwrap_or(0));
        const OVER_THE_LAST: u8 = 8;
        const PART_OF_THE_FRAME: u8 = 32;
        let has_flags = version >= 2 && header_kind >= 2;
        if has_flags && flags & PART_OF_THE_FRAME != 0 {
            return Err(Damaged);
        }
        let is_whole = !has_flags || flags & OVER_THE_LAST == 0;
        let color_size = *kind.checked_sub(1).and_then(|kind| COLOR_SIZES.get(kind / 2)).ok_or(Damaged)?;
        let has_first_book = kind % 2 == 1 && header_kind != 0;
        let book = if has_first_book { 0 } else { book.checked_sub(1).ok_or(Damaged)? };
        let changes = Changes::new(detail, book).ok_or(Damaged)?;

        // One bit for each block, and the ones of a row end at a whole byte.
        let row_size = if is_whole { 0 } else { (width / 4).div_ceil(8) };
        let data = data.get(size..).ok_or(Damaged)?;
        let (stays, data) = data.split_at_checked(row_size * (height / 4)).ok_or(Damaged)?;
        let mut reader = Reader { data, at: 0, index: 0, sum: 0 };
        reader.next_byte()?;
        let mut above = vec![0u32; width / 2];
        for (y, row) in self.pairs.chunks_exact_mut(width / 2).enumerate() {
            reader.sum = 0;
            let stays = &stays[y / 4 * row_size..];
            // The first pair of a block has a change of color, and the second one.
            let has_color = match (y % 4, color_size) {
                (0, (width, _)) | (2, (width, 2)) => [true, width == 2],
                _ => [false; 2],
            };
            for (x, (block, above)) in
                row.as_chunks_mut::<2>().0.iter_mut().zip(above.as_chunks_mut::<2>().0).enumerate()
            {
                if !is_whole && stays[x / 8] >> (x % 8) & 1 != 0 {
                    reader.sum = block[1].wrapping_sub(above[1]);
                    *above = *block;
                    continue;
                }
                for index in 0..2 {
                    if has_color[index] {
                        reader.change(&changes.color)?;
                    }
                    reader.change(&changes.light)?;
                    above[index] = above[index].wrapping_add(reader.sum);
                    block[index] = above[index];
                }
            }
        }
        Ok(())
    }

    /// The last frame, from the top row.
    pub fn points(&self) -> Vec<Color> {
        self.pairs
            .iter()
            .flat_map(|&pair| [pair & 0x7FFF, pair >> 16 & 0x7FFF])
            .map(|color| levels(low(color)))
            .collect()
    }
}

fn low(color: u32) -> u16 {
    let [first, second, ..] = color.to_le_bytes();
    u16::from_le_bytes([first, second])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    /// A frame of 8 by 4 points, of blocks of 2 by 2, with these bytes after the header.
    fn frame(is_over_the_last: bool, bytes: &[u8]) -> Vec<u8> {
        let header = [8, 0, 1, 4, 0, 8, 0, 0, 0, 2, 2, if is_over_the_last { 8 } else { 0 }];
        let size = u8::try_from(header.len() + 1).unwrap();
        // The last byte of the header is mixed with the first one after it.
        let mut data = [&header[..], bytes].concat();
        for index in (0..header.len()).rev() {
            let next = data.get(index + 1).copied().unwrap_or(0);
            data[index] ^= next;
        }
        [&[size.rotate_right(3)][..], &data].concat()
    }

    /// A byte of the first book for four changes, of nothing.
    const NOTHING: u8 = 1;

    #[test]
    fn whole_frame_starts_from_black_and_later_ones_keep_the_blocks_that_stay() {
        let mut decoder = Decoder::new(8, 4).unwrap();
        // More light in the left point of the first pair goes along the row and down to the others.
        let more_light = byte_for(0x20);
        let mut bytes = vec![more_light];
        bytes.extend([NOTHING; 12]);
        decoder.decode(&frame(false, &bytes));
        let first = decoder.points();
        assert!(first[0] != [0; 3] && first[1] == [0; 3], "{first:?}");
        assert!(first[2] == first[0] && first[24] == first[0], "{first:?}");
        // The first block stays, and the second has more light than it.
        decoder.decode(&frame(true, &[&[0b01, more_light][..], &[NOTHING; 12]].concat()));
        let second = decoder.points();
        assert!(second[..4] == first[..4] && second[4] > first[4] && second[5] == [0; 3], "{second:?}");
    }

    /// The byte of the first book whose second change has this name, the others naming none.
    fn byte_for(name: u8) -> u8 {
        let mut rest = tables::BOOKS[0];
        for byte in 0..=255 {
            let (names, after) = rest[1..].split_at(usize::from(rest[0] / 2));
            if names == [0, name, 0] {
                return byte;
            }
            rest = after;
        }
        panic!("no byte names it");
    }

    #[test]
    fn frame_of_another_size_or_cut_changes_nothing_that_it_does_not_reach() {
        let mut decoder = Decoder::new(16, 4).unwrap();
        decoder.decode(&frame(false, &[byte_for(0x20); 40]));
        assert!(decoder.points().iter().all(|&point| point == [0; 3]));
        assert!(Decoder::new(6, 4).is_none() && Decoder::new(0, 0).is_none());
    }

    #[test]
    fn any_data_is_safe() {
        for_each_seed(2_000, |random| {
            let mut decoder = Decoder::new(8, 4).unwrap();
            for _ in 0..4 {
                let bytes: Vec<u8> = (0..random.below(40)).map(|_| random.byte()).collect();
                decoder.decode(&bytes);
                let mut data = frame(random.below(2) == 0, &bytes);
                let at = random.below(12);
                data[at as usize] ^= random.byte();
                decoder.decode(&data);
            }
            assert_eq!(decoder.points().len(), 32);
        });
    }
}
