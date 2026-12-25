//! Intel Indeo 3, `IV31` and `IV32`: the codec of many videos from 1993 to 1998, which came with Windows.
//!
//! A frame has three planes: the light, and two of colors with a quarter of the points in each direction. A plane is
//! cut in two, again and again, until each cell is either a copy of a place of the last frame or a place, there or in
//! the row above, with changes. The changes come from books, two points at a time. There are two frames, and each new
//! one says which of them it replaces: the other is the last one.
//!
//! The decoder of FFmpeg showed how the parts fit together, and `tables` comes from it: see there.

mod tables;

use crate::bytes::u32_at;
use crate::cinepak::Color;
use crate::wmv9::motion::color;
use tables::{BOOKS, Book};

/// The sizes of points that the format allows.
const SIZES: [std::ops::RangeInclusive<usize>; 2] = [16..=640, 16..=480];
/// How many times a plane may be cut, one time inside the other.
const DEPTH: u32 = 20;

/// Data that breaks the rules of the format: the rest of the frame stays as it was.
struct Damaged;

struct Plane {
    width: usize,
    height: usize,
    /// Two frames, in levels up to 127, each with a row more before the first one.
    frames: [Vec<u8>; 2],
}

pub struct Decoder {
    width: usize,
    height: usize,
    planes: [Plane; 3],
    /// Which of the two frames is the last one.
    shown: usize,
}

/// A part of a plane, in squares of 4 by 4 points.
#[derive(Clone, Copy)]
struct Cell {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    /// Whether it was already said where it comes from, and what comes now are its changes.
    has_source: bool,
    /// How far down and to the right its place is in the last frame. Without it, it changes the row above.
    motion: Option<[i8; 2]>,
}

/// The plane as it comes in the file: the cuts, two bits each, and between them, from the next whole byte, the data of
/// the cells. The bits go on after that data, when the byte in which they were ends.
struct Reader<'a> {
    motions: &'a [[u8; 2]],
    data: &'a [u8],
    /// In bits.
    at: usize,
    /// Where the data of the next cell is, and how much of it there was since the byte of the bits, when there was.
    next: usize,
    passed: Option<usize>,
}

impl Reader<'_> {
    fn align(&mut self) {
        if self.at.is_multiple_of(8)
            && let Some(passed) = self.passed.take()
        {
            self.at += passed * 8;
        }
    }

    fn cut(&mut self) -> Result<u8, Damaged> {
        self.align();
        let byte = self.data.get(self.at / 8).ok_or(Damaged)?;
        let value = byte >> (6 - self.at % 8) & 3;
        self.at += 2;
        Ok(value)
    }

    /// Goes to the data of a cell.
    fn start(&mut self) {
        if self.passed.is_none() {
            self.next = self.at.div_ceil(8);
            self.passed = Some(0);
        }
    }

    fn byte(&mut self) -> Result<u8, Damaged> {
        let byte = *self.data.get(self.next).ok_or(Damaged)?;
        self.next += 1;
        self.passed = self.passed.map(|passed| passed + 1);
        Ok(byte)
    }
}

/// What a frame says for all its cells.
struct Choices<'a> {
    /// The frame that is made.
    frame: usize,
    first_book: usize,
    /// Pairs of books.
    pairs: &'a [u8],
}

/// How the changes of a cell are applied.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    /// Four points of each row.
    Plain,
    /// The same, of one row in two: the other is between its neighbors.
    HalfRows,
    /// Eight points of one row in two, in which each change is for two points.
    Large,
    /// Over the copy of the last frame, for two rows at a time: points as in `Plain` and as in `Large`.
    Over,
    OverLarge,
}

impl Decoder {
    /// `None` for a size that the format does not have.
    #[must_use]
    pub fn new(width: usize, height: usize) -> Option<Self> {
        if !SIZES[0].contains(&width)
            || !SIZES[1].contains(&height)
            || !width.is_multiple_of(4)
            || !height.is_multiple_of(4)
        {
            return None;
        }
        let plane = |width: usize, height: usize| {
            let mut frame = vec![0; width * (height + 1)];
            frame[..width].fill(64);
            Plane { width, height, frames: [frame.clone(), frame] }
        };
        let colors = || plane((width / 4).next_multiple_of(4), (height / 4).next_multiple_of(4));
        Some(Self { width, height, planes: [plane(width, height), colors(), colors()], shown: 0 })
    }

