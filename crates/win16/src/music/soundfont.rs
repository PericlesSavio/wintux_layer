// COPIED FROM WINTUX LAYER: crates/core/src/soundfont.rs, version 0.4.1 (commit ed1b769), 2026-12-25.
// Only the `crate::` paths were changed. Do not edit it here: when this layer becomes a part of WinTux Layer, this file is
// deleted and the original is used in its place.

//! SoundFont 2 banks: which recorded sample plays each note of each instrument, and how. Samples themselves are read
//! only when a note needs them, because a bank is large.

/// Why a bank cannot be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Damaged;

/// Where the parts of a bank are in its file, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// The samples: numbers of 16 bits.
    pub samples: (u64, u64),
    /// The presets, instruments and the headers of the samples.
    pub tables: (u64, u64),
}

/// Finds the parts of a bank, reading its file through `read(place, size)`.
pub fn layout(mut read: impl FnMut(u64, usize) -> Option<Vec<u8>>) -> Result<Layout, Damaged> {
    let head = read(0, 12).ok_or(Damaged)?;
    if head.get(..4) != Some(b"RIFF") || head.get(8..12) != Some(b"sfbk") {
        return Err(Damaged);
    }
    let end = 8 + u64::from(u32_at(&head, 4).ok_or(Damaged)?);
    let (mut samples, mut tables) = (None, None);
    let mut at = 12;
    while at + 12 <= end {
        let header = read(at, 12).ok_or(Damaged)?;
        let size = u64::from(u32_at(&header, 4).ok_or(Damaged)?);
        if header.get(..4) == Some(b"LIST") {
            match header.get(8..12) {
                Some(b"sdta") => {
                    let inner = read(at + 12, 8).ok_or(Damaged)?;
                    if inner.get(..4) == Some(b"smpl") {
                        samples = Some((at + 20, u64::from(u32_at(&inner, 4).ok_or(Damaged)?)));
                    }
                }
                Some(b"pdta") => tables = Some((at + 12, size.saturating_sub(4))),
                _ => {}
            }
        }
        at += 8 + size + size % 2;
    }
    Ok(Layout { samples: samples.ok_or(Damaged)?, tables: tables.ok_or(Damaged)? })
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*data.get(at..)?.first_chunk()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*data.get(at..)?.first_chunk()?))
}

/// A generator: what it changes, and its value.
#[derive(Clone, Copy, Debug)]
struct Generator {
    kind: u16,
    amount: [u8; 2],
}

impl Generator {
    fn value(self) -> i32 {
        i32::from(i16::from_le_bytes(self.amount))
    }

    fn range(self) -> (u8, u8) {
        (self.amount[0], self.amount[1])
    }
}

const START_OFFSET: u16 = 0;
const END_OFFSET: u16 = 1;
const LOOP_START_OFFSET: u16 = 2;
const LOOP_END_OFFSET: u16 = 3;
const START_COARSE: u16 = 4;
const END_COARSE: u16 = 12;
const PAN: u16 = 17;
const DELAY: u16 = 33;
const RELEASE: u16 = 38;
const INSTRUMENT: u16 = 41;
const KEY_RANGE: u16 = 43;
const VELOCITY_RANGE: u16 = 44;
const LOOP_START_COARSE: u16 = 45;
const KEY: u16 = 46;
const VELOCITY: u16 = 47;
const ATTENUATION: u16 = 48;
const LOOP_END_COARSE: u16 = 50;
const COARSE_TUNE: u16 = 51;
const FINE_TUNE: u16 = 52;
const SAMPLE: u16 = 53;
const SAMPLE_MODES: u16 = 54;
const SCALE_TUNING: u16 = 56;
const EXCLUSIVE_CLASS: u16 = 57;
const ROOT_KEY: u16 = 58;
const KINDS: usize = 61;

/// A zone of a preset or of an instrument: its generators, the global ones first.
#[derive(Clone, Debug, Default)]
struct Zone {
    generators: Vec<Generator>,
}

