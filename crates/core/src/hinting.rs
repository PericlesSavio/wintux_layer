//! The small programs inside TrueType fonts, which move the points of each letter to whole dots at each size. Without
//! them, the strokes of small letters without shades are uneven or broken. Numbers are in parts of 64 of a dot, and
//! directions in parts of 0x4000. A program that is wrong gives `None`, and the letter is then drawn without it.

/// A place or a distance: across, then up.
pub type Pair = [i32; 2];

/// The lengths of the font, before and after its programs run.
#[derive(Clone, Copy, Debug, Default)]
pub struct Limits {
    pub twilight: u16,
    pub storage: u16,
    pub functions: u16,
}

/// The points of a letter, or the ones that only programs use (the "twilight").
#[derive(Clone, Debug, Default)]
pub struct Zone {
    /// In units of the font.
    pub units: Vec<Pair>,
    /// In their size, before and after the programs.
    pub first: Vec<Pair>,
    pub now: Vec<Pair>,
    pub on_curve: Vec<bool>,
    pub touched: Vec<[bool; 2]>,
    /// The last point of each contour.
    pub ends: Vec<usize>,
}

impl Zone {
    /// From points in units, each with whether it is on the curve.
    #[must_use]
    pub fn new(units: Vec<Pair>, on_curve: Vec<bool>, ends: Vec<usize>, scale: i32) -> Self {
        let first: Vec<Pair> = units.iter().map(|point| point.map(|value| times_fixed(value, scale))).collect();
        let touched = vec![[false; 2]; units.len()];
        Self { now: first.clone(), units, first, on_curve, touched, ends }
    }
}

#[expect(clippy::cast_possible_truncation, reason = "as in the machine that fonts are made for, of 32 bits")]
const fn narrow(value: i64) -> i32 {
    value as i32
}

/// `value * by / over`, to the nearest one.
fn times_over(value: i32, by: i32, over: i32) -> i32 {
    let (product, over) = (i64::from(value) * i64::from(by), i64::from(over));
    if over == 0 {
        return i32::MAX;
    }
    let whole = (product.abs() + over.abs() / 2) / over.abs();
    narrow(if (product < 0) == (over < 0) { whole } else { -whole })
}

/// The product with a number that has 16 bits after the point.
#[must_use]
pub fn times_fixed(value: i32, by: i32) -> i32 {
    times_over(value, by, 0x1_0000)
}

fn add(a: Pair, b: Pair) -> Pair {
    [a[0].wrapping_add(b[0]), a[1].wrapping_add(b[1])]
}

fn less(a: Pair, b: Pair) -> Pair {
    [a[0].wrapping_sub(b[0]), a[1].wrapping_sub(b[1])]
}

/// How long a distance is along a direction.
fn along(distance: Pair, direction: Pair) -> i32 {
    let sum = (0..2).map(|axis| i64::from(distance[axis]) * i64::from(direction[axis])).sum::<i64>();
    narrow((sum + 0x2000 - i64::from(sum < 0)) >> 14)
}

/// The same direction with a length of one.
#[expect(clippy::cast_possible_truncation, reason = "the parts of a direction are small")]
fn direction(of: Pair) -> Pair {
    let [x, y] = of.map(f64::from);
    let length = x.hypot(y);
    if length == 0.0 { [0, 0] } else { [x, y].map(|part| (part / length * 16384.0).round() as i32) }
}

/// To which distances the ones of the letter are taken: the period, the phase and the threshold.
#[derive(Clone, Copy, Debug)]
enum Rounding {
    Off,
    /// The last value is what is added before the rest is cut.
    To {
        period: i32,
        phase: i32,
        threshold: i32,
    },
}

impl Rounding {
    const GRID: Self = Self::To { period: 64, phase: 0, threshold: 32 };

    /// The one that `SROUND` describes in a byte, for a grid with this side.
    const fn described(selector: i32, grid: i32) -> Self {
        let period = match selector & 0xC0 {
            0 => grid / 2,
            0x80 => grid * 2,
            _ => grid,
        };
        let phase = period * ((selector & 0x30) >> 4) / 4;
        let threshold = if selector & 0xF == 0 { period - 1 } else { ((selector & 0xF) - 4) * period / 8 };
        Self::To { period: period >> 8, phase: phase >> 8, threshold: threshold >> 8 }
    }

    /// The distance keeps its side: one that would pass zero stops at the first place of its own.
    fn apply(self, distance: i32) -> i32 {
        let Self::To { period, phase, threshold } = self else { return distance };
        let size = i64::from(distance).abs() + i64::from(threshold) - i64::from(phase);
        let size = narrow(size.div_euclid(period.max(1).into()) * i64::from(period)).wrapping_add(phase);
        let size = if size < 0 { phase } else { size };
        if distance < 0 { -size } else { size }
    }
}

