//! Sound: how games store it and how several sounds become the one that goes to the speakers.

use std::ops::RangeInclusive;

use crate::input::VolumeChange;

/// What comes out of `Voice::mix`: this many frames in a second, each one with left and right.
pub const RATE: u32 = 44_100;
pub const CHANNELS: usize = 2;

/// The size of `WAVEFORMATEX`.
pub const WAVE_FORMAT_SIZE: usize = 18;

/// How the numbers of a sound are stored. Only sounds without compression.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaveFormat {
    is_stereo: bool,
    has_16_bits: bool,
    pub rate: u32,
}

impl WaveFormat {
    /// What a primary buffer has until the game chooses.
    pub const DEFAULT: Self = Self { is_stereo: true, has_16_bits: false, rate: 22_050 };

    /// Reads the start of `WAVEFORMATEX`: the kind, the channels, the rate, bytes in a second, bytes in a frame and bits.
    /// `None` for what is not supported. The fourth and the fifth are repetitions, which some games leave wrong.
    #[must_use]
    pub fn from_bytes(bytes: &[u8; 16]) -> Option<Self> {
        const PCM: u16 = 1;
        let short = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let rate = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        let is_stereo = match short(2) {
            1 => false,
            2 => true,
            _ => return None,
        };
        let has_16_bits = match short(14) {
            8 => false,
            16 => true,
            _ => return None,
        };
        (short(0) == PCM && is_valid_rate(rate)).then_some(Self { is_stereo, has_16_bits, rate })
    }

    /// Writes `WAVEFORMATEX`, whose last field is the size of what a compressed sound would need.
    #[must_use]
    pub fn to_bytes(self) -> [u8; WAVE_FORMAT_SIZE] {
        let channels = if self.is_stereo { 2 } else { 1 };
        let bits = if self.has_16_bits { 16 } else { 8 };
        let words = [1 | channels << 16, self.rate, self.rate * self.frame_size(), self.frame_size() | bits << 16];
        let mut bytes = [0; WAVE_FORMAT_SIZE];
        bytes.as_chunks_mut().0.iter_mut().zip(words).for_each(|(place, word)| *place = word.to_le_bytes());
        bytes
    }

    /// How many bytes each moment of the sound takes.
    #[must_use]
    pub fn frame_size(self) -> u32 {
        (1 << u32::from(self.is_stereo)) << u32::from(self.has_16_bits)
    }

    /// The byte that fills a sound with silence.
    #[must_use]
    pub fn silence(self) -> u8 {
        if self.has_16_bits { 0 } else { 0x80 }
    }

    /// Left and right, as numbers of 16 bits.
    fn read(self, frame: &[u8]) -> [f32; CHANNELS] {
        let sample = |index: usize| {
            if self.has_16_bits {
                f32::from(i16::from_le_bytes([frame[index * 2], frame[index * 2 + 1]]))
            } else {
                (f32::from(frame[index]) - 128.0) * 256.0
            }
        };
        let left = sample(0);
        [left, if self.is_stereo { sample(1) } else { left }]
    }
}

/// The limits of DirectSound.
pub const RATES: RangeInclusive<u32> = 100..=200_000;

#[must_use]
pub fn is_valid_rate(rate: u32) -> bool {
    RATES.contains(&rate)
}

/// A sound that can be playing.
#[derive(Clone, Debug)]
pub struct Voice {
    pub format: WaveFormat,
    /// How many frames it has.
    frames: u32,
    /// How many of its frames pass in a second.
    pub frequency: u32,
    /// In hundredths of a decibel, from -10000 to 0.
    pub volume: i32,
    /// Less volume on the left when positive, and on the right when negative, in the same unit.
    pub pan: i32,
    pub is_playing: bool,
    pub is_looping: bool,
    /// The current frame, with 32 bits of fraction.
    position: u64,
}

/// The quietest volume, which is silence.
pub const SILENCE: i32 = -10_000;

