//! Reads the music of MP3 files: MPEG-1 layer III with 44100 moments in a second, which is what games have. What the
//! standard calls intensity stereo is not known: those files play with what is only on their left side.

mod tables;

use std::collections::VecDeque;
use std::sync::OnceLock;

use crate::sound::CHANNELS;

/// The bands into which each channel is divided, and the values of each one in a granule, which is half of a frame.
const BANDS: usize = 32;
const VALUES: usize = 18;
const LINES: usize = BANDS * VALUES;

/// Where the groups of lines that share a scale start.
const LONG_GROUPS: [usize; 23] =
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 52, 62, 74, 90, 110, 134, 162, 196, 238, 288, 342, 418, 576];
/// The same for each of the three windows of a short block.
const SHORT_GROUPS: [usize; 14] = [0, 4, 8, 12, 16, 22, 30, 40, 52, 66, 84, 106, 136, 192];
/// In a mixed block, the groups that are long, and the first one that is short after them, at the same line.
const MIXED_LONG: usize = 8;
const MIXED_SHORT: usize = 3;

/// The kind of block with three short windows.
const SHORT: usize = 2;

/// What the first bytes of a frame say.
#[derive(Clone, Copy, Debug)]
struct Header {
    /// Of the whole frame, in bytes.
    size: usize,
    is_mono: bool,
    /// The channels are the sum and the difference of the sides.
    has_sides_mixed: bool,
    has_checksum: bool,
}

impl Header {
    const SIZE: usize = 4;

    fn read(file: &[u8], at: usize) -> Option<Self> {
        const RATES: [usize; 14] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
        const JOINT: u8 = 1;
        const MONO: u8 = 3;
        let &[first, second, third, fourth] = file.get(at..)?.first_chunk()?;
        // The mark, version 1, layer III, and 44100 moments in a second.
        if first != 0xFF || second & 0xFE != 0xFA || third & 0x0C != 0 {
            return None;
        }
        let rate = RATES.get(usize::from(third >> 4).checked_sub(1)?)?;
        let mode = fourth >> 6;
        Some(Self {
            size: 144_000 * rate / 44_100 + usize::from(third >> 1 & 1),
            is_mono: mode == MONO,
            has_sides_mixed: mode == JOINT && fourth & 0x20 != 0,
            has_checksum: second & 1 == 0,
        })
    }

    /// The bytes that say how the sound of the frame is stored.
    const fn description_size(self) -> usize {
        if self.is_mono { 17 } else { 32 }
    }

    /// Where the sound starts in the frame.
    const fn sound_at(self) -> usize {
        Self::SIZE + if self.has_checksum { 2 } else { 0 } + self.description_size()
    }
}

/// Reads bits, from the highest one of each byte. After the end there are only zeros.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    /// The next 32 bits, which stay to be read.
    fn peek(&self) -> u32 {
        let from = self.data.get(self.at / 8..).unwrap_or_default();
        let bytes = (0..5).fold(0_u64, |all, index| all << 8 | u64::from(from.get(index).copied().unwrap_or(0)));
        ((bytes << (24 + self.at % 8)) >> 32) as u32
    }

    /// Up to 16 bits.
    fn take(&mut self, count: u32) -> u16 {
        let [low, high, ..] = (u64::from(self.peek()) >> (32 - count)).to_le_bytes();
        self.at += count as usize;
        u16::from_le_bytes([low, high])
    }

    fn take_flag(&mut self) -> bool {
        self.take(1) != 0
    }

    /// A number whose size depends on `count`, from the smallest one.
    fn take_size(&mut self, count: u32) -> usize {
        usize::from(self.take(count))
    }
}

/// How a channel is stored in a granule.
#[derive(Clone, Copy, Debug, Default)]
struct Granule {
    /// Of the scales and of the values together.
    bits: usize,
    /// How many pairs come before the values that are at most one.
    pair_count: usize,
    gain: u16,
    scale_sizes: usize,
    /// The kind of block: 0 for the usual one, 1 and 3 for the ones before and after short ones.
    kind: usize,
    is_mixed: bool,
    tables: [usize; 3],
    /// How much quieter each window of a short block is.
    window_gains: [u16; 3],
    /// The groups of the first two regions, each one with its table.
    regions: [usize; 2],
    has_high_boost: bool,
    has_big_scales: bool,
    has_plain_ones: bool,
}

