//! TrueType fonts: their tables are read, and each letter is drawn in dots without shades, as Windows 98 draws text
//! in games. The programs of the font, in `hinting`, fit the strokes to the dots. A stroke that is still thinner than a dot
//! keeps one dot, as the dropout control of TrueType does.

use crate::hinting::{Limits, Machine, Pair, Zone, times_fixed};

/// Why a font cannot be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Damaged;

/// A font, read from the bytes of its file.
#[derive(Clone, Copy, Debug)]
pub struct Face<'a> {
    data: &'a [u8],
    pub units_per_em: u16,
    /// Above and below the line on which letters stand, as Windows measures them (`usWinAscent`, `usWinDescent`).
    pub ascent: u16,
    pub descent: u16,
    /// The average width of a letter (`xAvgCharWidth`).
    pub average_width: i16,
    /// Whether its letters are already bold.
    pub is_bold: bool,
    names: Option<usize>,
    glyph_count: u16,
    metric_count: u16,
    has_long_offsets: bool,
    locations: usize,
    glyphs: usize,
    metrics: usize,
    /// The table of format 4 that gives the glyph of each character.
    characters: usize,
    /// Whether that table is the one of a font of symbols, whose characters are after `SYMBOLS`.
    has_symbols: bool,
    hints: Hints<'a>,
}

/// What the programs of a font need, all of it empty in a font without them.
#[derive(Clone, Copy, Debug)]
struct Hints<'a> {
    limits: Limits,
    /// `cvt `, `fpgm` and `prep`.
    distances: &'a [u8],
    functions: &'a [u8],
    preparation: &'a [u8],
}

/// The platform and the encoding of the table of a font of symbols.
const WINDOWS_SYMBOLS: (u16, u16) = (3, 0);

/// Where the characters of a font of symbols start: `A` is at 0xF041.
const SYMBOLS: u16 = 0xF000;

fn u16_at(data: &[u8], place: usize) -> Option<u16> {
    Some(u16::from_be_bytes(*data.get(place..)?.first_chunk()?))
}

fn i16_at(data: &[u8], place: usize) -> Option<i16> {
    u16_at(data, place).map(u16::cast_signed)
}

fn u32_at(data: &[u8], place: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*data.get(place..)?.first_chunk()?))
}

impl<'a> Face<'a> {
    pub fn read(data: &'a [u8]) -> Result<Self, Damaged> {
        Self::try_read(data).ok_or(Damaged)
    }

    fn try_read(data: &'a [u8]) -> Option<Self> {
        let count = usize::from(u16_at(data, 4)?);
        let table = |tag: &[u8; 4]| {
            (0..count).find_map(|index| {
                let record = 12 + 16 * index;
                (data.get(record..record + 4)? == tag).then(|| u32_at(data, record + 8).map(|place| place as usize))?
            })
        };
        let contents = |tag: &[u8; 4]| {
            let record = (0..count).map(|index| 12 + 16 * index).find(|&at| data.get(at..at + 4) == Some(tag))?;
            let start = u32_at(data, record + 8)? as usize;
            data.get(start..start.checked_add(u32_at(data, record + 12)? as usize)?)
        };
        let head = table(b"head")?;
        let most = table(b"maxp")?;
        let horizontal = table(b"hhea")?;
        let os2 = table(b"OS/2")?;
        let characters = table(b"cmap")?;
        let subtables = usize::from(u16_at(data, characters + 2)?);
        // Windows Unicode first, then any Unicode, and the symbols of Windows at last, of format 4.
        let wanted = [(3, 1), (0, 3), (0, 4), WINDOWS_SYMBOLS];
        let (characters, kind) = wanted.iter().find_map(|&(platform, encoding)| {
            (0..subtables).find_map(|index| {
                let record = characters + 4 + 8 * index;
                let is_it = u16_at(data, record)? == platform && u16_at(data, record + 2)? == encoding;
                let place = characters + u32_at(data, record + 4)? as usize;
                (is_it && u16_at(data, place)? == 4).then_some((place, (platform, encoding)))
            })
        })?;
        Some(Self {
            data,
            units_per_em: u16_at(data, head + 18).filter(|&units| units > 0)?,
            ascent: u16_at(data, os2 + 74)?,
            descent: u16_at(data, os2 + 76)?,
            average_width: i16_at(data, os2 + 2)?,
            is_bold: u16_at(data, head + 44)? & 1 != 0,
            names: table(b"name"),
            glyph_count: u16_at(data, most + 4)?,
            metric_count: u16_at(data, horizontal + 34).filter(|&count| count > 0)?,
            has_long_offsets: i16_at(data, head + 50)? == 1,
            locations: table(b"loca")?,
            glyphs: table(b"glyf")?,
            metrics: table(b"hmtx")?,
            characters,
            has_symbols: kind == WINDOWS_SYMBOLS,
            hints: Hints {
                // Fonts of the shortest kind of this table have no programs.
                limits: Limits {
                    twilight: u16_at(data, most + 16).unwrap_or(0),
                    storage: u16_at(data, most + 18).unwrap_or(0),
                    functions: u16_at(data, most + 20).unwrap_or(0),
                },
                distances: contents(b"cvt ").unwrap_or_default(),
                functions: contents(b"fpgm").unwrap_or_default(),
                preparation: contents(b"prep").unwrap_or_default(),
            },
        })
    }

