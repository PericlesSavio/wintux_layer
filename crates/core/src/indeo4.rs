//! Intel Indeo Video Interactive 4, `IV41`: the codec of many videos of games from 1995 to 1998, which came with them.
//!
//! A frame has three planes: the light, and two of colors with a quarter of the points in each direction. The light may
//! be cut in four bands of half the size: one with the picture and three with its details. Each band is divided in tiles,
//! and these in squares, whose blocks are either whole or changes to a place of another frame, or to the middle of two.
//! The numbers of a block go through a transform.
//!
//! The format was never published. This follows the decoder of FFmpeg, copyright (c) 2009-2011 Maxim Poliakovski, under
//! the LGPL, version 2.1 or later.

mod band;
mod bits;
mod changes;
mod tables;

use std::sync::{Arc, LazyLock};

use crate::cinepak::Color;
use crate::wmv9::motion::color;
use band::{Band, Frames};
use bits::{Bits, Book};

/// The data is not of a frame, or ends before it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Damaged;

/// What a frame is made from.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// From nothing, and the ones after it need nothing that is before it.
    Whole,
    /// From nothing too.
    Alone,
    /// From the last one that others are made from.
    Change,
    /// From that one and the one before it.
    Between,
    /// As a change, but no other frame is made from it.
    Aside,
    /// Nothing new.
    Empty,
    /// Shows the frame that came together with a whole one.
    Late,
}

impl Kind {
    fn read(bits: &mut Bits<'_>) -> Result<Self, Damaged> {
        let kinds = [Self::Whole, Self::Alone, Self::Change, Self::Between, Self::Aside, Self::Empty, Self::Late];
        kinds.get(bits.number(3)? as usize).copied().ok_or(Damaged)
    }

    const fn is_kept(self) -> bool {
        matches!(self, Self::Whole | Self::Alone | Self::Change)
    }
}

/// What the header says to all the bands.
struct Choices {
    kind: Kind,
    /// For the squares, and for the blocks of the bands that do not have their own.
    squares: Arc<Book>,
    blocks: Arc<Book>,
    /// Whether each square says how its steps change, even the empty ones.
    has_steps: bool,
}

/// The books that a frame can name: the ones of the squares and the ones of the blocks.
static KNOWN_BOOKS: LazyLock<[KnownBooks; 2]> =
    LazyLock::new(|| tables::BOOKS.map(|books| books.map(|rows| Book::new(rows).map(Arc::new))));

const SQUARES: usize = 0;
const BLOCKS: usize = 1;

/// None of them is damaged, which only reading them tells.
type KnownBooks = [Result<Arc<Book>, Damaged>; 8];

/// The planes of a frame, as they are shown.
type Planes = [Vec<u8>; 3];

pub struct Decoder {
    width: usize,
    height: usize,
    /// The size of the tiles of the light, and whether it is cut in four. The bands are made again when it changes.
    layout: Option<([usize; 2], bool)>,
    /// The ones of the light, and then the two of colors.
    bands: Vec<Band>,
    frames: Frames,
    last_kind: Kind,
    /// The last frame to show, and the one that waits to be shown.
    shown: Planes,
    waiting: Option<Planes>,
}

impl Decoder {
    /// `None` for a size that no film of the time has.
    #[must_use]
    pub fn new(width: usize, height: usize) -> Option<Self> {
        const LARGEST_SIDE: usize = 2048;
        if !(1..=LARGEST_SIDE).contains(&width) || !(1..=LARGEST_SIDE).contains(&height) {
            return None;
        }
        let colors = vec![128; width.div_ceil(4) * height.div_ceil(4)];
        Some(Self {
            width,
            height,
            layout: None,
            bands: Vec::new(),
            frames: Frames { made: 0, last: 1, before: 2 },
            last_kind: Kind::Whole,
            shown: [vec![0; width * height], colors.clone(), colors],
            waiting: None,
        })
    }

    /// Decodes a frame. An empty or damaged one changes nothing in what is shown.
    pub fn decode(&mut self, data: &[u8]) {
        if let Ok(Some(planes)) = self.read(data, true) {
            self.shown = planes;
        }
    }