impl Granule {
    fn read(bits: &mut Bits) -> Self {
        let mut granule = Self {
            bits: bits.take_size(12),
            pair_count: bits.take_size(9),
            gain: bits.take(8),
            scale_sizes: bits.take_size(4),
            ..Self::default()
        };
        if bits.take_flag() {
            granule.kind = bits.take_size(2);
            granule.is_mixed = bits.take_flag();
            granule.tables = [bits.take_size(5), bits.take_size(5), 0];
            granule.window_gains = [bits.take(3), bits.take(3), bits.take(3)];
        } else {
            granule.tables = [bits.take_size(5), bits.take_size(5), bits.take_size(5)];
            granule.regions = [bits.take_size(4), bits.take_size(3)];
        }
        granule.has_high_boost = bits.take_flag();
        granule.has_big_scales = bits.take_flag();
        granule.has_plain_ones = bits.take_flag();
        granule
    }

    fn is_short(&self) -> bool {
        self.kind == SHORT
    }

    /// The lines where the second and the third table start.
    fn region_starts(&self) -> [usize; 2] {
        if self.kind != 0 {
            return [36, LINES];
        }
        let first = self.regions[0] + 1;
        [first, first + self.regions[1] + 1].map(|group| LONG_GROUPS[group.min(22)])
    }

    /// The groups in the order in which they are stored: the first line, how many there are, and the window of a short
    /// one.
    fn groups(&self) -> Vec<(usize, usize, Option<usize>)> {
        let long = |count: usize| (0..count).map(|group| (LONG_GROUPS[group], LONG_GROUPS[group + 1], None));
        let short = |from: usize| {
            (from..13).flat_map(|group| {
                (0..3).map(move |window| (SHORT_GROUPS[group], SHORT_GROUPS[group + 1], Some(window)))
            })
        };
        let all: Vec<_> = match (self.is_short(), self.is_mixed) {
            (false, _) => long(22).collect(),
            (true, false) => short(0).collect(),
            (true, true) => long(MIXED_LONG).chain(short(MIXED_SHORT)).collect(),
        };
        all.into_iter().map(|(start, end, window)| (start, end - start, window)).collect()
    }
}

/// The scale of each group, in the order of `Granule::groups`. The last ones have none.
type Scales = [u8; 39];

fn read_scales(bits: &mut Bits, granule: &Granule, kept: Option<(&Scales, usize)>) -> Scales {
    const SIZES: [[u32; 2]; 16] = [
        [0, 0],
        [0, 1],
        [0, 2],
        [0, 3],
        [3, 0],
        [1, 1],
        [1, 2],
        [1, 3],
        [2, 1],
        [2, 2],
        [2, 3],
        [3, 1],
        [3, 2],
        [3, 3],
        [4, 2],
        [4, 3],
    ];
    /// The parts of a long block that may stay as in the granule before, with a flag for each one.
    const PARTS: [usize; 5] = [0, 6, 11, 16, 21];
    let (first, all) = match (granule.is_short(), granule.is_mixed) {
        (false, _) => (11, 21),
        (true, false) => (18, 36),
        (true, true) => (17, 35),
    };
    let mut scales = [0; 39];
    for (index, scale) in scales[..all].iter_mut().enumerate() {
        if let Some((before, flags)) = kept
            && !granule.is_short()
            && let Some(part) = PARTS.windows(2).position(|part| (part[0]..part[1]).contains(&index))
            && flags & 8 >> part != 0
        {
            *scale = before[index];
            continue;
        }
        *scale = bits.take(SIZES[granule.scale_sizes][usize::from(index >= first)]).to_le_bytes()[0];
    }
    scales
}

/// Codes of different sizes, in order.
struct Codes {
    /// Where each one starts, at the highest bits.
    starts: Vec<u32>,
    sizes: Vec<u8>,
    values: Vec<u8>,
}