    /// Decodes a frame. An empty one, or one of another size, changes nothing.
    pub fn decode(&mut self, data: &[u8]) {
        // The one that is damaged shows what it could make.
        let _ = self.read(data);
    }

    fn read(&mut self, data: &[u8]) -> Result<(), Damaged> {
        const MARK: u32 = u32::from_be_bytes(*b"FRMH");
        const VERSION: u32 = 32;
        /// Levels of 8 bits, and motions of half a point, which no film has.
        const UNKNOWN: u32 = 0x32;
        const EMPTY: usize = 16;
        let number = |at: u32| u32_at(data, at).map_err(|_| Damaged);
        if number(0)? ^ number(4)? ^ number(12)? ^ MARK != number(8)? {
            return Err(Damaged);
        }
        let body = &data[16..];
        let (version, flags) = (number(16)? & 0xFFFF, number(16)? >> 16);
        let size = (number(20)? as usize).div_ceil(8);
        let sides = number(28)?;
        let is_same_size = sides as usize == self.height | self.width << 16;
        if version != VERSION || flags & UNKNOWN != 0 || size == EMPTY || !is_same_size {
            return Err(Damaged);
        }
        let body = &body[..size.min(body.len())];
        let choices = Choices {
            frame: (flags >> 9 & 1) as usize,
            first_book: number(24)? as usize & 0xFF,
            pairs: body.get(32..48).ok_or(Damaged)?,
        };
        // The light, then the two colors, which the file has in the other order.
        let starts = [number(32)? as usize, number(40)? as usize, number(36)? as usize];
        self.shown = choices.frame;
        for (plane, start) in self.planes.iter_mut().zip(starts) {
            let end = starts.into_iter().filter(|&other| other > start).min().unwrap_or(body.len());
            // A cut of the light is at most of 160 points, and one of the colors, of 40.
            let strip = if plane.width == self.width { 40 } else { 10 };
            plane.decode(body.get(start..end.min(body.len())).ok_or(Damaged)?, strip, &choices)?;
        }
        Ok(())
    }

    /// The last frame, from the top row.
    #[must_use]
    pub fn points(&self) -> Vec<Color> {
        let [light, blue, red] = &self.planes;
        let row = |plane: &Plane, y: usize| (y + 1) * plane.width;
        let mut points = Vec::with_capacity(self.width * self.height);
        for y in 0..self.height {
            let lights = &light.frames[self.shown][row(light, y)..][..self.width];
            let blues = &blue.frames[self.shown][row(blue, y / 4)..];
            let reds = &red.frames[self.shown][row(red, y / 4)..];
            points.extend(
                lights.iter().enumerate().map(|(x, &level)| color([level, blues[x / 4], reds[x / 4]].map(|it| it * 2))),
            );
        }
        points
    }
}

impl Plane {
    fn decode(&mut self, data: &[u8], strip: usize, choices: &Choices<'_>) -> Result<(), Damaged> {
        let count = u32_at(data, 0).map_err(|_| Damaged)? as usize;
        let motions = data.get(4..).and_then(|rest| rest.get(..count.checked_mul(2)?)).ok_or(Damaged)?;
        let data = &data[4 + motions.len()..];
        let mut reader = Reader { motions: motions.as_chunks().0, data, at: 0, next: 0, passed: None };
        let whole =
            Cell { x: 0, y: 0, width: self.width / 4, height: self.height / 4, has_source: false, motion: None };
        self.read_cell(&mut reader, whole, DEPTH, strip, choices)
    }

