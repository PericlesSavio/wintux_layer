//! A band of a plane: its tiles, their squares and the blocks of these.

use std::sync::Arc;

use super::bits::{Bits, Book, signed};
use super::changes::{Block, Transform};
use super::tables::{LARGE_STEPS, MEANINGS, Meanings, ORDERS, SMALL_STEPS, STEPS};
use super::{BLOCKS, Choices, Damaged, Kind, read_named_book, skip_if_set};

/// The largest square. The rows of a band are longer when it is needed for the last one.
const LARGEST: usize = 16;

/// Which of the three frames of each band is made now, and the last two that others are made from.
#[derive(Clone, Copy)]
pub struct Frames {
    pub made: usize,
    pub last: usize,
    pub before: usize,
}

impl Frames {
    /// Before a new frame, keeps the one that was just made, if others need it.
    pub const fn turn(&mut self, last: Kind, now: Kind) {
        if last.is_kept() {
            let Self { made, last, before } = *self;
            // The one that is between two needs both.
            *self = if now.is_kept() {
                Self { made: last, last: made, before }
            } else {
                Self { made: before, last: made, before: last }
            };
        }
    }
}

pub struct Band {
    plane: u32,
    number: u32,
    /// The points of a row, which may be more than the ones that are shown.
    width: usize,
    /// The points of a side of its squares.
    square: usize,
    frames: [Vec<i16>; 3],
    tiles: Vec<Tile>,
    settings: Option<Settings>,
}

struct Tile {
    x: usize,
    y: usize,
    width: usize,
    squares: Vec<Square>,
}

#[derive(Clone, Copy, Default)]
struct Square {
    source: Source,
    /// One bit for each block that has numbers.
    blocks: u32,
    /// How much its steps are from the ones of the band.
    steps: i8,
    /// From where it comes in the last frame, or in the only one there is, and in the other one. In points or in halves
    /// of them.
    motion: [i8; 2],
    other: [i8; 2],
}

/// What a square changes.
#[derive(Clone, Copy, Default, PartialEq)]
enum Source {
    #[default]
    Nothing,
    One,
    Other,
    Both,
}

/// What the header of a band says, which the next one may take from it.
#[derive(Clone)]
struct Settings {
    has_halves: bool,
    takes_motion: bool,
    takes_steps: bool,
    steps: i32,
    transform: Transform,
    order: &'static [u8],
    table: usize,
    codes: Arc<Book>,
    meanings: Meanings,
}

/// The bands of a frame: one or four of the light, and one of each color.
pub fn all([width, height]: [usize; 2], tiles: [usize; 2], is_cut: bool) -> Result<Vec<Band>, Damaged> {
    if [width, height].iter().chain(&tiles).any(|&side| side == 0) || is_cut && tiles.iter().any(|side| side % 2 != 0) {
        return Err(Damaged);
    }
    let part = if is_cut { 2 } else { 1 };
    let light = [width, height].map(|side| side.div_ceil(part));
    let colors = [width, height].map(|side| side.div_ceil(4));
    let square = LARGEST / part;
    let count = if is_cut { 4 } else { 1 };
    let mut bands: Vec<Band> =
        (0..count).map(|number| Band::new(0, number, light, tiles.map(|side| side / part), square)).collect();
    bands.extend([1, 2].map(|plane| Band::new(plane, 0, colors, tiles.map(|side| side.div_ceil(4)), 4)));
    // The squares of a band may repeat what the ones of the first band say.
    let same = |band: &Band| {
        let counts = band.tiles.iter().map(|tile| tile.squares.len());
        counts.eq(bands[0].tiles.iter().map(|tile| tile.squares.len()))
    };
    if bands.iter().all(same) { Ok(bands) } else { Err(Damaged) }
}

