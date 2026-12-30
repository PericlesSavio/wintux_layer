//! Films in files of Windows (`.avi`), as DirectShow and the commands of MCI play them. Their picture is only known in
//! VP3, Cinepak, Indeo 3 and Indeo 4.

use crate::adpcm::{HEADER_SIZE, Sound};
use crate::avi::{self, Stream};
use crate::bytes::u32_at;
use crate::cinepak::{self, Color};
use crate::indeo3;
use crate::indeo4;
use crate::pixels::Picture;
use crate::sound::{CHANNELS, RATE, Voice, WaveFormat};
use crate::vp3;

pub struct Film {
    file: Vec<u8>,
    sound: Audio,
    /// The next moment of the sound, at the rate of the mixer.
    at: u32,
    /// The width and the height of its picture.
    pub size: [u32; 2],
    pictures: Option<Pictures>,
}

enum Audio {
    /// As the mixer has it: 16 bits, two sides and its rate. It is read from the file.
    Ready(Stream),
    /// Another one, whole, with no compression.
    Other(Vec<u8>, Voice),
}

enum Decoder {
    Vp3(Box<vp3::Decoder>),
    Cinepak(cinepak::Decoder),
    Indeo3(indeo3::Decoder),
    Indeo4(Box<indeo4::Decoder>),
}

impl Decoder {
    fn new(codec: [u8; 4], [width, height]: [u32; 2]) -> Option<Self> {
        let [width, height] = [width as usize, height as usize];
        match &codec.map(|letter| letter.to_ascii_lowercase()) {
            b"vp31" => vp3::Decoder::new(width, height).map(|decoder| Self::Vp3(Box::new(decoder))),
            // No film of the time is larger.
            b"cvid" if width <= 2048 && height <= 2048 => Some(Self::Cinepak(cinepak::Decoder::new(width, height))),
            b"iv31" | b"iv32" => indeo3::Decoder::new(width, height).map(Self::Indeo3),
            b"iv41" => indeo4::Decoder::new(width, height).map(|decoder| Self::Indeo4(Box::new(decoder))),
            _ => None,
        }
    }

    fn decode(&mut self, data: &[u8]) {
        match self {
            Self::Vp3(decoder) => decoder.decode(data),
            Self::Cinepak(decoder) => decoder.decode(data),
            Self::Indeo3(decoder) => decoder.decode(data),
            Self::Indeo4(decoder) => decoder.decode(data),
        }
    }

    fn colors(&self) -> Vec<u32> {
        let color = |[red, green, blue]: Color| u32::from_be_bytes([0, red, green, blue]);
        match self {
            Self::Vp3(decoder) => decoder.points().into_iter().map(color).collect(),
            Self::Cinepak(decoder) => decoder.points().iter().copied().map(color).collect(),
            Self::Indeo3(decoder) => decoder.points().into_iter().map(color).collect(),
            Self::Indeo4(decoder) => decoder.points().into_iter().map(color).collect(),
        }
    }
}

/// The frames of the film.
struct Pictures {
    stream: Stream,
    decoder: Decoder,
    /// How many frames were made, from the start.
    made: u32,
    last: Picture,
}

impl Film {
    /// `None` when it is not a film, or when its sound is not known. A film whose picture is not known must have its
    /// sound as the one of the mixer: 16 bits, two sides and its rate.
    #[must_use]
    pub fn new(file: Vec<u8>) -> Option<Self> {
        const PLAIN: u16 = 1;
        let mut streams = avi::read(&file)?;
        let picture = streams.swap_remove(streams.iter().position(|stream| stream.kind() == avi::VIDEO)?);
        // Without a negative height, which is for rows from the top.
        let size = [u32_at(&picture.format, 4).ok()?, u32_at(&picture.format, 8).ok()?.cast_signed().unsigned_abs()];
        let sound = streams.swap_remove(streams.iter().position(|stream| stream.kind() == avi::AUDIO)?);
        let start = [PLAIN, 2].map(u16::to_le_bytes).concat();
        let wanted = [start, RATE.to_le_bytes().to_vec()].concat();
        let is_known = sound.format.starts_with(&wanted) && sound.format.get(12..16) == Some(&[4, 0, 16, 0]);
        let pictures = Pictures::new(picture, size);
        let sound = match is_known {
            true => Audio::Ready(sound),
            false if pictures.is_some() => Audio::convert(&file, &sound)?,
            false => return None,
        };
        Some(Self { file, sound, at: 0, size, pictures })
    }

    /// The next moments of the sound, or fewer at the end.
    pub fn next(&mut self, count: usize) -> Vec<[f32; CHANNELS]> {
        let stream = match &mut self.sound {
            Audio::Ready(stream) => stream,
            Audio::Other(data, voice) => {
                let mut moments = vec![[0.0; CHANNELS]; count.min(voice.frames_left())];
                voice.mix(&mut moments, |place, to| {
                    if let Some(from) = data.get(place as usize..place as usize + to.len()) {
                        to.copy_from_slice(from);
                    }
                });
                self.at += u32::try_from(moments.len()).unwrap_or(0);
                return moments;
            }
        };
        let count = u32::try_from(count).unwrap_or(u32::MAX);
        let Ok((data, read)) = stream.read(&self.file, self.at, count, u32::MAX) else { return Vec::new() };
        self.at += read;
        let value = |low, high| f32::from(i16::from_le_bytes([low, high]));
        data.as_chunks::<4>().0.iter().map(|&[a, b, c, d]| [value(a, b), value(c, d)]).collect()
    }

    /// Whether the codec of the picture is known.
    #[must_use]
    pub fn has_picture(&self) -> bool {
        self.pictures.is_some()
    }

