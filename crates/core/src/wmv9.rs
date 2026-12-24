//! Windows Media Video 9, `WMV3`: the codec of videos from 2003 on, as in SMPTE 421M, with the simple and main profiles.
//!
//! A frame is whole, or changes the last one. It is cut in macroblocks of 16 by 16 points, and they in six blocks of
//! 8 by 8: four of light, and one for each of the two colors, which have half the points in each direction. A block
//! is whole, or is one that moved, to which something may be added.
//!
//! Frames between two others, frames of another size and other rare features are not here: `Decoder::new` refuses the
//! videos that use them.
//!
//! The decoder of FFmpeg showed how the parts fit together, and `tables` comes from it: see there. Every frame of the
//! videos of MetalHeart is equal to the one that it makes.

#![expect(clippy::cast_possible_truncation, reason = "levels are small, and damaged data only makes wrong ones")]

mod bits;
mod blocks;
mod filters;
mod motion;
mod tables;

use std::sync::OnceLock;

use bits::{Bits, Books, Plane};
use blocks::{Levels, Reader, Split, transform};
use motion::{Blend, Points, Source, to_level};

/// What the header of the video says, in the four bytes after its `BITMAPINFOHEADER`.
#[derive(Clone, Copy, Default)]
struct Features {
    smooths_edges: bool,
    changes_quantizer: bool,
    blends_blocks: bool,
}

impl Features {
    fn read(header: [u8; 4]) -> Option<Self> {
        let mut bits = Bits::new(&header);
        let profile = bits.number(2);
        // Two that must be zero, and the numbers of frames and bytes in a second.
        let is_common = bits.number(2) == 0;
        bits.number(8);
        let smooths_edges = bits.flag();
        // Other kinds of block, frames of another size, a transform that all have, and simpler and longer motions.
        let is_common = is_common && bits.number(5) == 0b00100;
        let quantizers = bits.number(2);
        let cuts_blocks = bits.flag();
        let is_common = is_common && !bits.flag();
        let blends_blocks = bits.flag();
        // Marks to start again, fewer levels, frames between others, how the quantizer is told and frames to be made.
        let is_common = is_common && bits.number(8) == 0 && bits.flag();
        (is_common && profile <= 1 && quantizers <= 1 && cuts_blocks).then_some(Self {
            smooths_edges,
            changes_quantizer: quantizers == 1,
            blends_blocks,
        })
    }
}

/// What a frame remembers of a block, for the next ones and for the filters.
#[derive(Clone, Copy, Default)]
struct Block {
    is_whole: bool,
    /// Whether it has more than the first level: only in a whole frame.
    is_coded: bool,
    /// The first level, before its scale.
    first: i16,
    /// The levels of its first column and of its first row, before their scale.
    sides: [[i16; 8]; 2],
    /// In quarters of a point.
    motion: [i32; 2],
    /// Which quarters have levels, from the last one.
    quarters: u8,
    split: Split,
}

/// The blocks of one kind, with a border of empty ones on every side.
struct Grid {
    width: usize,
    height: usize,
    blocks: Vec<Block>,
}

impl Grid {
    fn new(width: usize, height: usize) -> Self {
        Self { width, height, blocks: vec![Block::default(); (width + 2) * (height + 2)] }
    }

    /// The place of the block in the list. The one above is a `row` before it.
    fn index(&self, x: usize, y: usize) -> usize {
        (y + 1) * self.row() + x + 1
    }

    fn row(&self) -> usize {
        self.width + 2
    }

    fn at(&self, x: usize, y: usize) -> &Block {
        &self.blocks[self.index(x, y)]
    }
}

/// How the quantizer changes among the macroblocks. The other ones are negative, to tell them from the one of the frame,
/// the only that may have a half.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Quantizers {
    One,
    /// The one for some edges of the frame, by bits: on the left, above, on the right and below.
    Edges(i32, u8),
    /// A bit chooses this one.
    Two(i32),
    /// Each macroblock tells its own.
    Many,
}

/// The header of a frame.
struct Header {
    is_whole: bool,
    quantizer: i32,
    /// A half more.
    half: i32,
    /// Whether the steps between the levels are all the same, the one around zero too.
    is_uniform: bool,
    /// The tables of the levels: for whole blocks, light and color, and for the others.
    sets: [usize; 3],
    /// The table of the first levels.
    first: usize,
    round: i32,
    changes: Option<Changes>,
}

/// The rest of the header of a frame that changes the last one.
struct Changes {
    blend: Blend,
    /// Whether motions have quarters of a point, and not only halves.
    has_quarters: bool,
    /// The macroblocks with a motion for each block, and the ones without anything but the motion.
    has_four: Plane,
    is_skipped: Plane,
    levels: Option<([u8; 256], [u8; 256])>,
    motion: usize,
    coded: usize,
    quantizers: Quantizers,
    /// How all the blocks are cut, or each one tells.
    split: Option<Split>,
    /// The tables of the cuts.
    fineness: usize,
}

/// How the next blocks of a macroblock are cut.
#[derive(Clone, Copy)]
enum Cut {
    /// All in the same way, each telling which halves it has.
    All(Split),
    /// The first block is cut in this way, and the others too if the flag is set.
    First(Split, bool),
    Same(Split),
    Each,
}

