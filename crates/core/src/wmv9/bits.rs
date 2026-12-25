//! The bits of a frame, and the codes of variable length in them.

use super::tables::{self, Table};

pub struct Bits<'a> {
    data: &'a [u8],
    /// In bits.
    place: usize,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, place: 0 }
    }

    /// The next 32 bits, with zeros after the end.
    fn next(&self) -> u32 {
        let start = self.place / 8;
        let mut bytes = [0; 8];
        if let Some(whole) = self.data.get(start..start + 8) {
            bytes.copy_from_slice(whole);
        } else {
            let rest = self.data.get(start..).unwrap_or_default();
            bytes[..rest.len()].copy_from_slice(rest);
        }
        (u64::from_be_bytes(bytes) << (self.place % 8) >> 32) as u32
    }

    /// A number of up to 32 bits.
    pub fn number(&mut self, count: u32) -> i32 {
        let number = self.next().checked_shr(32 - count).unwrap_or(0);
        self.place += count as usize;
        number.cast_signed()
    }

    pub fn flag(&mut self) -> bool {
        self.number(1) != 0
    }

    /// How many zeros there are before a one, which is not looked for after so many.
    pub fn zeros(&mut self, limit: usize) -> usize {
        (0..limit).take_while(|_| !self.flag()).count()
    }

    /// 0, 1 or 2, which are `0`, `10` and `11`.
    pub fn choice(&mut self) -> usize {
        if self.flag() { 1 + usize::from(self.flag()) } else { 0 }
    }

    pub fn is_over(&self) -> bool {
        self.place > self.data.len() * 8
    }
}

/// A table of codes, ready to be searched.
pub struct Codes {
    /// The symbol and the length for each beginning of this many bits, or no length for a longer code.
    short: Vec<(u8, u8)>,
    /// All of them, in order, as if they had 32 bits: the code, the length and the symbol.
    all: Vec<(u32, u8, u8)>,
}

const SHORT: u32 = 10;

impl Codes {
    pub fn new(table: &Table) -> Self {
        let mut all: Vec<(u32, u8, u8)> = (0..=u8::MAX)
            .zip(table.codes.iter().zip(table.lengths))
            .map(|(symbol, (&code, &length))| (code << (32 - u32::from(length)), length, symbol))
            .collect();
        all.sort_unstable();
        Self::prepare(all)
    }

    /// From each symbol and its length, in the order of the codes, which are all used.
    pub fn in_order(symbols: impl Iterator<Item = (u8, u8)>) -> Self {
        let mut next = 0u32;
        let codes = symbols.map(|(symbol, length)| {
            let code = next;
            next = next.wrapping_add(1 << (32 - u32::from(length)));
            (code, length, symbol)
        });
        Self::prepare(codes.collect())
    }

    fn prepare(all: Vec<(u32, u8, u8)>) -> Self {
        let mut codes = Self { short: Vec::new(), all };
        codes.short = (0..1 << SHORT)
            .map(|start: u32| {
                let (symbol, length) = codes.search(start << (32 - SHORT)).unwrap_or_default();
                if u32::from(length) > SHORT { (0, 0) } else { (symbol, length) }
            })
            .collect();
        codes
    }

    fn search(&self, bits: u32) -> Option<(u8, u8)> {
        let after = self.all.partition_point(|&(code, ..)| code <= bits);
        let (code, length, symbol) = *self.all.get(after.checked_sub(1)?)?;
        ((code ^ bits).leading_zeros() >= u32::from(length)).then_some((symbol, length))
    }

    /// The symbol of the next code. None is the one of damaged data.
    pub fn read(&self, bits: &mut Bits) -> Option<usize> {
        let next = bits.next();
        let (symbol, length) = match self.short[(next >> (32 - SHORT)) as usize] {
            (_, 0) => self.search(next)?,
            short => short,
        };
        bits.place += usize::from(length);
        Some(symbol.into())
    }
}

/// All the tables.
pub struct Books {
    plane_modes: Codes,
    pairs: Codes,
    sixes: Codes,
    pub coded_whole: Codes,
    pub coded: [Codes; 4],
    pub motion: [Codes; 4],
    pub splits_of_macroblock: [Codes; 3],
    pub splits_of_block: [Codes; 3],
    pub quarters: [Codes; 3],
    /// For the light and for the color.
    pub first: [[Codes; 2]; 2],
    pub levels: [Codes; 8],
}