impl Zone {
    fn find(&self, kind: u16) -> Option<Generator> {
        self.generators.iter().rev().find(|generator| generator.kind == kind).copied()
    }

    fn covers(&self, key: u8, velocity: u8) -> bool {
        let inside = |kind, value| {
            self.find(kind).is_none_or(|range: Generator| (range.range().0..=range.range().1).contains(&value))
        };
        inside(KEY_RANGE, key) && inside(VELOCITY_RANGE, velocity)
    }
}

#[derive(Clone, Debug)]
struct Preset {
    program: u16,
    bank: u16,
    zones: Vec<Zone>,
}

/// The header of a sample: where it is, in samples from the start of all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub start: u32,
    pub end: u32,
    loop_start: u32,
    loop_end: u32,
    rate: u32,
    key: u8,
    correction: i8,
}

/// How a sample plays for a note. Places are in samples from the start of its sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub sample: usize,
    pub start: u32,
    pub end: u32,
    pub loop_start: u32,
    pub loop_end: u32,
    pub loops: bool,
    pub rate: u32,
    /// The key at which the sample sounds as recorded, and a change of it in cents.
    pub root: i32,
    pub tune: i32,
    /// Cents for each key.
    pub scale: i32,
    /// In centibels.
    pub attenuation: i32,
    /// From -500, on the left, to 500.
    pub pan: i32,
    /// Delay, attack, hold and decay in timecents, sustain in centibels below the top, release in timecents.
    pub envelope: [i32; 6],
    pub exclusive: i32,
    pub key: Option<u8>,
    pub velocity: Option<u8>,
}

/// The presets, instruments and samples of a bank.
#[derive(Clone, Debug, Default)]
pub struct Bank {
    presets: Vec<Preset>,
    instruments: Vec<Vec<Zone>>,
    pub samples: Vec<Sample>,
}

/// The records of a table, without the last one, which only ends it.
fn records(data: &[u8], size: usize) -> impl Iterator<Item = &[u8]> {
    let count = (data.len() / size).saturating_sub(1);
    data.chunks_exact(size).take(count)
}

/// The zones of presets or of instruments: each one has its first bag, and a bag has its first generator.
fn zones(owners: &[(usize, usize)], bags: &[u8], generators: &[u8]) -> Result<Vec<Vec<Zone>>, Damaged> {
    let bag = |index: usize| u16_at(bags, 4 * index).map(usize::from).ok_or(Damaged);
    let generators: Vec<Generator> = generators
        .as_chunks::<4>()
        .0
        .iter()
        .map(|record| Generator { kind: u16::from_le_bytes([record[0], record[1]]), amount: [record[2], record[3]] })
        .collect();
    owners
        .iter()
        .map(|&(first, last)| {
            (first..last)
                .map(|index| {
                    let (from, to) = (bag(index)?, bag(index + 1)?);
                    Ok(Zone { generators: generators.get(from..to).ok_or(Damaged)?.to_vec() })
                })
                .collect::<Result<_, Damaged>>()
        })
        .collect()
}

