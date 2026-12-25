//! VP3.1, `VP31`: the codec of On2 that games used in videos from 2000 on, and from which Theora came.
//!
//! A frame is whole, or changes the last one or the last whole one. Its three planes, of light and of the two colors,
//! are cut in blocks of 8 by 8 points. The file goes by squares of 4 by 4 blocks, along a path that has no jumps; the
//! kind and the motion are the same for a macroblock, of 2 by 2 blocks of light and one of each color. Rows are
//! counted from the bottom.
//!
//! The decoder of FFmpeg showed how the parts fit together, and `tables` comes from it: see there.

#![expect(clippy::cast_possible_truncation, reason = "levels are small, and damaged data only makes wrong ones")]

mod tables;

use std::sync::OnceLock;

use crate::wmv9::bits::{Bits, Codes};
use crate::wmv9::motion::{Points, colors, to_level};
use tables::{ORDER, PATH, SCALES};

/// How a block is made. The numbers are the ones of the file.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Kind {
    /// Changes the same place of the last frame.
    #[default]
    Still,
    Whole,
    /// Changes a place of the last frame, with a motion of its own, the last motion, or the one before it.
    Moved,
    MovedAsLast,
    MovedAsBefore,
    /// Changes the last whole frame.
    Golden,
    GoldenMoved,
    /// Each block of light has its motion.
    FourMotions,
}

impl Kind {
    /// The orders of the kinds, from the most common one, among which a frame chooses.
    const ORDERS: [[Self; 8]; 6] = {
        use Kind::{FourMotions, Golden, GoldenMoved, Moved, MovedAsBefore, MovedAsLast, Still, Whole};
        [
            [MovedAsLast, MovedAsBefore, Moved, Still, Whole, Golden, GoldenMoved, FourMotions],
            [MovedAsLast, MovedAsBefore, Still, Moved, Whole, Golden, GoldenMoved, FourMotions],
            [MovedAsLast, Moved, MovedAsBefore, Still, Whole, Golden, GoldenMoved, FourMotions],
            [MovedAsLast, Moved, Still, MovedAsBefore, Whole, Golden, GoldenMoved, FourMotions],
            [Still, MovedAsLast, MovedAsBefore, Moved, Whole, Golden, GoldenMoved, FourMotions],
            [Still, Golden, MovedAsLast, MovedAsBefore, Moved, Whole, GoldenMoved, FourMotions],
        ]
    };

    const ALL: [Self; 8] = [
        Self::Still,
        Self::Whole,
        Self::Moved,
        Self::MovedAsLast,
        Self::MovedAsBefore,
        Self::Golden,
        Self::GoldenMoved,
        Self::FourMotions,
    ];