/// What the instructions of a program leave for the next ones.
#[derive(Clone, Copy, Debug)]
struct State {
    references: [usize; 3],
    /// Whether each of the three zones in use is the one of the letter.
    is_letter: [bool; 3],
    projection: Pair,
    /// The projection for the places before the programs.
    first_projection: Pair,
    freedom: Pair,
    times: i32,
    least: i32,
    rounding: Rounding,
    flips: bool,
    cut_in: i32,
    single_cut_in: i32,
    single: i32,
    delta_base: i32,
    delta_shift: i32,
    /// `INSTCTRL`: 1 is to run no program for letters, and 2 to start them from the usual state.
    control: i32,
}

const ACROSS: Pair = [0x4000, 0];
const UP: Pair = [0, 0x4000];

impl State {
    const USUAL: Self = Self {
        references: [0; 3],
        is_letter: [true; 3],
        projection: ACROSS,
        first_projection: ACROSS,
        freedom: ACROSS,
        times: 1,
        least: 64,
        rounding: Rounding::GRID,
        flips: true,
        cut_in: 68,
        single_cut_in: 0,
        single: 0,
        delta_base: 9,
        delta_shift: 3,
        control: 0,
    };

    /// The part of it that each program finds as usual.
    const fn restarted(self) -> Self {
        Self {
            references: [0; 3],
            is_letter: [true; 3],
            projection: ACROSS,
            first_projection: ACROSS,
            freedom: ACROSS,
            times: 1,
            rounding: Rounding::GRID,
            ..self
        }
    }
}

/// Runs the programs of a font at one size.
#[derive(Clone, Debug)]
pub struct Machine<'a> {
    /// Dots in the side of the letters.
    size: i32,
    /// Parts of a dot in a unit, with 16 bits after the point.
    pub scale: i32,
    /// The same for the units of the points: a letter made of others has them already in their size.
    points_scale: i32,
    stack: Vec<i32>,
    storage: Vec<i32>,
    /// The distances that the letters of the font share.
    distances: Vec<i32>,
    functions: Vec<Option<&'a [u8]>>,
    /// Instructions that the font adds.
    added: Vec<(u8, &'a [u8])>,
    twilight: Zone,
    letter: Zone,
    state: State,
    /// How many instructions it may still run, as a wrong program could never end.
    left: u32,
}

/// Where a program is.
struct Reader<'a> {
    code: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Option<u8> {
        let byte = *self.code.get(self.at)?;
        self.at += 1;
        Some(byte)
    }

    fn word(&mut self) -> Option<i32> {
        Some(i16::from_be_bytes([self.byte()?, self.byte()?]).into())
    }

    /// Goes past the values after an instruction that puts them in the stack.
    fn skip_values(&mut self, code: u8) -> Option<()> {
        self.at += match code {
            0x40 => usize::from(self.byte()?),
            0x41 => 2 * usize::from(self.byte()?),
            0xB0..=0xB7 => usize::from(code - 0xAF),
            0xB8..=0xBF => 2 * usize::from(code - 0xB7),
            _ => 0,
        };
        Some(())
    }

    /// Goes to the end of an `IF`, or to its `ELSE` when it may stop there.
    fn skip_if(&mut self, stops_at_else: bool) -> Option<()> {
        let mut depth = 0;
        loop {
            let code = self.byte()?;
            match code {
                0x58 => depth += 1,
                0x1B if depth == 0 && stops_at_else => return Some(()),
                0x59 if depth == 0 => return Some(()),
                0x59 => depth -= 1,
                _ => self.skip_values(code)?,
            }
        }
    }

    /// The instructions until the end of a function.
    fn body(&mut self) -> Option<&'a [u8]> {
        let start = self.at;
        loop {
            let code = self.byte()?;
            if code == 0x2D {
                return self.code.get(start..self.at - 1);
            }
            self.skip_values(code)?;
        }
    }

    /// Jumps from the instruction that was just read.
    fn jump(&mut self, distance: i32) -> Option<()> {
        self.at = (self.at - 1).checked_add_signed(isize::try_from(distance).ok()?)?;
        Some(())
    }
}

impl<'a> Machine<'a> {
    /// Runs the two programs of the font for a size, in dots. `distances` are in units.
    #[must_use]
    pub fn new(
        (size, units): (u16, u16),
        limits: Limits,
        distances: &[i16],
        functions: &'a [u8],
        preparation: &'a [u8],
    ) -> Option<Self> {
        let scale = narrow((i64::from(size) << 22) / i64::from(units.max(1)));
        let points = vec![[0; 2]; usize::from(limits.twilight)];
        let mut machine = Self {
            size: size.into(),
            scale,
            points_scale: scale,
            stack: Vec::new(),
            storage: vec![0; limits.storage.into()],
            distances: distances.iter().map(|&distance| times_fixed(distance.into(), scale)).collect(),
            functions: vec![None; limits.functions.into()],
            added: Vec::new(),
            twilight: Zone::new(points, vec![true; limits.twilight.into()], Vec::new(), scale),
            letter: Zone::default(),
            state: State::USUAL,
            left: 0,
        };
        machine.start(functions)?;
        machine.state = State::USUAL;
        machine.start(preparation)?;
        let state = machine.state;
        machine.state = if state.control & 2 == 0 { state } else { State { control: state.control, ..State::USUAL } };
        Some(machine)
    }