pub fn gain(volume: i32) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "volumes are small numbers")]
    let volume = volume as f32;
    if volume <= SILENCE as f32 { 0.0 } else { 10_f32.powf(volume / 2000.0) }
}

impl Voice {
    #[must_use]
    pub fn new(format: WaveFormat, size: u32) -> Self {
        let frames = size / format.frame_size();
        Self {
            format,
            frames,
            frequency: format.rate,
            volume: 0,
            pan: 0,
            is_playing: false,
            is_looping: false,
            position: 0,
        }
    }

    /// Where it is, in bytes.
    #[must_use]
    pub fn position(&self) -> u32 {
        self.frame() * self.format.frame_size()
    }

    fn frame(&self) -> u32 {
        (self.position >> 32) as u32
    }

    /// Where it will be after some milliseconds, in bytes. What comes before may already be on its way out.
    #[must_use]
    pub fn position_after(&self, milliseconds: u32) -> u32 {
        let ahead = u64::from(self.frequency) * u64::from(milliseconds) / 1000;
        let frame = (u64::from(self.frame()) + ahead) % u64::from(self.frames.max(1));
        u32::try_from(frame).unwrap_or(0) * self.format.frame_size()
    }

    /// How many frames of ours it fills until its end, without repetition. Zero when it does not play.
    #[must_use]
    pub fn frames_left(&self) -> usize {
        let step = (u64::from(self.frequency) << 32) / u64::from(RATE);
        let left = (u64::from(self.frames) << 32).saturating_sub(self.position);
        if !self.is_playing || step == 0 { 0 } else { usize::try_from(left.div_ceil(step)).unwrap_or(usize::MAX) }
    }

    /// If the next `count` frames of ours reach a place, in bytes. The one where it already is counts only when the
    /// sound comes back to it.
    #[must_use]
    pub fn will_reach(&self, bytes: u32, count: usize) -> bool {
        let place = u64::from(bytes / self.format.frame_size()) << 32;
        let end = u64::from(self.frames) << 32;
        if !self.is_playing || place >= end {
            return false;
        }
        let step = (u64::from(self.frequency) << 32) / u64::from(RATE);
        let distance = match place.checked_sub(self.position) {
            Some(ahead) if ahead > 0 => ahead,
            _ if self.is_looping => place + end - self.position,
            _ => return false,
        };
        distance <= step * count as u64
    }

    /// Past the end is the start.
    pub fn go_to(&mut self, bytes: u32) {
        self.position = u64::from(bytes / self.format.frame_size() % self.frames.max(1)) << 32;
    }

    /// Adds the sound to `out` and moves forward. `read` copies bytes of the sound, from a position.
    pub fn mix(&mut self, out: &mut [[f32; CHANNELS]], mut read: impl FnMut(u32, &mut [u8])) {
        if !self.is_playing || self.frames == 0 || out.is_empty() {
            return;
        }
        let step = (u64::from(self.frequency) << 32) / u64::from(RATE);
        let first = self.position >> 32;
        let fraction = self.position & 0xFFFF_FFFF;
        let last = (fraction + step * (out.len() as u64 - 1)) >> 32;
        // One more than the last, because each value is between two frames.
        let data = self.copy_frames(first, last + 2, &mut read);
        let size = self.format.frame_size() as usize;
        let frame = |index: u64| {
            let start = usize::try_from(index).map_or(usize::MAX, |index| index.saturating_mul(size));
            data.get(start..start.saturating_add(size)).map_or([0.0; CHANNELS], |bytes| self.format.read(bytes))
        };
        let gains = [gain(self.volume - self.pan.max(0)), gain(self.volume + self.pan.min(0))];
        let mut at = fraction;
        for sums in out.iter_mut() {
            #[expect(clippy::cast_precision_loss, reason = "a part of the way between two values")]
            let part = (at & 0xFFFF_FFFF) as f32 / 4_294_967_296.0;
            let (current, next) = (frame(at >> 32), frame((at >> 32) + 1));
            for channel in 0..CHANNELS {
                sums[channel] += (current[channel] + (next[channel] - current[channel]) * part) * gains[channel];
            }
            at += step;
        }
        let end = u64::from(self.frames) << 32;
        self.position += step * out.len() as u64;
        if self.position >= end {
            self.is_playing = self.is_looping;
            self.position = if self.is_looping { self.position % end } else { 0 };
        }
    }