impl Codes {
    fn new(sizes: &[u8], values: &[u8]) -> Self {
        let mut next = 0_u32;
        let starts = sizes.iter().map(|&size| {
            let start = next;
            // After the last one it is zero again.
            next = next.wrapping_add(1 << (32 - u32::from(size)));
            start
        });
        Self { starts: starts.collect(), sizes: sizes.to_vec(), values: values.to_vec() }
    }

    fn read(&self, bits: &mut Bits) -> u8 {
        let ahead = bits.peek();
        let index = self.starts.partition_point(|&start| start <= ahead) - 1;
        bits.at += usize::from(self.sizes[index]);
        self.values[index]
    }
}

/// What is calculated once.
struct Tables {
    pairs: Vec<Codes>,
    /// Four values of at most one, in the four bits of each.
    ones: Codes,
    /// How each value of a long and of a short block adds to each moment.
    long: [[f32; VALUES]; 36],
    short: [[f32; 6]; 12],
    /// By the kind of block.
    windows: [[f32; 36]; 4],
    /// How each band adds to each value of the synthesis, and its window.
    synthesis: [[f32; BANDS]; 64],
    window: [f32; 512],
    /// How the lines near the limit of two bands mix.
    near: [(f32, f32); 8],
}

#[expect(clippy::cast_possible_truncation, clippy::cast_precision_loss, reason = "small numbers, and tables of `f32`")]
fn tables() -> &'static Tables {
    use std::f64::consts::PI;
    static TABLES: OnceLock<Tables> = OnceLock::new();
    const ONES_SIZES: [u8; 16] = [6, 6, 6, 6, 6, 6, 5, 5, 5, 5, 5, 4, 4, 4, 4, 1];
    const ONES: [u8; 16] = [11, 15, 13, 14, 7, 5, 9, 6, 3, 10, 12, 2, 1, 4, 8, 0];
    let cosine = |angle: f64| angle.cos() as f32;
    TABLES.get_or_init(|| {
        let mut at = 0;
        let pairs = tables::CODE_COUNTS.iter().map(|count| {
            let range = at..at + count;
            at += count;
            Codes::new(&tables::CODE_SIZES[range.clone()], &tables::CODE_PAIRS[range])
        });
        let block = |moment: usize, value: usize, size: usize| {
            cosine(PI / (2 * size) as f64 * ((2 * moment + 1 + size / 2) * (2 * value + 1)) as f64)
        };
        let half = |moment: usize, size: usize| (PI / size as f64 * (moment as f64 + 0.5)).sin() as f32;
        let before_short = |moment: usize| match moment {
            0..18 => half(moment, 36),
            18..24 => 1.0,
            24..30 => half(moment - 18, 12),
            _ => 0.0,
        };
        Tables {
            pairs: pairs.collect(),
            ones: Codes::new(&ONES_SIZES, &ONES),
            long: std::array::from_fn(|moment| std::array::from_fn(|value| block(moment, value, 36))),
            short: std::array::from_fn(|moment| std::array::from_fn(|value| block(moment, value, 12))),
            windows: [
                std::array::from_fn(|moment| half(moment, 36)),
                std::array::from_fn(before_short),
                std::array::from_fn(|moment| if moment < 12 { half(moment, 12) } else { 0.0 }),
                std::array::from_fn(|moment| before_short(35 - moment)),
            ],
            synthesis: std::array::from_fn(|value| {
                std::array::from_fn(|band| cosine(((16 + value) * (2 * band + 1)) as f64 * PI / 64.0))
            }),
            window: std::array::from_fn(|index| {
                // The second half is the first one backwards. The signs change with each 64.
                let value = tables::WINDOW[index.min(512 - index)] as f32 / 65_536.0;
                if index > 256 && index % 64 != 0 { -value } else { value }
            }),
            near: [-0.6, -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142, -0.0037].map(|value: f64| {
                let size = (1.0 + value * value).sqrt();
                ((1.0 / size) as f32, (value / size) as f32)
            }),
        }
    })
}

