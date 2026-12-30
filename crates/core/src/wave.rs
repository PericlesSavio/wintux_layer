//! Sounds of files `.wav` without compression, whole in memory.

use crate::bytes::slice;
use crate::riff::{self, Wanted};
use crate::sound::{CHANNELS, RATE, Voice, WaveFormat};

/// A sound that goes from a place in it to another one.
pub struct Wave {
    pub voice: Voice,
    pub data: Vec<u8>,
    /// Where it stops, in bytes.
    until: u32,
    has_ended: bool,
}

impl Wave {
    /// `None` for what is not a `.wav` file, or has a compressed sound.
    #[must_use]
    pub fn read(file: &[u8]) -> Option<Self> {
        let find = |from, name: [u8; 4]| riff::find(file, from, u32::MAX, Wanted::Named(u32::from_le_bytes(name)));
        let (_, start) = riff::find(file, 0, u32::MAX, Wanted::Riff(u32::from_le_bytes(*b"WAVE")))?;
        let (format, _) = find(start, *b"fmt ")?;
        let format = WaveFormat::from_bytes(slice(file, format.data, 16).ok()?.try_into().ok()?)?;
        let (wave, _) = find(start, *b"data")?;
        // Some files say that they have more than what is there.
        let size = wave.size.min(u32::try_from(file.len()).ok()?.checked_sub(wave.data)?);
        let size = size - size % format.frame_size();
        let data = slice(file, wave.data, size).ok()?.to_vec();
        (size > 0).then(|| Self { voice: Voice::new(format, size), data, until: size, has_ended: false })
    }

    fn size(&self) -> u32 {
        u32::try_from(self.data.len()).unwrap_or(u32::MAX)
    }

    fn milliseconds(&self, bytes: u32) -> u32 {
        let frames = u64::from(bytes / self.voice.format.frame_size());
        u32::try_from(frames * 1000 / u64::from(self.voice.format.rate)).unwrap_or(u32::MAX)
    }

    fn bytes(&self, milliseconds: u32) -> u32 {
        let frames = u64::from(milliseconds) * u64::from(self.voice.format.rate) / 1000;
        u32::try_from(frames * u64::from(self.voice.format.frame_size())).unwrap_or(u32::MAX).min(self.size())
    }

    /// In milliseconds.
    #[must_use]
    pub fn length(&self) -> u32 {
        self.milliseconds(self.size())
    }

    /// Where it is, in milliseconds.
    #[must_use]
    pub fn position(&self) -> u32 {
        self.milliseconds(if self.has_ended { self.until } else { self.voice.position() })
    }

    /// Goes to a place, in milliseconds. After the end is the end.
    pub fn go_to(&mut self, milliseconds: u32) {
        let place = self.bytes(milliseconds);
        self.has_ended = place == self.size();
        self.until = self.size();
        self.voice.go_to(place);
    }

    /// Chooses where it stops, in milliseconds, until it goes to another place.
    pub fn stop_at(&mut self, milliseconds: u32) {
        self.until = self.bytes(milliseconds);
    }

    /// The next moments, fewer than asked for when it ends.
    pub fn next(&mut self, count: usize) -> Vec<[f32; CHANNELS]> {
        let left = self.until.saturating_sub(self.voice.position()) / self.voice.format.frame_size();
        let rate = u64::from(self.voice.format.rate);
        let left = usize::try_from((u64::from(left) * u64::from(RATE)).div_ceil(rate)).unwrap_or(usize::MAX);
        let count_now = if self.has_ended { 0 } else { count.min(left) };
        let mut moments = vec![[0.0; CHANNELS]; count_now];
        self.voice.is_playing = true;
        let data = &self.data;
        self.voice.mix(&mut moments, |offset, into| {
            if let Some(from) = data.get(offset as usize..offset as usize + into.len()) {
                into.copy_from_slice(from);
            }
        });
        self.has_ended |= count_now < count || !self.voice.is_playing;
        moments
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound;

    /// A second and a half, in stereo of 16 bits, whose values grow.
    fn long() -> Wave {
        let data: Vec<u8> = (0..6615_u16).flat_map(|at| [at; 2 * 10]).flat_map(u16::to_le_bytes).collect();
        Wave::read(&sound::wav(&data)).expect("a sound")
    }

    #[test]
    fn sound_is_heard_until_its_end() {
        let mut wave = long();
        assert_eq!((wave.length(), wave.position()), (1500, 0));
        let first = wave.next(44_100);
        assert_eq!((first.len(), first[20], wave.position()), (44_100, [2.0; 2], 1000));
        assert_eq!((wave.next(44_100).len(), wave.position()), (22_050, 1500));
        assert!(wave.next(10).is_empty());
        wave.go_to(500);
        assert_eq!((wave.position(), wave.next(1)), (500, vec![[2205.0; 2]]));
    }

    #[test]
    fn sound_stops_at_a_place() {
        let mut wave = long();
        wave.go_to(100);
        wave.stop_at(300);
        assert_eq!((wave.next(44_100).len(), wave.position()), (8820, 300));
        // Going to a place forgets where it had to stop.
        wave.go_to(100);
        assert_eq!(wave.next(44_100).len(), 44_100);
        wave.go_to(9000);
        assert_eq!((wave.position(), wave.next(5).len()), (1500, 0));
    }

    #[test]
    fn files_that_are_not_sounds_are_refused() {
        let file = sound::wav(&[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(Wave::read(&file).map(|wave| wave.data.len()), Some(8));
        // A part of a frame is not heard.
        assert_eq!(Wave::read(&file[..file.len() - 1]).map(|wave| wave.data.len()), Some(4));
        for end in 0..file.len() - 4 {
            assert!(Wave::read(&file[..end]).is_none(), "{end}");
        }
    }
}