impl Books {
    pub fn new() -> Self {
        Self {
            plane_modes: Codes::new(&tables::PLANE_MODES),
            pairs: Codes::new(&tables::PAIRS),
            sixes: Codes::new(&tables::SIXES),
            coded_whole: Codes::new(&tables::CODED_WHOLE),
            coded: tables::CODED.each_ref().map(Codes::new),
            motion: tables::MOTION.each_ref().map(Codes::new),
            splits_of_macroblock: tables::SPLITS_OF_MACROBLOCK.each_ref().map(Codes::new),
            splits_of_block: tables::SPLITS_OF_BLOCK.each_ref().map(Codes::new),
            quarters: tables::QUARTERS.each_ref().map(Codes::new),
            first: [&tables::FIRST_LIGHT, &tables::FIRST_COLOR].map(|both| both.each_ref().map(Codes::new)),
            levels: tables::LEVELS.each_ref().map(Codes::new),
        }
    }
}

/// A flag for each macroblock.
pub enum Plane {
    /// Each one is with its macroblock.
    Apart,
    Together(Vec<bool>),
}

impl Plane {
    pub fn flag(&self, index: usize, bits: &mut Bits) -> bool {
        match self {
            Self::Apart => bits.flag(),
            Self::Together(flags) => flags[index],
        }
    }

    pub fn read(bits: &mut Bits, books: &Books, width: usize, height: usize) -> Option<Self> {
        let is_inverted = bits.flag();
        let mode = books.plane_modes.read(bits)?;
        let mut flags = vec![false; width * height];
        match mode {
            0 => return Some(Self::Apart),
            1 | 2 => {
                let single = flags.len() % 2;
                if single == 1 {
                    flags[0] = bits.flag();
                }
                for pair in flags[single..].as_chunks_mut::<2>().0 {
                    let code = books.pairs.read(bits)?;
                    *pair = [code & 1 != 0, code & 2 != 0];
                }
            }
            3 | 4 => {
                // Six at a time, in a rectangle that is 2 wide or 3 wide.
                let (wide, high) = if height.is_multiple_of(3) && !width.is_multiple_of(3) { (2, 3) } else { (3, 2) };
                let (left, top) = (width % wide, height % high);
                for y in (top..height).step_by(high) {
                    for x in (left..width).step_by(wide) {
                        let code = books.sixes.read(bits)?;
                        for bit in 0..6 {
                            flags[(y + bit / wide) * width + x + bit % wide] = code >> bit & 1 != 0;
                        }
                    }
                }
                read_columns(bits, &mut flags, width, 0..left);
                read_rows(bits, &mut flags[..top * width], width, left);
            }
            5 => read_rows(bits, &mut flags, width, 0),
            _ => read_columns(bits, &mut flags, width, 0..width),
        }
        if matches!(mode, 2 | 4) {
            // Each one is told from the ones before it: the one on the left, or the one above when both differ from it.
            for index in 0..flags.len() {
                let (x, y) = (index % width, index / width);
                let guess = match (x, y) {
                    (0, 0) => is_inverted,
                    (_, 0) => flags[index - 1],
                    (0, _) => flags[index - width],
                    _ if flags[index - 1] != flags[index - width] => is_inverted,
                    _ => flags[index - 1],
                };
                flags[index] ^= guess;
            }
        } else if is_inverted {
            flags.iter_mut().for_each(|flag| *flag = !*flag);
        }
        Some(Self::Together(flags))
    }
}

/// Each row, from a column, says first whether it has any flag.
fn read_rows(bits: &mut Bits, flags: &mut [bool], width: usize, left: usize) {
    for row in flags.chunks_exact_mut(width) {
        if bits.flag() {
            row[left..].iter_mut().for_each(|flag| *flag = bits.flag());
        }
    }
}

fn read_columns(bits: &mut Bits, flags: &mut [bool], width: usize, columns: std::ops::Range<usize>) {
    for x in columns {
        if bits.flag() {
            flags.iter_mut().skip(x).step_by(width).for_each(|flag| *flag = bits.flag());
        }
    }
}