    /// Moves the points of a letter. The last four are not of the letter: the first two are its start and its end.
    pub fn run(&self, code: &'a [u8], mut letter: Zone, is_composite: bool) -> Option<Zone> {
        const EXTRA: usize = 4;
        letter.first.clone_from(&letter.now);
        let end = letter.now.len().checked_sub(EXTRA)?;
        for (index, axis) in [(0, 0), (1, 0), (2, 1), (3, 1)] {
            let place = &mut letter.now[end + index][axis];
            *place = place.wrapping_add(32) & -64;
        }
        if self.state.control & 1 != 0 || code.is_empty() {
            return Some(letter);
        }
        let mut machine = self.clone();
        if is_composite {
            letter.units.clone_from(&letter.now);
            machine.points_scale = 0x1_0000;
        }
        machine.letter = letter;
        machine.start(code)?;
        Some(machine.letter)
    }

    fn start(&mut self, code: &'a [u8]) -> Option<()> {
        const MOST: u32 = 200_000;
        self.stack.clear();
        self.state = self.state.restarted();
        self.left = MOST;
        self.call(code, 0)
    }

    fn pop(&mut self) -> Option<i32> {
        self.stack.pop()
    }

    fn pop_index(&mut self) -> Option<usize> {
        usize::try_from(self.pop()?).ok()
    }

    fn push(&mut self, value: i32) -> Option<()> {
        const MOST: usize = 0x1_0000;
        self.stack.push(value);
        (self.stack.len() <= MOST).then_some(())
    }

    /// One of the three zones in use.
    fn zone(&self, which: usize) -> &Zone {
        if self.state.is_letter[which] { &self.letter } else { &self.twilight }
    }

    fn zone_mut(&mut self, which: usize) -> &mut Zone {
        if self.state.is_letter[which] { &mut self.letter } else { &mut self.twilight }
    }

    fn now(&self, which: usize, point: usize) -> Option<Pair> {
        self.zone(which).now.get(point).copied()
    }

    fn first(&self, which: usize, point: usize) -> Option<Pair> {
        self.zone(which).first.get(point).copied()
    }

    /// How a distance along the freedom is for the projection.
    fn meeting(&self) -> i32 {
        const LEAST: i32 = 0x400;
        let (freedom, projection) = (self.state.freedom, self.state.projection);
        let product =
            narrow((0..2).map(|axis| i64::from(freedom[axis]) * i64::from(projection[axis])).sum::<i64>() >> 14);
        if product.abs() < LEAST { 0x4000 } else { product }
    }

    /// How far to go along the freedom to go this far along the projection.
    fn step(&self, distance: i32) -> Pair {
        let meeting = self.meeting();
        self.state.freedom.map(|part| times_over(distance, part, meeting))
    }

    fn move_point(&mut self, which: usize, point: usize, distance: i32) -> Option<()> {
        let step = self.step(distance);
        self.shift(which, point, step, true)
    }

    fn shift(&mut self, which: usize, point: usize, step: Pair, touches: bool) -> Option<()> {
        let freedom = self.state.freedom;
        let zone = self.zone_mut(which);
        let place = zone.now.get_mut(point)?;
        for axis in (0..2).filter(|&axis| freedom[axis] != 0) {
            place[axis] = place[axis].wrapping_add(step[axis]);
            zone.touched[point][axis] |= touches;
        }
        Some(())
    }

    /// The distance between two points before the programs, from the units, which are more exact, if both have them.
    fn first_distance(&self, (from_zone, from): (usize, usize), (to_zone, to): (usize, usize)) -> Option<i32> {
        let axis = self.state.first_projection;
        if self.state.is_letter[from_zone] && self.state.is_letter[to_zone] {
            let distance = less(*self.zone(to_zone).units.get(to)?, *self.zone(from_zone).units.get(from)?);
            return Some(times_fixed(along(distance, axis), self.points_scale));
        }
        Some(along(less(self.first(to_zone, to)?, self.first(from_zone, from)?), axis))
    }

    fn distance_now(&self, (from_zone, from): (usize, usize), (to_zone, to): (usize, usize)) -> Option<i32> {
        Some(along(less(self.now(to_zone, to)?, self.now(from_zone, from)?), self.state.projection))
    }