impl Band {
    fn new(plane: u32, number: u32, size: [usize; 2], tile: [usize; 2], square: usize) -> Self {
        let [width, height] = size.map(|side| side.next_multiple_of(if plane == 0 { LARGEST } else { 8 }));
        let mut tiles = Vec::new();
        for y in (0..size[1]).step_by(tile[1]) {
            for x in (0..size[0]).step_by(tile[0]) {
                let (width, height) = (tile[0].min(size[0] - x), tile[1].min(size[1] - y));
                let count = width.div_ceil(square) * height.div_ceil(square);
                tiles.push(Tile { x, y, width, squares: vec![Square::default(); count] });
            }
        }
        let frames = std::array::from_fn(|_| vec![0; width * height]);
        Self { plane, number, width, square, frames, tiles, settings: None }
    }

    pub fn row(&self, frame: usize, y: usize) -> &[i16] {
        &self.frames[frame][y * self.width..][..self.width]
    }

    /// Reads its part of a frame. `first` is the first band of the light, when this is another one.
    pub fn read(
        &mut self,
        bits: &mut Bits<'_>,
        choices: &Choices,
        frames: Frames,
        first: Option<&Self>,
    ) -> Result<(), Damaged> {
        let settings = self.read_header(bits, choices)?;
        let mut made = std::mem::take(&mut self.frames[frames.made]);
        let [last, before] = [frames.last, frames.before].map(|frame| &self.frames[frame][..]);
        // The one that is between two comes first from the older one.
        let sources = if choices.kind == Kind::Between { [before, last] } else { [last, before] };
        let mut maker = Maker {
            settings: &settings,
            width: self.width,
            square: self.square,
            is_first: first.is_none(),
            scale: first.map_or(0, |first| first.square.ilog2() - self.square.ilog2()),
            sources,
            made: &mut made,
        };
        let firsts = first.map(|first| &first.tiles);
        let mut start = bits.at;
        let mut read = || {
            for (index, tile) in self.tiles.iter_mut().enumerate() {
                let first = firsts.map(|tiles| &tiles[index].squares[..]);
                if bits.is_set()? {
                    maker.copy(tile, first)?;
                    continue;
                }
                let size = tile_size(bits)?;
                maker.read_squares(bits, choices, tile, first)?;
                maker.read_blocks(bits, tile)?;
                if (bits.at - start) / 8 != size {
                    return Err(Damaged);
                }
                start += size * 8;
            }
            Ok(())
        };
        let result = read();
        bits.align();
        self.frames[frames.made] = made;
        self.settings = Some(settings);
        result
    }

    fn read_header(&self, bits: &mut Bits<'_>, choices: &Choices) -> Result<Settings, Damaged> {
        let is_this = bits.number(2)? == self.plane && bits.number(4)? == self.number;
        let is_empty = bits.is_set()?;
        if !is_this || is_empty {
            return Err(Damaged);
        }
        // The size of the header.
        skip_if_set(bits, 16)?;
        let has_halves = match bits.number(2)? {
            0 => false,
            1 => true,
            _ => return Err(Damaged),
        };
        // The sum of the band.
        skip_if_set(bits, 16)?;
        let (square, block) = match bits.number(2)? {
            0 => (16, 8),
            1 => (8, 8),
            2 => (4, 4),
            _ => return Err(Damaged),
        };
        let (takes_motion, takes_steps) = (bits.is_set()?, bits.is_set()?);
        let steps = bits.number(5)?.cast_signed();
        let is_as_last = bits.is_set()?;
        let (transform, order, table) = if is_as_last && choices.kind != Kind::Whole {
            self.settings.as_ref().map(|last| (last.transform, last.order, last.table)).ok_or(Damaged)?
        } else {
            let transform = Transform::from_number(bits.number(5)?).ok_or(Damaged)?;
            let order = *ORDERS.get(bits.number(4)? as usize).ok_or(Damaged)?;
            (transform, order, usize::from(*STEPS.get(bits.number(5)? as usize).ok_or(Damaged)?))
        };
        let is_of_size = transform.size == block && order.len() == block * block;
        if square != self.square || !is_of_size || block == 4 && table >= SMALL_STEPS[0].len() {
            return Err(Damaged);
        }
        let codes = if bits.is_set()? { read_named_book(bits, BLOCKS)? } else { choices.blocks.clone() };
        let mut meanings = MEANINGS[if bits.is_set()? { bits.number(3)? as usize } else { 8 }].clone();
        if bits.is_set()? {
            const MOST: u32 = 61;
            let count = bits.number(8)?;
            if count > MOST {
                return Err(Damaged);
            }
            for _ in 0..count {
                meanings.swap(bits.number(8)?.to_le_bytes()[0], bits.number(8)?.to_le_bytes()[0]);
            }
        }
        bits.align();
        Ok(Settings { has_halves, takes_motion, takes_steps, steps, transform, order, table, codes, meanings })
    }
}