    /// The names by which programs ask for it: the one of its family and its whole one, in each language,
    /// with the ones for Windows first.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        const FAMILY: u16 = 1;
        const WHOLE: u16 = 4;
        const MACINTOSH: u16 = 1;
        let read = |table: usize, index: usize| {
            let number = |place| u16_at(self.data, place);
            let record = table + 6 + 12 * index;
            if !matches!(number(record + 6)?, FAMILY | WHOLE) {
                return None;
            }
            let start = table + usize::from(number(table + 4)?) + usize::from(number(record + 10)?);
            let bytes = self.data.get(start..start + usize::from(number(record + 8)?))?;
            let is_macintosh = number(record)? == MACINTOSH;
            let name = if is_macintosh {
                bytes.iter().copied().map(char::from).collect()
            } else {
                let units: Vec<u16> = bytes.as_chunks().0.iter().map(|&unit| u16::from_be_bytes(unit)).collect();
                String::from_utf16_lossy(&units)
            };
            Some((is_macintosh, name))
        };
        let Some(table) = self.names else { return Vec::new() };
        let count = usize::from(u16_at(self.data, table + 2).unwrap_or(0));
        let mut names: Vec<(bool, String)> = (0..count).filter_map(|index| read(table, index)).collect();
        names.sort_by_key(|&(is_macintosh, _)| is_macintosh);
        names.into_iter().map(|(_, name)| name).filter(|name| !name.is_empty()).collect()
    }

    /// The glyph of a character, or zero, the one of missing characters.
    #[must_use]
    pub fn glyph(&self, character: char) -> u16 {
        self.try_glyph(character).unwrap_or(0)
    }

    fn try_glyph(&self, character: char) -> Option<u16> {
        let code = u16::try_from(u32::from(character)).ok()?;
        let code = if self.has_symbols && code < 0x100 { SYMBOLS + code } else { code };
        let table = self.characters;
        let segments = usize::from(u16_at(self.data, table + 6)? / 2);
        let ends = table + 14;
        let starts = ends + 2 * segments + 2;
        let deltas = starts + 2 * segments;
        let offsets = deltas + 2 * segments;
        let segment =
            (0..segments).find(|&index| u16_at(self.data, ends + 2 * index).is_some_and(|end| end >= code))?;
        let start = u16_at(self.data, starts + 2 * segment)?;
        if code < start {
            return None;
        }
        let delta = u16_at(self.data, deltas + 2 * segment)?;
        let offset = u16_at(self.data, offsets + 2 * segment)?;
        if offset == 0 {
            return Some(code.wrapping_add(delta));
        }
        let place = offsets + 2 * segment + usize::from(offset) + 2 * usize::from(code - start);
        let glyph = u16_at(self.data, place)?;
        (glyph != 0).then(|| glyph.wrapping_add(delta))
    }

    /// How far the next letter goes, in units.
    #[must_use]
    pub fn advance(&self, glyph: u16) -> u16 {
        let index = usize::from(glyph.min(self.metric_count - 1));
        u16_at(self.data, self.metrics + 4 * index).unwrap_or(0)
    }

    /// How far a letter starts from its place, in units.
    fn bearing(&self, glyph: u16) -> Option<i16> {
        let (glyph, last) = (usize::from(glyph), usize::from(self.metric_count) - 1);
        let place = if glyph <= last { 4 * glyph + 2 } else { 4 * last + 4 + 2 * (glyph - last - 1) };
        i16_at(self.data, self.metrics + place)
    }

    /// Where the description of a glyph is, and its size.
    fn place(&self, glyph: u16) -> Option<(usize, usize)> {
        if glyph >= self.glyph_count {
            return None;
        }
        let index = usize::from(glyph);
        let (start, end) = if self.has_long_offsets {
            (
                u32_at(self.data, self.locations + 4 * index)? as usize,
                u32_at(self.data, self.locations + 4 * index + 4)? as usize,
            )
        } else {
            let at = |index| u16_at(self.data, self.locations + 2 * index).map(|offset| 2 * usize::from(offset));
            (at(index)?, at(index + 1)?)
        };
        Some((self.glyphs + start, end.checked_sub(start)?))
    }

    /// The contours of a glyph, in units, with points that are on the curve or that control it.
    #[must_use]
    pub fn contours(&self, glyph: u16) -> Vec<Vec<Point>> {
        let mut contours = Vec::new();
        self.add_contours(glyph, Transform::IDENTITY, 0, &mut contours);
        contours
    }

    fn add_contours(&self, glyph: u16, transform: Transform, depth: u32, to: &mut Vec<Vec<Point>>) -> Option<()> {
        const DEEPEST: u32 = 8;
        let (place, size) = self.place(glyph)?;
        if size == 0 || depth > DEEPEST {
            return Some(());
        }
        let count = i16_at(self.data, place)?;
        if count >= 0 {
            for contour in self.simple(place, count.unsigned_abs())? {
                to.push(contour.into_iter().map(|point| transform.apply(point)).collect());
            }
            return Some(());
        }
        self.composite(place + 10, transform, depth, to)
    }

    fn simple(&self, place: usize, count: u16) -> Option<Vec<Vec<Point>>> {
        let Outline { units, on_curve, ends, .. } = self.outline(place, count)?;
        let points = units.iter().zip(on_curve);
        let mut points = points.map(|(&[x, y], on_curve)| Point { x: f32_of(x), y: f32_of(y), on_curve });
        let mut start = 0;
        let mut contours = Vec::with_capacity(ends.len());
        for end in ends {
            contours.push(points.by_ref().take((end + 1).checked_sub(start)?).collect());
            start = end + 1;
        }
        Some(contours)
    }

    fn outline(&self, place: usize, count: u16) -> Option<Outline<'a>> {
        const ON_CURVE: u8 = 0x01;
        const X_SHORT: u8 = 0x02;
        const Y_SHORT: u8 = 0x04;
        const REPEAT: u8 = 0x08;
        const X_SAME: u8 = 0x10;
        const Y_SAME: u8 = 0x20;
        let data = self.data;
        let ends: Vec<usize> = (0..usize::from(count))
            .map(|index| u16_at(data, place + 10 + 2 * index).map(usize::from))
            .collect::<Option<_>>()?;
        let total = ends.last().map_or(0, |&last| last + 1);
        let instructions = place + 10 + 2 * usize::from(count);
        let mut at = instructions + 2 + usize::from(u16_at(data, instructions)?);
        let program = data.get(instructions + 2..at)?;
        let mut flags = Vec::with_capacity(total);
        while flags.len() < total {
            let flag = *data.get(at)?;
            at += 1;
            flags.push(flag);
            if flag & REPEAT != 0 {
                let times = *data.get(at)?;
                at += 1;
                flags.extend(std::iter::repeat_n(flag, usize::from(times)));
            }
        }
        flags.truncate(total);
        let mut read = |short: u8, same: u8| -> Option<Vec<i32>> {
            let mut value = 0i32;
            let mut values = Vec::with_capacity(total);
            for &flag in &flags {
                if flag & short != 0 {
                    let step = i32::from(*data.get(at)?);
                    at += 1;
                    value += if flag & same != 0 { step } else { -step };
                } else if flag & same == 0 {
                    value += i32::from(i16_at(data, at)?);
                    at += 2;
                }
                values.push(value);
            }
            Some(values)
        };
        let xs = read(X_SHORT, X_SAME)?;
        let ys = read(Y_SHORT, Y_SAME)?;
        Some(Outline {
            units: xs.into_iter().zip(ys).map(|(x, y)| [x, y]).collect(),
            on_curve: flags.iter().map(|flag| flag & ON_CURVE != 0).collect(),
            ends,
            program,
        })
    }

    /// The contours of a glyph in parts of 64 of a dot, fitted to the dots by the programs of the font, and how far the
    /// next letter goes, in dots. `None` when the font has no programs, or they are wrong.
    #[must_use]
    pub fn fitted(&self, glyph: u16, size: u16) -> Option<(Vec<Vec<Point>>, u32)> {
        if self.hints.preparation.is_empty() {
            return None;
        }
        let distances: Vec<i16> =
            self.hints.distances.as_chunks().0.iter().map(|&distance| i16::from_be_bytes(distance)).collect();
        let Hints { limits, functions, preparation, .. } = self.hints;
        let machine = Machine::new((size, self.units_per_em), limits, &distances, functions, preparation)?;
        let mut zone = self.fit(&machine, glyph, 0)?;
        let sides = zone.now.split_off(zone.now.len().checked_sub(EXTRA)?);
        let start = sides[0][0];
        let mut points = zone.now.iter().zip(&zone.on_curve).map(|(&[x, y], &on_curve)| Point {
            x: f32_of(x.wrapping_sub(start)),
            y: f32_of(y),
            on_curve,
        });
        let mut first = 0;
        let mut contours = Vec::with_capacity(zone.ends.len());
        for end in zone.ends {
            contours.push(points.by_ref().take((end + 1).checked_sub(first)?).collect());
            first = end + 1;
        }
        let advance = sides[1][0].wrapping_sub(start).wrapping_add(32) >> 6;
        Some((contours, u32::try_from(advance).unwrap_or(0)))
    }

    /// The points of a glyph after its programs, with four more: its start, its end, its top and its bottom.
    fn fit(&self, machine: &Machine<'a>, glyph: u16, depth: u32) -> Option<Zone> {
        const DEEPEST: u32 = 8;
        let (place, size) = self.place(glyph)?;
        if depth > DEEPEST {
            return None;
        }
        let left = if size == 0 { 0 } else { i32::from(i16_at(self.data, place + 2)?) };
        let start = left - i32::from(self.bearing(glyph)?);
        let sides = [
            [start, 0],
            [start + i32::from(self.advance(glyph)), 0],
            [0, self.ascent.into()],
            [0, -i32::from(self.descent)],
        ];
        let count = if size == 0 { 0 } else { i16_at(self.data, place)? };
        if count < 0 {
            return self.fit_parts(machine, place + 10, sides, depth);
        }
        let mut outline = if size == 0 { Outline::default() } else { self.outline(place, count.unsigned_abs())? };
        // Every contour has its points, in order.
        if !outline.ends.is_sorted() || outline.ends.last().is_some_and(|&last| last >= outline.units.len()) {
            return None;
        }
        outline.units.extend(sides);
        outline.on_curve.resize(outline.units.len(), true);
        let zone = Zone::new(outline.units, outline.on_curve, outline.ends, machine.scale);
        machine.run(outline.program, zone, false)
    }

    /// The same for a glyph made of others, each one fitted by itself, and then all of them together.
    fn fit_parts(&self, machine: &Machine<'a>, place: usize, sides: [Pair; EXTRA], depth: u32) -> Option<Zone> {
        const MOST_POINTS: usize = 0x4000;
        let mut zone = Zone::default();
        let mut sides = sides.map(|side| side.map(|value| times_fixed(value, machine.scale)));
        let mut at = Some(place);
        let mut program: &[u8] = &[];
        while let Some(place) = at {
            let (part, next) = Part::read(self.data, place)?;
            let mut inner = self.fit(machine, part.glyph, depth + 1)?;
            let own = inner.now.split_off(inner.now.len().checked_sub(EXTRA)?);
            if part.gives_sides {
                sides.copy_from_slice(&own);
            }
            let mut step = part.offset.map(|value| times_fixed(value, machine.scale));
            if part.rounds {
                step = step.map(|value| value.wrapping_add(32) & -64);
            }
            let before = zone.now.len();
            zone.now.extend(inner.now.into_iter().map(|point| {
                let [x, y] = if part.is_whole() { point } else { part.turn(point) };
                [x.wrapping_add(step[0]), y.wrapping_add(step[1])]
            }));
            zone.on_curve.extend(&inner.on_curve[..zone.now.len() - before]);
            zone.ends.extend(inner.ends.iter().map(|end| end + before));
            if zone.now.len() > MOST_POINTS {
                return None;
            }
            if next.is_none() && part.has_program {
                let size = usize::from(u16_at(self.data, part.end)?);
                program = self.data.get(part.end + 2..part.end + 2 + size)?;
            }
            at = next;
        }
        zone.now.extend(sides);
        zone.on_curve.resize(zone.now.len(), true);
        zone.touched = vec![[false; 2]; zone.now.len()];
        zone.units.clone_from(&zone.now);
        machine.run(program, zone, true)
    }

    fn composite(&self, place: usize, transform: Transform, depth: u32, to: &mut Vec<Vec<Point>>) -> Option<()> {
        let mut at = Some(place);
        while let Some(place) = at {
            let (part, next) = Part::read(self.data, place)?;
            let offset = (f32_of(part.offset[0]), f32_of(part.offset[1]));
            self.add_contours(part.glyph, transform.after(Transform { matrix: part.matrix, offset }), depth + 1, to);
            at = next;
        }
        Some(())
    }
}