impl Bank {
    /// Reads the tables of a bank, the list `pdta`.
    pub fn read(tables: &[u8]) -> Result<Self, Damaged> {
        let mut parts: [&[u8]; 9] = [&[]; 9];
        let names = [b"phdr", b"pbag", b"pmod", b"pgen", b"inst", b"ibag", b"imod", b"igen", b"shdr"];
        let mut at = 0;
        while at + 8 <= tables.len() {
            let size = u32_at(tables, at + 4).ok_or(Damaged)? as usize;
            let body = tables.get(at + 8..at + 8 + size).ok_or(Damaged)?;
            if let Some(index) = names.iter().position(|name| tables.get(at..at + 4) == Some(&name[..])) {
                parts[index] = body;
            }
            at += 8 + size;
        }
        let [
            presets,
            preset_bags,
            _,
            preset_generators,
            instruments,
            instrument_bags,
            _,
            instrument_generators,
            samples,
        ] = parts;
        let owners = |data: &[u8], size: usize, bag: usize| -> Vec<(usize, usize)> {
            let firsts: Vec<usize> =
                data.chunks_exact(size).filter_map(|record| u16_at(record, bag).map(usize::from)).collect();
            firsts.windows(2).map(|pair| (pair[0], pair[1].max(pair[0]))).collect()
        };
        let preset_zones = zones(&owners(presets, 38, 24), preset_bags, preset_generators)?;
        let presets = records(presets, 38)
            .zip(preset_zones)
            .map(|(record, zones)| {
                Ok(Preset {
                    program: u16_at(record, 20).ok_or(Damaged)?,
                    bank: u16_at(record, 22).ok_or(Damaged)?,
                    zones,
                })
            })
            .collect::<Result<_, Damaged>>()?;
        let instruments = zones(&owners(instruments, 22, 20), instrument_bags, instrument_generators)?;
        let samples = records(samples, 46)
            .map(|record| {
                let number = |at| u32_at(record, at).ok_or(Damaged);
                Ok(Sample {
                    start: number(20)?,
                    end: number(24)?,
                    loop_start: number(28)?,
                    loop_end: number(32)?,
                    rate: number(36)?.max(1),
                    key: record[40],
                    correction: record[41].cast_signed(),
                })
            })
            .collect::<Result<_, Damaged>>()?;
        Ok(Self { presets, instruments, samples })
    }

    /// The regions that play a key at a velocity, with an instrument of a bank. A missing instrument is replaced by
    /// the first of its bank, or by the one of the first bank.
    #[must_use]
    pub fn regions(&self, bank: u16, program: u8, key: u8, velocity: u8) -> Vec<Region> {
        let program = u16::from(program);
        let preset = self
            .presets
            .iter()
            .find(|preset| (preset.bank, preset.program) == (bank, program))
            .or_else(|| self.presets.iter().find(|preset| preset.bank == bank && preset.program == 0))
            .or_else(|| self.presets.iter().find(|preset| (preset.bank, preset.program) == (0, program)))
            .or_else(|| self.presets.first());
        let Some(preset) = preset else { return Vec::new() };
        let mut found = Vec::new();
        let (global, zones) = split(&preset.zones, INSTRUMENT);
        for zone in zones.iter().filter(|zone| zone.covers(key, velocity)) {
            let Some(instrument) =
                zone.find(INSTRUMENT).and_then(|found| self.instruments.get(found.value().unsigned_abs() as usize))
            else {
                continue;
            };
            let added = [global, Some(zone)];
            let (inner_global, inner_zones) = split(instrument, SAMPLE);
            for inner in inner_zones.iter().filter(|inner| inner.covers(key, velocity)) {
                if let Some(region) = self.region(&[inner_global, Some(inner)], &added) {
                    found.push(region);
                }
            }
        }
        found
    }