pub struct Decoder {
    features: Features,
    width: usize,
    height: usize,
    /// In macroblocks.
    columns: usize,
    rows: usize,
    /// The last frame and the one that is being made: the light, and the two colors.
    last: [Points; 3],
    next: [Points; 3],
    grids: [Grid; 3],
    /// The points of the whole blocks, until their edges are blended.
    whole: [Vec<[i16; 64]>; 3],
    /// Of each macroblock.
    quantizers: Vec<i32>,
    round: i32,
}

fn books() -> &'static Books {
    static BOOKS: OnceLock<Books> = OnceLock::new();
    BOOKS.get_or_init(Books::new)
}

/// The kind of a block of a macroblock, and its place among the ones of this kind.
fn place_of(number: usize, column: usize, row: usize) -> (usize, usize, usize) {
    if number < 4 { (0, column * 2 + number % 2, row * 2 + number / 2) } else { (number - 3, column, row) }
}

impl Decoder {
    /// None for a video that uses something that is not here.
    pub fn new(width: usize, height: usize, header: [u8; 4]) -> Option<Self> {
        let features = Features::read(header)?;
        let (columns, rows) = (width.div_ceil(16), height.div_ceil(16));
        if columns == 0 || rows == 0 {
            return None;
        }
        // The light has two blocks in each direction of a macroblock, and the colors have one.
        let sides = [2, 1, 1];
        let frame = || sides.map(|side| Points::new(columns * 8 * side, rows * 8 * side));
        Some(Self {
            features,
            width,
            height,
            columns,
            rows,
            last: frame(),
            next: frame(),
            grids: sides.map(|side| Grid::new(columns * side, rows * side)),
            whole: sides.map(|side| vec![[0; 64]; columns * side * rows * side]),
            quantizers: vec![0; columns * rows],
            round: 0,
        })
    }

    /// Decodes a frame over the one before it. Data that ends early leaves the rest as it was.
    pub fn decode(&mut self, data: &[u8]) {
        let mut bits = Bits::new(data);
        let Some(header) = self.read_header(&mut bits) else { return };
        for (next, last) in self.next.iter_mut().zip(&self.last) {
            next.levels.copy_from_slice(&last.levels);
        }
        self.grids.iter_mut().for_each(|grid| grid.blocks.fill(Block::default()));
        self.quantizers.fill(0);
        let is_fine =
            header.quantizer < 8 || header.changes.as_ref().is_some_and(|it| it.quantizers != Quantizers::One);
        let mut reader = Reader::new(books(), is_fine);
        for index in 0..self.columns * self.rows {
            let (column, row) = (index % self.columns, index / self.columns);
            let read = match &header.changes {
                None => self.read_whole(&mut bits, &mut reader, &header, column, row),
                Some(changes) => self.read_change(&mut bits, &mut reader, &header, changes, column, row),
            };
            if read.is_none() || bits.is_over() {
                break;
            }
        }
        self.finish(&header);
        std::mem::swap(&mut self.last, &mut self.next);
    }

    /// Draws the whole blocks and hides the edges.
    fn finish(&mut self, header: &Header) {
        let is_blended = self.features.blends_blocks && header.quantizer >= 9;
        // Around the middle, but in whole frames that are not blended.
        let middle = if header.is_whole && !is_blended { 0 } else { 128 };
        for ((grid, blocks), points) in self.grids.iter().zip(&mut self.whole).zip(&mut self.next) {
            if is_blended {
                filters::blend(grid, blocks);
            }
            for (index, block) in blocks.iter().enumerate() {
                let (x, y) = (index % grid.width, index / grid.width);
                if !grid.at(x, y).is_whole {
                    continue;
                }
                for (line, levels) in block.as_chunks::<8>().0.iter().enumerate() {
                    let start = (y * 8 + line) * points.width + x * 8;
                    for (to, &level) in points.levels[start..start + 8].iter_mut().zip(levels) {
                        *to = to_level(i32::from(level) + middle);
                    }
                }
            }
            if self.features.smooths_edges {
                filters::smooth(grid, points, header.quantizer);
            }
        }
    }

    fn read_header(&mut self, bits: &mut Bits) -> Option<Header> {
        // The number of the frame, which nothing needs.
        bits.number(2);
        let is_whole = !bits.flag();
        if is_whole {
            // How full the buffer of the player should be.
            bits.number(7);
        }
        let number = usize::try_from(bits.number(5)).ok().filter(|&number| number > 0)?;
        let quantizer = tables::QUANTIZERS[number];
        let is_fine = number < 9;
        let half = i32::from(is_fine && bits.flag());
        let round = if is_whole { 1 } else { 1 - self.round };
        let changes = if is_whole { None } else { Some(self.read_changes(bits, quantizer)?) };
        // Without its own quantizer, no macroblock has a half.
        let half = if changes.as_ref().is_some_and(|it| it.quantizers == Quantizers::Many) { 0 } else { half };
        let coarse = |choice, offset| match choice {
            0 if is_fine => 6 + offset,
            0 => 2 + offset,
            1 => offset,
            _ => 4 + offset,
        };
        let choice = bits.choice();
        let light = if is_whole { bits.choice() } else { choice };
        self.round = round;
        Some(Header {
            is_whole,
            quantizer,
            half,
            is_uniform: is_fine,
            sets: [coarse(light, 0), coarse(choice, 1), coarse(choice, 1)],
            first: usize::from(bits.flag()),
            round,
            changes,
        })
    }