    /// Returns the frame to show, if there is a new one.
    fn read(&mut self, data: &[u8], is_first: bool) -> Result<Option<Planes>, Damaged> {
        let mut bits = Bits::new(data);
        let (kind, choices) = self.read_header(&mut bits)?;
        let last_kind = std::mem::replace(&mut self.last_kind, kind);
        if kind == Kind::Late {
            return Ok(self.waiting.take());
        }
        self.frames.turn(last_kind, kind);
        let Some(choices) = choices else { return Ok(None) };
        for index in 0..self.bands.len() {
            let (before, rest) = self.bands.split_at_mut(index);
            rest[0].read(&mut bits, &choices, self.frames, before.first())?;
        }
        let planes = self.planes();
        if kind == Kind::Whole && is_first {
            // The next frame that others need may come here, when there are some between the two.
            if let Some(next) = next_frame(bits) {
                self.waiting = self.read(next, false).ok().flatten();
            }
        }
        Ok(Some(planes))
    }

    /// Returns no choices for a frame that has nothing else.
    fn read_header(&mut self, bits: &mut Bits<'_>) -> Result<(Kind, Option<Choices>), Damaged> {
        const SIZE_IS_HERE: usize = 7;
        if bits.number(18)? != START {
            return Err(Damaged);
        }
        let kind = Kind::read(bits)?;
        let _has_transparency = bits.is_set()?;
        if bits.is_set()? {
            return Err(Damaged);
        }
        skip_if_set(bits, 24)?;
        if matches!(kind, Kind::Empty | Kind::Late) {
            return Ok((kind, None));
        }
        // A password, which is not needed.
        skip_if_set(bits, 32)?;
        let [width, height] = match bits.number(3)? as usize {
            SIZE_IS_HERE => {
                let height = bits.number(16)? as usize;
                [bits.number(16)? as usize, height]
            }
            size => tables::SIZES[size],
        };
        let mut tiles = [width, height];
        if bits.is_set()? {
            const WHOLE: usize = 15;
            for side in [1, 0] {
                let number = bits.number(4)? as usize;
                tiles[side] = if number == WHOLE { tiles[side] } else { (number + 1) * 32 };
            }
        }
        // The only known colors have a quarter of the points in each direction.
        let has_other_colors = bits.number(2)? != 0;
        let (is_cut, are_colors_cut) = (is_cut(bits)?, is_cut(bits)?);
        if has_other_colors || are_colors_cut || [width, height] != [self.width, self.height] {
            return Err(Damaged);
        }
        if self.layout != Some((tiles, is_cut)) {
            self.bands = band::all([width, height], tiles, is_cut)?;
            self.layout = Some((tiles, is_cut));
        }
        // The number of the frame, and how long it takes to decode.
        skip_if_set(bits, 20)?;
        skip_if_set(bits, 8)?;
        let squares = read_book(bits, SQUARES)?;
        let blocks = read_book(bits, BLOCKS)?;
        skip_if_set(bits, 3)?;
        bits.skip(1)?;
        let has_steps = bits.is_set()?;
        bits.skip(5)?;
        skip_if_set(bits, 3)?;
        // The sum of all.
        skip_if_set(bits, 16)?;
        while bits.is_set()? {
            bits.skip(8)?;
        }
        bits.skip(1)?;
        bits.align();
        Ok((kind, Some(Choices { kind, squares, blocks, has_steps })))
    }

    fn planes(&self) -> Planes {
        let (light, colors) = self.bands.split_at(self.bands.len() - 2);
        let level = |value: i32| u8::try_from((value + 128).clamp(0, 255)).unwrap_or(0);
        let made = self.frames.made;
        let plane = |band: &Band, width: usize, height: usize| {
            (0..height).flat_map(|y| band.row(made, y)[..width].iter().map(|&value| level(value.into()))).collect()
        };
        let light = if let [first, columns, rows, both] = light {
            let mut points = Vec::with_capacity(self.width * self.height);
            for y in 0..self.height {
                let [first, down, across, both] = [first, columns, rows, both].map(|band| band.row(made, y / 2));
                points.extend((0..self.width).map(|x| {
                    let [first, down, across, both] = [first, down, across, both].map(|row| i32::from(row[x / 2]));
                    let (down, both) = if y % 2 == 0 { (down, both) } else { (-down, -both) };
                    let (across, both) = if x % 2 == 0 { (across, both) } else { (-across, -both) };
                    level((first + down + across + both + 2) >> 2)
                }));
            }
            points
        } else {
            plane(&light[0], self.width, self.height)
        };
        let [width, height] = [self.width, self.height].map(|side| side.div_ceil(4));
        [light, plane(&colors[0], width, height), plane(&colors[1], width, height)]
    }