    /// Takes a distance to the one that all the others have, when it is near.
    fn single(&self, distance: i32) -> i32 {
        let State { single, single_cut_in, .. } = self.state;
        let is_near = distance.wrapping_abs().wrapping_sub(single).wrapping_abs() < single_cut_in;
        if is_near { single * distance.signum() } else { distance }
    }

    /// Not shorter than the least distance, on the side of the first one.
    fn at_least(&self, distance: i32, first: i32) -> i32 {
        if first >= 0 { distance.max(self.state.least) } else { distance.min(-self.state.least) }
    }

    /// Does something to as many points of the stack as `SLOOP` said.
    fn for_points(&mut self, mut act: impl FnMut(&mut Self, usize) -> Option<()>) -> Option<()> {
        for _ in 0..std::mem::replace(&mut self.state.times, 1) {
            let point = self.pop_index()?;
            act(self, point)?;
        }
        Some(())
    }

    /// The direction from a point to another, or across it.
    fn line(&mut self, code: u8, is_first: bool, (from, to): (usize, usize)) -> Option<Pair> {
        let place = |which, point| if is_first { self.first(which, point) } else { self.now(which, point) };
        let [x, y] = less(place(1, to)?, place(2, from)?);
        Some(match (x, y) {
            (0, 0) => ACROSS,
            _ if code & 1 == 0 => direction([x, y]),
            _ => direction([y.wrapping_neg(), x]),
        })
    }

    fn call(&mut self, code: &'a [u8], depth: u32) -> Option<()> {
        const DEEPEST: u32 = 64;
        if depth > DEEPEST {
            return None;
        }
        let mut reader = Reader { code, at: 0 };
        while reader.at < code.len() {
            self.left = self.left.checked_sub(1)?;
            let code = reader.byte()?;
            match code {
                0x1B => reader.skip_if(false)?,
                0x1C => {
                    let distance = self.pop()?;
                    reader.jump(distance)?;
                }
                0x78 | 0x79 => {
                    let (is_true, distance) = (self.pop()? != 0, self.pop()?);
                    if is_true == (code == 0x78) {
                        reader.jump(distance)?;
                    }
                }
                0x58 => {
                    if self.pop()? == 0 {
                        reader.skip_if(true)?;
                    }
                }
                0x2A | 0x2B => {
                    let function = self.pop_index()?;
                    let times = if code == 0x2A { self.pop()? } else { 1 };
                    let body = (*self.functions.get(function)?)?;
                    for _ in 0..times {
                        self.left = self.left.checked_sub(1)?;
                        self.call(body, depth + 1)?;
                    }
                }
                0x2C => {
                    let function = self.pop_index()?;
                    *self.functions.get_mut(function)? = Some(reader.body()?);
                }
                0x89 => {
                    let added = u8::try_from(self.pop()?).ok()?;
                    self.added.push((added, reader.body()?));
                }
                0x40 | 0x41 | 0xB0..=0xBF => {
                    let count = if code < 0xB0 { reader.byte()? } else { (code & 7) + 1 };
                    let are_words = code == 0x41 || code >= 0xB8;
                    for _ in 0..count {
                        let value = if are_words { reader.word()? } else { reader.byte()?.into() };
                        self.push(value)?;
                    }
                }
                _ => {
                    if let Some(&(_, body)) = self.added.iter().rev().find(|&&(added, _)| added == code) {
                        self.call(body, depth + 1)?;
                    } else {
                        self.instruction(code)?;
                    }
                }
            }
        }
        Some(())
    }

    fn instruction(&mut self, code: u8) -> Option<()> {
        match code {
            0x00..=0x0E | 0x86 | 0x87 => self.choose_direction(code),
            0x10..=0x1A | 0x1D..=0x1F | 0x3D | 0x4D | 0x4E | 0x5E | 0x5F | 0x76 | 0x77 | 0x7A | 0x7C | 0x7D | 0x8E => {
                self.choose(code)
            }
            0x20..=0x26 | 0x8A => self.arrange(code),
            0x42..=0x45 | 0x70 | 0x73..=0x75 => self.keep(code),
            0x4B | 0x4C | 0x50..=0x57 | 0x5A..=0x5C | 0x60..=0x6F | 0x88 | 0x8B | 0x8C => self.calculate(code),
            0x0F | 0x27 | 0x29 | 0x46..=0x4A | 0x5D | 0x71 | 0x72 | 0x80..=0x82 => self.change_points(code),
            0x2E..=0x3C | 0x3E | 0x3F | 0xC0..=0xFF => self.place_points(code),
            // An end of an `IF` that was run, what only says how thin parts are drawn, and what does nothing.
            0x59 | 0x4F => Some(()),
            0x7E | 0x7F | 0x85 | 0x8D => self.pop().map(drop),
            _ => None,
        }
    }