    fn read_changes(&self, bits: &mut Bits, quantizer: i32) -> Option<Changes> {
        /// How motions are told: whether each macroblock may have four, with quarters of a point, and the blend.
        const FOUR: (bool, bool, Blend) = (true, true, Blend::Cubic);
        const ONE: (bool, bool, Blend) = (false, true, Blend::Cubic);
        const HALVES: (bool, bool, Blend) = (false, false, Blend::Cubic);
        const SIMPLE: (bool, bool, Blend) = (false, false, Blend::Half);
        let modes = if quantizer > 12 { [SIMPLE, ONE, HALVES, FOUR] } else { [ONE, FOUR, HALVES, SIMPLE] };
        // After three zeros, a one says that the light changed, and another number is the mode.
        let (mode, levels) = match bits.zeros(4) {
            3 => {
                let mode = modes[bits.zeros(3)];
                (mode, Some(read_levels(bits)))
            }
            zeros => (modes[zeros.min(3)], None),
        };
        let (may_have_four, has_quarters, blend) = mode;
        let mut read_plane = || Plane::read(bits, books(), self.columns, self.rows);
        let has_four =
            if may_have_four { read_plane()? } else { Plane::Together(vec![false; self.columns * self.rows]) };
        let is_skipped = read_plane()?;
        let motion = bits.number(2) as usize;
        let coded = bits.number(2) as usize;
        let quantizers =
            if self.features.changes_quantizer { read_quantizers(bits, quantizer) } else { Quantizers::One };
        let split =
            bits.flag().then(|| [Split::Whole, Split::Rows, Split::Columns, Split::Quarters][bits.number(2) as usize]);
        let fineness = usize::from(quantizer > 4) + usize::from(quantizer > 12);
        Some(Changes { blend, has_quarters, has_four, is_skipped, levels, motion, coded, quantizers, split, fineness })
    }

    /// A macroblock of a whole frame.
    fn read_whole(
        &mut self,
        bits: &mut Bits,
        reader: &mut Reader,
        header: &Header,
        column: usize,
        row: usize,
    ) -> Option<()> {
        self.quantizers[row * self.columns + column] = header.quantizer;
        let coded = books().coded_whole.read(bits)?;
        let goes_on = bits.flag();
        for number in 0..6 {
            let mut is_coded = coded >> (5 - number) & 1 != 0;
            if number < 4 {
                // It is told from the ones around it.
                let grid = &mut self.grids[0];
                let (_, x, y) = place_of(number, column, row);
                let (index, line) = (grid.index(x, y), grid.row());
                let [left, corner, above] =
                    [index - 1, index - line - 1, index - line].map(|at| grid.blocks[at].is_coded);
                is_coded ^= if corner == above { left } else { above };
                grid.blocks[index].is_coded = is_coded;
            }
            self.read_whole_block(bits, reader, header, (number, column, row), is_coded, goes_on)?;
        }
        Some(())
    }

    /// The quantizers of the blocks on the left and above, and of the one that is both. Zero out of the frame.
    fn quantizers_around(&self, (number, column, row): (usize, usize, usize)) -> [i32; 3] {
        let at = |left: bool, above: bool| {
            let column = column.checked_sub(usize::from(left));
            let row = row.checked_sub(usize::from(above));
            column.zip(row).map_or(0, |(column, row)| self.quantizers[row * self.columns + column])
        };
        // Some are in the same macroblock.
        let (leaves_left, leaves_above) = (number >= 4 || number % 2 == 0, !(2..4).contains(&number));
        [at(leaves_left, false), at(false, leaves_above), at(leaves_left, leaves_above)]
    }