/// Adds the sign that follows a value, if it is not zero.
fn signed(value: u16, bits: &mut Bits) -> f32 {
    let value = f32::from(value);
    if value != 0.0 && bits.take_flag() { -value } else { value }
}

/// The values of a granule as they are stored, until this bit.
fn read_values(bits: &mut Bits, granule: &Granule, end: usize) -> [f32; LINES] {
    /// Which codes each table uses, and how many bits follow the values of 15.
    const TABLES: [(usize, u32); 32] = [
        (0, 0),
        (1, 0),
        (2, 0),
        (3, 0),
        (0, 0),
        (4, 0),
        (5, 0),
        (6, 0),
        (7, 0),
        (8, 0),
        (9, 0),
        (10, 0),
        (11, 0),
        (12, 0),
        (0, 0),
        (13, 0),
        (14, 1),
        (14, 2),
        (14, 3),
        (14, 4),
        (14, 6),
        (14, 8),
        (14, 10),
        (14, 13),
        (15, 4),
        (15, 5),
        (15, 6),
        (15, 7),
        (15, 8),
        (15, 9),
        (15, 11),
        (15, 13),
    ];
    let codes = tables();
    let mut values = [0.0; LINES];
    let starts = granule.region_starts();
    let mut line = 0;
    let pairs_end = (granule.pair_count * 2).min(LINES);
    while line < pairs_end && bits.at < end {
        let region = starts.iter().filter(|&&start| line >= start).count();
        let (codes_of, more) = TABLES[granule.tables[region]];
        // The table 0 has no codes: all its values are zero.
        if codes_of != 0 {
            let pair = codes.pairs[codes_of - 1].read(bits);
            for (index, value) in [pair >> 4, pair & 15].into_iter().enumerate() {
                let extra = if value == 15 && more > 0 { bits.take(more) } else { 0 };
                values[line + index] = signed(u16::from(value) + extra, bits);
            }
        }
        line += 2;
    }
    while line + 4 <= LINES && bits.at < end {
        let ones = if granule.has_plain_ones { 15 - bits.take(4).to_le_bytes()[0] } else { codes.ones.read(bits) };
        for index in 0..4 {
            values[line + index] = signed(u16::from(ones >> (3 - index) & 1), bits);
        }
        // The last ones may go past the end, and then they are not real.
        if bits.at > end {
            values[line..line + 4].fill(0.0);
        }
        line += 4;
    }
    values
}

/// Gives each value its real size, and puts the three windows of short blocks side by side.
fn scale_values(values: &[f32; LINES], granule: &Granule, scales: &Scales) -> [f32; LINES] {
    const HIGH_BOOST: [u8; 22] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2, 0];
    let mut result = [0.0; LINES];
    let mut from = 0;
    for (index, (start, count, window)) in granule.groups().into_iter().enumerate() {
        let boost = if granule.has_high_boost && !granule.is_short() { HIGH_BOOST[index] } else { 0 };
        let scale = i16::from(scales[index] + boost) * if granule.has_big_scales { 4 } else { 2 };
        let quieter = window.map_or(0, |window| 8 * granule.window_gains[window].cast_signed());
        // In quarters of a power of two.
        let size = 2_f32.powf(f32::from(granule.gain.cast_signed() - 210 - scale - quieter) / 4.0);
        for (index, &value) in values[from..from + count].iter().enumerate() {
            if value != 0.0 {
                let place = window.map_or(start + index, |window| 3 * (start + index) + window);
                result[place] = value * value.abs().cbrt() * size;
            }
        }
        from += count;
    }
    result
}

/// What a channel remembers between granules.
struct Channel {
    /// The second half of the last blocks, which is added to the first one of the next.
    overlap: [f32; LINES],
    /// The last values of the synthesis, from `newest` on, and around.
    history: [f32; 1024],
    newest: usize,
}

impl Channel {
    const fn new() -> Self {
        Self { overlap: [0.0; LINES], history: [0.0; 1024], newest: 0 }
    }