    /// Reads a cell until its end, with all the ones that are cut from it.
    fn read_cell(
        &mut self,
        reader: &mut Reader<'_>,
        mut cell: Cell,
        depth: u32,
        strip: usize,
        choices: &Choices<'_>,
    ) -> Result<(), Damaged> {
        const CUT_ROWS: u8 = 0;
        const CUT_COLUMNS: u8 = 1;
        const NO_DATA: u8 = 2;
        let depth = depth.checked_sub(1).ok_or(Damaged)?;
        let half = |size: usize| if size > 2 { (size + 2) / 4 * 2 } else { 1 };
        loop {
            match reader.cut()? {
                CUT_ROWS => {
                    let height = half(cell.height);
                    let first = Cell { height, ..cell };
                    cell.y += height;
                    cell.height = cell.height.checked_sub(height).filter(|&rest| rest > 0).ok_or(Damaged)?;
                    self.read_cell(reader, first, depth, strip, choices)?;
                }
                CUT_COLUMNS => {
                    let width = match cell.width {
                        width if width > strip * 2 => strip * 2,
                        width if width > strip => strip,
                        width => half(width),
                    };
                    let first = Cell { width, ..cell };
                    cell.x += width;
                    cell.width = cell.width.checked_sub(width).filter(|&rest| rest > 0).ok_or(Damaged)?;
                    self.read_cell(reader, first, depth, strip, choices)?;
                }
                NO_DATA if !cell.has_source => cell.has_source = true,
                NO_DATA => {
                    if reader.cut()? >= 2 {
                        return Err(Damaged);
                    }
                    return self.copy(cell, choices.frame);
                }
                _ if !cell.has_source => {
                    reader.start();
                    let motion = reader.motions.get(usize::from(reader.byte()?)).ok_or(Damaged)?;
                    cell.motion = Some(motion.map(u8::cast_signed));
                    cell.has_source = true;
                }
                _ => {
                    reader.start();
                    return self.change(reader, cell, choices);
                }
            }
        }
    }

    /// Where the first point of a cell is.
    fn place(&self, cell: Cell) -> usize {
        (cell.y * 4 + 1) * self.width + cell.x * 4
    }

    /// Where the points that a cell copies or changes are in the last frame.
    fn source(&self, cell: Cell, [down, right]: [i8; 2]) -> Result<usize, Damaged> {
        // The row before the first one can be used too.
        let y = (cell.y * 4 + 1).checked_add_signed(down.into()).ok_or(Damaged)?;
        let x = (cell.x * 4).checked_add_signed(right.into()).ok_or(Damaged)?;
        if y + cell.height * 4 > self.height + 1 || x + cell.width * 4 > self.width {
            return Err(Damaged);
        }
        Ok(y * self.width + x)
    }

    fn copy(&mut self, cell: Cell, frame: usize) -> Result<(), Damaged> {
        let from = self.source(cell, cell.motion.ok_or(Damaged)?)?;
        let to = self.place(cell);
        let [first, second] = &mut self.frames;
        let (into, last) = if frame == 0 { (first, second) } else { (second, first) };
        for row in (0..cell.height * 4).map(|row| row * self.width) {
            into[to + row..][..cell.width * 4].copy_from_slice(&last[from + row..][..cell.width * 4]);
        }
        Ok(())
    }

    /// Reads the changes of a cell.
    fn change(&mut self, reader: &mut Reader<'_>, cell: Cell, choices: &Choices<'_>) -> Result<(), Damaged> {
        let kind = reader.byte()?;
        let (mode, mut book) = (kind >> 4, usize::from(kind & 0xF));
        let is_moved = cell.motion.is_some();
        let way = match mode {
            0 | 1 => Way::Plain,
            3 | 4 if !is_moved => Way::HalfRows,
            10 if !is_moved => Way::Large,
            10 => Way::OverLarge,
            11 if is_moved => Way::Over,
            _ => return Err(Damaged),
        };
        let to = self.place(cell);
        let (source, from) = match cell.motion {
            None => (choices.frame, to - self.width),
            Some(motion) if way == Way::Plain => (choices.frame ^ 1, self.source(cell, motion)?),
            Some(_) => {
                self.copy(cell, choices.frame)?;
                (choices.frame, to)
            }
        };
        // Two books, for one row and for the next, or the same one for all.
        let books = if matches!(mode, 1 | 4) {
            let pair = usize::from(choices.pairs[book]);
            [pair & 0xF, pair >> 4].map(|book| book + choices.first_book)
        } else {
            book += choices.first_book;
            [book; 2]
        };
        let [Some(even), Some(odd)] = books.map(|book| BOOKS.get(book)) else { return Err(Damaged) };
        if book >= 8 && !matches!(way, Way::Over | Way::OverLarge) {
            for level in &mut self.frames[source][from..][..cell.width * 4] {
                *level = round(book % 8, *level);
            }
        }
        let books = Books { of_rows: [even, odd], swap: books.map(|book| book >= 16) };
        let mut work = Work { plane: self, frame: choices.frame, source, way, books };
        work.read(reader, cell, to, from)
    }
}