impl Meanings {
    fn swap(&mut self, a: u8, b: u8) {
        self.steps.swap(a.into(), b.into());
        self.values.swap(a.into(), b.into());
        for special in [&mut self.end, &mut self.full] {
            if *special == a {
                *special = b;
            } else if *special == b {
                *special = a;
            }
        }
    }
}

/// How many bytes a tile has, with this number.
fn tile_size(bits: &mut Bits<'_>) -> Result<usize, Damaged> {
    const LONG: u32 = 255;
    let mut size = if bits.is_set()? { bits.number(8)? } else { 0 };
    if size == LONG {
        size = bits.number(24)?;
    }
    bits.align();
    if size == 0 { Err(Damaged) } else { Ok(size as usize) }
}

/// Makes the points of a band.
struct Maker<'a> {
    settings: &'a Settings,
    width: usize,
    square: usize,
    /// Whether it is the first band of the light.
    is_first: bool,
    /// How many times the motions of the first band are halved to be the ones of this one.
    scale: u32,
    /// The frames that the squares of one source and of the other one come from.
    sources: [&'a [i16]; 2],
    made: &'a mut [i16],
}

/// A place in a frame, and whether it is half a point after it, to the right and down.
#[derive(Clone, Copy)]
struct Place {
    at: usize,
    halves: [bool; 2],
}

