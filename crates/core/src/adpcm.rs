//! Sound that the audio converter of Windows (`msacm32.dll`) turns into plain samples: plain sound of another kind, and
//! the two old compressed ones, "MS ADPCM" and "IMA ADPCM", which take four bits for each sample.
//!
//! Source: Microsoft, "Multimedia Data Standards Update" (1994), and IMA, "Recommended Practices for Enhancing Digital
//! Audio Compatibility in Multimedia Systems" (1992).

/// The start of `WAVEFORMATEX`, up to its bits.
pub const HEADER_SIZE: usize = 16;

const PCM: u16 = 1;
const MICROSOFT: u16 = 2;
const IMA: u16 = 0x11;

/// How a sound is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Plain { has_16_bits: bool },
    Microsoft,
    Ima,
}

/// A sound of one or two channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sound {
    kind: Kind,
    channels: usize,
    pub rate: u32,
    /// Bytes that are read together: one moment of a plain sound, or a whole block of a compressed one.
    block: usize,
}

/// The pairs of numbers with which "MS ADPCM" guesses the next sample. A sound carries them in its format.
const GUESSES: [(i16, i16); 7] = [(256, 0), (512, -256), (0, 0), (192, 64), (240, 0), (460, -208), (392, -232)];

/// The formats that can be read here, as the whole `WAVEFORMATEX` of each one, at the rates that Windows offers.
#[must_use]
pub fn formats() -> Vec<Vec<u8>> {
    const RATES: [(u32, u16); 4] = [(8000, 256), (11025, 256), (22050, 512), (44100, 1024)];
    let mut formats = Vec::new();
    for (kind, bits) in [(PCM, 8), (PCM, 16), (MICROSOFT, 4), (IMA, 4)] {
        for (rate, compressed_block) in RATES {
            for channels in [1, 2_u16] {
                let block = if kind == PCM { channels * bits / 8 } else { compressed_block * channels };
                // The moments of a block, and then what is only of each kind.
                let (moments, rest) = match kind {
                    PCM => (1, Vec::new()),
                    MICROSOFT => {
                        let moments = (block - 7 * channels) * 2 / channels + 2;
                        let guesses = GUESSES.iter().flat_map(|&(first, second)| [first, second]);
                        let guesses = guesses.flat_map(i16::to_le_bytes);
                        (moments, [moments, 7].into_iter().flat_map(u16::to_le_bytes).chain(guesses).collect())
                    }
                    _ => {
                        let moments = (block - 4 * channels) * 2 / channels + 1;
                        (moments, moments.to_le_bytes().to_vec())
                    }
                };
                let mut format = [kind, channels].map(u16::to_le_bytes).concat();
                format.extend(rate.to_le_bytes());
                format.extend((rate * u32::from(block) / u32::from(moments)).to_le_bytes());
                format.extend([block, bits, u16::try_from(rest.len()).unwrap_or(0)].map(u16::to_le_bytes).concat());
                format.extend(rest);
                formats.push(format);
            }
        }
    }
    formats
}

impl Sound {
    /// Reads the start of `WAVEFORMATEX`. `None` for what is not known here.
    #[must_use]
    pub fn read(header: &[u8; HEADER_SIZE]) -> Option<Self> {
        let short = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
        let channels = usize::from(short(2));
        let rate = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
        let written_block = usize::from(short(12));
        let (kind, block) = match (short(0), short(14)) {
            (PCM, 8) => (Kind::Plain { has_16_bits: false }, channels),
            (PCM, 16) => (Kind::Plain { has_16_bits: true }, channels * 2),
            (MICROSOFT, 4) => (Kind::Microsoft, written_block),
            (IMA, 4) => (Kind::Ima, written_block),
            _ => return None,
        };
        let sound = Self { kind, channels, rate, block };
        // A block that has at least its header, and whole groups of samples.
        let is_block_right = match kind {
            Kind::Plain { .. } => true,
            Kind::Microsoft => block >= 7 * channels,
            Kind::Ima => block >= 4 * channels && block.is_multiple_of(4 * channels),
        };
        ((1..=2).contains(&channels) && rate > 0 && is_block_right).then_some(sound)
    }

    #[must_use]
    pub fn is_plain(self) -> bool {
        matches!(self.kind, Kind::Plain { .. })
    }

    /// How many moments are in a block.
    fn moments(self) -> usize {
        match self.kind {
            Kind::Plain { .. } => 1,
            Kind::Microsoft => (self.block - 7 * self.channels) * 2 / self.channels + 2,
            Kind::Ima => (self.block - 4 * self.channels) * 2 / self.channels + 1,
        }
    }

    /// The size of `size` bytes of this sound once they are written as another one, which is plain. A block that is not
    /// whole counts as one.
    #[must_use]
    pub fn size_as(self, to: Self, size: usize) -> usize {
        size.div_ceil(self.block).saturating_mul(self.moments()).saturating_mul(to.block)
    }