    /// The last frame, from the top row.
    #[must_use]
    pub fn points(&self) -> Vec<Color> {
        let [light, red, blue] = &self.shown;
        let row = self.width.div_ceil(4);
        let rows = light.chunks(self.width).enumerate();
        rows.flat_map(|(y, lights)| {
            let place = move |x: usize| y / 4 * row + x / 4;
            lights.iter().enumerate().map(move |(x, &level)| color([level, blue[place(x)], red[place(x)]]))
        })
        .collect()
    }
}

/// What every frame starts with.
const START: u32 = 0x3FFF8;

/// Skips a number that is there only when a bit is set.
fn skip_if_set(bits: &mut Bits<'_>, size: usize) -> Result<(), Damaged> {
    if bits.is_set()? { bits.skip(size) } else { Ok(()) }
}

/// Whether a plane is cut in four bands. Each part could be cut again, which no film has.
fn is_cut(bits: &mut Bits<'_>) -> Result<bool, Damaged> {
    const FOUR: u32 = 2;
    const NOT_CUT: u32 = 3;
    match bits.number(2)? {
        NOT_CUT => Ok(false),
        FOUR if bits.number(8)? == 0b1111_1111 => Ok(true),
        _ => Err(Damaged),
    }
}

/// The frame that comes after a whole one in the same data, past the name of the program that made them.
fn next_frame(mut bits: Bits<'_>) -> Option<&[u8]> {
    const CHANGE: u32 = 2;
    while bits.number(8).ok()? != 0 {}
    bits.skip(64 - (bits.at & 0x18)).ok()?;
    (bits.peek(21) == START | CHANGE << 18).then(|| bits.rest())
}

/// The usual book of the squares or of the blocks, or the one that the frame names.
fn read_book(bits: &mut Bits<'_>, purpose: usize) -> Result<Arc<Book>, Damaged> {
    if bits.is_set()? { read_named_book(bits, purpose) } else { KNOWN_BOOKS[purpose][7].clone() }
}