impl Maker<'_> {
    /// Reads what the squares of a tile are. `first` are the same squares in the first band.
    fn read_squares(
        &self,
        bits: &mut Bits<'_>,
        choices: &Choices,
        tile: &mut Tile,
        first: Option<&[Square]>,
    ) -> Result<(), Damaged> {
        let settings = self.settings;
        let count = if self.square == settings.transform.size { 1 } else { 4 };
        let is_whole = matches!(choices.kind, Kind::Whole | Kind::Alone);
        let says_steps = self.is_first && choices.has_steps;
        let byte = |number: i32| number.to_le_bytes()[0].cast_signed();
        let mut motion = [0_i32; 2];
        for (index, square) in tile.squares.iter_mut().enumerate() {
            let first = first.map(|squares| squares[index]);
            let mut moves = |bits: &mut Bits<'_>| {
                for side in [1, 0] {
                    motion[side] += bits.signed(&choices.squares)?;
                }
                Ok(motion.map(byte))
            };
            *square = Square::default();
            if bits.is_set()? {
                if choices.kind == Kind::Whole {
                    return Err(Damaged);
                }
                square.source = Source::One;
                if says_steps {
                    square.steps = byte(bits.signed(&choices.squares)?);
                }
                if let Some(first) = first.filter(|_| settings.takes_motion) {
                    square.motion = self.scaled(first.motion);
                }
                continue;
            }
            square.source = if settings.takes_motion {
                first.ok_or(Damaged)?.source
            } else if is_whole {
                Source::Nothing
            } else {
                let size = if choices.kind == Kind::Between { 2 } else { 1 };
                [Source::Nothing, Source::One, Source::Other, Source::Both][bits.number(size)? as usize]
            };
            square.blocks = bits.number(count)?;
            if settings.takes_steps {
                square.steps = first.map_or(0, |first| first.steps);
            } else if square.blocks != 0 || says_steps {
                square.steps = byte(bits.signed(&choices.squares)?);
            }
            if square.source == Source::Nothing {
                continue;
            }
            if let Some(first) = first.filter(|_| settings.takes_motion) {
                square.motion = self.scaled(first.motion);
            } else {
                square.motion = moves(bits)?;
                if square.source == Source::Both {
                    square.other = moves(bits)?.map(i8::wrapping_neg);
                }
            }
            if square.source == Source::Other {
                square.other = square.motion.map(i8::wrapping_neg);
                square.motion = [0; 2];
            }
        }
        bits.align();
        Ok(())
    }

    /// The motion of a square of the first band, in the size of this one.
    fn scaled(&self, motion: [i8; 2]) -> [i8; 2] {
        if self.scale == 0 {
            return motion;
        }
        motion.map(|side| {
            let side = i32::from(side);
            ((side + i32::from(side > 0) + self.scale.cast_signed() - 1) >> self.scale).to_le_bytes()[0].cast_signed()
        })
    }

    /// Reads the blocks of a tile and makes its points.
    fn read_blocks(&mut self, bits: &mut Bits<'_>, tile: &Tile) -> Result<(), Damaged> {
        let settings = self.settings;
        let transform = settings.transform;
        let mut last_first = 0;
        for (index, square) in tile.squares.iter().enumerate() {
            let place = self.place(tile, index);
            let sources = self.find(place, square)?;
            let steps = (settings.steps + i32::from(square.steps)).clamp(0, 31).cast_unsigned();
            for (block, at) in self.blocks(place).enumerate() {
                let points = if square.blocks >> block & 1 != 0 {
                    let mut numbers = settings.numbers(bits, square.source != Source::Nothing, steps)?;
                    if square.source == Source::Nothing && transform.follows_last() {
                        last_first = limited(last_first + numbers[0]);
                        numbers[0] = last_first;
                    }
                    Some(transform.points(numbers))
                } else if square.source == Source::Nothing {
                    Some(transform.flat(last_first))
                } else {
                    None
                };
                self.put(at, place, sources, points.as_ref());
            }
        }
        bits.align();
        Ok(())
    }

    /// Makes a tile that has no data: a copy, with the motions of the first band if it takes them.
    fn copy(&mut self, tile: &mut Tile, first: Option<&[Square]>) -> Result<(), Damaged> {
        for (index, square) in tile.squares.iter_mut().enumerate() {
            (square.source, square.blocks) = (Source::One, 0);
            if self.is_first {
                (square.steps, square.motion) = (self.settings.steps.to_le_bytes()[0].cast_signed(), [0; 2]);
            }
            let Some(first) = first.map(|squares| squares[index]) else { continue };
            if self.settings.takes_steps {
                square.steps = first.steps;
            }
            if self.settings.takes_motion {
                square.motion = self.scaled(first.motion);
            }
        }
        for (index, square) in tile.squares.iter().enumerate() {
            let place = self.place(tile, index);
            let square = if self.settings.takes_motion { *square } else { Square { motion: [0; 2], ..*square } };
            let sources = self.find(place, &square)?;
            for at in self.blocks(place) {
                self.put(at, place, sources, None);
            }
        }
        Ok(())
    }

    /// Where a square of a tile starts.
    fn place(&self, tile: &Tile, index: usize) -> usize {
        let columns = tile.width.div_ceil(self.square);
        (tile.y + index / columns * self.square) * self.width + tile.x + index % columns * self.square
    }

    /// Where the blocks of a square start.
    fn blocks(&self, square: usize) -> impl Iterator<Item = usize> + use<> {
        let (size, width) = (self.settings.transform.size, self.width);
        let side = self.square / size;
        (0..side * side).map(move |block| square + block / side * size * width + block % side * size)
    }

    /// Where a square comes from, in each of the two frames. It must be whole there.
    fn find(&self, place: usize, square: &Square) -> Result<[Option<Place>; 2], Damaged> {
        let height = self.made.len() / self.width;
        let find = |motion: [i8; 2]| {
            let half = u32::from(self.settings.has_halves);
            let halves = motion.map(|side| self.settings.has_halves && side & 1 != 0);
            let side = |from: usize, side: usize, limit: usize| {
                let start = from.checked_add_signed(isize::from(motion[side] >> half))?;
                (start + self.square + usize::from(halves[side]) <= limit).then_some(start)
            };
            let x = side(place % self.width, 0, self.width).ok_or(Damaged)?;
            let y = side(place / self.width, 1, height).ok_or(Damaged)?;
            Ok(Some(Place { at: y * self.width + x, halves }))
        };
        Ok(match square.source {
            Source::Nothing => [None; 2],
            Source::One => [find(square.motion)?, None],
            Source::Other => [None, find(square.other)?],
            Source::Both => [find(square.motion)?, find(square.other)?],
        })
    }

    /// Makes a block at a place, with its changes to where its square, that starts at `square`, comes from.
    fn put(&mut self, at: usize, square: usize, sources: [Option<Place>; 2], changes: Option<&Block>) {
        let size = self.settings.transform.size;
        let mut points = [0; 64];
        for (place, source) in sources.iter().zip(self.sources) {
            if let Some(place) = place {
                add(&mut points[..size * size], source, place.at + at - square, place.halves, self.width);
            }
        }
        if sources.iter().all(Option::is_some) {
            points.iter_mut().for_each(|point| *point >>= 1);
        }
        if let Some(changes) = changes {
            points.iter_mut().zip(changes).for_each(|(point, change)| *point += change);
        }
        for (row, points) in points[..size * size].chunks_exact(size).enumerate() {
            for (to, &point) in self.made[at + row * self.width..][..size].iter_mut().zip(points) {
                *to = i16::try_from(limited(point)).unwrap_or(0);
            }
        }
    }
}