    /// The size that gives at most `size` bytes of another sound, which is plain.
    #[must_use]
    pub fn size_from(self, to: Self, size: usize) -> usize {
        (size / (self.moments() * to.block)).saturating_mul(self.block)
    }

    /// Converts the whole blocks of `data` that fit in `room` bytes. Returns how many bytes were read, and the sound.
    #[must_use]
    pub fn convert(self, to: Self, data: &[u8], room: usize) -> (usize, Vec<u8>) {
        let fitting = room / (self.moments() * to.block);
        let mut written = Vec::new();
        let mut used = 0;
        for block in data.chunks_exact(self.block).take(fitting) {
            used += self.block;
            let samples = match self.kind {
                Kind::Plain { has_16_bits: false } => {
                    block.iter().map(|&byte| (i16::from(byte) - 0x80) * 0x100).collect()
                }
                Kind::Plain { has_16_bits: true } => {
                    block.as_chunks::<2>().0.iter().map(|&bytes| i16::from_le_bytes(bytes)).collect()
                }
                Kind::Microsoft => microsoft(block, self.channels),
                Kind::Ima => ima(block, self.channels),
            };
            for moment in samples.chunks_exact(self.channels) {
                to.write(moment, &mut written);
            }
        }
        (used, written)
    }

    /// Writes a moment as this sound, which is plain, with the channels that it has.
    fn write(self, moment: &[i16], to: &mut Vec<u8>) {
        let (left, right) = (moment[0], moment[moment.len() - 1]);
        #[expect(clippy::cast_possible_truncation, reason = "the middle of two samples is one too")]
        let middle = ((i32::from(left) + i32::from(right)) / 2) as i16;
        let samples = if self.channels == 1 { vec![middle] } else { vec![left, right] };
        for sample in samples {
            let [low, high] = sample.to_le_bytes();
            if self.kind == (Kind::Plain { has_16_bits: true }) {
                to.push(low);
            }
            // Samples of eight bits have their silence in the middle.
            to.push(if self.kind == (Kind::Plain { has_16_bits: false }) { high ^ 0x80 } else { high });
        }
    }
}

fn limit(sample: i32) -> i16 {
    i16::try_from(sample.clamp(i16::MIN.into(), i16::MAX.into())).unwrap_or_default()
}

fn microsoft(block: &[u8], channels: usize) -> Vec<i16> {
    const FACTORS: [(i32, i32); 7] = [(256, 0), (512, -256), (0, 0), (192, 64), (240, 0), (460, -208), (392, -232)];
    const CHANGES: [i32; 16] = [230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230];
    struct Channel {
        factors: (i32, i32),
        step: i32,
        last: i32,
        before: i32,
    }
    let short = |at: usize| i32::from(i16::from_le_bytes([block[at], block[at + 1]]));
    let mut states: Vec<Channel> = (0..channels)
        .map(|channel| Channel {
            factors: FACTORS[usize::from(block[channel]).min(FACTORS.len() - 1)],
            step: short(channels + channel * 2),
            last: short(channels * 3 + channel * 2),
            before: short(channels * 5 + channel * 2),
        })
        .collect();
    let mut samples: Vec<i16> = states.iter().map(|state| limit(state.before)).collect();
    samples.extend(states.iter().map(|state| limit(state.last)));
    let halves = block[channels * 7..].iter().flat_map(|&byte| [byte >> 4, byte & 0xF]);
    for (index, half) in halves.enumerate() {
        let state = &mut states[index % channels];
        let signed = i32::from(half) - if half >= 8 { 16 } else { 0 };
        let guess = (state.last * state.factors.0 + state.before * state.factors.1) / 256;
        let sample = limit(guess.saturating_add(signed.saturating_mul(state.step)));
        state.before = state.last;
        state.last = sample.into();
        state.step = (CHANGES[usize::from(half)].saturating_mul(state.step) / 256).max(16);
        samples.push(sample);
    }
    samples.truncate(samples.len() / channels * channels);
    samples
}