/// The points that programs find after the ones of the letter: its start, its end, its top and its bottom.
const EXTRA: usize = 4;

/// The points of a glyph that is not made of others, in units, and its program.
#[derive(Default)]
struct Outline<'a> {
    units: Vec<Pair>,
    on_curve: Vec<bool>,
    ends: Vec<usize>,
    program: &'a [u8],
}

/// A glyph inside another one.
struct Part {
    glyph: u16,
    offset: Pair,
    matrix: [f32; 4],
    /// Whether it starts at a whole dot, and whether the letter starts and ends where it does.
    rounds: bool,
    gives_sides: bool,
    has_program: bool,
    /// Where its description ends.
    end: usize,
}

impl Part {
    /// Reads a part, and where the next one is.
    fn read(data: &[u8], mut place: usize) -> Option<(Self, Option<usize>)> {
        const WORDS: u16 = 0x0001;
        const XY_VALUES: u16 = 0x0002;
        const ROUND: u16 = 0x0004;
        const SCALE: u16 = 0x0008;
        const MORE: u16 = 0x0020;
        const XY_SCALE: u16 = 0x0040;
        const TWO_BY_TWO: u16 = 0x0080;
        const PROGRAM: u16 = 0x0100;
        const GIVES_SIDES: u16 = 0x0200;
        let flags = u16_at(data, place)?;
        let glyph = u16_at(data, place + 2)?;
        place += 4;
        let offset = if flags & WORDS == 0 {
            let pair = [*data.get(place)?, *data.get(place + 1)?].map(u8::cast_signed);
            place += 2;
            pair.map(i32::from)
        } else {
            let pair = [i16_at(data, place)?, i16_at(data, place + 2)?];
            place += 4;
            pair.map(i32::from)
        };
        let fixed = |at: usize| i16_at(data, at).map(|value| f32::from(value) / 16384.0);
        let mut matrix = [1.0, 0.0, 0.0, 1.0];
        if flags & SCALE != 0 {
            let scale = fixed(place)?;
            matrix = [scale, 0.0, 0.0, scale];
            place += 2;
        } else if flags & XY_SCALE != 0 {
            matrix = [fixed(place)?, 0.0, 0.0, fixed(place + 2)?];
            place += 4;
        } else if flags & TWO_BY_TWO != 0 {
            matrix = [fixed(place)?, fixed(place + 2)?, fixed(place + 4)?, fixed(place + 6)?];
            place += 8;
        }
        let part = Self {
            glyph,
            // Points matched by their numbers are rare in Latin letters, and are placed without moving.
            offset: if flags & XY_VALUES == 0 { [0; 2] } else { offset },
            matrix,
            rounds: flags & ROUND != 0,
            gives_sides: flags & GIVES_SIDES != 0,
            has_program: flags & PROGRAM != 0,
            end: place,
        };
        Some((part, (flags & MORE != 0).then_some(place)))
    }

