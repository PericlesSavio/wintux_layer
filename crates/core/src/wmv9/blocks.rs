//! The levels of a block of 8 by 8, and the points that they make.

use super::bits::{Bits, Books};
use super::tables::{self, Meanings};

/// Levels, by rows.
pub type Levels = [i32; 64];

/// How a block of a frame that changes the last one is cut. Some leave a half without levels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Split {
    #[default]
    Whole,
    /// 8 by 4.
    Bottom,
    Top,
    Rows,
    /// 4 by 8.
    Right,
    Left,
    Columns,
    Quarters,
}

impl Split {
    /// As the codes of a macroblock number them.
    pub const ALL: [Self; 8] =
        [Self::Whole, Self::Bottom, Self::Top, Self::Rows, Self::Right, Self::Left, Self::Columns, Self::Quarters];

    /// As the codes of a block number them, by how fine the quantizer is.
    pub const OF_BLOCK: [[Self; 8]; 3] = [
        [Self::Rows, Self::Columns, Self::Whole, Self::Quarters, Self::Top, Self::Bottom, Self::Right, Self::Left],
        [Self::Whole, Self::Right, Self::Left, Self::Quarters, Self::Rows, Self::Columns, Self::Bottom, Self::Top],
        [Self::Whole, Self::Columns, Self::Quarters, Self::Bottom, Self::Right, Self::Left, Self::Rows, Self::Top],
    ];

    /// The width and the height of each part, and where each level of it goes.
    pub fn parts(self) -> (usize, usize, &'static [usize]) {
        match self {
            Self::Whole => (8, 8, &tables::ORDER_CHANGE),
            Self::Bottom | Self::Top | Self::Rows => (8, 4, &tables::ORDER_8X4[..32]),
            Self::Right | Self::Left | Self::Columns => (4, 8, &tables::ORDER_4X8[..32]),
            Self::Quarters => (4, 4, &tables::ORDER_4X4),
        }
    }
}

/// Reads the levels of blocks. The first level that no code has tells how many bits the next ones have, in all the
/// frame.
pub struct Reader<'a> {
    pub books: &'a Books,
    /// The bits of the zeros and of the level.
    sizes: Option<(u32, u32)>,
    /// Whether these numbers are written for a fine quantizer.
    is_fine: bool,
}

impl<'a> Reader<'a> {
    pub fn new(books: &'a Books, is_fine: bool) -> Self {
        Self { books, sizes: None, is_fine }
    }

    /// The levels of a part of a block, put in its order from a place in it.
    pub fn read(
        &mut self,
        bits: &mut Bits,
        set: usize,
        order: &[usize],
        start: usize,
        mut put: impl FnMut(usize, i32),
    ) -> Option<()> {
        let mut next = start;
        loop {
            let (is_last, zeros, level) = self.read_one(bits, set)?;
            next += zeros;
            // Damaged data may go on after the end.
            let Some(&place) = order.get(next) else { return Some(()) };
            put(place, level);
            next += 1;
            if is_last {
                return Some(());
            }
        }
    }

    fn read_one(&mut self, bits: &mut Bits, set: usize) -> Option<(bool, usize, i32)> {
        let meanings = &tables::MEANINGS[set];
        let codes = &self.books.levels[set];
        let mut index = codes.read(bits)?;
        let (mut more_level, mut more_zeros) = (false, false);
        if index == meanings.levels.len() {
            match bits.zeros(2) {
                0 => more_level = true,
                1 => more_zeros = true,
                _ => return self.read_escaped(bits),
            }
            index = codes.read(bits)?;
        }
        let mut level = i32::from(*meanings.levels.get(index)?);
        let mut zeros = usize::from(meanings.zeros[index]);
        let is_last = index >= meanings.first_last;
        if more_level {
            level += highest(meanings, is_last, |other_zeros, other| (usize::from(other_zeros) == zeros, other));
        } else if more_zeros {
            let most = highest(meanings, is_last, |other_zeros, other| (i32::from(other) == level, other_zeros));
            zeros += most as usize + 1;
        }
        Some((is_last, zeros, if bits.flag() { -level } else { level }))
    }

    fn read_escaped(&mut self, bits: &mut Bits) -> Option<(bool, usize, i32)> {
        let is_last = bits.flag();
        let is_fine = self.is_fine;
        let (zeros, level) = *self.sizes.get_or_insert_with(|| {
            let level = if is_fine {
                match bits.number(3) {
                    0 => bits.number(2) + 8,
                    size => size,
                }
                .cast_unsigned()
            } else {
                bits.zeros(6) as u32 + 2
            };
            (3 + bits.number(2).cast_unsigned(), level)
        });
        let zeros = bits.number(zeros) as usize;
        let is_negative = bits.flag();
        let level = bits.number(level);
        Some((is_last, zeros, if is_negative { -level } else { level }))
    }
}

/// The highest of the numbers that a test chooses, among the codes that end a block or the ones that do not.
fn highest(meanings: &Meanings, is_last: bool, test: impl Fn(u8, u8) -> (bool, u8)) -> i32 {
    let range = if is_last { meanings.first_last..meanings.levels.len() } else { 0..meanings.first_last };
    let chosen = range.filter_map(|index| {
        let (is_chosen, number) = test(meanings.zeros[index], meanings.levels[index]);
        is_chosen.then_some(number)
    });
    chosen.max().unwrap_or(0).into()
}

/// The points of a part of a block, made from its levels: first along the rows, then along the columns.
pub fn transform(levels: &mut Levels, start: usize, width: usize, height: usize) {
    for row in 0..height {
        let row = start + row * 8;
        if width == 8 {
            let line = std::array::from_fn(|x| levels[row + x]);
            levels[row..row + 8].copy_from_slice(&eight(line, 4, 0).map(|value| value >> 3));
        } else {
            let line = std::array::from_fn(|x| levels[row + x]);
            levels[row..row + 4].copy_from_slice(&four(line, 4).map(|value| value >> 3));
        }
    }
    for column in start..start + width {
        if height == 8 {
            let line = eight(std::array::from_fn(|y| levels[column + y * 8]), 64, 1);
            (0..8).for_each(|y| levels[column + y * 8] = line[y] >> 7);
        } else {
            let line = four(std::array::from_fn(|y| levels[column + y * 8]), 64);
            (0..4).for_each(|y| levels[column + y * 8] = line[y] >> 7);
        }
    }
}

fn eight([a, b, c, d, e, f, g, h]: [i32; 8], round: i32, more: i32) -> [i32; 8] {
    let (sum, difference) = (12 * (a + e) + round, 12 * (a - e) + round);
    let (wide, narrow) = (16 * c + 6 * g, 6 * c - 16 * g);
    let even = [sum + wide, difference + narrow, difference - narrow, sum - wide];
    let odd = [
        16 * b + 15 * d + 9 * f + 4 * h,
        15 * b - 4 * d - 16 * f - 9 * h,
        9 * b - 16 * d + 4 * f + 15 * h,
        4 * b - 9 * d + 15 * f - 16 * h,
    ];
    std::array::from_fn(|index| match index {
        0..4 => even[index] + odd[index],
        _ => even[7 - index] - odd[7 - index] + more,
    })
}

fn four([a, b, c, d]: [i32; 4], round: i32) -> [i32; 4] {
    let (sum, difference) = (17 * (a + c) + round, 17 * (a - c) + round);
    let (wide, narrow) = (22 * b + 10 * d, 10 * b - 22 * d);
    [sum + wide, difference + narrow, difference - narrow, sum - wide]
}