    /// The directions along which points are measured and moved.
    fn choose_direction(&mut self, code: u8) -> Option<()> {
        let axis = if code & 1 == 0 { UP } else { ACROSS };
        let chosen = match code {
            0x00..=0x05 => axis,
            0x06..=0x09 | 0x86 | 0x87 => {
                let (from, to) = (self.pop_index()?, self.pop_index()?);
                if code >= 0x86 {
                    self.state.projection = self.line(code, false, (from, to))?;
                    self.state.first_projection = self.line(code, true, (from, to))?;
                    return Some(());
                }
                self.line(code, false, (from, to))?
            }
            0x0A | 0x0B => {
                let [y, x] = [self.pop()?, self.pop()?].map(|part| part << 16 >> 16);
                direction([x, y])
            }
            0x0C | 0x0D => {
                let [x, y] = if code == 0x0C { self.state.projection } else { self.state.freedom };
                self.push(x)?;
                return self.push(y);
            }
            _ => self.state.projection,
        };
        if matches!(code, 0x00..=0x03 | 0x06 | 0x07 | 0x0A) {
            (self.state.projection, self.state.first_projection) = (chosen, chosen);
        }
        if matches!(code, 0x00 | 0x01 | 0x04 | 0x05 | 0x08 | 0x09 | 0x0B | 0x0E) {
            self.state.freedom = chosen;
        }
        Some(())
    }

    fn choose(&mut self, code: u8) -> Option<()> {
        const DIAGONAL: i32 = 0x2D41;
        let to = |period, phase, threshold| Rounding::To { period, phase, threshold };
        match code {
            0x18 => self.state.rounding = Rounding::GRID,
            0x19 => self.state.rounding = to(64, 32, 32),
            0x3D => self.state.rounding = to(32, 0, 16),
            0x7A => self.state.rounding = Rounding::Off,
            0x7C => self.state.rounding = to(64, 0, 63),
            0x7D => self.state.rounding = to(64, 0, 0),
            0x4D | 0x4E => self.state.flips = code == 0x4D,
            _ => {
                let value = self.pop()?;
                match code {
                    0x10..=0x12 => self.state.references[usize::from(code - 0x10)] = usize::try_from(value).ok()?,
                    0x13..=0x15 => self.state.is_letter[usize::from(code - 0x13)] = value != 0,
                    0x16 => self.state.is_letter = [value != 0; 3],
                    0x17 => self.state.times = (value >= 0).then_some(value.min(0xFFFF))?,
                    0x1A => self.state.least = value,
                    0x1D => self.state.cut_in = value,
                    0x1E => self.state.single_cut_in = value,
                    0x1F => self.state.single = times_fixed(value, self.scale),
                    0x5E => self.state.delta_base = value,
                    0x5F => self.state.delta_shift = (0..=6).contains(&value).then_some(value)?,
                    0x76 => self.state.rounding = Rounding::described(value, 0x4000),
                    0x77 => self.state.rounding = Rounding::described(value, DIAGONAL),
                    _ => {
                        let (which, choice) = (value, self.pop()?);
                        if matches!(which, 1 | 2) && (choice == 0 || choice == which) {
                            self.state.control = self.state.control & !which | choice;
                        }
                    }
                }
            }
        }
        Some(())
    }

    fn arrange(&mut self, code: u8) -> Option<()> {
        let length = self.stack.len();
        match code {
            0x20 => self.push(*self.stack.last()?),
            0x21 => self.pop().map(drop),
            0x22 => {
                self.stack.clear();
                Some(())
            }
            0x23 => {
                self.stack.swap(length.checked_sub(2)?, length - 1);
                Some(())
            }
            0x24 => self.push(i32::try_from(length).ok()?),
            0x8A => {
                self.stack.get_mut(length.checked_sub(3)?..)?.rotate_left(1);
                Some(())
            }
            _ => {
                let from_top = self.pop_index()?;
                let place = self.stack.len().checked_sub(from_top).filter(|_| from_top > 0)?;
                let value = if code == 0x25 { self.stack[place] } else { self.stack.remove(place) };
                self.push(value)
            }
        }
    }

    /// The numbers of the program and the distances of the font.
    fn keep(&mut self, code: u8) -> Option<()> {
        match code {
            0x43 | 0x45 => {
                let from = if code == 0x43 { &self.storage } else { &self.distances };
                let place = usize::try_from(*self.stack.last()?).ok()?;
                *self.stack.last_mut()? = *from.get(place)?;
            }
            0x42 | 0x44 | 0x70 => {
                let (value, place) = (self.pop()?, self.pop_index()?);
                let value = if code == 0x70 { times_fixed(value, self.scale) } else { value };
                *if code == 0x42 { &mut self.storage } else { &mut self.distances }.get_mut(place)? = value;
            }
            _ => {
                for _ in 0..self.pop()? {
                    let (place, change) = (self.pop_index()?, self.pop()?);
                    if let Some(step) = self.delta(change, i32::from(code - 0x73)) {
                        let distance = self.distances.get_mut(place)?;
                        *distance = distance.wrapping_add(step);
                    }
                }
            }
        }
        Some(())
    }