    fn is_whole(&self) -> bool {
        let same = |a: f32, b: f32| (a - b).abs() < f32::EPSILON;
        self.matrix.into_iter().zip([1.0, 0.0, 0.0, 1.0]).all(|(a, b)| same(a, b))
    }

    /// The point in the size and the direction of the part.
    #[expect(clippy::cast_possible_truncation, reason = "the points of a letter are near it")]
    fn turn(&self, [x, y]: Pair) -> Pair {
        let whole = Transform { matrix: self.matrix, offset: (0.0, 0.0) };
        let turned = whole.apply(Point { x: f32_of(x), y: f32_of(y), on_curve: true });
        [turned.x.round() as i32, turned.y.round() as i32]
    }
}

#[expect(clippy::cast_precision_loss, reason = "coordinates of fonts are small")]
fn f32_of(value: i32) -> f32 {
    value as f32
}

/// A point of a contour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
    pub on_curve: bool,
}

/// How the parts of a composite glyph are placed: `[xx, xy, yx, yy]`, then a distance.
#[derive(Clone, Copy, Debug)]
struct Transform {
    matrix: [f32; 4],
    offset: (f32, f32),
}

impl Transform {
    const IDENTITY: Self = Self { matrix: [1.0, 0.0, 0.0, 1.0], offset: (0.0, 0.0) };