    /// A whole block. Its first level is told from the ones around it, and when it goes on from one of them, its first
    /// column or row too.
    fn read_whole_block(
        &mut self,
        bits: &mut Bits,
        reader: &mut Reader,
        header: &Header,
        place: (usize, usize, usize),
        is_coded: bool,
        goes_on: bool,
    ) -> Option<()> {
        let (number, column, row) = place;
        let (kind, x, y) = place_of(number, column, row);
        let own = self.quantizers[row * self.columns + column];
        let quantizer = own.abs();
        let first_scale = tables::FIRST_SCALES[quantizer as usize];
        let change = self.read_first(bits, header, kind, quantizer)?;

        let around = self.quantizers_around(place);
        let grid = &self.grids[kind];
        let index = grid.index(x, y);
        let [left, above, corner] = [index - 1, index - grid.row(), index - grid.row() - 1].map(|at| grid.blocks[at]);
        // What a whole frame has around it.
        let outer = match header.is_whole {
            true if header.quantizer < 9 || !self.features.blends_blocks => (1024 + first_scale / 2) / first_scale,
            _ => 0,
        };
        let first_of = |block: &Block, other: i32| match (block.is_whole, i32::from(block.first)) {
            (false, _) => outer,
            (true, first) if other == 0 || other.abs() == quantizer => first,
            (true, first) => rescale(first * tables::FIRST_SCALES[other.unsigned_abs() as usize], first_scale),
        };
        let [a, b, c] = [first_of(&above, around[1]), first_of(&corner, around[2]), first_of(&left, around[0])];
        let is_nearer_left = (a - b).abs() <= (b - c).abs();
        let is_from_left =
            if header.is_whole { is_nearer_left } else { left.is_whole && (!above.is_whole || is_nearer_left) };
        let has_neighbor = header.is_whole || left.is_whole || above.is_whole;
        let goes_on = goes_on && has_neighbor;
        let first = change + if is_from_left { c } else { a };

        let mut levels: Levels = [0; 64];
        if is_coded {
            let order = match (header.is_whole, goes_on, is_from_left) {
                (false, ..) => &tables::ORDER_CHANGE,
                (true, false, _) => &tables::ORDER_WHOLE,
                (true, true, false) => &tables::ORDER_FROM_ABOVE,
                (true, true, true) => &tables::ORDER_FROM_LEFT,
            };
            let set = header.sets[kind];
            reader.read(bits, set, order, 1, |place, level| levels[place] = level)?;
        }
        if goes_on {
            let (side, step, other) =
                if is_from_left { (left.sides[0], 8, around[0]) } else { (above.sides[1], 1, around[1]) };
            let steps = |quantizer: i32| quantizer.abs() * 2 + if quantizer < 0 { 0 } else { header.half } - 1;
            for (place, &level) in side.iter().enumerate().skip(1) {
                let level = i32::from(level);
                levels[place * step] += if other == 0 || steps(other) == steps(own) {
                    level
                } else {
                    rescale(level * steps(other), steps(own))
                };
            }
        }
        let sides = [8, 1].map(|step| std::array::from_fn(|place| short(levels[place * step])));

        scale(&mut levels[1..], own, header);
        levels[0] = short(first * first_scale).into();
        transform(&mut levels, 0, 8, 8);
        let grid = &mut self.grids[kind];
        self.whole[kind][y * grid.width + x] = levels.map(short);
        let block = &mut grid.blocks[index];
        *block = Block { is_whole: true, first: short(first), sides, quarters: 0xF, ..*block };
        Some(())
    }

    /// How much the first level of a block changes from the one that is guessed.
    fn read_first(&self, bits: &mut Bits, header: &Header, kind: usize, quantizer: i32) -> Option<i32> {
        const ESCAPE: usize = 119;
        // The finest quantizers have more bits.
        let more = match quantizer {
            1 => 2,
            2 => 1,
            _ => 0,
        };
        let change = match books().first[kind.min(1)][header.first].read(bits)? {
            0 => return Some(0),
            ESCAPE => bits.number(8 + more),
            symbol => ((symbol as i32) << more) + bits.number(more) - ((1 << more) - 1),
        };
        Some(if bits.flag() { -change } else { change })
    }

    /// A macroblock of a frame that changes the last one.
    fn read_change(
        &mut self,
        bits: &mut Bits,
        reader: &mut Reader,
        header: &Header,
        changes: &Changes,
        column: usize,
        row: usize,
    ) -> Option<()> {
        let index = row * self.columns + column;
        let has_four = changes.has_four.flag(index, bits);
        let is_skipped = changes.is_skipped.flag(index, bits);
        // For each block, whether it has levels.
        let mut is_coded = [false; 6];
        let mut goes_on = false;
        let mut cut = changes.split.map_or(Cut::All(Split::Whole), Cut::All);
        let read_flags = |bits: &mut Bits| -> Option<[bool; 6]> {
            let coded = books().coded[changes.coded].read(bits)?;
            Some(std::array::from_fn(|number| coded >> (5 - number) & 1 != 0))
        };
        if has_four {
            let flags = if is_skipped { [false; 6] } else { read_flags(bits)? };
            for number in 0..4 {
                let change = if flags[number] { read_motion(bits, changes)? } else { Motion::default() };
                is_coded[number] = change.has_levels;
                self.place_motion(bits, (number, column, row), &change, changes, false);
            }
            let is_whole = self.whole_blocks(column, row);
            let is_color_whole = is_whole.iter().filter(|&&is_whole| is_whole).count() >= 3;
            is_coded[4..].copy_from_slice(&flags[4..]);
            for kind in 1..3 {
                let block = self.grids[kind].index(column, row);
                self.grids[kind].blocks[block].is_whole = is_color_whole;
            }
            self.move_light(header, changes, column, row, true);
            self.move_colors(header, changes, column, row);
            let is_whole = self.whole_blocks(column, row);
            let has_whole = is_whole.contains(&true);
            let has_levels = is_coded.iter().zip(is_whole).any(|(&is_coded, is_whole)| is_coded && !is_whole);
            if !has_whole && !has_levels {
                return Some(());
            }
            self.quantizers[index] = self.read_quantizer(bits, header, changes, column, row);
            goes_on =
                (0..6).any(|number| is_whole[number] && self.has_whole_beside(number, column, row)) && bits.flag();
            if has_levels {
                cut = read_cut(bits, changes, cut)?;
            }
        } else {
            let change = if is_skipped { Motion::default() } else { read_motion(bits, changes)? };
            self.place_motion(bits, (0, column, row), &change, changes, true);
            if change.is_whole {
                for kind in 1..3 {
                    let block = self.grids[kind].index(column, row);
                    self.grids[kind].blocks[block].is_whole = true;
                }
            }
            if !is_skipped {
                if change.is_whole && !change.has_levels {
                    self.quantizers[index] = self.read_quantizer(bits, header, changes, column, row);
                    goes_on = bits.flag();
                } else if change.has_levels {
                    goes_on = change.is_whole && bits.flag();
                    is_coded = read_flags(bits)?;
                    self.quantizers[index] = self.read_quantizer(bits, header, changes, column, row);
                    if !change.is_whole {
                        cut = read_cut(bits, changes, cut)?;
                    }
                } else {
                    self.quantizers[index] = header.quantizer;
                }
            }
            if !change.is_whole {
                self.move_light(header, changes, column, row, false);
                self.move_colors(header, changes, column, row);
            }
        }
        let is_whole = self.whole_blocks(column, row);
        for number in 0..6 {
            if is_whole[number] {
                self.read_whole_block(bits, reader, header, (number, column, row), is_coded[number], goes_on)?;
            } else if is_coded[number] {
                self.read_block(bits, reader, header, changes, (number, column, row), &mut cut)?;
            }
        }
        Some(())
    }