    /// A change that is only for one size: which one, and how much.
    fn delta(&self, change: i32, group: i32) -> Option<i32> {
        let size = (change >> 4 & 0xF) + 16 * group;
        let step = (change & 0xF) - 8;
        let step = if step >= 0 { step + 1 } else { step };
        (self.size == size.wrapping_add(self.state.delta_base)).then(|| step * (1 << (6 - self.state.delta_shift)))
    }

    fn calculate(&mut self, code: u8) -> Option<()> {
        /// The version of the machine that fonts of the time look for.
        const VERSION: i32 = 35;
        if matches!(code, 0x4B | 0x4C) {
            return self.push(if code == 0x4B { self.size } else { self.size * 64 });
        }
        let last = self.pop()?;
        let value = match code {
            0x56 | 0x57 => i32::from((self.state.rounding.apply(last) & 64 != 0) == (code == 0x56)),
            0x5C => i32::from(last == 0),
            0x64 => last.wrapping_abs(),
            0x65 => last.wrapping_neg(),
            0x66 => last & -64,
            0x67 => last.wrapping_add(63) & -64,
            0x68..=0x6B => self.state.rounding.apply(last),
            0x6C..=0x6F => last,
            0x88 => (last & 1) * VERSION,
            _ => {
                let first = self.pop()?;
                match code {
                    0x50 => i32::from(first < last),
                    0x51 => i32::from(first <= last),
                    0x52 => i32::from(first > last),
                    0x53 => i32::from(first >= last),
                    0x54 => i32::from(first == last),
                    0x55 => i32::from(first != last),
                    0x5A => i32::from(first != 0 && last != 0),
                    0x5B => i32::from(first != 0 || last != 0),
                    0x60 => first.wrapping_add(last),
                    0x61 => first.wrapping_sub(last),
                    0x62 if last == 0 => return None,
                    0x62 => narrow(i64::from(first) * 64 / i64::from(last)),
                    0x63 => times_over(first, last, 64),
                    0x8B => first.max(last),
                    _ => first.min(last),
                }
            }
        };
        self.push(value)
    }

    fn change_points(&mut self, code: u8) -> Option<()> {
        match code {
            0x0F => self.cross(),
            0x27 => {
                let (second, first) = (self.pop_index()?, self.pop_index()?);
                let half = self.distance_now((1, first), (0, second))? / 2;
                self.move_point(1, first, half)?;
                self.move_point(0, second, -half)
            }
            0x29 => {
                let (point, freedom) = (self.pop_index()?, self.state.freedom);
                let touched = self.zone_mut(0).touched.get_mut(point)?;
                (0..2).filter(|&axis| freedom[axis] != 0).for_each(|axis| touched[axis] = false);
                Some(())
            }
            0x46 | 0x47 => {
                let point = self.pop_index()?;
                self.push(if code == 0x47 {
                    along(self.first(2, point)?, self.state.first_projection)
                } else {
                    along(self.now(2, point)?, self.state.projection)
                })
            }
            0x48 => {
                let (place, point) = (self.pop()?, self.pop_index()?);
                let step = place.wrapping_sub(along(self.now(2, point)?, self.state.projection));
                self.move_point(2, point, step)?;
                if !self.state.is_letter[2] {
                    self.twilight.first[point] = self.twilight.now[point];
                }
                Some(())
            }
            0x49 | 0x4A => {
                let (from, to) = (self.pop_index()?, self.pop_index()?);
                self.push(if code == 0x49 {
                    self.distance_now((1, from), (0, to))?
                } else {
                    self.first_distance((1, from), (0, to))?
                })
            }
            0x5D | 0x71 | 0x72 => {
                let group = if code == 0x5D { 0 } else { i32::from(code - 0x70) };
                for _ in 0..self.pop()? {
                    let (point, change) = (self.pop_index()?, self.pop()?);
                    if let Some(step) = self.delta(change, group) {
                        // Programs name points that some letters do not have.
                        let _ = self.move_point(0, point, step);
                    }
                }
                Some(())
            }
            0x80 => self.for_points(|machine, point| {
                let on_curve = machine.letter.on_curve.get_mut(point)?;
                *on_curve = !*on_curve;
                Some(())
            }),
            _ => {
                let (last, first) = (self.pop_index()?, self.pop_index()?);
                self.letter.on_curve.get_mut(first..=last)?.fill(code == 0x81);
                Some(())
            }
        }
    }