    fn apply(&self, point: Point) -> Point {
        let [xx, xy, yx, yy] = self.matrix;
        let x = point.x * xx + point.y * yx + self.offset.0;
        let y = point.x * xy + point.y * yy + self.offset.1;
        Point { x, y, on_curve: point.on_curve }
    }

    /// This one applied after `inner`.
    fn after(&self, inner: Self) -> Self {
        let [a, b, c, d] = self.matrix;
        let [e, f, g, h] = inner.matrix;
        let moved = self.apply(Point { x: inner.offset.0, y: inner.offset.1, on_curve: true });
        Self { matrix: [e * a + f * c, e * b + f * d, g * a + h * c, g * b + h * d], offset: (moved.x, moved.y) }
    }
}

/// The dots of a letter: its box, from the corner of the cell where it is drawn, and whether each dot is set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bitmap {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub height: usize,
    pub dots: Vec<bool>,
}

impl Bitmap {
    /// The dots that are set, from the corner of the cell.
    pub fn set_dots(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        let columns = self.width.max(1);
        self.dots.iter().enumerate().filter(|&(_, &is_set)| is_set).map(move |(index, _)| {
            let (x, y) = (index % columns, index / columns);
            (self.left + i32::try_from(x).unwrap_or(0), self.top + i32::try_from(y).unwrap_or(0))
        })
    }
}

#[expect(clippy::cast_possible_truncation, reason = "the values are small coordinates of letters")]
fn whole(value: f32) -> i32 {
    value.floor() as i32
}