    /// Turns the lines of a granule into its moments.
    fn synthesize(&mut self, mut lines: [f32; LINES], granule: &Granule) -> [f32; LINES] {
        let tables = tables();
        // Between long blocks, the lines at both sides of the limit of two bands were mixed.
        let limits = match (granule.is_short(), granule.is_mixed) {
            (false, _) => BANDS - 1,
            (true, true) => 1,
            (true, false) => 0,
        };
        for limit in (1..=limits).map(|band| band * VALUES) {
            for (index, (own, other)) in tables.near.iter().enumerate() {
                let (below, above) = (lines[limit - 1 - index], lines[limit + index]);
                lines[limit - 1 - index] = below * own - above * other;
                lines[limit + index] = above * own + below * other;
            }
        }
        let mut result = [0.0; LINES];
        let mut bands = [[0.0; BANDS]; VALUES];
        for (band, values) in lines.as_chunks::<VALUES>().0.iter().enumerate() {
            let kind = if granule.is_mixed && band < 2 { 0 } else { granule.kind };
            let block = if kind == SHORT { short_block(values, tables) } else { long_block(values, kind, tables) };
            let overlap = &mut self.overlap[band * VALUES..][..VALUES];
            for (moment, overlap) in overlap.iter_mut().enumerate() {
                let value = block[moment] + *overlap;
                bands[moment][band] = if band % 2 == 1 && moment % 2 == 1 { -value } else { value };
                *overlap = block[VALUES + moment];
            }
        }
        for (bands, out) in bands.iter().zip(result.as_chunks_mut::<BANDS>().0) {
            self.newest = (self.newest + 1024 - 64) % 1024;
            for (value, angles) in self.history[self.newest..][..64].iter_mut().zip(&tables.synthesis) {
                *value = angles.iter().zip(bands).map(|(angle, band)| angle * band).sum();
            }
            for (index, out) in out.iter_mut().enumerate() {
                let part = |half: usize| {
                    let at = half / 2 * 128 + half % 2 * 96 + index;
                    self.history[(self.newest + at) % 1024] * tables.window[half * BANDS + index]
                };
                *out = (0..16).map(part).sum::<f32>() * 32_768.0;
            }
        }
        result
    }
}

fn long_block(values: &[f32; VALUES], kind: usize, tables: &Tables) -> [f32; 36] {
    if values.iter().all(|&value| value == 0.0) {
        return [0.0; 36];
    }
    std::array::from_fn(|moment| {
        let sum: f32 = tables.long[moment].iter().zip(values).map(|(angle, value)| angle * value).sum();
        sum * tables.windows[kind][moment]
    })
}

/// Three small blocks, one after the other, in the middle of the place of a long one.
fn short_block(values: &[f32; VALUES], tables: &Tables) -> [f32; 36] {
    let mut result = [0.0; 36];
    for window in 0..3 {
        for moment in 0..12 {
            let sum: f32 =
                tables.short[moment].iter().enumerate().map(|(index, angle)| angle * values[3 * index + window]).sum();
            result[6 + 6 * window + moment] += sum * tables.windows[SHORT][moment];
        }
    }
    result
}

/// An MP3 file, and where it is being played.
pub struct Decoder {
    file: Vec<u8>,
    /// The first frame with sound, and the next one.
    start: usize,
    at: usize,
    /// The end of the sound of the last frames, where the one of the next may start.
    kept: Vec<u8>,
    channels: [Channel; CHANNELS],
    /// What was read and was not asked for yet.
    ready: VecDeque<[f32; CHANNELS]>,
}