/// Moves a level to one that the changes of a book can be added to without leaving the scale.
fn round(book: usize, level: u8) -> u8 {
    const MORE: [i16; 8] = [1, 1, 2, -3, -3, 3, 4, 4];
    const THEN: [i16; 8] = [0, 1, 0, 4, 4, 1, 0, 1];
    let level = i16::from(level & 127);
    let rounded = match (book, level) {
        // The ones that would leave it, and two that the decoder of Intel has in this way.
        (0, 127) => 126,
        (1, 119 | 120) => 118,
        (2, 126 | 127) => 124,
        (6, 124..) => 120,
        (1, 7) | (4, 8) => 10,
        _ => {
            let step = [2, 3, 4, 5, 6, 7, 8, 9][book];
            (level + MORE[book]) / step * step + THEN[book]
        }
    };
    u8::try_from(rounded).unwrap_or(0)
}

struct Books {
    /// For the even rows of a block and for the odd ones.
    of_rows: [&'static Book; 2],
    /// Whether the two pairs of a byte come in the other order.
    swap: [bool; 2],
}

/// A cell whose changes are being applied.
struct Work<'a> {
    plane: &'a mut Plane,
    frame: usize,
    /// The frame with the points that are changed.
    source: usize,
    way: Way,
    books: Books,
}