/// Turns contours into straight lines, in dots: `scale` dots for each unit across and down, with the line on which
/// letters stand at `baseline` dots from the top.
fn lines(contours: &[Vec<Point>], scale: (f32, f32), baseline: f32) -> Vec<Vec<[(f32, f32); 2]>> {
    let place = |point: Point| (point.x * scale.0, baseline - point.y * scale.1);
    let mut all = Vec::new();
    for contour in contours.iter().filter(|contour| !contour.is_empty()) {
        let mut lines = Vec::new();
        // The curve starts on a point on it: the first one, the last one or the middle of both.
        let count = contour.len();
        let first = contour.iter().position(|point| point.on_curve);
        let start = match first {
            Some(index) => contour[index],
            None => middle(contour[0], contour[count - 1]),
        };
        let skip = first.unwrap_or(0);
        let mut previous = place(start);
        let mut control: Option<Point> = None;
        let points =
            (1..=count).map(|step| contour[(skip + step) % count]).chain(first.is_none().then_some(contour[0]));
        let add_curve = |from: (f32, f32), control: Point, to: (f32, f32), lines: &mut Vec<[(f32, f32); 2]>| {
            let control = place(control);
            let length = (control.0 - from.0).abs()
                + (control.1 - from.1).abs()
                + (to.0 - control.0).abs()
                + (to.1 - control.1).abs();
            let steps = whole(length * 4.0).clamp(8, 32);
            let mut last = from;
            for step in 1..=steps {
                let t = f32_of(step) / f32_of(steps);
                let u = 1.0 - t;
                let point = (
                    u * u * from.0 + 2.0 * u * t * control.0 + t * t * to.0,
                    u * u * from.1 + 2.0 * u * t * control.1 + t * t * to.1,
                );
                lines.push([last, point]);
                last = point;
            }
        };
        for point in points {
            match (point.on_curve, control) {
                (true, None) => {
                    let to = place(point);
                    lines.push([previous, to]);
                    previous = to;
                }
                (true, Some(last)) => {
                    let to = place(point);
                    add_curve(previous, last, to, &mut lines);
                    previous = to;
                    control = None;
                }
                (false, None) => control = Some(point),
                (false, Some(last)) => {
                    let to = place(middle(last, point));
                    add_curve(previous, last, to, &mut lines);
                    previous = to;
                    control = Some(point);
                }
            }
        }
        let close = place(start);
        match control {
            Some(last) => add_curve(previous, last, close, &mut lines),
            None => lines.push([previous, close]),
        }
        all.push(lines);
    }
    all
}

fn middle(a: Point, b: Point) -> Point {
    Point { x: (a.x + b.x) / 2.0, y: (a.y + b.y) / 2.0, on_curve: true }
}

/// Part of a side: two ends, first the place where the line is and then the one along it; whether it goes to later
/// lines; and its run.
type Edge = ([(f32, f32); 2], bool, usize);

/// The sides of a letter, for lines that go across it, or down.
struct Sides {
    edges: Vec<Edge>,
    /// Edges that follow each other in one way: where they end, and which run follows, in the other way.
    runs: Vec<(f32, usize)>,
    are_rows: bool,
}

/// Where a side is crossed: the place, 1 or -1 for its way, and its run.
type Crossing = (f32, i32, usize);

impl Sides {
    fn new(contours: &[Vec<[(f32, f32); 2]>], are_rows: bool) -> Self {
        let mut sides = Self { edges: Vec::new(), runs: Vec::new(), are_rows };
        let turned = |(x, y): (f32, f32)| if are_rows { (y, x) } else { (x, y) };
        for contour in contours {
            let first_run = sides.runs.len();
            let first_edge = sides.edges.len();
            let mut last_way = None;
            for &[from, to] in contour {
                let ends = [turned(from), turned(to)];
                if ends[0].0.total_cmp(&ends[1].0).is_eq() {
                    continue;
                }
                let is_forward = ends[0].0 < ends[1].0;
                if last_way != Some(is_forward) {
                    sides.runs.push((0.0, sides.runs.len() + 1));
                    last_way = Some(is_forward);
                }
                let run = sides.runs.len() - 1;
                sides.runs[run].0 = ends[1].0;
                sides.edges.push((ends, is_forward, run));
            }
            let Some(last_run) = sides.runs.len().checked_sub(1).filter(|&last| last > first_run) else { continue };
            sides.runs[last_run].1 = first_run;
            // The contour may start in the middle of a run.
            if last_way == sides.edges.get(first_edge).map(|edge| edge.1) {
                sides.runs[last_run] = sides.runs[first_run];
                sides.edges[first_edge..]
                    .iter_mut()
                    .filter(|edge| edge.2 == first_run)
                    .for_each(|edge| edge.2 = last_run);
            }
        }
        sides
    }