    /// Copies frames in the order they are heard. Without repetition, what comes after the end is missing.
    fn copy_frames(&self, first: u64, count: u64, read: &mut impl FnMut(u32, &mut [u8])) -> Vec<u8> {
        let mut data = Vec::new();
        let (mut at, mut left) = (first, count);
        while left > 0 {
            if at >= u64::from(self.frames) {
                if !self.is_looping {
                    break;
                }
                at = 0;
            }
            let now = left.min(u64::from(self.frames) - at);
            let size = self.format.frame_size();
            let (Ok(offset), Ok(bytes)) = (u32::try_from(at * u64::from(size)), usize::try_from(now * u64::from(size)))
            else {
                break;
            };
            let start = data.len();
            data.resize(start + bytes, 0);
            read(offset, &mut data[start..]);
            left -= now;
            at += now;
        }
        data
    }
}

/// How loud everything is, as the user chose it.
#[derive(Clone, Copy, Debug)]
pub struct Volume {
    percent: u8,
    /// Where the sound returns to after being muted.
    before: u8,
}

impl Volume {
    /// Without a choice, or after starting in silence, all of it.
    const WHOLE: u8 = 100;

    #[must_use]
    pub fn new(percent: u8) -> Self {
        Self { percent, before: if percent == 0 { Self::WHOLE } else { percent } }
    }

    #[must_use]
    pub fn percent(self) -> u8 {
        self.percent
    }

    pub fn apply(self, sums: &mut [[f32; CHANNELS]]) {
        let part = f32::from(self.percent) / f32::from(Self::WHOLE);
        sums.as_flattened_mut().iter_mut().for_each(|value| *value *= part);
    }

    pub fn change(&mut self, change: VolumeChange) {
        const STEP: u8 = 5;
        match change {
            VolumeChange::Louder => self.percent = self.percent.saturating_add(STEP).min(Self::WHOLE),
            VolumeChange::Quieter => self.percent = self.percent.saturating_sub(STEP),
            VolumeChange::Mute if self.percent == 0 => self.percent = self.before,
            VolumeChange::Mute => (self.percent, self.before) = (0, self.percent),
        }
    }
}

impl Default for Volume {
    fn default() -> Self {
        Self::new(Self::WHOLE)
    }
}

/// The volume of a device of `waveOut`: the left side in the low half and the right one in the high half.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaveVolume(pub u32);

impl WaveVolume {
    pub fn apply(self, sums: &mut [[f32; CHANNELS]]) {
        let [left_low, left_high, right_low, right_high] = self.0.to_le_bytes();
        let parts = [[left_low, left_high], [right_low, right_high]]
            .map(|side| f32::from(u16::from_le_bytes(side)) / f32::from(u16::MAX));
        for sums in sums {
            for (sum, part) in sums.iter_mut().zip(parts) {
                *sum *= part;
            }
        }
    }
}

impl Default for WaveVolume {
    fn default() -> Self {
        Self(u32::MAX)
    }
}

/// Turns what was added up into numbers of 16 bits, for the sound server or a file.
#[must_use]
pub fn to_bytes(sums: &[[f32; CHANNELS]]) -> Vec<u8> {
    #[expect(clippy::cast_possible_truncation, reason = "a conversion of `f32` stops at the limits")]
    sums.iter().flatten().flat_map(|&sum| (sum.round() as i16).to_le_bytes()).collect()
}