    fn whole_blocks(&self, column: usize, row: usize) -> [bool; 6] {
        std::array::from_fn(|number| {
            let (kind, x, y) = place_of(number, column, row);
            self.grids[kind].at(x, y).is_whole
        })
    }

    fn has_whole_beside(&self, number: usize, column: usize, row: usize) -> bool {
        let (kind, x, y) = place_of(number, column, row);
        let grid = &self.grids[kind];
        let index = grid.index(x, y);
        grid.blocks[index - 1].is_whole || grid.blocks[index - grid.row()].is_whole
    }

    /// Levels that are added to a block that moved.
    fn read_block(
        &mut self,
        bits: &mut Bits,
        reader: &mut Reader,
        header: &Header,
        changes: &Changes,
        place: (usize, usize, usize),
        cut: &mut Cut,
    ) -> Option<()> {
        let (number, column, row) = place;
        let (kind, x, y) = place_of(number, column, row);
        let quantizer = self.quantizers[row * self.columns + column];
        let (split, tells_halves) = match *cut {
            Cut::All(split) => (split, true),
            Cut::First(split, is_for_all) => {
                *cut = if is_for_all { Cut::Same(split) } else { Cut::Each };
                (split, false)
            }
            Cut::Same(split) => (split, true),
            Cut::Each => {
                (Split::OF_BLOCK[changes.fineness][books().splits_of_block[changes.fineness].read(bits)?], false)
            }
        };
        // The parts without levels, the last one in the first bit.
        let (split, empty) = match split {
            Split::Whole => (split, 0),
            Split::Quarters => (split, 14 - books().quarters[changes.fineness].read(bits)?),
            _ => {
                let (whole, empty) = match split {
                    Split::Bottom => (Split::Rows, 2),
                    Split::Top => (Split::Rows, 1),
                    Split::Right => (Split::Columns, 2),
                    Split::Left => (Split::Columns, 1),
                    other => (other, 0),
                };
                // Both, only the second one or only the first one.
                (whole, if tells_halves { [0, 2, 1][bits.choice()] } else { empty })
            }
        };
        let (width, height, order) = split.parts();
        let count = 64 / (width * height);
        let mut quarters = 0;
        let points = &mut self.next[kind];
        for part in (0..count).filter(|part| empty >> (count - 1 - part) & 1 == 0) {
            let (left, top) = match split {
                Split::Whole => (0, 0),
                Split::Rows => (0, part * 4),
                Split::Columns => (part * 4, 0),
                _ => (part % 2 * 4, part / 2 * 4),
            };
            quarters |= match (split, part) {
                (Split::Whole, _) => 0b1111,
                (Split::Rows, 0) => 0b1100,
                (Split::Rows, _) => 0b0011,
                (Split::Columns, 0) => 0b1010,
                (Split::Columns, _) => 0b0101,
                _ => 0b1000 >> part,
            };
            let mut levels: Levels = [0; 64];
            let start = top * 8 + left;
            reader.read(bits, header.sets[2], order, 0, |place, level| levels[start + place] = level)?;
            scale(&mut levels, quantizer, header);
            transform(&mut levels, start, width, height);
            for line in top..top + height {
                let to = (y * 8 + line) * points.width + x * 8 + left;
                let from = line * 8 + left;
                for (point, &more) in points.levels[to..to + width].iter_mut().zip(&levels[from..from + width]) {
                    *point = to_level(i32::from(*point) + more);
                }
            }
        }
        let grid = &mut self.grids[kind];
        let index = grid.index(x, y);
        let block = &mut grid.blocks[index];
        (block.split, block.quarters) = (split, quarters);
        Some(())
    }