/// One of the known books, or a new one, by its rows.
fn read_named_book(bits: &mut Bits<'_>, purpose: usize) -> Result<Arc<Book>, Damaged> {
    const NEW: usize = 7;
    let number = bits.number(3)? as usize;
    if number != NEW {
        return KNOWN_BOOKS[purpose][number].clone();
    }
    let count = bits.number(4)?;
    let rows = (0..count).map(|_| bits.number(4).map(|row| row.to_le_bytes()[0])).collect::<Result<Vec<u8>, _>>()?;
    if rows.is_empty() { Err(Damaged) } else { Book::new(&rows).map(Arc::new) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    /// The bits of a frame, from the lowest one.
    struct Writer {
        bits: Vec<bool>,
        books: [Book; 2],
    }

    impl Writer {
        /// The header of a frame of 16 by 16 points, with the usual books.
        fn new(kind: u32) -> Self {
            let books = tables::BOOKS.map(|books| Book::new(books[7]).expect("a known book"));
            let mut writer = Self { bits: Vec::new(), books };
            writer.numbers(&[(18, START), (3, kind), (3, 0), (1, 0), (3, 7), (16, 16), (16, 16)]);
            // No tiles, the usual colors, planes that are not cut and nothing else.
            writer.numbers(&[(1, 0), (2, 0), (2, 3), (2, 3), (2, 0), (2, 0), (3, 0), (5, 0), (2, 0), (2, 0)]);
            writer.align();
            writer
        }

        fn numbers(&mut self, numbers: &[(u32, u32)]) {
            for &(size, number) in numbers {
                self.bits.extend((0..size).map(|bit| number >> bit & 1 != 0));
            }
        }

        fn code(&mut self, book: usize, code: u8) {
            let bits = (1..=13).flat_map(|size| (0..1_u32 << size).map(move |number| (size, number)));
            let is_code = |&(size, number): &(u32, u32)| {
                let bytes = number.to_le_bytes();
                let mut bits = Bits::new(&bytes);
                bits.code(&self.books[book]) == Ok(code) && bits.at == size as usize
            };
            let bits = bits.into_iter().find(is_code).expect("a code of the book");
            self.numbers(&[bits]);
        }

        fn align(&mut self) {
            self.bits.resize(self.bits.len().next_multiple_of(8), false);
        }

        /// A band with one tile, whose squares have this. Its numbers go through the slant.
        fn band(&mut self, plane: u32, squares: impl FnOnce(&mut Self)) {
            let small = u32::from(plane != 0);
            self.numbers(&[(2, plane), (4, 0), (1, 0), (1, 0), (2, 0), (1, 0), (2, small * 2), (2, 0), (5, 8), (1, 0)]);
            self.numbers(&[(5, 4 + small * 7), (4, small * 5), (5, small * 15), (3, 0)]);
            self.align();
            self.numbers(&[(1, 0), (1, 1)]);
            let size = self.bits.len();
            self.numbers(&[(8, 0)]);
            self.align();
            squares(self);
            self.align();
            // The size counts itself.
            let bytes = (self.bits.len() - (size - 2)) / 8;
            (0..8).for_each(|bit| self.bits[size + bit] = bytes >> bit & 1 != 0);
        }

        fn bytes(&self) -> Vec<u8> {
            self.bits.chunks(8).map(|byte| byte.iter().rev().fold(0, |all, &bit| all << 1 | u8::from(bit))).collect()
        }
    }

    /// A frame whose light is 40 more than gray in the left half.
    fn whole() -> Writer {
        let mut writer = Writer::new(0);
        writer.band(0, |writer| {
            // A square with numbers in all its blocks, and no change of its steps.
            writer.numbers(&[(1, 0), (4, 0b1111)]);
            writer.code(SQUARES, 0);
            writer.align();
            // The first number is twice the points, and each one is the change from the last.
            for first in [80_i32, -80, 80, -80] {
                let code = if first > 0 { first * 2 - 1 } else { first * -2 }.to_le_bytes();
                let [low, high] = [code[0] & 0x3F, code[0] >> 6 | code[1] << 2];
                for code in [tables::MEANINGS[8].full, 0, low, high, tables::MEANINGS[8].end] {
                    writer.code(BLOCKS, code);
                }
            }
        });
        for plane in [1, 2] {
            writer.band(plane, |writer| writer.numbers(&[(2, 0)]));
        }
        writer
    }

    #[test]
    fn blocks_follow_the_last_one_and_empty_squares_copy() {
        let mut decoder = Decoder::new(16, 16).expect("a size of the format");
        decoder.decode(&whole().bytes());
        let row: Vec<u8> = [[168; 8], [128; 8]].concat();
        assert_eq!(decoder.shown, [row.repeat(16), vec![128; 16], vec![128; 16]]);
        // One frame of empty squares, and another one that is all empty.
        let mut copy = Writer::new(2);
        for plane in 0..3 {
            copy.band(plane, |writer| writer.numbers(&[(1, 1)]));
        }
        for data in [copy.bytes(), [START | 5 << 18, 0].map(u32::to_le_bytes).concat(), Vec::new()] {
            decoder.decode(&data);
            assert_eq!(decoder.shown[0], row.repeat(16));
        }
    }

    #[test]
    fn damaged_frames_are_not_fatal() {
        let good = whole().bytes();
        for_each_seed(3000, |random| {
            let mut decoder = Decoder::new(16, 16).expect("a size of the format");
            for kind in [0, 2, 3, 4] {
                let mut data = good.clone();
                data[2] |= kind << 2;
                data.extend((0..20).map(|_| random.byte()));
                for _ in 0..3 {
                    let place = 12 + usize::from(random.byte()) % (data.len() - 12);
                    data[place] = random.byte();
                }
                decoder.decode(&data);
            }
            assert_eq!(decoder.points().len(), 256);
        });
    }

    #[test]
    fn other_sizes_are_refused() {
        assert!(Decoder::new(0, 16).is_none() && Decoder::new(16, 4000).is_none());
        let mut decoder = Decoder::new(32, 16).expect("a size of the format");
        assert!(decoder.read(&whole().bytes(), true).is_err());
    }
}