/// Makes a WAV file with what `to_bytes` returns.
#[must_use]
pub fn wav(data: &[u8]) -> Vec<u8> {
    const FRAME: u32 = 4;
    let size = u32::try_from(data.len()).unwrap_or(u32::MAX);
    let mut file = b"RIFF".to_vec();
    file.extend(size.saturating_add(36).to_le_bytes());
    file.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * FRAME).to_le_bytes());
    file.extend(b"\x04\0\x10\0data");
    file.extend(size.to_le_bytes());
    file.extend(data);
    file
}

/// How much faster or slower music plays, which also makes it higher or lower, as a tape does.
pub struct Speed {
    rate: f64,
    /// Where the next moment is, between the two that are around it.
    place: f64,
    around: [[f32; CHANNELS]; 2],
}

impl Speed {
    const POSSIBLE: RangeInclusive<f64> = 0.01..=100.0;

    /// `None` when it cannot play at this rate, where 1 is the usual one.
    #[must_use]
    pub fn new(rate: f64) -> Option<Self> {
        Self::POSSIBLE.contains(&rate).then_some(Self { rate, place: 0.0, around: [[0.0; CHANNELS]; 2] })
    }

    #[must_use]
    pub const fn rate(&self) -> f64 {
        self.rate
    }

    /// The next moments, taken from the music as needed: fewer than asked when it ends.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "the places are positive and small")]
    pub fn next(&mut self, count: usize, mut take: impl FnMut(usize) -> Vec<[f32; CHANNELS]>) -> Vec<[f32; CHANNELS]> {
        let mut played = Vec::with_capacity(count);
        let mut place = self.place;
        let mut needed = 0;
        for _ in 0..count {
            place += self.rate;
            needed += place as usize;
            place = place.fract();
        }
        let mut coming = take(needed).into_iter();
        for _ in 0..count {
            let [before, after] = self.around;
            let part = self.place as f32;
            played.push(std::array::from_fn(|side| before[side] + (after[side] - before[side]) * part));
            self.place += self.rate;
            for _ in 0..self.place as usize {
                let Some(moment) = coming.next() else { return played };
                self.around = [self.around[1], moment];
            }
            self.place = self.place.fract();
        }
        played
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_takes_more_or_less_of_the_music() {
        let play = |rate: f64, parts: [usize; 2]| {
            let mut music: Vec<[f32; 2]> = (1..=8u8).map(|value| [f32::from(value), 0.0]).collect();
            let mut speed = Speed::new(rate).expect("possible");
            let mut take = |count: usize| music.drain(..count.min(music.len())).collect();
            parts.map(|count| speed.next(count, &mut take).iter().map(|moment| moment[0]).collect::<Vec<f32>>())
        };
        // The first two are the silence before the music.
        assert_eq!(play(1.0, [4, 3]), [vec![0.0, 0.0, 1.0, 2.0], vec![3.0, 4.0, 5.0]]);
        assert_eq!(play(2.0, [3, 3]), [vec![0.0, 1.0, 3.0], vec![5.0, 7.0]]);
        assert_eq!(play(0.5, [5, 2]), [vec![0.0, 0.0, 0.0, 0.5, 1.0], vec![1.5, 2.0]]);
        assert!([0.0, -1.0, f64::NAN, 101.0].iter().all(|&rate| Speed::new(rate).is_none()));
    }

    #[test]
    fn volume_of_waves_is_apart_for_each_side() {
        let mut sums = [[1000.0, -1000.0]; 2];
        WaveVolume::default().apply(&mut sums);
        assert_eq!(sums, [[1000.0, -1000.0]; 2]);
        WaveVolume(0xFFFF_0000).apply(&mut sums);
        assert_eq!(sums, [[0.0, -1000.0]; 2]);
    }

    #[test]
    fn volume_has_limits_and_returns_after_silence() {
        use VolumeChange::{Louder, Mute, Quieter};
        for (start, changes, end) in [
            (27, &[Louder][..], 32),
            (98, &[Louder, Louder], 100),
            (3, &[Quieter, Quieter], 0),
            (27, &[Mute], 0),
            (27, &[Mute, Mute], 27),
            (27, &[Mute, Louder], 5),
            (0, &[Mute], 100),
            (0, &[Louder], 5),
        ] {
            let mut volume = Volume::new(start);
            changes.iter().for_each(|&change| volume.change(change));
            assert_eq!(volume.percent(), end, "{start} {changes:?}");
        }
        let mut sums = [[1000.0, -200.0]];
        Volume::new(50).apply(&mut sums);
        assert_eq!(to_bytes(&sums), to_bytes(&[[500.0, -100.0]]));
    }
    use crate::random::for_each_seed;

    fn format(channels: u8, bits: u8, rate: u32) -> WaveFormat {
        let mut bytes = [0; 16];
        (bytes[0], bytes[2], bytes[14]) = (1, channels, bits);
        bytes[4..8].copy_from_slice(&rate.to_le_bytes());
        WaveFormat::from_bytes(&bytes).unwrap()
    }

    /// Plays `data` and returns what comes out, rounded.
    fn play(voice: &mut Voice, data: &[u8], count: usize) -> Vec<[i32; 2]> {
        let mut out = vec![[0.0; 2]; count];
        voice.mix(&mut out, |offset, into| {
            into.copy_from_slice(&data[offset as usize..offset as usize + into.len()]);
        });
        #[expect(clippy::cast_possible_truncation, reason = "small numbers")]
        out.into_iter().map(|sums| sums.map(|sum| sum.round() as i32)).collect()
    }

    fn playing(format: WaveFormat, size: usize, is_looping: bool) -> Voice {
        Voice { is_playing: true, is_looping, ..Voice::new(format, u32::try_from(size).unwrap()) }
    }

    #[test]
    fn places_are_reached_once_in_each_turn() {
        for (is_looping, start, place, count, is_reached) in [
            (false, 0, 4, 3, false),
            (false, 0, 4, 4, true),
            (false, 4, 4, 9, false),
            (false, 6, 4, 9, false),
            (true, 4, 4, 9, false),
            (true, 4, 4, 10, true),
            (true, 6, 0, 4, true),
            (true, 6, 0, 3, false),
            (true, 0, 10, 99, false),
        ] {
            let mut voice = playing(format(1, 8, RATE), 10, is_looping);
            voice.go_to(start);
            assert_eq!(voice.will_reach(place, count), is_reached, "{is_looping} {start} {place} {count}");
            voice.is_playing = false;
            assert!(!voice.will_reach(place, count));
        }
    }

    #[test]
    fn frames_left_end_the_voice() {
        // Ten frames at half our rate fill twenty of ours.
        let mut voice = playing(format(1, 8, RATE / 2), 10, false);
        assert_eq!(voice.frames_left(), 20);
        play(&mut voice, &[128; 10], 15);
        assert_eq!(voice.frames_left(), 5);
        play(&mut voice, &[128; 10], 4);
        assert!(voice.is_playing);
        play(&mut voice, &[128; 10], 1);
        assert!(!voice.is_playing);
        assert_eq!(voice.frames_left(), 0);
    }

    #[test]
    fn formats_are_understood() {
        assert_eq!(format(2, 16, 44_100).frame_size(), 4);
        assert_eq!(format(1, 8, 11_025).frame_size(), 1);
        assert_eq!((format(1, 8, 100).silence(), format(1, 16, 100).silence()), (0x80, 0));
        for (at, value) in [(0, 2), (2, 3), (14, 4), (5, 0)] {
            let mut bytes = [1, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0];
            assert!(WaveFormat::from_bytes(&bytes).is_some());
            bytes[at] = value;
            assert_eq!(WaveFormat::from_bytes(&bytes), None, "{at}");
        }
    }

    #[test]
    fn each_format_gives_left_and_right() {
        let data = [0x10, 0x20, 0x30, 0x40];
        let first = |channels, bits| play(&mut playing(format(channels, bits, RATE), 4, false), &data, 1)[0];
        assert_eq!(first(2, 16), [0x2010, 0x4030]);
        assert_eq!(first(1, 16), [0x2010; 2]);
        assert_eq!(first(2, 8), [(0x10 - 128) * 256, (0x20 - 128) * 256]);
        assert_eq!(first(1, 8), [(0x10 - 128) * 256; 2]);
    }

    #[test]
    fn slower_sounds_are_filled_and_stop_at_the_end() {
        let data: Vec<u8> = [0_i16, 100, 200].iter().flat_map(|value| value.to_le_bytes()).collect();
        let mut voice = playing(format(1, 16, RATE / 2), data.len(), false);
        let out: Vec<i32> = play(&mut voice, &data, 5).into_iter().map(|[left, _]| left).collect();
        assert_eq!(out, [0, 50, 100, 150, 200]);
        assert!(voice.is_playing && voice.position() == 4);
        // From the last frame to the silence that comes after it.
        assert_eq!(play(&mut voice, &data, 3), [[100; 2], [0; 2], [0; 2]]);
        assert!(!voice.is_playing && voice.position() == 0);
        assert_eq!(play(&mut voice, &data, 1), [[0; 2]]);
    }

    #[test]
    fn repetition_has_no_gap_even_between_two_calls() {
        let data = [129, 130, 131];
        let mut voice = playing(format(1, 8, RATE), 3, true);
        let mut out = play(&mut voice, &data, 4);
        out.extend(play(&mut voice, &data, 7));
        let expected: Vec<[i32; 2]> = (0..11).map(|index| [(index % 3 + 1) * 256; 2]).collect();
        assert_eq!(out, expected);
        assert_eq!((voice.position(), voice.position_after(1000)), (2, 2));
    }

    #[test]
    fn volume_and_pan_choose_how_much_goes_to_each_side() {
        let data = 10_000_i16.to_le_bytes();
        let sides = |volume, pan| {
            let mut voice = Voice { volume, pan, ..playing(format(1, 16, RATE), 2, true) };
            play(&mut voice, &data, 1)[0]
        };
        // 20 decibels are ten times.
        assert_eq!(sides(-2000, 0), [1000, 1000]);
        assert_eq!(sides(0, 2000), [1000, 10_000]);
        assert_eq!(sides(-2000, -2000), [1000, 100]);
        assert_eq!(sides(SILENCE, 0), [0, 0]);
    }

    #[test]
    fn sums_that_are_too_loud_stop_at_the_limit() {
        assert_eq!(to_bytes(&[[40_000.0, -40_000.0], [1.0, -1.0]]), [0xFF, 0x7F, 0x00, 0x80, 1, 0, 0xFF, 0xFF]);
    }

    #[test]
    fn every_value_comes_out_as_it_was() {
        for value in i16::MIN..=i16::MAX {
            for near in [-0.4, 0.0, 0.4] {
                let sum = f32::from(value) + near;
                assert_eq!(to_bytes(&[[sum, sum]])[..2], value.to_le_bytes(), "{sum}");
            }
        }
    }

    #[test]
    fn any_position_and_frequency_stay_inside_the_sound() {
        for_each_seed(2000, |random| {
            let size = random.below(40);
            let format = format([1, 2][random.below(2) as usize], [8, 16][random.below(2) as usize], 100);
            let mut voice = playing(format, size as usize, random.below(2) == 0);
            voice.frequency = 100 + random.below(200_000);
            voice.go_to(random.below(size + 1));
            play(&mut voice, &vec![1; size as usize], random.below(50) as usize);
            assert!(voice.position() < size.max(1));
        });
    }
}