    /// Puts a point where two lines cross, or in the middle of them when they are almost side by side.
    fn cross(&mut self) -> Option<()> {
        let [b1, b0, a1, a0, point] =
            [self.pop_index()?, self.pop_index()?, self.pop_index()?, self.pop_index()?, self.pop_index()?];
        let (a0, a1, b0, b1) = (self.now(1, a0)?, self.now(1, a1)?, self.now(0, b0)?, self.now(0, b1)?);
        let (a, b, between) = (less(a1, a0), less(b1, b0), less(b0, a0));
        let crossed = |of: Pair| times_over(of[0], b[1].wrapping_neg(), 64).wrapping_add(times_over(of[1], b[0], 64));
        let (area, beside) = (crossed(a), times_over(a[0], b[0], 64).wrapping_add(times_over(a[1], b[1], 64)));
        let place = if 19 * i64::from(area).abs() > i64::from(beside).abs() {
            let far = crossed(between);
            add(a0, a.map(|part| times_over(far, part, area)))
        } else {
            [0, 1].map(|axis| add(add(a0, a1), add(b0, b1))[axis] / 4)
        };
        let zone = self.zone_mut(2);
        *zone.now.get_mut(point)? = place;
        zone.touched[point] = [true; 2];
        Some(())
    }

    fn place_points(&mut self, code: u8) -> Option<()> {
        match code {
            0x2E | 0x2F => {
                let point = self.pop_index()?;
                let place = along(self.now(0, point)?, self.state.projection);
                let step = if code == 0x2F { self.state.rounding.apply(place).wrapping_sub(place) } else { 0 };
                self.move_point(0, point, step)?;
                self.state.references[..2].fill(point);
                Some(())
            }
            0x30 | 0x31 => {
                interpolate(&mut self.letter, usize::from(code == 0x30));
                Some(())
            }
            0x32..=0x38 => self.shift_points(code),
            0x39 => self.keep_between(),
            0x3A | 0x3B => {
                let (distance, point) = (self.pop()?, self.pop_index()?);
                let reference = self.state.references[0];
                if !self.state.is_letter[1] {
                    let place = add(self.first(0, reference)?, self.step(distance));
                    *self.twilight.first.get_mut(point)? = place;
                    self.twilight.now[point] = place;
                }
                let now = self.distance_now((0, reference), (1, point))?;
                self.move_point(1, point, distance.wrapping_sub(now))?;
                self.follow(point, code == 0x3B);
                Some(())
            }
            0x3C => self.for_points(|machine, point| {
                let distance = machine.distance_now((0, machine.state.references[0]), (1, point))?;
                machine.move_point(1, point, distance.wrapping_neg())
            }),
            0x3E | 0x3F => {
                let (shared, point) = (self.pop_index()?, self.pop_index()?);
                let distance = *self.distances.get(shared)?;
                let mut wanted = distance;
                if !self.state.is_letter[0] {
                    let place = self.state.freedom.map(|part| times_over(distance, part, 0x4000));
                    *self.twilight.first.get_mut(point)? = place;
                    self.twilight.now[point] = place;
                }
                let place = along(self.now(0, point)?, self.state.projection);
                if code == 0x3F {
                    if wanted.wrapping_sub(place).wrapping_abs() > self.state.cut_in {
                        wanted = place;
                    }
                    wanted = self.state.rounding.apply(wanted);
                }
                self.move_point(0, point, wanted.wrapping_sub(place))?;
                self.state.references[..2].fill(point);
                Some(())
            }
            0xC0..=0xDF => {
                let (point, reference) = (self.pop_index()?, self.state.references[0]);
                let first = self.single(self.first_distance((0, reference), (1, point))?);
                self.set_distance(code, point, first, first)
            }
            _ => self.place_by_distance(code),
        }
    }

    /// `MIRP`: at the distance that the font gives, when the one of the letter is near it.
    fn place_by_distance(&mut self, code: u8) -> Option<()> {
        let (distance, point) = (self.pop()?, self.pop_index()?);
        let mut wanted = match distance {
            -1 => 0,
            _ => *self.distances.get(usize::try_from(distance).ok()?)?,
        };
        wanted = self.single(wanted);
        let reference = self.state.references[0];
        if !self.state.is_letter[1] {
            let step = self.state.freedom.map(|part| times_over(wanted, part, 0x4000));
            let place = add(self.first(0, reference)?, step);
            *self.twilight.first.get_mut(point)? = place;
            self.twilight.now[point] = place;
        }
        let first = along(less(self.first(1, point)?, self.first(0, reference)?), self.state.first_projection);
        if self.state.flips && (first < 0) != (wanted < 0) {
            wanted = wanted.wrapping_neg();
        }
        let is_far = wanted.wrapping_sub(first).wrapping_abs() > self.state.cut_in;
        if code & 4 != 0 && self.state.is_letter[0] == self.state.is_letter[1] && is_far {
            wanted = first;
        }
        self.set_distance(code, point, wanted, first)
    }