/// Adds a block of a frame to the points, from the middle of two or four of its points when it is at half of one.
fn add(points: &mut [i32], source: &[i16], at: usize, [right, down]: [bool; 2], width: usize) {
    let size = points.len().isqrt();
    for (row, points) in points.chunks_exact_mut(size).enumerate() {
        let start = at + row * width;
        let line = |start: usize| &source[start..start + size];
        match (right, down) {
            (false, false) => {
                for (point, &from) in points.iter_mut().zip(line(start)) {
                    *point += i32::from(from);
                }
            }
            (true, true) => {
                let above = line(start).iter().zip(line(start + 1));
                let below = line(start + width).iter().zip(line(start + width + 1));
                for (point, ((&a, &b), (&c, &d))) in points.iter_mut().zip(above.zip(below)) {
                    *point += (i32::from(a) + i32::from(b) + i32::from(c) + i32::from(d)) >> 2;
                }
            }
            _ => {
                let other = line(start + if right { 1 } else { width });
                for (point, (&a, &b)) in points.iter_mut().zip(line(start).iter().zip(other)) {
                    *point += (i32::from(a) + i32::from(b)) >> 1;
                }
            }
        }
    }
}

/// What no good film passes.
fn limited(number: i32) -> i32 {
    number.clamp(i16::MIN.into(), i16::MAX.into())
}

impl Settings {
    /// Reads the numbers of a block.
    fn numbers(&self, bits: &mut Bits<'_>, is_change: bool, steps: u32) -> Result<Block, Damaged> {
        let mut numbers = [0; 64];
        let kind = usize::from(is_change);
        let table: &[u16] =
            if self.transform.size == 8 { &LARGE_STEPS[kind][self.table] } else { &SMALL_STEPS[kind][self.table] };
        // The place after the last number.
        let mut next = 0;
        loop {
            let code = bits.code(&self.codes)?;
            if code == self.meanings.end {
                break;
            }
            let (step, value) = if code == self.meanings.full {
                let step = usize::from(bits.code(&self.codes)?) + 1;
                let low = i32::from(bits.code(&self.codes)?);
                (step, signed(i32::from(bits.code(&self.codes)?) << 6 | low))
            } else {
                (self.meanings.steps[usize::from(code)].into(), self.meanings.values[usize::from(code)].into())
            };
            next += step;
            let place = usize::from(*next.checked_sub(1).and_then(|last| self.order.get(last)).ok_or(Damaged)?);
            let by = ((u32::from(table[place]) * steps) >> 9).cast_signed();
            let more = if by > 1 { value * by + value.signum() * (((by ^ 1) - 1) >> 1) } else { value };
            numbers[place] = limited(more);
        }
        // An end alone is not a block.
        if next == 0 { Err(Damaged) } else { Ok(numbers) }
    }
}