    /// Finds the motion of a block, or of the four of a macroblock, from the ones around it, and keeps it.
    fn place_motion(
        &mut self,
        bits: &mut Bits,
        (number, column, row): (usize, usize, usize),
        change: &Motion,
        changes: &Changes,
        is_for_all: bool,
    ) {
        let grid = &mut self.grids[0];
        let (_, x, y) = place_of(number, column, row);
        let (index, line) = (grid.index(x, y), grid.row());
        let motion = if change.is_whole {
            [0; 2]
        } else {
            let is_last = column + 1 == self.columns;
            let (has_above, has_left) = (row > 0 || number >= 2, column > 0 || number % 2 == 1);
            // The one above and a bit to a side.
            let other = match number {
                _ if is_for_all => {
                    if is_last {
                        index - line - 1
                    } else {
                        index - line + 2
                    }
                }
                0 if column > 0 => index - line - 1,
                1 if is_last => index - line - 1,
                3 => index - line - 1,
                _ => index - line + 1,
            };
            let has_other = has_above && !(is_for_all && self.columns == 1);
            let near = |has: bool, index: usize| has.then(|| &grid.blocks[index]);
            let (above, other, left) =
                (near(has_above, index - line), near(has_other, other), near(has_left, index - 1));
            guess_motion(bits, [above, other, left], (x, y), (grid.width, grid.height), is_for_all)
        };
        let step = if changes.has_quarters { 1 } else { 2 };
        // The limits of a motion: it goes around them.
        let around = |value: i32, limit: i32| ((value + limit) & (2 * limit - 1)) - limit;
        let motion = if change.is_whole {
            motion
        } else {
            [around(motion[0] + change.by[0] * step, 256), around(motion[1] + change.by[1] * step, 128)]
        };
        let places = if is_for_all { &[index, index + 1, index + line, index + line + 1][..] } else { &[index] };
        for &place in places {
            (grid.blocks[place].motion, grid.blocks[place].is_whole) = (motion, change.is_whole);
        }
    }

    fn source<'a>(
        &self,
        points: &'a Points,
        header: &Header,
        kind: usize,
        levels: Option<&'a [u8; 256]>,
    ) -> Source<'a> {
        let macroblock = if kind == 0 { 16 } else { 8 };
        Source { points, macroblock, levels, round: header.round }
    }

    /// Copies the light of a macroblock from the last frame, all together or by blocks.
    fn move_light(&mut self, header: &Header, changes: &Changes, column: usize, row: usize, has_four: bool) {
        let source = self.source(&self.last[0], header, 0, changes.levels.as_ref().map(|levels| &levels.0));
        let (size, count) = if has_four { (8, 4) } else { (16, 1) };
        for number in 0..count {
            let (_, x, y) = place_of(number, column, row);
            let block = self.grids[0].at(x, y);
            if !block.is_whole {
                source.copy(&mut self.next[0], (x * 8, y * 8), size, block.motion, changes.blend);
            }
        }
    }

    /// The same for the colors, whose motion comes from the ones of the light.
    fn move_colors(&mut self, header: &Header, changes: &Changes, column: usize, row: usize) {
        let blocks = (0..4).map(|number| {
            let (_, x, y) = place_of(number, column, row);
            self.grids[0].at(x, y)
        });
        let motions: Vec<[i32; 2]> = blocks.filter(|block| !block.is_whole).map(|block| block.motion).collect();
        if motions.len() < 2 {
            return;
        }
        let motion = [0, 1].map(|axis| {
            let mut values: Vec<i32> = motions.iter().map(|motion| motion[axis]).collect();
            values.sort_unstable();
            let middle = match values[..] {
                [_, middle, _] => middle,
                [a, b] | [_, a, b, _] => (a + b) / 2,
                _ => 0,
            };
            (middle + i32::from(middle & 3 == 3)) >> 1
        });
        for kind in 1..3 {
            let source = self.source(&self.last[kind], header, kind, changes.levels.as_ref().map(|levels| &levels.1));
            source.copy(&mut self.next[kind], (column * 8, row * 8), 8, motion, Blend::Quarter);
            let index = self.grids[kind].index(column, row);
            self.grids[kind].blocks[index].motion = motion;
        }
    }

    fn read_quantizer(&self, bits: &mut Bits, header: &Header, changes: &Changes, column: usize, row: usize) -> i32 {
        let own = match changes.quantizers {
            Quantizers::One => header.quantizer,
            Quantizers::Two(other) => {
                if bits.flag() {
                    -other
                } else {
                    header.quantizer
                }
            }
            Quantizers::Many => match bits.number(3) {
                7 => -bits.number(5),
                more => -header.quantizer - more,
            },
            Quantizers::Edges(other, edges) => {
                let is_at = [column == 0, row == 0, column + 1 == self.columns, row + 1 == self.rows];
                let is_edge = (0..4).any(|edge| edges >> edge & 1 != 0 && is_at[edge]);
                if is_edge { -other } else { header.quantizer }
            }
        };
        if matches!(own.abs(), 1..=31) { own } else { 1 }
    }

    /// The colors of the frame, from the top row.
    pub fn points(&self) -> Vec<[u8; 3]> {
        let [light, blue, red] = &self.last;
        let mut points = Vec::with_capacity(self.width * self.height);
        for y in 0..self.height {
            let lights = &light.levels[y * light.width..][..self.width];
            let place = y / 2 * blue.width;
            let (blues, reds) = (&blue.levels[place..], &red.levels[place..]);
            points.extend(lights.iter().enumerate().map(|(x, &level)| {
                // From the levels of television, 16 to 235, in parts of 65536.
                let level = (i32::from(level) - 16) * 76309 + 32768;
                let (blue, red) = (i32::from(blues[x / 2]) - 128, i32::from(reds[x / 2]) - 128);
                [level + 104597 * red, level - 25675 * blue - 53279 * red, level + 132201 * blue]
                    .map(|color| to_level(color >> 16))
            }));
        }
        points
    }
}

/// What the data says of a motion, or that the block is whole.
#[derive(Default)]
struct Motion {
    by: [i32; 2],
    is_whole: bool,
    has_levels: bool,
}