    /// What it changes: nothing, the last frame, or the last whole one.
    fn source(self) -> usize {
        match self {
            Self::Whole => 0,
            Self::Golden | Self::GoldenMoved => 2,
            _ => 1,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Block {
    /// `None` when it stays as it was in the last frame.
    kind: Option<Kind>,
    /// In halves of a point.
    motion: [i32; 2],
    /// How many of its levels were read.
    count: usize,
}

/// The blocks of one of the three planes.
struct Grid {
    columns: usize,
    rows: usize,
    blocks: Vec<Block>,
    /// The blocks of each square, in the order of the file.
    squares: Vec<Vec<usize>>,
    levels: Vec<[i16; 64]>,
}

impl Grid {
    fn new(columns: usize, rows: usize) -> Self {
        let square = |left: usize, bottom: usize| {
            let places = PATH.iter().map(|&(x, y)| (left * 4 + x, bottom * 4 + y));
            places.filter(|&(x, y)| x < columns && y < rows).map(|(x, y)| y * columns + x).collect()
        };
        let squares = (0..rows.div_ceil(4)).flat_map(|y| (0..columns.div_ceil(4)).map(move |x| (x, y)));
        Self {
            columns,
            rows,
            blocks: vec![Block::default(); columns * rows],
            squares: squares.map(|(x, y)| square(x, y)).collect(),
            levels: vec![[0; 64]; columns * rows],
        }
    }
}

/// The tables of codes, ready to be searched.
struct Books {
    square_runs: Codes,
    block_runs: Codes,
    kinds: Codes,
    motions: Codes,
    levels: Vec<Codes>,
}

fn books() -> &'static Books {
    static BOOKS: OnceLock<Books> = OnceLock::new();
    let count = |lengths: &[u8]| Codes::in_order((0..=u8::MAX).zip(lengths.iter().copied()));
    BOOKS.get_or_init(|| Books {
        square_runs: count(&tables::SQUARE_RUNS),
        block_runs: count(&tables::BLOCK_RUNS),
        kinds: count(&tables::KINDS),
        motions: count(&tables::MOTIONS),
        levels: tables::LEVELS.iter().map(|table| Codes::in_order(table.iter().copied())).collect(),
    })
}

pub struct Decoder {
    width: usize,
    height: usize,
    grids: [Grid; 3],
    last: [Points; 3],
    golden: [Points; 3],
    next: [Points; 3],
}

impl Decoder {
    /// `None` when the size is not one of whole macroblocks.
    #[must_use]
    pub fn new(width: usize, height: usize) -> Option<Self> {
        const LARGEST: usize = 4096;
        let is_known = |size: usize| size > 0 && size <= LARGEST && size.is_multiple_of(16);
        let planes = || [1, 2, 2].map(|part| Points::new(width / part, height / part));
        (is_known(width) && is_known(height)).then(|| Self {
            width,
            height,
            grids: [8, 16, 16].map(|side| Grid::new(width / side, height / side)),
            last: planes(),
            golden: planes(),
            next: planes(),
        })
    }

    /// Makes the next frame. An empty one repeats the last frame, and so does one that is damaged.
    pub fn decode(&mut self, data: &[u8]) {
        if !data.is_empty() {
            self.read(&mut Bits::new(data));
        }
    }

    /// The colors of the frame, from the top row.
    #[must_use]
    pub fn points(&self) -> Vec<[u8; 3]> {
        colors(&self.last, self.width, (0..self.height).rev())
    }

    fn read(&mut self, bits: &mut Bits) -> Option<()> {
        let is_whole = !bits.flag();
        bits.flag();
        let quality = bits.number(6) as usize;
        if is_whole {
            // The size, in a form that is not used any more.
            bits.number(8);
            let version = bits.number(5);
            // How whole frames are written, of which there is one way, and two bits for the future.
            if version != 1 || bits.number(3) & 0b100 != 0 {
                return None;
            }
        }
        for grid in &mut self.grids {
            grid.blocks.fill(Block::default());
            grid.levels.fill([0; 64]);
        }
        if is_whole {
            let whole = Block { kind: Some(Kind::Whole), ..Block::default() };
            self.grids.iter_mut().for_each(|grid| grid.blocks.fill(whole));
        } else {
            self.read_changed(bits)?;
            self.read_motions(bits)?;
        }
        self.read_levels(bits)?;
        self.grids.iter_mut().for_each(Grid::add_first_levels);
        let limit = tables::SMOOTH_LIMIT[quality];
        for kind in 0..3 {
            let grid = &self.grids[kind];
            let scales = [SCALES[kind.min(1)], SCALES[2]];
            let scales = [0, 1].map(|changes| scale(&scales[changes], quality, changes));
            grid.draw(&mut self.next[kind], &self.last[kind], &self.golden[kind], &scales);
            if limit > 0 {
                grid.smooth(&mut self.next[kind], limit);
            }
        }
        std::mem::swap(&mut self.last, &mut self.next);
        if is_whole {
            self.golden.clone_from(&self.last);
        }
        Some(())
    }

    /// Reads which blocks change. All of them are `Still`, until their kinds are read.
    fn read_changed(&mut self, bits: &mut Bits) -> Option<()> {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Square {
            Same,
            Partly,
            Changed,
        }
        let count = self.grids.iter().map(|grid| grid.squares.len()).sum();
        let mut squares = vec![Square::Same; count];
        for (wanted, is_first) in [(Square::Partly, true), (Square::Changed, false)] {
            // The second time is for the squares that are left, if there are any.
            let mut left = squares.iter_mut().filter(|square| is_first || **square == Square::Same).peekable();
            if left.peek().is_none() {
                continue;
            }
            let mut is_wanted = bits.flag();
            while left.peek().is_some() {
                const LONG: usize = 34;
                let run = books().square_runs.read(bits)? + 1;
                let run = if run == LONG { run + bits.number(12) as usize } else { run };
                for square in left.by_ref().take(run) {
                    if is_wanted {
                        *square = wanted;
                    }
                }
                is_wanted = !is_wanted;
            }
        }
        // The first run turns it.
        let mut is_changed = squares.contains(&Square::Partly) && !bits.flag();
        let mut run = 0;
        let mut squares = squares.into_iter();
        for grid in &mut self.grids {
            for (blocks, square) in grid.squares.iter().zip(squares.by_ref()) {
                for &block in blocks {
                    if square == Square::Partly {
                        if run == 0 {
                            is_changed = !is_changed;
                            run = books().block_runs.read(bits)? + 1;
                        }
                        run -= 1;
                    }
                    if square == Square::Changed || square == Square::Partly && is_changed {
                        grid.blocks[block].kind = Some(Kind::Still);
                    }
                }
            }
        }
        Some(())
    }

    /// Reads the kind of each macroblock, and then their motions.
    fn read_motions(&mut self, bits: &mut Bits) -> Option<()> {
        const APART: usize = 7;
        let [light, blue, red] = &mut self.grids;
        let (columns, rows) = (blue.columns, blue.rows);
        let order = match bits.number(3) as usize {
            0 => {
                let mut order = [Kind::Still; 8];
                for kind in Kind::ALL {
                    order[bits.number(3) as usize] = kind;
                }
                Some(order)
            }
            APART => None,
            order => Some(Kind::ORDERS[order - 1]),
        };
        // Each square of light has 2 by 2 macroblocks, along the same path.
        let squares = (0..rows.div_ceil(2)).flat_map(|y| (0..columns.div_ceil(2)).map(move |x| (x, y)));
        let all = squares.flat_map(|(x, y)| PATH_OF_FOUR.map(|(right, up)| (x * 2 + right, y * 2 + up)));
        let all: Vec<(usize, usize)> = all.filter(|&(x, y)| x < columns && y < rows).collect();
        let lights =
            |(x, y)| [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(right, up)| (y * 2 + up) * columns * 2 + x * 2 + right);
        let mut kinds = Vec::with_capacity(all.len());
        for &place in &all {
            let is_written = lights(place).iter().any(|&block| light.blocks[block].kind.is_some());
            let kind = match order {
                _ if !is_written => Kind::Still,
                Some(order) => order[books().kinds.read(bits)?],
                None => Kind::ALL[bits.number(3) as usize],
            };
            kinds.push(kind);
        }
        let is_plain = bits.flag();
        // 0, 1, -1, 2, -2 and so on. The plain ones have two zeros first.
        let mut read = || -> Option<[i32; 2]> {
            let mut one = || {
                let number = if is_plain { bits.number(6) } else { books().motions.read(bits)? as i32 + 1 };
                Some(if number & 1 == 0 { number >> 1 } else { -(number >> 1) })
            };
            Some([one()?, one()?])
        };
        let (mut last, mut before) = ([0; 2], [0; 2]);
        for (&place, kind) in all.iter().zip(kinds) {
            let mut motions = [[0; 2]; 4];
            match kind {
                Kind::Still | Kind::Whole | Kind::Golden => {}
                Kind::GoldenMoved => motions = [read()?; 4],
                Kind::Moved => {
                    motions = [read()?; 4];
                    (before, last) = (last, motions[0]);
                }
                Kind::MovedAsLast => motions = [last; 4],
                Kind::MovedAsBefore => {
                    motions = [before; 4];
                    (before, last) = (last, before);
                }
                Kind::FourMotions => {
                    before = last;
                    for (motion, block) in motions.iter_mut().zip(lights(place)) {
                        if light.blocks[block].kind.is_some() {
                            *motion = read()?;
                            last = *motion;
                        }
                    }
                }
            }
            for (motion, block) in motions.into_iter().zip(lights(place)) {
                light.blocks[block].set(kind, motion);
            }
            // The colors have half the points: halves of a point become quarters, which count as a half.
            let motion = [0, 1].map(|side| {
                let sum: i32 = motions.iter().map(|motion| motion[side]).sum();
                let middle = if sum > 0 { (sum + 2) >> 2 } else { (sum + 1) >> 2 };
                middle >> 1 | middle & 1
            });
            for grid in [&mut *blue, &mut *red] {
                grid.blocks[place.1 * columns + place.0].set(kind, motion);
            }
        }
        Some(())
    }

    /// Reads the levels of the blocks that change: the first one of every block, then the second one, and so on.
    fn read_levels(&mut self, bits: &mut Bits) -> Option<()> {
        // The blocks that are still waiting for levels.
        let mut waiting = self.grids.each_ref().map(|grid| {
            let blocks = grid.squares.iter().flatten().copied();
            blocks.filter(|&block| grid.blocks[block].kind.is_some()).collect::<Vec<_>>()
        });
        // How many of the next blocks have no more levels.
        let mut ended = 0;
        let mut chosen = [0; 2];
        for level in 0..64 {
            if level <= 1 {
                chosen = [0; 2].map(|_: usize| bits.number(4) as usize);
            }
            let group = match level {
                0 => 0,
                1..=5 => 1,
                6..=14 => 2,
                15..=27 => 3,
                _ => 4,
            };
            for (kind, (grid, waiting)) in self.grids.iter_mut().zip(&mut waiting).enumerate() {
                let codes = &books().levels[group * 16 + chosen[kind.min(1)]];
                let mut is_damaged = false;
                waiting.retain(|&index| {
                    let block = &mut grid.blocks[index];
                    if block.count > level || is_damaged {
                        return true;
                    }
                    if ended == 0 {
                        match codes.read(bits).map(|symbol| read_token(bits, symbol)) {
                            Some(Token::End(count)) => ended = count,
                            Some(Token::Level { zeros, value }) => {
                                if let Some(&place) = ORDER.get(level + zeros) {
                                    grid.levels[index][place] = value;
                                }
                                block.count = level + zeros + 1;
                                return true;
                            }
                            None => {
                                is_damaged = true;
                                return true;
                            }
                        }
                    }
                    ended -= 1;
                    false
                });
                if is_damaged {
                    return None;
                }
            }
        }
        Some(())
    }
}

/// The macroblocks of a square of light, in the order of the file.
const PATH_OF_FOUR: [(usize, usize); 4] = [(0, 0), (0, 1), (1, 1), (1, 0)];

enum Token {
    /// This block and the next ones have no more levels: how many of them, together.
    End(usize),
    Level {
        /// Levels before it that are zero.
        zeros: usize,
        value: i16,
    },
}

fn read_token(bits: &mut Bits, symbol: usize) -> Token {
    let level = |zeros: i32, value: i32| Token::Level { zeros: zeros as usize, value: value as i16 };
    /// A bit that says if it is negative, and then so many bits to add to it.
    fn signed(bits: &mut Bits, first: i32, more: u32) -> i32 {
        let is_negative = bits.flag();
        let value = first + bits.number(more);
        if is_negative { -value } else { value }
    }
    match symbol {
        0..=2 => Token::End(symbol + 1),
        3 => Token::End(4 + bits.number(2) as usize),
        4 => Token::End(8 + bits.number(3) as usize),
        5 => Token::End(16 + bits.number(4) as usize),
        6 => match bits.number(12) as usize {
            0 => Token::End(usize::MAX),
            count => Token::End(count),
        },
        7 => level(bits.number(3), 0),
        8 => level(bits.number(6), 0),
        9 => level(0, 1),
        10 => level(0, -1),
        11 => level(0, 2),
        12 => level(0, -2),
        13..=16 => level(0, signed(bits, symbol as i32 - 10, 0)),
        17 => level(0, signed(bits, 7, 1)),
        18 => level(0, signed(bits, 9, 2)),
        19 => level(0, signed(bits, 13, 3)),
        20 => level(0, signed(bits, 21, 4)),
        21 => level(0, signed(bits, 37, 5)),
        22 => level(0, signed(bits, 69, 9)),
        23..=27 => level(symbol as i32 - 22, signed(bits, 1, 0)),
        28 | 29 => {
            let value = signed(bits, 1, 0);
            level(if symbol == 28 { 6 + bits.number(2) } else { 10 + bits.number(3) }, value)
        }
        _ => {
            let value = signed(bits, 2, 1);
            level(if symbol == 30 { 1 } else { 2 + bits.number(1) }, value)
        }
    }
}

/// The scales of the levels of a block with this quality. `changes` is 1 for one that changes another, or 0.
fn scale(scales: &[i32; 64], quality: usize, changes: usize) -> [i32; 64] {
    let mut place = 0;
    scales.map(|scale| {
        let is_first = place == 0;
        place += 1;
        let by = if is_first { tables::FIRST_SCALE[quality] } else { tables::OTHER_SCALE[quality] };
        (by * scale / 100 * 4).clamp(8 << (changes + usize::from(is_first)), 4096)
    })
}

impl Block {
    fn set(&mut self, kind: Kind, motion: [i32; 2]) {
        if self.kind.is_some() {
            self.kind = Some(kind);
        }
        self.motion = motion;
    }
}

impl Grid {
    /// The first level of a block is written as the difference from what its neighbors tell.
    fn add_first_levels(&mut self) {
        // The last one of each source, for the blocks without neighbors.
        let mut last = [0i16; 3];
        for index in 0..self.blocks.len() {
            let Some(kind) = self.blocks[index].kind else { continue };
            let (x, y) = (index % self.columns, index / self.columns);
            // Only the ones that change the same frame.
            let neighbor = |is_there: bool, back: usize| {
                let place = is_there.then(|| index - back)?;
                let is_like = self.blocks[place].kind?.source() == kind.source();
                is_like.then(|| i32::from(self.levels[place][0]))
            };
            let left = neighbor(x > 0, 1);
            let below = neighbor(y > 0, self.columns);
            let below_left = neighbor(x > 0 && y > 0, self.columns + 1);
            let below_right = neighbor(x + 1 < self.columns && y > 0, self.columns.saturating_sub(1));
            let told = match (below_left, below, below_right, left) {
                (None, None, None, None) => i32::from(last[kind.source()]),
                (Some(corner), Some(below), _, Some(left)) => {
                    let told = (116 * (below + left) - 104 * corner) / 128;
                    [below, left, corner].into_iter().find(|near| (told - near).abs() > 128).unwrap_or(told)
                }
                (_, _, Some(right), Some(left)) => (53 * right + 75 * left) / 128,
                (None, Some(below), None, Some(left)) => (below + left) * 64 / 128,
                (Some(left), Some(below), Some(right), None) => (24 * (left + right) + 80 * below) / 128,
                (_, Some(below), _, None) => below,
                (Some(left), None, Some(right), None) => (left + right) * 64 / 128,
                (_, None, None, Some(only)) | (None, None, Some(only), None) | (Some(only), None, None, None) => only,
            };
            let level = &mut self.levels[index][0];
            *level = level.wrapping_add(told as i16);
            last[kind.source()] = *level;
        }
    }

    /// Makes all the blocks of the next frame.
    fn draw(&self, next: &mut Points, last: &Points, golden: &Points, scales: &[[i32; 64]; 2]) {
        let width = next.width;
        for (index, (block, levels)) in self.blocks.iter().zip(&self.levels).enumerate() {
            let (x, y) = (index % self.columns * 8, index / self.columns * 8);
            let source = if block.kind.is_some_and(|kind| kind.source() == 2) { golden } else { last };
            let mut points = [[0; 8]; 8];
            if block.kind != Some(Kind::Whole) {
                let motion = if block.kind.is_some() { block.motion } else { [0; 2] };
                points = moved(source, (x, y), motion);
            }
            if block.kind == Some(Kind::Whole) {
                let added = transform(levels, &scales[0], 128);
                points = added.map(|row| row.map(to_level));
            } else if block.kind.is_some() {
                let added = if block.count == 0 {
                    // Only what the neighbors tell.
                    [[(i32::from(levels[0]) * scales[1][0] + 15) >> 5; 8]; 8]
                } else {
                    transform(levels, &scales[1], 0)
                };
                for (point, added) in points.iter_mut().flatten().zip(added.iter().flatten()) {
                    *point = to_level(i32::from(*point) + added);
                }
            }
            for (row, points) in points.iter().enumerate() {
                next.levels[(y + row) * width + x..][..8].copy_from_slice(points);
            }
        }
    }

    /// Makes the edges of the blocks that changed smooth. The order matters: some points change twice.
    fn smooth(&self, points: &mut Points, limit: i32) {
        let width = points.width;
        let is_same = |index: usize| self.blocks[index].kind.is_none();
        for index in (0..self.blocks.len()).filter(|&index| !is_same(index)) {
            let (x, y) = (index % self.columns, index / self.columns);
            let start = y * 8 * width + x * 8;
            // From each edge, the next point across it, and the next one along it.
            if x > 0 {
                smooth_edge(points, start, (1, width), limit);
            }
            if y > 0 {
                smooth_edge(points, start, (width, 1), limit);
            }
            // The next block does it, when it changed too.
            if x + 1 < self.columns && is_same(index + 1) {
                smooth_edge(points, start + 8, (1, width), limit);
            }
            if y + 1 < self.rows && is_same(index + self.columns) {
                smooth_edge(points, start + 8 * width, (width, 1), limit);
            }
        }
    }
}

fn smooth_edge(points: &mut Points, start: usize, (across, along): (usize, usize), limit: i32) {
    for place in (0..8).map(|number| start + number * along) {
        let at = |place: usize| i32::from(points.levels[place]);
        let (before, after) = (at(place - across), at(place));
        let change = (at(place - 2 * across) - at(place + across) + (after - before) * 3 + 4) >> 3;
        // Small differences go away; large ones are part of the picture.
        let change = change.signum() * change.abs().min((2 * limit - change.abs()).max(0));
        points.levels[place - across] = to_level(before + change);
        points.levels[place] = to_level(after - change);
    }
}

/// A block of another frame, from a place that may be between points and out of the frame.
fn moved(source: &Points, (x, y): (usize, usize), [right, up]: [i32; 2]) -> [[u8; 8]; 8] {
    let (width, height) = (source.width, source.levels.len() / source.width);
    let (left, bottom) = (x as i32 + (right >> 1), y as i32 + (up >> 1));
    // One more in each direction, for the halves.
    let columns: [usize; 9] = std::array::from_fn(|x| (left + x as i32).clamp(0, width as i32 - 1) as usize);
    let square: [[u8; 9]; 9] = std::array::from_fn(|y| {
        let row = &source.levels[(bottom + y as i32).clamp(0, height as i32 - 1) as usize * width..][..width];
        match usize::try_from(left).ok().and_then(|left| row.get(left..left + 9)) {
            Some(points) => std::array::from_fn(|x| points[x]),
            None => columns.map(|x| row[x]),
        }
    });
    // The two points of which each one is the middle: in both directions, the ones along the motion.
    let (first, second) = match (right & 1, up & 1) {
        (0, 0) => ((0, 0), (0, 0)),
        (_, 0) => ((0, 0), (1, 0)),
        (0, _) => ((0, 0), (0, 1)),
        _ if (right ^ up) >= 0 => ((0, 0), (1, 1)),
        _ => ((1, 0), (0, 1)),
    };
    std::array::from_fn(|y| {
        std::array::from_fn(|x| {
            let at = |(right, up): (usize, usize)| u16::from(square[y + up][x + right]);
            ((at(first) + at(second)) >> 1) as u8
        })
    })
}

/// The points that the levels make, with `middle` added to all of them.
fn transform(levels: &[i16; 64], scales: &[i32; 64], middle: i32) -> [[i32; 8]; 8] {
    let mut half = [[0; 8]; 8];
    for ((half, levels), scales) in half.iter_mut().zip(levels.as_chunks::<8>().0).zip(scales.as_chunks::<8>().0) {
        if levels.iter().any(|&level| level != 0) {
            let row = std::array::from_fn(|x| i32::from((i32::from(levels[x]) * scales[x]) as i16));
            *half = waves(row, 0).map(|level| i32::from(level as i16));
        }
    }
    let mut points = [[0; 8]; 8];
    for x in 0..8 {
        // Rounds, as 16 is one.
        let column = waves(half.map(|row| row[x]), 8 + 16 * middle);
        for (row, level) in points.iter_mut().zip(column) {
            row[x] = level >> 4;
        }
    }
    points
}

/// The transform in one direction: from how much there is of eight waves, to eight points.
fn waves(from: [i32; 8], added: i32) -> [i32; 8] {
    /// The cosines of the parts of a quarter of a turn, from one to seven eighths of it, in parts of 65536.
    const COSINES: [i32; 8] = [0, 64277, 60547, 54491, 46341, 36410, 25080, 12785];
    let by = |part: usize, level: i32| COSINES[part].wrapping_mul(level) >> 16;
    let a = by(1, from[1]) + by(7, from[7]);
    let b = by(7, from[1]) - by(1, from[7]);
    let c = by(3, from[3]) + by(5, from[5]);
    let d = by(3, from[5]) - by(5, from[3]);
    let (less, other) = (by(4, a - c), by(4, b - d));
    let (more, rest) = (a + c, b + d);
    let e = by(4, from[0] + from[4]) + added;
    let f = by(4, from[0] - from[4]) + added;
    let g = by(2, from[2]) + by(6, from[6]);
    let h = by(6, from[2]) - by(2, from[6]);
    let (outer, inner) = (e + g, e - g);
    let (up, down) = (f + less, f - less);
    let (high, low) = (other + h, other - h);
    [outer + more, up + high, up - high, inner + rest, inner - rest, down + low, down - low, outer - more]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes numbers of so many bits, and symbols of tables.
    #[derive(Default)]
    struct Writer(Vec<bool>);

    impl Writer {
        fn number(&mut self, number: u32, count: u32) -> &mut Self {
            self.0.extend((0..count).rev().map(|bit| number >> bit & 1 != 0));
            self
        }

        fn symbol(&mut self, table: &[(u8, u8)], wanted: u8) -> &mut Self {
            let mut code = 0u32;
            for &(symbol, length) in table {
                if symbol == wanted {
                    return self.number(code >> (32 - length), length.into());
                }
                code += 1 << (32 - length);
            }
            panic!("no symbol {wanted}");
        }

        fn bytes(&self) -> Vec<u8> {
            let byte = |bits: &[bool]| (0..8).fold(0, |byte, bit| byte << 1 | u8::from(bits.get(bit) == Some(&true)));
            self.0.chunks(8).map(byte).collect()
        }

        /// The end of the levels of all the blocks: the longest run, which has no number.
        fn end(&mut self, table: usize) -> &mut Self {
            self.symbol(&tables::LEVELS[table], 6).number(0, 12)
        }
    }

    const QUALITY: u32 = 63;

    /// 16 by 16 points, with the light a little stronger than the middle, and no color.
    fn whole() -> Vec<u8> {
        let mut writer = Writer::default();
        // Whole, version 1.
        writer.number(QUALITY, 8).number(0, 8).number(1, 5).number(0, 3);
        // 2, and the other blocks are as their neighbors.
        writer.number(0, 8).symbol(&tables::LEVELS[0], 11).end(0).number(0, 8).bytes()
    }

    /// The same, where the first block of light becomes stronger.
    fn changed() -> Vec<u8> {
        let mut writer = Writer::default();
        writer.number(0x80 | QUALITY, 8);
        // The square of light changes partly: a run of one, and then one of two that do not.
        writer.number(1, 1).number(0b0, 1).number(0b100, 3);
        // The other two do not change at all.
        writer.number(0, 1).number(0b100, 3);
        // One block changes, and the other three do not.
        writer.number(1, 1).number(0b00, 2).number(0b100, 3);
        // The kind of the macroblock, by the fifth order, and plain motions.
        writer.number(5, 3).number(0, 1).number(1, 1);
        writer.number(0, 8).symbol(&tables::LEVELS[0], 11).number(0, 8).end(16).bytes()
    }

    #[test]
    fn frames_change_the_ones_before() {
        let mut decoder = Decoder::new(16, 16).unwrap();
        decoder.decode(&whole());
        // 2 by 16, and its transform: 32 eighths, with the middle.
        assert_eq!(decoder.last.each_ref().map(|plane| plane.levels[0]), [129, 128, 128]);
        assert!(decoder.last[0].levels.iter().all(|&level| level == 129), "{:?}", decoder.last[0].levels);
        decoder.decode(&[]);
        assert_eq!(decoder.last[0].levels[0], 129, "the same one again");
        decoder.decode(&changed());
        let light = &decoder.last[0].levels;
        assert_eq!([light[0], light[7 * 16 + 7], light[8], light[8 * 16]], [131, 131, 129, 129]);
        // Rows are from the bottom.
        let points = decoder.points();
        assert!(points[15 * 16][0] > points[0][0]);
        assert!(Decoder::new(16, 20).is_none());
    }

    #[test]
    fn damaged_frames_never_panic() {
        let mut decoder = Decoder::new(48, 32).unwrap();
        let mut random = 1u32;
        for frame in 0..400 {
            let mut data = if frame % 8 == 0 { whole() } else { vec![0x80 | (frame % 64) as u8] };
            data.extend((0..200).map(|_| {
                random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (random >> 16) as u8
            }));
            decoder.decode(&data);
        }
    }
}