    /// The frame of this moment of the sound.
    pub fn picture(&mut self) -> Option<&Picture> {
        let pictures = self.pictures.as_mut()?;
        pictures.advance(&self.file, self.at);
        Some(&pictures.last)
    }

    /// How many frames it has, and how many have already passed.
    #[must_use]
    pub fn frames(&self) -> [u32; 2] {
        self.pictures.as_ref().map_or([0; 2], |pictures| {
            let length = pictures.stream.length();
            [length, pictures.passed(self.at).min(length)]
        })
    }

    /// Returns to the start.
    pub fn rewind(&mut self) {
        self.at = 0;
        if let Audio::Other(_, voice) = &mut self.sound {
            voice.go_to(0);
            voice.is_playing = true;
        }
    }
}

impl Audio {
    /// Turns a sound into 16 bits, with its sides and its rate.
    fn convert(file: &[u8], stream: &Stream) -> Option<Self> {
        let header: [u8; HEADER_SIZE] = stream.format.get(..HEADER_SIZE)?.try_into().ok()?;
        let sound = Sound::read(&header)?;
        // The same one, but plain and of 16 bits.
        let block = u16::from(header[2]) * 2;
        let mut wanted = header;
        wanted[..2].copy_from_slice(&1_u16.to_le_bytes());
        wanted[8..12].copy_from_slice(&(sound.rate.saturating_mul(block.into())).to_le_bytes());
        wanted[12..14].copy_from_slice(&block.to_le_bytes());
        wanted[14..].copy_from_slice(&16_u16.to_le_bytes());
        let (plain, format) = (Sound::read(&wanted)?, WaveFormat::from_bytes(&wanted)?);
        let (data, _) = stream.read(file, 0, stream.length(), u32::MAX).ok()?;
        let (_, data) = sound.convert(plain, &data, usize::MAX);
        let mut voice = Voice::new(format, u32::try_from(data.len()).ok()?);
        voice.is_playing = true;
        Some(Self::Other(data, voice))
    }
}

impl Pictures {
    fn new(stream: Stream, [width, height]: [u32; 2]) -> Option<Self> {
        let decoder = Decoder::new(u32_at(&stream.format, 16).ok()?.to_le_bytes(), [width, height])?;
        let last = Picture { width, height, colors: vec![0; width as usize * height as usize] };
        Some(Self { stream, decoder, made: 0, last })
    }

    /// How many frames end before this moment of the sound.
    fn passed(&self, moment: u32) -> u32 {
        // So many frames in so much time.
        let number = |place| u64::from(u32_at(&self.stream.header, place).unwrap_or(0).max(1));
        let passed = u64::from(moment) * number(24) / (number(20) * u64::from(RATE));
        u32::try_from(passed).unwrap_or(u32::MAX)
    }

    /// Makes the frames until this moment of the sound.
    fn advance(&mut self, file: &[u8], moment: u32) {
        let wanted = self.passed(moment).saturating_add(1).min(self.stream.length());
        if wanted == self.made {
            return;
        }
        // The first frame is whole, so that the decoder needs nothing to start again.
        for frame in if wanted < self.made { 0 } else { self.made }..wanted {
            if let Ok((data, _)) = self.stream.read(file, frame, 1, u32::MAX) {
                self.decoder.decode(&data);
            }
        }
        self.made = wanted;
        self.last.colors = self.decoder.colors();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let size = u32::try_from(data.len()).unwrap().to_le_bytes();
        [name, &size[..], data, &vec![0; data.len() % 2]].concat()
    }

    /// Four frames in a second, of 4 by 4 points, all empty, and a second of sound at 22050 moments with one side.
    fn film(codec: &[u8; 4]) -> Vec<u8> {
        let mut picture = b"vids".to_vec();
        picture.resize(56, 0);
        picture[20] = 1;
        picture[24] = 4;
        let mut bitmap = vec![0; 40];
        (bitmap[4], bitmap[8]) = (4, 4);
        bitmap[16..20].copy_from_slice(codec);
        let mut sound = b"auds".to_vec();
        sound.resize(56, 0);
        let wave = [1, 0, 1, 0, 0x22, 0x56, 0, 0, 0x44, 0xAC, 0, 0, 2, 0, 16, 0];
        let stream = |header: &[u8], format: &[u8]| {
            chunk(b"LIST", &[&b"strl"[..], &chunk(b"strh", header), &chunk(b"strf", format)].concat())
        };
        let headers =
            [&b"hdrl"[..], &chunk(b"avih", &[0; 56]), &stream(&picture, &bitmap), &stream(&sound, &wave)].concat();
        let samples = 1000_i16.to_le_bytes().repeat(22_050);
        let movie = [&b"movi"[..], &chunk(b"00dc", b"").repeat(4), &chunk(b"01wb", &samples)].concat();
        chunk(b"RIFF", &[&b"AVI "[..], &chunk(b"LIST", &headers), &chunk(b"LIST", &movie)].concat())
    }

    #[test]
    fn sound_of_another_rate_lasts_the_same_time() {
        let mut film = Film::new(film(b"cvid")).expect("a film");
        for _ in 0..2 {
            assert_eq!(film.next(22_050), vec![[1000.0; CHANNELS]; 22_050]);
            assert_eq!(film.picture().map(|picture| (picture.width, picture.height)), Some((4, 4)));
            assert_eq!(film.pictures.as_ref().map(|pictures| pictures.made), Some(3), "half a second");
            assert_eq!(film.frames(), [4, 2]);
            assert_eq!(film.next(30_000).len(), 22_050);
            assert_eq!(film.frames(), [4, 4]);
            assert!(film.next(10).is_empty());
            film.rewind();
        }
    }

    #[test]
    fn films_of_unknown_pictures_need_the_sound_of_the_mixer() {
        assert!(Film::new(film(b"none")).is_none());
    }
}