impl Decoder {
    /// `None` for what is not music that it can play.
    #[must_use]
    pub fn new(file: Vec<u8>) -> Option<Self> {
        let mut start = 0;
        if let Some(&[b'I', b'D', b'3', _, _, _, a, b, c, d]) = file.first_chunk() {
            // The size of the names of the song, with 7 bits in each byte.
            start = 10 + [a, b, c, d].iter().fold(0, |size, &byte| size << 7 | usize::from(byte & 0x7F));
        }
        // The music starts there, or after some zeros. Farther, it could be the sound of a film.
        start += file.get(start..)?.iter().take_while(|&&byte| byte == 0).count();
        let header = Header::read(&file, start)?;
        // The first frame may have no sound, and only say how long the file is.
        let mark = file.get(start + header.sound_at()..)?.first_chunk::<4>();
        if mark.is_some_and(|mark| mark == b"Xing" || mark == b"Info") {
            start += header.size;
        }
        Some(Self {
            file,
            start,
            at: start,
            kept: Vec::new(),
            channels: [const { Channel::new() }; CHANNELS],
            ready: VecDeque::new(),
        })
    }

    /// Returns to the start.
    pub fn rewind(&mut self) {
        self.at = self.start;
        self.kept.clear();
        self.channels = [const { Channel::new() }; CHANNELS];
        self.ready.clear();
    }

    /// The next moments, as numbers of 16 bits. There are fewer than asked for only at the end.
    pub fn next(&mut self, count: usize) -> Vec<[f32; CHANNELS]> {
        while self.ready.len() < count && self.read_frame().is_some() {}
        self.ready.drain(..count.min(self.ready.len())).collect()
    }

    /// `None` at the end of the file.
    fn read_frame(&mut self) -> Option<()> {
        /// The farthest that a frame can look back.
        const MOST_KEPT: usize = 511;
        let start = find(&self.file, &mut self.at)?;
        let header = Header::read(&self.file, start)?;
        self.at = start + header.size;
        let frame = &self.file[start..self.at.min(self.file.len())];
        let (Some(description), Some(sound)) = (
            frame.get(header.sound_at() - header.description_size()..header.sound_at()),
            frame.get(header.sound_at()..),
        ) else {
            return Some(());
        };
        let mut description = Bits { data: description, at: 0 };
        let back = description.take_size(9);
        let from = self.kept.len().checked_sub(back);
        self.kept.extend(sound);
        // The sound starts in a frame that was not read, as after an error: silence, for as long.
        let moments = match from {
            Some(from) => read_sound(&self.kept[from..], &mut description, header, &mut self.channels),
            None => vec![[0.0; CHANNELS]; 2 * LINES],
        };
        self.ready.extend(moments);
        let extra = self.kept.len().saturating_sub(MOST_KEPT);
        self.kept.drain(..extra);
        Some(())
    }
}

/// Goes to the next frame. Another one must follow it, or the end: what is not sound may look like a frame.
fn find(file: &[u8], at: &mut usize) -> Option<usize> {
    while *at + Header::SIZE <= file.len() {
        if let Some(header) = Header::read(file, *at) {
            let next = *at + header.size;
            // After the last one there may be the names of the song.
            if Header::read(file, next).is_some() || next + 128 >= file.len() {
                return Some(*at);
            }
        }
        *at += 1;
    }
    None
}

