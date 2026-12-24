//! TrueType fonts: their tables are read, and each letter is drawn in dots without shades, as Windows 98 draws text
//! in games. There are no hints: a stroke thinner than a dot keeps one dot, as the dropout control of TrueType does.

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
}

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
        let head = table(b"head")?;
        let horizontal = table(b"hhea")?;
        let os2 = table(b"OS/2")?;
        let characters = table(b"cmap")?;
        let subtables = usize::from(u16_at(data, characters + 2)?);
        // Windows Unicode first, then any Unicode, of format 4.
        let wanted = [(3, 1), (0, 3), (0, 4)];
        let characters = wanted.iter().find_map(|&(platform, encoding)| {
            (0..subtables).find_map(|index| {
                let record = characters + 4 + 8 * index;
                let is_it = u16_at(data, record)? == platform && u16_at(data, record + 2)? == encoding;
                let place = characters + u32_at(data, record + 4)? as usize;
                (is_it && u16_at(data, place)? == 4).then_some(place)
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
            glyph_count: u16_at(data, table(b"maxp")? + 4)?,
            metric_count: u16_at(data, horizontal + 34).filter(|&count| count > 0)?,
            has_long_offsets: i16_at(data, head + 50)? == 1,
            locations: table(b"loca")?,
            glyphs: table(b"glyf")?,
            metrics: table(b"hmtx")?,
            characters,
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
        let mut contours = Vec::with_capacity(ends.len());
        let mut start = 0;
        for end in ends {
            let points = (start..=end).filter_map(|index| {
                let on_curve = flags.get(index)? & ON_CURVE != 0;
                Some(Point { x: f32_of(*xs.get(index)?), y: f32_of(*ys.get(index)?), on_curve })
            });
            contours.push(points.collect());
            start = end + 1;
        }
        Some(contours)
    }

    fn composite(&self, mut place: usize, transform: Transform, depth: u32, to: &mut Vec<Vec<Point>>) -> Option<()> {
        const WORDS: u16 = 0x0001;
        const XY_VALUES: u16 = 0x0002;
        const SCALE: u16 = 0x0008;
        const MORE: u16 = 0x0020;
        const XY_SCALE: u16 = 0x0040;
        const TWO_BY_TWO: u16 = 0x0080;
        let data = self.data;
        loop {
            let flags = u16_at(data, place)?;
            let glyph = u16_at(data, place + 2)?;
            place += 4;
            let (first, second) = if flags & WORDS == 0 {
                let pair = [*data.get(place)?, *data.get(place + 1)?].map(u8::cast_signed);
                place += 2;
                (i32::from(pair[0]), i32::from(pair[1]))
            } else {
                let pair = (i16_at(data, place)?, i16_at(data, place + 2)?);
                place += 4;
                (i32::from(pair.0), i32::from(pair.1))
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
            // Points matched by their numbers are rare in Latin letters, and are placed without moving.
            let offset = if flags & XY_VALUES == 0 { (0.0, 0.0) } else { (f32_of(first), f32_of(second)) };
            let part = Transform { matrix, offset };
            self.add_contours(glyph, transform.after(part), depth + 1, to);
            if flags & MORE == 0 {
                return Some(());
            }
        }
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
fn lines(contours: &[Vec<Point>], scale: (f32, f32), baseline: f32) -> Vec<[(f32, f32); 2]> {
    let place = |point: Point| (point.x * scale.0, baseline - point.y * scale.1);
    let mut lines = Vec::new();
    for contour in contours.iter().filter(|contour| !contour.is_empty()) {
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
            let steps = whole(length / 2.0).clamp(2, 16);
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
    }
    lines
}

fn middle(a: Point, b: Point) -> Point {
    Point { x: (a.x + b.x) / 2.0, y: (a.y + b.y) / 2.0, on_curve: true }
}

/// Where lines cross a line across, at `y`, and which way each one goes.
fn crossings(lines: &[[(f32, f32); 2]], at: f32, across: bool) -> Vec<(f32, i32)> {
    let mut found: Vec<(f32, i32)> = lines
        .iter()
        .filter_map(|&[a, b]| {
            let (a, b) = if across { (a, b) } else { ((a.1, a.0), (b.1, b.0)) };
            let is_down = a.1 < b.1;
            let (low, high) = if is_down { (a, b) } else { (b, a) };
            (low.1 <= at && at < high.1)
                .then(|| (low.0 + (at - low.1) * (high.0 - low.0) / (high.1 - low.1), if is_down { 1 } else { -1 }))
        })
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found
}

/// The parts of a line across that are inside, by the rule that any winding is inside.
fn spans(crossings: &[(f32, i32)]) -> Vec<(f32, f32)> {
    let mut spans = Vec::new();
    let mut winding = 0;
    let mut start = 0.0;
    for &(place, direction) in crossings {
        let was_inside = winding != 0;
        winding += direction;
        match (was_inside, winding != 0) {
            (false, true) => start = place,
            (true, false) => spans.push((start, place)),
            _ => {}
        }
    }
    spans
}

/// Draws contours: a dot is set when its center is inside, and a part thinner than a dot keeps the dot at its middle.
#[must_use]
pub fn draw(contours: &[Vec<Point>], scale: (f32, f32), baseline: f32) -> Bitmap {
    let lines = lines(contours, scale, baseline);
    if lines.is_empty() {
        return Bitmap::default();
    }
    let edges = lines.iter().flatten();
    let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in edges {
        (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x), bottom.max(y));
    }
    let (left, top) = (whole(left), whole(top));
    let (width, height) = (whole(right) - left + 1, whole(bottom) - top + 1);
    let (Ok(width), Ok(height)) = (usize::try_from(width), usize::try_from(height)) else { return Bitmap::default() };
    let mut dots = vec![false; width * height];
    let mut set = |x: i32, y: i32| {
        if let (Ok(x), Ok(y)) = (usize::try_from(x - left), usize::try_from(y - top))
            && x < width
            && y < height
        {
            dots[y * width + x] = true;
        }
    };
    let center = |dot: i32| f32_of(dot) + 0.5;
    // The dots whose centers are inside, row by row, and those that keep thin parts across.
    for row in top..top + i32::try_from(height).unwrap_or(0) {
        for (start, end) in spans(&crossings(&lines, center(row), true)) {
            let (first, last) = (whole(start + 0.5), whole(end + 0.5) - 1);
            if first > last {
                set(whole((start + end) / 2.0), row);
            }
            (first..=last).for_each(|column| set(column, row));
        }
    }
    // Parts thinner than a dot down, column by column.
    for column in left..left + i32::try_from(width).unwrap_or(0) {
        for (start, end) in spans(&crossings(&lines, center(column), false)) {
            if whole(start + 0.5) > whole(end + 0.5) - 1 {
                set(column, whole((start + end) / 2.0));
            }
        }
    }
    Bitmap { left, top, width, height, dots }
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
                    let _ = draw(&face.contours(glyph), (0.01, 0.01), 12.0);
                }
            }
        });
    }
}