fn read_motion(bits: &mut Bits, changes: &Changes) -> Option<Motion> {
    const LONG: usize = 35;
    const WHOLE: usize = 36;
    /// The bits of each size, and the ones that were left before it.
    const SIZES: [(u32, i32); 6] = [(0, 0), (2, 1), (3, 3), (4, 7), (5, 15), (8, 31)];
    let symbol = books().motion[changes.motion].read(bits)? + 1;
    let (symbol, has_levels) = if symbol > WHOLE { (symbol - WHOLE - 1, true) } else { (symbol, false) };
    let quarters = u32::from(changes.has_quarters);
    let by = match symbol {
        0 | WHOLE => [0; 2],
        LONG => [bits.number(8 + quarters), bits.number(7 + quarters)],
        _ => [symbol % 6, symbol / 6].map(|size| {
            let (count, before) = SIZES[size];
            // The longest size has one bit less without quarters.
            let count = if size == 5 { count - 1 + quarters } else { count };
            if count == 0 {
                return before;
            }
            let value = bits.number(count);
            let distance = (value >> 1) + before;
            if value & 1 != 0 { -distance } else { distance }
        }),
    };
    Some(Motion { by, is_whole: symbol == WHOLE, has_levels })
}

/// The motion of a block at a place, from the ones above, above to a side and on the left. When it is far from one
/// of them, a bit chooses which one.
fn guess_motion(
    bits: &mut Bits,
    around: [Option<&Block>; 3],
    place: (usize, usize),
    full: (usize, usize),
    is_for_all: bool,
) -> [i32; 2] {
    const FAR: i32 = 32;
    let motions = around.map(|block| block.map_or([0; 2], |block| block.motion));
    let [above, other, left] = motions;
    let guess = if around.iter().flatten().count() > 1 {
        [0, 1].map(|axis| {
            let mut values = motions.map(|motion| motion[axis]);
            values.sort_unstable();
            values[1]
        })
    } else {
        match around {
            [Some(_), ..] => above,
            [_, _, Some(_)] => left,
            _ => other,
        }
    };
    // No farther than just out of the frame, in quarters of a point.
    let first = if is_for_all { -60 } else { -28 };
    let limit = |guess: i32, place: usize, full: usize| {
        let place = place as i32 * 32;
        guess.clamp(first - place, (full as i32 * 32 - 4 - place).max(first - place))
    };
    let guess = [limit(guess[0], place.0, full.0), limit(guess[1], place.1, full.1)];
    if let [Some(block_above), _, Some(block_left)] = around {
        let is_far = |block: &Block, motion: [i32; 2]| {
            let from = if block.is_whole { [0; 2] } else { motion };
            (guess[0] - from[0]).abs() + (guess[1] - from[1]).abs() > FAR
        };
        if is_far(block_above, above) || is_far(block_left, left) {
            return if bits.flag() { above } else { left };
        }
    }
    guess
}

/// How the first block of a macroblock is cut, when the frame does not say it for all.
fn read_cut(bits: &mut Bits, changes: &Changes, cut: Cut) -> Option<Cut> {
    if changes.split.is_some() {
        return Some(cut);
    }
    let symbol = books().splits_of_macroblock[changes.fineness].read(bits)?;
    Some(Cut::First(Split::ALL[symbol % 8], symbol >= 8))
}

fn read_quantizers(bits: &mut Bits, quantizer: i32) -> Quantizers {
    if !bits.flag() {
        return Quantizers::One;
    }
    let read_other = |bits: &mut Bits| match bits.number(3) {
        7 => bits.number(5),
        more => quantizer + more + 1,
    };
    match bits.number(2) {
        0 => Quantizers::Edges(read_other(bits), 0b1111),
        1 => {
            // Two that meet, from the left and above.
            let edges = [0b0011, 0b0110, 0b1100, 0b1001][bits.number(2) as usize];
            Quantizers::Edges(read_other(bits), edges)
        }
        2 => {
            let edges = 1 << bits.number(2);
            Quantizers::Edges(read_other(bits), edges)
        }
        _ if bits.flag() => Quantizers::Two(read_other(bits)),
        _ => Quantizers::Many,
    }
}

/// The new levels of light and of color for each one of the last frame.
fn read_levels(bits: &mut Bits) -> ([u8; 256], [u8; 256]) {
    let (scale, shift) = (bits.number(6), bits.number(6));
    let (scale, shift) = if scale == 0 {
        (-64, (255 - shift * 2) * 64 + if shift > 31 { 128 * 64 } else { 0 })
    } else {
        (scale + 32, if shift > 31 { shift - 64 } else { shift } * 64)
    };
    let level = |index: usize| index as i32;
    (
        std::array::from_fn(|index| to_level((scale * level(index) + shift + 32) >> 6)),
        std::array::from_fn(|index| to_level((scale * (level(index) - 128) + 128 * 64 + 32) >> 6)),
    )
}

/// The same level for another scale: it comes multiplied by its own.
fn rescale(level: i32, scale: i32) -> i32 {
    let inverse = usize::try_from(scale - 1).ok().and_then(|index| tables::INVERSES.get(index)).copied().unwrap_or(0);
    ((i64::from(level) * i64::from(inverse) + 0x2_0000) >> 18) as i32
}

fn scale(levels: &mut [i32], quantizer: i32, header: &Header) {
    let scale = quantizer.abs() * 2 + if quantizer < 0 { 0 } else { header.half };
    let more = if header.is_uniform { 0 } else { quantizer.abs() };
    for level in levels.iter_mut().filter(|level| **level != 0) {
        *level = short(*level * scale + level.signum() * more).into();
    }
}