    /// Builds a region from the generators of an instrument, which replace each other, and of a preset, which add.
    fn region(&self, own: &[Option<&Zone>; 2], added: &[Option<&Zone>; 2]) -> Option<Region> {
        let mut values = [None; KINDS];
        for zone in own.iter().flatten() {
            for generator in &zone.generators {
                if let Some(value) = values.get_mut(usize::from(generator.kind)) {
                    *value = Some(generator.value());
                }
            }
        }
        let mut extra = [0; KINDS];
        for zone in added.iter().flatten() {
            let mut local = [None; KINDS];
            for generator in &zone.generators {
                if let Some(value) = local.get_mut(usize::from(generator.kind)) {
                    *value = Some(generator.value());
                }
            }
            // The local zone of the preset replaces its global one, and both add to the instrument.
            for (kind, value) in local.iter().enumerate() {
                if let Some(value) = value {
                    extra[kind] = *value;
                }
            }
        }
        let get = |kind: u16, usual: i32| values[usize::from(kind)].unwrap_or(usual) + extra[usize::from(kind)];
        let only = |kind: u16| values[usize::from(kind)];
        let index = only(SAMPLE)?.unsigned_abs() as usize;
        let sample = self.samples.get(index)?;
        let length = sample.end.checked_sub(sample.start)?;
        let place = |base: u32, fine: u16, coarse: u16| {
            let moved =
                i64::from(base) - i64::from(sample.start) + i64::from(get(fine, 0)) + 32768 * i64::from(get(coarse, 0));
            u32::try_from(moved.clamp(0, i64::from(length))).unwrap_or(0)
        };
        let key = |kind| only(kind).and_then(|value| u8::try_from(value).ok()).filter(|&value| value < 128);
        let envelope = [DELAY, DELAY + 1, DELAY + 2, DELAY + 3, DELAY + 4, RELEASE]
            .map(|kind| get(kind, if kind == DELAY + 4 { 0 } else { -12000 }));
        Some(Region {
            sample: index,
            start: place(sample.start, START_OFFSET, START_COARSE),
            end: place(sample.end, END_OFFSET, END_COARSE),
            loop_start: place(sample.loop_start, LOOP_START_OFFSET, LOOP_START_COARSE),
            loop_end: place(sample.loop_end, LOOP_END_OFFSET, LOOP_END_COARSE),
            loops: matches!(only(SAMPLE_MODES), Some(1 | 3)),
            rate: sample.rate,
            root: key(ROOT_KEY).map_or(i32::from(sample.key.min(127)), i32::from),
            tune: get(COARSE_TUNE, 0) * 100 + get(FINE_TUNE, 0) + i32::from(sample.correction),
            scale: get(SCALE_TUNING, 100),
            attenuation: get(ATTENUATION, 0).max(0),
            pan: get(PAN, 0).clamp(-500, 500),
            envelope,
            exclusive: only(EXCLUSIVE_CLASS).unwrap_or(0),
            key: key(KEY),
            velocity: key(VELOCITY),
        })
    }
}