    /// Places have whole parts of 64 of a dot, cut to the left and to the bottom, as in the machine of TrueType.
    fn cut(&self, place: f32) -> f32 {
        let parts = place * 64.0;
        (if self.are_rows { parts.floor() } else { parts.ceil() }) / 64.0
    }

    /// The dot nearest to the middle of a thin part. The one on the left, or the lower one, comes first.
    fn nearest(&self, (from, to): (f32, f32)) -> i32 {
        const PART: f32 = 1.0 / 64.0;
        if self.are_rows {
            whole(self.cut((from + to - PART) / 2.0))
        } else {
            -whole(-self.cut((from + to + PART) / 2.0)) - 1
        }
    }

    /// The parts inside of the letter at a line, by the rule that any winding is inside.
    fn parts(&self, at: f32) -> Vec<(Crossing, Crossing)> {
        let mut found: Vec<Crossing> = self
            .edges
            .iter()
            .filter_map(|&([a, b], is_forward, run)| {
                let (low, high) = if is_forward { (a, b) } else { (b, a) };
                (low.0 <= at && at < high.0).then(|| {
                    let place = low.1 + (at - low.0) * (high.1 - low.1) / (high.0 - low.0);
                    (place, if is_forward { 1 } else { -1 }, run)
                })
            })
            .collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut parts = Vec::new();
        let mut winding = 0;
        let mut start = (0.0, 0, 0);
        for crossing in found {
            let was_inside = winding != 0;
            winding += crossing.1;
            match (was_inside, winding != 0) {
                (false, true) => start = crossing,
                (true, false) => parts.push((start, crossing)),
                _ => {}
            }
        }
        parts
    }

    /// Whether a thin part is only the tip of a stroke, which ends before the next line. Tips are not kept.
    fn is_tip(&self, at: f32, (from, _, a): Crossing, (to, _, b): Crossing) -> bool {
        [(a, b), (b, a)].into_iter().any(|(first, second)| {
            let Some(&(end, next)) = self.runs.get(first) else { return false };
            let beyond = (end - at).abs();
            next == second && beyond < 1.0 && !(beyond >= 0.5 && to - from >= 0.5)
        })
    }
}