/// The moments of a frame, from its sound and what remains of its description.
fn read_sound(
    sound: &[u8],
    description: &mut Bits,
    header: Header,
    channels: &mut [Channel; CHANNELS],
) -> Vec<[f32; CHANNELS]> {
    let count = if header.is_mono { 1 } else { CHANNELS };
    description.take(if header.is_mono { 5 } else { 3 });
    let mut flags = [0; CHANNELS];
    flags[..count].fill_with(|| description.take_size(4));
    let mut granules = [[Granule::default(); CHANNELS]; 2];
    for granule in &mut granules {
        granule[..count].fill_with(|| Granule::read(description));
    }
    let mut bits = Bits { data: sound, at: 0 };
    let mut scales: [Option<Scales>; CHANNELS] = [None; CHANNELS];
    let mut moments = Vec::with_capacity(2 * LINES);
    for granule in &granules {
        let mut lines = [[0.0; LINES]; CHANNELS];
        for channel in 0..count {
            let granule = &granule[channel];
            let end = bits.at + granule.bits;
            let new = read_scales(&mut bits, granule, scales[channel].as_ref().map(|before| (before, flags[channel])));
            let values = read_values(&mut bits, granule, end);
            lines[channel] = scale_values(&values, granule, &new);
            scales[channel] = Some(new);
            bits.at = end;
        }
        if header.has_sides_mixed {
            let [sums, differences] = &mut lines;
            for (sum, difference) in sums.iter_mut().zip(differences) {
                (*sum, *difference) = (
                    (*sum + *difference) * std::f32::consts::FRAC_1_SQRT_2,
                    (*sum - *difference) * std::f32::consts::FRAC_1_SQRT_2,
                );
            }
        }
        let [left, right] = lines;
        let left = channels[0].synthesize(left, &granule[0]);
        let right = if header.is_mono { left } else { channels[1].synthesize(right, &granule[1]) };
        moments.extend(left.into_iter().zip(right).map(|(left, right)| [left, right]));
    }
    moments
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    /// Silence, and then 441 and 882 turns in a second at each side, with a quarter and an eighth of the greatest size.
    const TONE: &[u8] = include_bytes!("mp3/tone.mp3");

    fn play(file: Vec<u8>) -> Vec<[f32; CHANNELS]> {
        Decoder::new(file).unwrap().next(usize::MAX)
    }

    #[test]
    #[expect(clippy::cast_precision_loss, reason = "small numbers")]
    fn each_side_has_its_tone() {
        let sound = play(TONE.to_vec());
        assert_eq!(sound.len() % 1152, 0);
        assert!(sound[..4000].iter().flatten().all(|value| value.abs() < 40.0));
        let part = &sound[10_000..20_000];
        // The file is small, so its tones are not perfect. The first moment that goes up tells how late the sound is.
        let late = part.windows(2).position(|pair| pair[0][0] < 0.0 && pair[1][0] >= 0.0).unwrap() + 1;
        let shift = part[late][0] / (part[late][0] - part[late - 1][0]);
        for (index, moment) in part[late..].iter().enumerate() {
            let angle = (index as f32 + shift) * std::f32::consts::TAU / 100.0;
            let expected = [8192.0 * angle.sin(), 4096.0 * (2.0 * angle).sin()];
            assert!(
                (0..2).all(|side| (moment[side] - expected[side]).abs() < 600.0),
                "{index} {moment:?} {expected:?}"
            );
        }
    }

    #[test]
    fn pieces_and_a_return_to_the_start_give_the_same() {
        let all = play(TONE.to_vec());
        let mut decoder = Decoder::new(TONE.to_vec()).unwrap();
        decoder.next(5000);
        decoder.rewind();
        let mut pieces: Vec<[f32; CHANNELS]> = Vec::new();
        loop {
            let piece = decoder.next(441);
            pieces.extend(&piece);
            if piece.len() < 441 {
                break;
            }
        }
        assert!(pieces == all && decoder.next(1).is_empty());
    }

    #[test]
    fn what_comes_before_the_music_is_passed() {
        let start = TONE.iter().position(|&byte| byte == 0xFF).unwrap();
        // Names of the song with 130 bytes, and zeros after them.
        let mut file = b"ID3\x03\0\0\0\0\x01\x02".to_vec();
        file.extend([0xFF; 130]);
        file.extend([0; 50]);
        file.extend(&TONE[start..]);
        assert!(play(file) == play(TONE.to_vec()));
        for other in [&b""[..], b"ID3", b"RIFF1234AVI ", &[0; 5000], &[0xFF, 0xFB]] {
            assert!(Decoder::new(other.to_vec()).is_none());
        }
        assert!(Decoder::new([&b"RIFF"[..], &TONE[start..]].concat()).is_none());
    }

    #[test]
    fn damaged_files_still_end() {
        for_each_seed(30, |random| {
            let mut file = TONE.to_vec();
            let size = u32::try_from(file.len()).unwrap();
            for _ in 0..=random.below(20) {
                file[random.below(size) as usize] = random.below(256).to_le_bytes()[0];
            }
            file.truncate(random.below(size + 1) as usize);
            if let Some(mut decoder) = Decoder::new(file) {
                assert!(decoder.next(usize::MAX).len() < 40_000);
            }
        });
    }
}