/// The global zone, the first one when it does not end with the generator that ends the others, and the others.
fn split(zones: &[Zone], last: u16) -> (Option<&Zone>, &[Zone]) {
    match zones.split_first() {
        Some((first, rest)) if first.generators.last().is_none_or(|generator| generator.kind != last) => {
            (Some(first), rest)
        }
        _ => (None, zones),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::music::random::for_each_seed;

    fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut data = id.to_vec();
        data.extend(u32::try_from(body.len()).expect("small").to_le_bytes());
        data.extend(body);
        data
    }

    fn generators(list: &[(u16, i16)]) -> Vec<u8> {
        list.iter().flat_map(|&(kind, value)| [kind.to_le_bytes(), value.to_le_bytes()].concat()).collect()
    }

    fn range(low: u8, high: u8) -> i16 {
        i16::from_le_bytes([low, high])
    }

    /// A bank with a preset of two zones, low and high keys, over an instrument with a global zone, and a sample of a
    /// square wave of 100 samples that loops.
    #[must_use]
    pub fn bank() -> Vec<u8> {
        let mut preset = b"Square\0\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec();
        preset.extend([0, 0, 0, 0, 0, 0]);
        preset.extend([0; 12]);
        let mut end = b"EOP\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec();
        end.extend([0, 0, 0, 0, 2, 0]);
        end.extend([0; 12]);
        let preset_generators = generators(&[
            (KEY_RANGE, range(0, 59)),
            (INSTRUMENT, 0),
            (KEY_RANGE, range(60, 127)),
            (ATTENUATION, 60),
            (INSTRUMENT, 0),
            (0, 0),
        ]);
        let preset_bags = [0u16, 0, 2, 0, 5, 0].iter().flat_map(|value| value.to_le_bytes()).collect::<Vec<_>>();
        let mut instrument = b"Square\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec();
        instrument[20] = 0;
        let mut instrument_end = b"EOI\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec();
        instrument_end[20] = 2;
        let instrument_generators = generators(&[(PAN, -500), (SAMPLE_MODES, 1), (ROOT_KEY, 69), (SAMPLE, 0), (0, 0)]);
        let instrument_bags = [0u16, 0, 2, 0, 4, 0].iter().flat_map(|value| value.to_le_bytes()).collect::<Vec<_>>();
        let mut sample = b"Square\0\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec();
        for number in [0u32, 100, 10, 90, 44_000] {
            sample.extend(number.to_le_bytes());
        }
        sample.extend([60, 0xFE, 0, 0, 1, 0]);
        let tables = [
            chunk(b"phdr", &[preset, end].concat()),
            chunk(b"pbag", &preset_bags),
            chunk(b"pmod", &[0; 10]),
            chunk(b"pgen", &preset_generators),
            chunk(b"inst", &[instrument, instrument_end].concat()),
            chunk(b"ibag", &instrument_bags),
            chunk(b"imod", &[0; 10]),
            chunk(b"igen", &instrument_generators),
            chunk(b"shdr", &[sample, vec![0; 46]].concat()),
        ]
        .concat();
        let samples: Vec<u8> =
            (0..146i16).flat_map(|index| if index % 20 < 10 { 8000i16 } else { -8000 }.to_le_bytes()).collect();
        let lists = [
            chunk(b"LIST", &[b"INFO".to_vec(), chunk(b"ifil", &[2, 0, 1, 0])].concat()),
            chunk(b"LIST", &[b"sdta".to_vec(), chunk(b"smpl", &samples)].concat()),
            chunk(b"LIST", &[b"pdta".to_vec(), tables].concat()),
        ]
        .concat();
        chunk(b"RIFF", &[b"sfbk".to_vec(), lists].concat())
    }

    fn reader(data: &[u8]) -> impl FnMut(u64, usize) -> Option<Vec<u8>> + '_ {
        move |at, size| data.get(usize::try_from(at).ok()?..)?.get(..size).map(<[u8]>::to_vec)
    }

    fn tables<'a>(data: &'a [u8], layout: &Layout) -> Option<&'a [u8]> {
        let (from, size) = (usize::try_from(layout.tables.0).ok()?, usize::try_from(layout.tables.1).ok()?);
        data.get(from..).map(|rest| &rest[..rest.len().min(size)])
    }

    pub fn read(file: &[u8]) -> Bank {
        let layout = layout(reader(file)).expect("layout");
        Bank::read(tables(file, &layout).expect("tables")).expect("bank")
    }

    #[test]
    fn notes_find_their_samples() {
        let file = bank();
        let layout = layout(reader(&file)).expect("layout");
        assert_eq!(layout.samples.1, 292);
        let bank = read(&file);
        let low = bank.regions(0, 0, 40, 100);
        let expected = Region {
            sample: 0,
            start: 0,
            end: 100,
            loop_start: 10,
            loop_end: 90,
            loops: true,
            rate: 44_000,
            root: 69,
            tune: -2,
            scale: 100,
            attenuation: 0,
            pan: -500,
            envelope: [-12000, -12000, -12000, -12000, 0, -12000],
            exclusive: 0,
            key: None,
            velocity: None,
        };
        assert_eq!(low, [expected]);
        // The high zone adds its attenuation; a missing instrument is replaced by the first one.
        assert_eq!(bank.regions(0, 0, 80, 100)[0].attenuation, 60);
        assert_eq!(bank.regions(128, 5, 80, 100)[0].attenuation, 60);
    }

    #[test]
    fn damaged_banks_never_panic() {
        let file = bank();
        let length = u32::try_from(file.len()).expect("small");
        for_each_seed(500, |random| {
            let mut data = file.clone();
            for _ in 0..4 {
                let place = random.below(length) as usize;
                data[place] = random.byte();
            }
            let data = &data[..random.below(length + 1) as usize];
            if let Ok(layout) = layout(reader(data))
                && let Some(tables) = tables(data, &layout)
                && let Ok(bank) = Bank::read(tables)
            {
                let _ = bank.regions(0, random.byte() & 0x7F, random.byte() & 0x7F, 100);
            }
        });
    }
}