impl Work<'_> {
    fn read(&mut self, reader: &mut Reader<'_>, cell: Cell, to: usize, from: usize) -> Result<(), Damaged> {
        let columns = if matches!(self.way, Way::Large | Way::OverLarge) { 2 } else { 1 };
        let rows = if self.way == Way::Plain { 1 } else { 2 };
        if !cell.width.is_multiple_of(columns) || !cell.height.is_multiple_of(rows) {
            return Err(Damaged);
        }
        let is_moved = cell.motion.is_some();
        // The next blocks that do not change, and whether they are left as they are in the frame.
        let (mut still, mut skips) = (0, false);
        for y in (0..cell.height).step_by(rows) {
            for x in (0..cell.width).step_by(columns) {
                let place = y * 4 * self.plane.width + x * 4;
                let (to, from) = (to + place, from + place);
                let is_first = y == 0;
                if still > 0 {
                    still -= 1;
                    if is_moved || !skips || self.way == Way::Large {
                        self.keep(to, from, 4, is_first);
                    }
                    continue;
                }
                let mut line = 0;
                while line < 4 {
                    let row = line * rows * self.plane.width;
                    let (to, from) = (to + row, from + row);
                    let is_top = is_first && line == 0;
                    let code = reader.byte()?;
                    let mut lines = 4 - line;
                    match code {
                        ..=0xF7 => {
                            let changes = self.changes(reader, code, line)?;
                            self.apply(to, from, changes, is_top, cell.y == 0);
                            lines = 1;
                        }
                        // The first two, three or four lines of the block do not change, and with the first code
                        // the next block does not either.
                        0xFC..=0xFF => {
                            if code == 0xFC {
                                (still, skips) = (1, false);
                            }
                            lines = (257 - usize::from(code.max(0xFD))).checked_sub(line).ok_or(Damaged)?;
                            if lines == 0 {
                                return Err(Damaged);
                            }
                            self.keep(to, from, lines, is_top);
                        }
                        0xFB => {
                            let count = reader.byte()?;
                            still = usize::from(count & 0x1F).checked_sub(1).ok_or(Damaged)?;
                            if count >= 64 {
                                return Err(Damaged);
                            }
                            skips = count & 0x20 != 0;
                            if is_moved || !skips || self.way == Way::Large {
                                self.keep(to, from, lines, is_top);
                            }
                        }
                        // The whole block stays, and with the first code the next one too.
                        0xF9 | 0xFA if line == 0 => {
                            if code == 0xF9 {
                                (still, skips) = (1, true);
                            }
                            if is_moved {
                                self.keep(to, from, lines, is_top);
                            }
                        }
                        _ => return Err(Damaged),
                    }
                    line += lines;
                }
            }
        }
        Ok(())
    }

    /// The changes that a code names: two pairs.
    fn changes(&self, reader: &mut Reader<'_>, code: u8, line: usize) -> Result<[[i8; 2]; 2], Damaged> {
        let has_two = matches!(self.way, Way::Plain | Way::HalfRows);
        let Book { changes, pairs, parts } = self.books.of_rows[if has_two { line % 2 } else { 1 }];
        let numbers = match code.checked_sub(*pairs) {
            None => {
                let first = reader.byte()?;
                if first >= *pairs {
                    return Err(Damaged);
                }
                [first, code]
            }
            Some(both) if self.books.swap[line % 2] => [both % parts, both / parts],
            Some(both) => [both / parts, both % parts],
        };
        // The last books name more pairs than they have.
        Ok(numbers.map(|number| changes.as_chunks().0.get(usize::from(number)).copied().unwrap_or_default()))
    }

    fn get<const COUNT: usize>(&self, frame: usize, at: usize) -> [u8; COUNT] {
        *self.plane.frames[frame][at..].first_chunk().expect("a cell is inside its plane")
    }

    fn put(&mut self, at: usize, points: &[u8]) {
        self.plane.frames[self.frame][at..at + points.len()].copy_from_slice(points);
    }

    fn apply(&mut self, to: usize, from: usize, changes: [[i8; 2]; 2], is_top: bool, is_at_edge: bool) {
        let below = to + self.plane.width;
        match self.way {
            Way::Plain => {
                let points = add(self.get(self.source, from), changes);
                self.put(to, &points);
            }
            Way::HalfRows => {
                let above = self.get(self.source, from);
                let points = add(above, changes);
                self.put(below, &points);
                self.put(to, &if is_top && is_at_edge { points } else { between(above, points) });
            }
            Way::Large => {
                let above = self.get(self.source, from);
                let points = add_large(if is_top { double(above) } else { above }, changes);
                self.put(below, &points);
                self.put(to, &if is_top && is_at_edge { points } else { between(above, points) });
            }
            Way::Over => {
                for row in [to, below] {
                    let points = add(self.get(self.frame, row), changes);
                    self.put(row, &points);
                }
            }
            Way::OverLarge => {
                for row in [to, below] {
                    let points = add_large(self.get(self.frame, row), changes);
                    self.put(row, &points);
                }
            }
        }
    }

    /// Lines of a block without changes.
    fn keep(&mut self, to: usize, from: usize, lines: usize, is_top: bool) {
        let width = self.plane.width;
        match self.way {
            Way::Plain | Way::HalfRows => {
                let rows = if self.way == Way::Plain { lines } else { lines * 2 };
                for row in (0..rows).map(|row| row * width) {
                    // One at a time, because a row can come from the one just made.
                    let points: [u8; 4] = self.get(self.source, from + row);
                    self.put(to + row, &points);
                }
            }
            Way::Large => {
                let above: [u8; 8] = self.get(self.source, from);
                let points = if is_top { double(above) } else { above };
                for row in 0..lines * 2 {
                    self.put(to + row * width, &points);
                }
                if is_top {
                    self.put(to, &between(above, points));
                }
            }
            // They are there already, from the last frame.
            Way::Over | Way::OverLarge => {}
        }
    }
}

/// Adds the changes to four points. A level that leaves the scale moves the next one, as in the decoders that add them
/// all at once.
fn add(points: [u8; 4], changes: [[i8; 2]; 2]) -> [u8; 4] {
    let [a, b, c, d] = points;
    let two = |points: [u8; 2], [first, second]: [i8; 2]| {
        let change = i16::from(second).wrapping_mul(256).wrapping_add(first.into());
        (u16::from_le_bytes(points).wrapping_add_signed(change) & 0x7F7F).to_le_bytes()
    };
    let ([a, b], [c, d]) = (two([a, b], changes[0]), two([c, d], changes[1]));
    [a, b, c, d]
}