fn ima(block: &[u8], channels: usize) -> Vec<i16> {
    const CHANGES: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
    const STEPS: [i32; 89] = [
        7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97,
        107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796,
        876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871,
        5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623,
        27086, 29794, 32767,
    ];
    const LAST_STEP: i32 = 88;
    let (header, groups) = block.split_at(4 * channels);
    let mut states: Vec<(i32, i32)> = (header.as_chunks::<4>().0.iter())
        .map(|&[low, high, step, _]| (i16::from_le_bytes([low, high]).into(), i32::from(step).min(LAST_STEP)))
        .collect();
    let mut samples = vec![0; ((groups.len() * 2) / channels + 1) * channels];
    for (place, (sample, _)) in samples.iter_mut().zip(&states) {
        *place = limit(*sample);
    }
    // Four bytes of each channel in turn, with the lower half of each one first.
    for (index, group) in groups.as_chunks::<4>().0.iter().enumerate() {
        let channel = index % channels;
        let (sample, step_index) = &mut states[channel];
        let halves = group.iter().flat_map(|&byte| [byte & 0xF, byte >> 4]);
        for (half_index, half) in halves.enumerate() {
            let step = STEPS[usize::try_from(*step_index).unwrap_or(0)];
            let part = |bit: u8, value: i32| if half & bit == 0 { 0 } else { value };
            let change = step / 8 + part(4, step) + part(2, step / 2) + part(1, step / 4);
            *sample = limit(if half & 8 == 0 { *sample + change } else { *sample - change }).into();
            *step_index = (*step_index + CHANGES[usize::from(half & 7)]).clamp(0, LAST_STEP);
            samples[(1 + index / channels * 8 + half_index) * channels + channel] = limit(*sample);
        }
    }
    samples
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    fn sound(kind: u16, channels: u16, block: u16, bits: u16) -> Option<Sound> {
        let mut header = [0; HEADER_SIZE];
        header[..2].copy_from_slice(&kind.to_le_bytes());
        header[2..4].copy_from_slice(&channels.to_le_bytes());
        header[4..8].copy_from_slice(&22_050u32.to_le_bytes());
        header[12..14].copy_from_slice(&block.to_le_bytes());
        header[14..].copy_from_slice(&bits.to_le_bytes());
        Sound::read(&header)
    }

    fn samples(bytes: &[u8]) -> Vec<i16> {
        bytes.as_chunks::<2>().0.iter().map(|&bytes| i16::from_le_bytes(bytes)).collect()
    }

    #[test]
    fn every_format_that_is_offered_can_be_read() {
        let formats = formats();
        assert_eq!(formats.len(), 32);
        for format in &formats {
            let sound = Sound::read(format.first_chunk().unwrap()).unwrap();
            if !sound.is_plain() {
                let moments = u16::from_le_bytes([format[18], format[19]]);
                assert_eq!(usize::from(moments), sound.moments(), "{format:?}");
            }
        }
    }

    #[test]
    fn plain_sounds_change_their_channels_and_bits() {
        let (small, large) = (sound(1, 1, 1, 8).unwrap(), sound(1, 2, 4, 16).unwrap());
        assert_eq!(small.convert(large, &[0x80, 0xFF], 100), (2, vec![0, 0, 0, 0, 0, 0x7F, 0, 0x7F]));
        assert_eq!(large.convert(small, &[0, 0x10, 0, 0x30, 9], 100), (4, vec![0xA0]));
        assert_eq!((small.size_as(large, 3), small.size_from(large, 11)), (12, 2));
        assert_eq!(small.convert(large, &[0x80; 9], 9).0, 2);
        assert!(sound(1, 3, 3, 8).is_none() && sound(0x55, 2, 1, 0).is_none() && sound(2, 2, 13, 4).is_none());
    }

    #[test]
    fn blocks_of_microsoft_follow_their_guesses() {
        let compressed = sound(2, 1, 8, 4).unwrap();
        let plain = sound(1, 1, 2, 16).unwrap();
        // The first factors repeat the last sample; the step is 16, and the halves are 1 and -1.
        let block = [0, 16, 0, 100, 0, 50, 0, 0x1F];
        let (used, written) = compressed.convert(plain, &block, 100);
        assert_eq!((used, samples(&written)), (8, vec![50, 100, 116, 100]));
        assert_eq!(compressed.size_as(plain, 8), 8);
    }

    #[test]
    fn blocks_of_ima_follow_their_steps() {
        let compressed = sound(0x11, 1, 8, 4).unwrap();
        let plain = sound(1, 1, 2, 16).unwrap();
        // The step starts at 7: 4 adds it and an eighth, and makes the next one 9; 8 takes an eighth of that.
        let (used, written) = compressed.convert(plain, &[100, 0, 0, 0, 0x84, 0, 0, 0], 100);
        assert_eq!((used, samples(&written)), (8, vec![100, 107, 106, 107, 107, 107, 107, 107, 107]));
        // Two channels, each with its own group.
        let compressed = sound(0x11, 2, 16, 4).unwrap();
        let block = [100, 0, 0, 0, 200, 0, 0, 0, 0x04, 0, 0, 0, 0, 0, 0, 0];
        let both = samples(&compressed.convert(sound(1, 2, 4, 16).unwrap(), &block, 100).1);
        assert_eq!((both.len(), &both[..4]), (18, &[100, 200, 107, 200][..]));
    }

    #[test]
    fn damaged_blocks_give_the_size_that_was_told() {
        for_each_seed(200, |random| {
            let data: Vec<u8> = (0..128).map(|_| random.byte()).collect();
            for (kind, channels, block) in [(2, 1, 32), (2, 2, 64), (0x11, 1, 32), (0x11, 2, 64)] {
                let (from, to) = (sound(kind, channels, block, 4).unwrap(), sound(1, 2, 4, 16).unwrap());
                assert_eq!(from.convert(to, &data, usize::MAX).1.len(), from.size_as(to, data.len()));
            }
        });
    }
}