/// Draws contours: a dot is set when its center is inside or on the edge. A part thinner than a dot, with no center in
/// it, keeps the nearest dot, except at the tip of a stroke.
#[must_use]
pub fn draw(contours: &[Vec<Point>], scale: (f32, f32), baseline: f32) -> Bitmap {
    let lines = lines(contours, scale, baseline);
    // The dots with a center in this range: the first and the last one, which is before the first when there is none.
    let centers = |from: f32, to: f32| (-whole(0.5 - from), whole(to - 0.5));
    let range = |places: &mut dyn Iterator<Item = f32>| {
        let (from, to) = places.fold((f32::MAX, f32::MIN), |(from, to), place| (from.min(place), to.max(place)));
        let (first, last) = centers(from, to);
        if first > last { (whole(f32::midpoint(from, to)), 1) } else { (first, last - first + 1) }
    };
    if lines.is_empty() {
        return Bitmap::default();
    }
    let points = || contours.iter().flatten();
    let (left, width) = range(&mut points().map(|point| point.x * scale.0));
    let (top, height) = range(&mut points().map(|point| baseline - point.y * scale.1));
    let (Ok(columns), Ok(rows)) = (usize::try_from(width), usize::try_from(height)) else { return Bitmap::default() };
    let Some(count) = columns.checked_mul(rows).filter(|&count| count <= 1 << 24) else { return Bitmap::default() };
    let mut dots = vec![false; count];
    for are_rows in [true, false] {
        let sides = Sides::new(&lines, are_rows);
        let (first_line, lines, start, length) =
            if are_rows { (top, height, left, width) } else { (left, width, top, height) };
        for line in 0..lines {
            let index = |place: i32| {
                let (x, y) = if are_rows { (place - start, line) } else { (line, place - start) };
                let is_inside = (0..length).contains(&(place - start));
                is_inside.then(|| usize::try_from(y * width + x).ok()).flatten()
            };
            let center = f32_of(first_line + line) + 0.5;
            for (from, to) in sides.parts(center) {
                let (first, last) = centers(from.0, to.0);
                if first > last {
                    if sides.is_tip(center, from, to) {
                        continue;
                    }
                    // The nearest of the two around it, or the other one when that one is out of the letter.
                    let near = sides.nearest((from.0, to.0));
                    let far = if near == first { last } else { first };
                    let (near, far) = if index(near).is_some() { (near, far) } else { (far, near) };
                    if !index(far).is_some_and(|far| dots[far])
                        && let Some(near) = index(near)
                    {
                        dots[near] = true;
                    }
                } else if are_rows {
                    (first..=last).filter_map(index).for_each(|dot| dots[dot] = true);
                } else {
                    // Only the edges that go exactly through centers, which the lines across do not find.
                    for (place, edge) in [(first, from.0), (last, to.0)] {
                        if (f32_of(place) + 0.5).total_cmp(&edge).is_eq()
                            && let Some(dot) = index(place)
                        {
                            dots[dot] = true;
                        }
                    }
                }
            }
        }
    }
    Bitmap { left, top, width: columns, height: rows, dots }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    const SANS: &[u8] = include_bytes!("../../../assets/fonts/LiberationSans-Regular.ttf");

    fn picture(bitmap: &Bitmap) -> Vec<String> {
        bitmap
            .dots
            .chunks(bitmap.width)
            .map(|row| row.iter().map(|&set| if set { '#' } else { '.' }).collect())
            .collect()
    }

    #[test]
    fn the_table_of_the_font_is_read() {
        let face = Face::read(SANS).expect("font");
        assert_eq!((face.units_per_em, face.ascent, face.descent, face.average_width), (2048, 1854, 434, 1187));
        let a = face.glyph('A');
        assert!(a != 0 && face.glyph('\u{E000}') == 0);
        assert_eq!(face.advance(a), 1366);
        assert_ne!(face.glyph('é'), face.glyph('e'));
        // `é` is made of `e` and an accent.
        assert!(face.contours(face.glyph('é')).len() > face.contours(face.glyph('e')).len());
    }

    #[test]
    fn letters_are_drawn_in_dots() {
        let face = Face::read(SANS).expect("font");
        let scale = 13.0 / 2048.0;
        let baseline = 1854.0 * scale;
        let bar: Vec<(i32, i32)> =
            draw(&face.contours(face.glyph('l')), (scale, scale), baseline.round()).set_dots().collect();
        // A bar one dot wide, from the top of the tall letters down to the line.
        assert!(bar.iter().all(|&(x, _)| x == 1));
        assert_eq!(bar.iter().map(|&(_, y)| y).max(), Some(11));
        assert_eq!(bar.len(), 9);
        let o = draw(&face.contours(face.glyph('o')), (scale, scale), baseline.round());
        let rows = picture(&o);
        // A ring: its middle row is set only at its sides.
        let middle = rows[rows.len() / 2].trim_matches('.');
        assert!(middle.starts_with('#') && middle.ends_with('#') && middle.contains('.'), "{rows:?}");
        assert_eq!(draw(&face.contours(face.glyph(' ')), (scale, scale), baseline), Bitmap::default());
    }

    #[test]
    fn small_letters_are_fitted_to_the_dots() {
        let face = Face::read(SANS).expect("font");
        let rows = |letter: char, size: u16| {
            let (contours, advance) = face.fitted(face.glyph(letter), size).expect("its programs work");
            (picture(&draw(&contours, (1.0 / 64.0, 1.0 / 64.0), 32.0)), advance)
        };
        // As FreeType draws them: strokes of one dot, and both sides of `o` and of `m` alike.
        let (o, advance) = rows('o', 11);
        assert_eq!(
            (o, advance),
            ([".####.", ".#..#.", "#....#", "#....#", ".#..#.", ".####."].map(String::from).to_vec(), 6)
        );
        let (m, _) = rows('m', 13);
        assert!(m[2..].iter().all(|row| row == "#...#...#"), "{m:?}");
        assert_eq!(face.fitted(face.glyph(' '), 11), Some((Vec::new(), 3)));
        // The accent of a letter made of two is above it, and does not touch it.
        let (accented, _) = rows('é', 13);
        assert_eq!(accented[accented.len() - 7..], rows('e', 13).0);
        assert!(accented.iter().any(|row| !row.contains('#')), "{accented:?}");
        // Wrong programs give nothing, and never run forever: this one jumps back to its start.
        let mut wrong = face;
        wrong.hints.preparation = &[0xB8, 0xFF, 0xFD, 0x1C];
        assert_eq!(wrong.fitted(face.glyph('o'), 11), None);
        wrong.hints.preparation = &[0x21];
        assert_eq!(wrong.fitted(face.glyph('o'), 11), None);
    }

    #[test]
    fn damaged_fonts_never_panic() {
        let length = u32::try_from(SANS.len()).expect("small font");
        for_each_seed(40, |random| {
            let mut data = SANS.to_vec();
            for _ in 0..8 {
                let place = random.below(length) as usize;
                data[place] = random.byte();
            }
            let cut = random.below(length) as usize;
            for data in [&data[..], &data[..cut]] {
                if let Ok(face) = Face::read(data) {
                    let glyph = face.glyph(char::from(random.byte()));
                    let _ = face.advance(glyph);
                    if let Some((contours, _)) = face.fitted(glyph, 12) {
                        let _ = draw(&contours, (1.0 / 64.0, 1.0 / 64.0), 12.0);
                    }
                    let _ = draw(&face.contours(glyph), (0.01, 0.01), 12.0);
                }
            }
        });
    }
}