/// Levels have 16 bits, and only damaged data goes out of them.
fn short(level: i32) -> i16 {
    level.clamp(i16::MIN.into(), i16::MAX.into()) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Main profile, with all that is here.
    const HEADER: [u8; 4] = [0x4F, 0xF9, 0x1A, 0x01];

    /// Bits written as text, with spaces to tell them apart.
    fn data(bits: &str) -> Vec<u8> {
        let bits: Vec<u8> = bits.bytes().filter(|byte| *byte != b' ').map(|byte| byte - b'0').collect();
        let byte = |bits: &[u8]| (0..8).fold(0, |byte, index| byte << 1 | bits.get(index).copied().unwrap_or(0));
        bits.chunks(8).map(byte).collect()
    }

    #[test]
    fn only_what_is_here_is_accepted() {
        assert!(Decoder::new(100, 100, HEADER).is_some());
        assert!(Decoder::new(100, 100, [0x4E, 0x91, 0x1A, 0x01]).is_some());
        assert!(Decoder::new(0, 100, HEADER).is_none());
        // The advanced profile, frames of another size, frames between others, and no more marks at the end.
        for header in
            [[0xCF, 0xF9, 0x1A, 0x01], [0x4F, 0xFB, 0x1A, 0x01], [0x4F, 0xF9, 0x1A, 0x11], [0x4F, 0xF9, 0x1A, 0]]
        {
            assert!(Decoder::new(100, 100, header).is_none(), "{header:x?}");
        }
    }

    #[test]
    fn a_frame_is_whole_or_moves_the_last_one() {
        let mut decoder = Decoder::new(32, 16, HEADER).unwrap();
        // The quantizer 6, all with the first tables. No block has more than its first level, whose scale is 9: the
        // light of the first macroblock is 9 levels below the usual one, and the one of the second 9 above the first.
        let start = "00 0 0000000 00110 0 0 0 0";
        let [below, above, same] = ["0000010 1", "0000010 0", "1"];
        let same_colors = "00 00";
        let first = format!("1 0 {below} {same} {same} {same} {same_colors}");
        let second = format!("1 0 {above} {same} {same} {same} {same_colors}");
        decoder.decode(&data(&format!("{start} {first} {second}")));
        let lights = |decoder: &Decoder| [3, 12, 19, 28].map(|x| decoder.last[0].levels[8 * 32 + x]);
        let before = lights(&decoder);
        assert!(before[0] < before[2] && before[0] == before[1] && before[2] == before[3], "{before:?}");
        // The usual level is 144, of the light and of the colors: 136 of grey, with 16 more of each color.
        assert_eq!((before[0], decoder.points()[0]), (133, [162, 117, 169]));

        // Every macroblock is skipped: one motion for each, and the plane of the skipped ones, inverted, by rows.
        decoder.decode(&data("00 1 00110 0 1 1 010 0 00 00 0 0 0"));
        assert_eq!(lights(&decoder), before);
        decoder.decode(&[]);
        assert_eq!(lights(&decoder), before);
    }

    #[test]
    fn every_code_is_found_by_its_bits() {
        let tables = [&tables::CODED_WHOLE, &tables::PLANE_MODES, &tables::SIXES];
        let more = tables::LEVELS.iter().chain(&tables::MOTION).chain(&tables::FIRST_LIGHT).chain(&tables::FIRST_COLOR);
        for table in tables.into_iter().chain(more) {
            let codes = bits::Codes::new(table);
            for (symbol, (code, length)) in table.codes.iter().zip(table.lengths).enumerate() {
                let bytes = (code << (32 - u32::from(*length))).to_be_bytes();
                assert_eq!(codes.read(&mut Bits::new(&bytes)), Some(symbol));
            }
        }
    }

    #[test]
    fn blocks_of_one_level_are_flat() {
        for (width, height) in [(8, 8), (8, 4), (4, 8), (4, 4)] {
            let mut levels: Levels = [0; 64];
            levels[0] = 64;
            transform(&mut levels, 0, width, height);
            let is_flat = (0..64).all(|index| {
                let is_inside = index % 8 < width && index / 8 < height;
                levels[index] == if is_inside { levels[0] } else { 0 }
            });
            assert!(is_flat && matches!(levels[0], 9..=18), "{width} by {height}: {levels:?}");
        }
    }

    #[test]
    fn damaged_frames_never_panic() {
        for header in [HEADER, [0x4E, 0x91, 0x1A, 0x01]] {
            let mut decoder = Decoder::new(50, 38, header).unwrap();
            for seed in 0..3000 {
                let mut state = seed * 2 + 1;
                let mut bytes: Vec<u8> = std::iter::repeat_with(|| {
                    state = u32::wrapping_mul(state, 1_664_525).wrapping_add(1_013_904_223);
                    // Many ones at times, and many zeros at others.
                    (state >> 24) as u8 & if seed % 3 == 0 { (state >> 16) as u8 } else { 0xFF }
                })
                .take(400)
                .collect();
                // The kind of the frame, and quantizers of all sizes.
                bytes[0] = bytes[0] & 0x1F | if seed % 4 == 0 { 0 } else { 0x20 };
                decoder.decode(&bytes);
            }
        }
    }
}