/// The same for eight points, where each change is for two.
fn add_large(points: [u8; 8], changes: [[i8; 2]; 2]) -> [u8; 8] {
    let mut sums = [0; 8];
    for ((sum, points), change) in sums.as_chunks_mut::<4>().0.iter_mut().zip(points.as_chunks::<4>().0).zip(changes) {
        let [first, second] = change.map(i32::from);
        let change = second.wrapping_mul(0x101_0000).wrapping_add(first * 0x101);
        *sum = (u32::from_le_bytes(*points).wrapping_add_signed(change) & 0x7F7F_7F7F).to_le_bytes();
    }
    sums
}

/// Each point of an even place, two times.
fn double(points: [u8; 8]) -> [u8; 8] {
    std::array::from_fn(|index| points[index & !1])
}

fn between<const COUNT: usize>(above: [u8; COUNT], below: [u8; COUNT]) -> [u8; COUNT] {
    std::array::from_fn(|index| u8::midpoint(above[index], below[index]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    /// A frame of 16 by 16 points: the light, and the two colors with the same data. `frame` is the one it replaces.
    fn frame(frame: u16, light: &[u8], color: &[u8]) -> Vec<u8> {
        let first = 48;
        let second = first + light.len();
        let third = second + color.len();
        let size = third + color.len();
        let [first, second, third, size] = [first, second, third, size].map(|number| u32::try_from(number).unwrap());
        let mut data = [0, 0, u32::from_be_bytes(*b"FRMH") ^ size, size].map(u32::to_le_bytes).concat();
        data.extend([32, frame << 9].map(u16::to_le_bytes).concat());
        data.extend([size * 8, 0, 16 | 16 << 16, first, second, third, 0].map(u32::to_le_bytes).concat());
        data.extend([0; 16]);
        [&data[..], light, color, color].concat()
    }

    /// No motions, and one cell that changes the row above it.
    const FIRST: [u8; 6] = [0, 0, 0, 0, 0b1011_0000, 0x00];

    fn grays(decoder: &Decoder) -> Vec<u8> {
        decoder.points().iter().map(|&[red, green, blue]| if red == green && green == blue { red } else { 0 }).collect()
    }

    #[test]
    fn cells_change_the_row_above_and_copy_the_last_frame() {
        let mut decoder = Decoder::new(16, 16).expect("a size of the format");
        // The first row has 2 more at two points, and all the rest is as the row above.
        let light = [&FIRST[..], &[0, 1, 0xFD, 0xFB, 15]].concat();
        let color = [&FIRST[..], &[0xFD]].concat();
        decoder.decode(&frame(0, &light, &color));
        // Twice 64 and twice 66, from the levels of television.
        let row = |bright: usize| (0..16).map(move |x| if (bright..bright + 2).contains(&x) { 135 } else { 130 });
        assert_eq!(grays(&decoder), row(0).cycle().take(256).collect::<Vec<u8>>());
        // The left half copies the last frame, and the right one its left, 8 points before.
        let copy = [2, 0, 0, 0, 0, 0, 0, 0xF8, 0b0111_1000, 0, 0b1110_0000, 1];
        let still = [1, 0, 0, 0, 0, 0, 0b1110_0000, 0];
        decoder.decode(&frame(1, &copy, &still));
        let expected: Vec<u8> = row(0).zip(row(8)).map(|(left, right)| left.max(right)).collect();
        assert_eq!(grays(&decoder), expected.repeat(16));
        // An empty frame changes nothing.
        decoder.decode(&frame(0, &[], &[])[..16]);
        assert_eq!(grays(&decoder), expected.repeat(16));
    }

    #[test]
    fn damaged_frames_are_not_fatal() {
        for_each_seed(3000, |random| {
            let mut decoder = Decoder::new(16, 16).expect("a size of the format");
            for number in 0..4 {
                let mut any = |start: &[u8]| {
                    let rest = (0..200).map(|_| random.byte());
                    start.iter().copied().chain(rest).collect::<Vec<u8>>()
                };
                let (light, color) = (any(&[8, 0, 0, 0]), any(&FIRST[..5]));
                decoder.decode(&frame(number % 2, &light, &color));
            }
            assert_eq!(decoder.points().len(), 256);
        });
    }

    #[test]
    fn sizes_out_of_the_format_are_refused() {
        assert!([(8, 16), (16, 484), (18, 16), (644, 16)].iter().all(|&(x, y)| Decoder::new(x, y).is_none()));
    }
}