    /// The end of `MDRP` and `MIRP`: the distance rounded, and not too short, if the instruction says so.
    fn set_distance(&mut self, code: u8, point: usize, wanted: i32, first: i32) -> Option<()> {
        let mut wanted = if code & 4 == 0 { wanted } else { self.state.rounding.apply(wanted) };
        if code & 8 != 0 {
            wanted = self.at_least(wanted, first);
        }
        let now = self.distance_now((0, self.state.references[0]), (1, point))?;
        self.move_point(1, point, wanted.wrapping_sub(now))?;
        self.follow(point, code & 16 != 0);
        Some(())
    }

    fn follow(&mut self, point: usize, is_next_start: bool) {
        let start = self.state.references[0];
        self.state.references = [if is_next_start { point } else { start }, start, point];
    }

    /// Moves points as a reference was moved, or by a distance (`SHPIX`).
    fn shift_points(&mut self, code: u8) -> Option<()> {
        if code == 0x38 {
            let distance = self.pop()?;
            let step = self.state.freedom.map(|part| times_over(distance, part, 0x4000));
            return self.for_points(|machine, point| machine.shift(2, point, step, true));
        }
        let (which, reference) =
            if code & 1 == 0 { (1, self.state.references[2]) } else { (0, self.state.references[1]) };
        let moved = less(self.now(which, reference)?, self.first(which, reference)?);
        let step = self.step(along(moved, self.state.projection));
        if code < 0x34 {
            return self.for_points(|machine, point| machine.shift(2, point, step, true));
        }
        let asked = self.pop_index()?;
        let zone = self.zone(2);
        let points = if code >= 0x36 {
            0..zone.ends.last().map_or(zone.now.len(), |&last| last + 1)
        } else {
            let start = if asked == 0 { 0 } else { zone.ends.get(asked - 1)? + 1 };
            start..zone.ends.get(asked)? + 1
        };
        let is_same_zone = self.state.is_letter[which] == self.state.is_letter[2];
        for point in points.filter(|&point| !(is_same_zone && point == reference)) {
            self.shift(2, point, step, code < 0x36)?;
        }
        Some(())
    }

    /// `IP`: points keep their places between the two references.
    fn keep_between(&mut self) -> Option<()> {
        let [_, start, end] = self.state.references;
        let has_units = self.state.is_letter == [true; 3];
        let place = |machine: &Self, which: usize, point: usize| {
            let zone = machine.zone(which);
            if has_units { zone.units.get(point).copied() } else { zone.first.get(point).copied() }
        };
        let axis = self.state.first_projection;
        let base = place(self, 0, start)?;
        let whole = place(self, 1, end).map_or(0, |end| along(less(end, base), axis));
        let whole_now = self.distance_now((0, start), (1, end)).unwrap_or(0);
        self.for_points(|machine, point| {
            let Some(from) = place(machine, 2, point) else { return Some(()) };
            let first = along(less(from, base), axis);
            let now = machine.distance_now((0, start), (2, point))?;
            let wanted = match (first, whole) {
                (0, _) => 0,
                (_, 0) if has_units => times_fixed(first, machine.points_scale),
                (_, 0) => first,
                _ => times_over(first, whole_now, whole),
            };
            machine.move_point(2, point, wanted.wrapping_sub(now))
        })
    }
}

/// `IUP`: the points of each contour that were not touched go with the ones around them.
fn interpolate(zone: &mut Zone, axis: usize) {
    let mut start = 0;
    for &end in &zone.ends {
        let touched: Vec<usize> = (start..=end).filter(|&point| zone.touched[point][axis]).collect();
        for (index, &from) in touched.iter().enumerate() {
            let to = touched[(index + 1) % touched.len()];
            let mut point = from;
            loop {
                point = if point == end { start } else { point + 1 };
                if point == to {
                    break;
                }
                zone.now[point][axis] = between(zone, axis, (from, to), point);
            }
        }
        start = end + 1;
    }
}

/// Where a point goes, from two of the same contour that were moved.
fn between(zone: &Zone, axis: usize, (from, to): (usize, usize), point: usize) -> i32 {
    let units = |point: usize| zone.units[point][axis];
    let (low, high) = if units(from) > units(to) { (to, from) } else { (from, to) };
    let (first, now) = (|point: usize| zone.first[point][axis], |point: usize| zone.now[point][axis]);
    let moved = |by: usize| first(point).wrapping_add(now(by).wrapping_sub(first(by)));
    if first(point) <= first(low) {
        moved(low)
    } else if first(point) >= first(high) {
        moved(high)
    } else if now(low) == now(high) || units(low) == units(high) {
        now(low)
    } else {
        let scale = times_over(now(high).wrapping_sub(now(low)), 0x1_0000, units(high).wrapping_sub(units(low)));
        now(low).wrapping_add(times_fixed(units(point).wrapping_sub(units(low)), scale))
    }
}
