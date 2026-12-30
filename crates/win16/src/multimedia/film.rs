//! Films in files of Windows (`.avi`): their frames and their sound. The pictures of 256 colors are known without
//! compression, with runs of a color and in Microsoft Video 1; the others, in Microsoft Video 1, Cinepak and Indeo 3.
//! And the animations of Autodesk Animator (`.fli` and `.flc`).

mod flic;

use std::sync::Arc;
use wintux_core::bytes::{u16_at, u32_at};
use wintux_core::cinepak::Color;
use wintux_core::{adpcm, avi, cinepak, indeo3, video};

pub struct Film {
    file: Vec<u8>,
    frames: Frames,
    decoder: Decoder,
    /// How many frames were decoded, from the start.
    made: u32,
    pub width: usize,
    pub height: usize,
    /// So many frames (the second one) in so many seconds (the first one).
    rate: [u32; 2],
    sound: Option<Arc<Sound>>,
}

enum Frames {
    Avi(avi::Stream),
    Flic(flic::Animation),
}

/// Samples of 16 bits, of each channel in turn.
pub struct Sound {
    pub channels: usize,
    pub rate: u32,
    pub samples: Vec<i16>,
}

enum Decoder {
    /// A number for each point, from the bottom row, and the colors of the numbers.
    Numbers(video::Kind, Vec<u8>, Vec<u32>),
    Video1(Vec<Color>),
    Cinepak(Box<cinepak::Decoder>),
    Indeo3(Box<indeo3::Decoder>),
    Flic(flic::Decoder),
}

fn pixel([red, green, blue]: Color) -> u32 {
    u32::from_be_bytes([0xFF, red, green, blue])
}

impl Decoder {
    fn new(format: &[u8], width: usize, height: usize) -> Option<Self> {
        let codec = u32_at(format, 16).ok()?;
        let letters = codec.to_le_bytes().map(|letter| letter.to_ascii_lowercase());
        match (u16_at(format, 14).ok()?, &letters) {
            (8, _) if let Some(kind) = video::Kind::of(codec) => {
                let used = u32_at(format, 32).ok().filter(|n| (1..256).contains(n)).unwrap_or(256);
                let start = u32_at(format, 0).ok()?;
                let color = |i: u32| u32_at(format, start + i * 4).map_or(0xFF00_0000, |color| 0xFF00_0000 | color);
                let mut colors: Vec<u32> = (0..used).map(color).collect();
                colors.resize(256, 0xFF00_0000);
                Some(Self::Numbers(kind, vec![0; video::row_size(width) * height], colors))
            }
            (16, b"cram" | b"msvc" | b"wham") => Some(Self::Video1(vec![[0; 3]; width * height])),
            (_, b"cvid") => Some(Self::Cinepak(Box::new(cinepak::Decoder::new(width, height)))),
            (_, b"iv31" | b"iv32") => indeo3::Decoder::new(width, height).map(|it| Self::Indeo3(Box::new(it))),
            _ => None,
        }
    }

    fn decode(&mut self, data: &[u8], width: usize, height: usize) {
        match self {
            _ if data.is_empty() => {} // the same frame again
            Self::Numbers(kind, frame, _) => video::decode(*kind, data, width, height, frame),
            Self::Video1(points) => video::video1_of_16_bits(data, width, height, points),
            Self::Cinepak(decoder) => decoder.decode(data),
            Self::Indeo3(decoder) => decoder.decode(data),
            Self::Flic(decoder) => decoder.decode(data),
        }
    }

    /// The last frame, from the top row.
    fn pixels(&self, width: usize) -> Vec<u32> {
        match self {
            Self::Numbers(_, frame, colors) => {
                let rows = frame.chunks_exact(video::row_size(width)).rev();
                rows.flat_map(|row| row[..width].iter().map(|n| colors[*n as usize])).collect()
            }
            Self::Video1(points) => points.iter().copied().map(pixel).collect(),
            Self::Cinepak(decoder) => decoder.points().iter().copied().map(pixel).collect(),
            Self::Indeo3(decoder) => decoder.points().into_iter().map(pixel).collect(),
            Self::Flic(decoder) => decoder.pixels(),
        }
    }
}

impl Film {
    /// Or what is not known of it.
    pub fn new(file: Vec<u8>) -> Result<Self, String> {
        if flic::is_one(&file) { Self::of_flic(file) } else { Self::of_avi(file) }
    }

    fn check(width: usize, height: usize) -> Result<(), String> {
        const LARGEST: usize = 2048;
        if (1..=LARGEST).contains(&width) && (1..=LARGEST).contains(&height) {
            Ok(())
        } else {
            Err(format!("a picture of {width}x{height}"))
        }
    }

    fn of_flic(file: Vec<u8>) -> Result<Self, String> {
        let animation = flic::Animation::read(&file).ok_or("a damaged animation")?;
        let (width, height, rate) = (animation.width, animation.height, animation.rate);
        Self::check(width, height)?;
        let decoder = Decoder::Flic(flic::Decoder::new(width, height));
        Ok(Self { file, frames: Frames::Flic(animation), decoder, made: 0, width, height, rate, sound: None })
    }

    fn of_avi(file: Vec<u8>) -> Result<Self, String> {
        let mut streams = avi::read(&file).ok_or("not a file of a film")?;
        let mut take = |kind| streams.iter().position(|s| s.kind() == kind).map(|i| streams.swap_remove(i));
        let (picture, sound) = (take(avi::VIDEO).ok_or("no picture")?, take(avi::AUDIO));
        let number = |place| u32_at(&picture.format, place).unwrap_or(0);
        // a negative height is for rows from the top
        let (width, height) = (number(4) as usize, number(8).cast_signed().unsigned_abs() as usize);
        Self::check(width, height)?;
        let decoder = Decoder::new(&picture.format, width, height).ok_or_else(|| {
            let codec = number(16).to_le_bytes();
            format!("a picture in {:?}, of {} bits", String::from_utf8_lossy(&codec), number(12) >> 16)
        })?;
        let rate = [20, 24].map(|place| u32_at(&picture.header, place).unwrap_or(0).max(1));
        let sound = sound.and_then(|stream| Sound::read(&file, &stream)).map(Arc::new);
        Ok(Self { file, frames: Frames::Avi(picture), decoder, made: 0, width, height, rate, sound })
    }

    /// Of Autodesk Animator, and not a film of Windows.
    pub fn is_animation(&self) -> bool {
        matches!(self.frames, Frames::Flic(_))
    }

    /// How many frames it has.
    pub fn length(&self) -> u32 {
        match &self.frames {
            Frames::Avi(picture) => picture.length(),
            Frames::Flic(animation) => animation.length(),
        }
    }

    /// The frame that is shown at a time, and when a frame starts, in milliseconds.
    pub fn frame_at(&self, time: u32) -> u32 {
        let [seconds, frames] = self.rate.map(u64::from);
        u32::try_from(u64::from(time) * frames / (seconds * 1000)).unwrap_or(u32::MAX)
    }

    pub fn time_of(&self, frame: u32) -> u32 {
        let [seconds, frames] = self.rate.map(u64::from);
        u32::try_from((u64::from(frame) * seconds * 1000).div_ceil(frames)).unwrap_or(u32::MAX)
    }

    /// A frame, from the top row, as `0xFFRRGGBB`. The ones before it are decoded first: it may only say what changed.
    pub fn frame(&mut self, number: u32) -> Vec<u32> {
        let wanted = number.saturating_add(1).min(self.length());
        // the first frame is whole
        for frame in if wanted < self.made { 0 } else { self.made }..wanted {
            match &self.frames {
                Frames::Avi(picture) => {
                    if let Ok((data, _)) = picture.read(&self.file, frame, 1, u32::MAX) {
                        self.decoder.decode(&data, self.width, self.height);
                    }
                }
                Frames::Flic(animation) => {
                    self.decoder.decode(animation.frame(&self.file, frame), self.width, self.height);
                }
            }
        }
        self.made = wanted;
        self.decoder.pixels(self.width)
    }

    pub fn sound(&self) -> Option<&Arc<Sound>> {
        self.sound.as_ref()
    }
}

/// Of a wave of 16 bits without compression.
fn header(channels: u16, rate: u32) -> [u8; 16] {
    let block = channels * 2;
    let mut all = [0; 16];
    all[..2].copy_from_slice(&1u16.to_le_bytes());
    all[2..4].copy_from_slice(&channels.to_le_bytes());
    all[4..8].copy_from_slice(&rate.to_le_bytes());
    all[8..12].copy_from_slice(&rate.saturating_mul(block.into()).to_le_bytes());
    all[12..14].copy_from_slice(&block.to_le_bytes());
    all[14..].copy_from_slice(&16u16.to_le_bytes());
    all
}

impl Sound {
    /// Whole, without its compression.
    fn read(file: &[u8], stream: &avi::Stream) -> Option<Self> {
        let (data, _) = stream.read(file, 0, stream.length(), u32::MAX).ok()?;
        Self::of(stream.format.get(..16)?.try_into().ok()?, &data)
    }

    /// From a `.wav` file.
    pub fn of_file(file: &[u8]) -> Option<Self> {
        const FIRST: u32 = 12;
        let (mut place, mut format) = (FIRST, None);
        while let (Some(name), Ok(size)) = (file.get(place as usize..place as usize + 4), u32_at(file, place + 4)) {
            let start = place as usize + 8;
            let data = &file[start..start.saturating_add(size as usize).min(file.len())];
            match name {
                b"fmt " => format = data.get(..16),
                b"data" => return Self::of(format?.try_into().ok()?, data),
                _ => {}
            }
            place = place.checked_add(8)?.checked_add(size)?.checked_add(size % 2)?;
        }
        None
    }

    /// In milliseconds.
    pub fn length(&self) -> u32 {
        let frames = self.samples.len() / self.channels.max(1);
        u32::try_from(frames as u64 * 1000 / u64::from(self.rate.max(1))).unwrap_or(u32::MAX)
    }

    /// From the start of the header of a wave (`WAVEFORMATEX`) and its data. Known without compression and in ADPCM.
    pub fn of(written: [u8; 16], data: &[u8]) -> Option<Self> {
        let from = adpcm::Sound::read(&written)?;
        let channels = u16::from_le_bytes([written[2], written[3]]);
        let to = adpcm::Sound::read(&header(channels, from.rate))?;
        let (_, bytes) = from.convert(to, data, usize::MAX);
        let samples = bytes.as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
        Some(Self { channels: channels.into(), rate: from.rate, samples })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
        [name, &(data.len() as u32).to_le_bytes()[..], data, &vec![0; data.len() % 2]].concat()
    }

    /// Four frames of 4 by 4 points, each of the color of its number, in two seconds, and as much sound at 1000 Hz.
    pub fn film(codec: &[u8; 4]) -> Vec<u8> {
        let mut picture = b"vids".to_vec();
        picture.resize(56, 0);
        (picture[20], picture[24]) = (1, 2);
        let mut bitmap = vec![0; 40 + 4 * 4];
        (bitmap[0], bitmap[4], bitmap[8], bitmap[14], bitmap[32]) = (40, 4, 4, 8, 4);
        bitmap[16..20].copy_from_slice(codec);
        (0..4).for_each(|i| bitmap[40 + i * 4] = i as u8);
        let mut sound = b"auds".to_vec();
        sound.resize(56, 0);
        let stream = |header: &[u8], format: &[u8]| {
            chunk(b"LIST", &[&b"strl"[..], &chunk(b"strh", header), &chunk(b"strf", format)].concat())
        };
        let streams = [stream(&picture, &bitmap), stream(&sound, &super::header(1, 1000))].concat();
        let headers = [&b"hdrl"[..], &chunk(b"avih", &[0; 56]), &streams].concat();
        let frames: Vec<u8> = (0..4).flat_map(|i| chunk(b"00dc", &[i, 0x80])).collect();
        let samples: Vec<u8> = (0..2000i16).flat_map(i16::to_le_bytes).collect();
        let movie = [&b"movi"[..], &frames, &chunk(b"01wb", &samples)].concat();
        chunk(b"RIFF", &[&b"AVI "[..], &chunk(b"LIST", &headers), &chunk(b"LIST", &movie)].concat())
    }

    #[test]
    fn frames_and_sound_go_together() {
        let mut film = Film::new(film(b"CRAM")).expect("a film");
        assert_eq!((film.length(), film.width, film.height), (4, 4, 4));
        for number in [2, 3, 0, 9] {
            assert_eq!(film.frame(number), vec![0xFF00_0000 | number.min(3); 16]);
        }
        assert_eq!([film.frame_at(0), film.frame_at(499), film.frame_at(500), film.time_of(3)], [0, 0, 1, 1500]);
        let sound = film.sound().expect("sound");
        assert_eq!((sound.rate, sound.samples.len(), sound.samples[1500]), (1000, 2000, 1500));
    }

    #[test]
    fn animations_go_back_and_forth() {
        let mut film = Film::new(flic::tests::animation()).expect("an animation");
        assert_eq!((film.length(), film.width, film.height, film.sound().is_none()), (2, 5, 2, true));
        assert_eq!([film.frame_at(99), film.frame_at(100), film.time_of(2)], [0, 1, 200]);
        let first = film.frame(0);
        assert_ne!(film.frame(1), first);
        assert_eq!(film.frame(0), first);
    }

    #[test]
    fn a_wave_file_is_read_by_its_pieces() {
        let samples: Vec<u8> = (0..500i16).flat_map(i16::to_le_bytes).collect();
        let pieces = [chunk(b"fmt ", &super::header(1, 1000)), chunk(b"LIST", &[1; 3]), chunk(b"data", &samples)];
        let file = chunk(b"RIFF", &[&b"WAVE"[..], &pieces.concat()].concat());
        let sound = Sound::of_file(&file).expect("a wave");
        assert_eq!((sound.length(), sound.samples[499]), (500, 499));
        // cut in the middle of the sound, and before it
        assert_eq!(Sound::of_file(&file[..file.len() - 500]).map(|sound| sound.length()), Some(250));
        assert!((0..40).all(|size| Sound::of_file(&file[..size]).is_none()));
    }

    #[test]
    fn what_is_not_known_is_told() {
        assert_eq!(Film::new(film(b"IV41")).err().as_deref(), Some("a picture in \"IV41\", of 8 bits"));
        assert!(Film::new(Vec::new()).is_err());
    }

    /// For the films of a game: `FILM=file.avi`, `FRAME=n`. Writes `OUT` as red, green and blue, to be compared with what
    /// another decoder makes.
    #[test]
    #[ignore = "needs a film of a game"]
    fn write_a_frame() {
        let of = |name| std::env::var(name).unwrap();
        let mut film = Film::new(std::fs::read(of("FILM")).unwrap()).unwrap();
        let pixels = film.frame(of("FRAME").parse().unwrap());
        let bytes: Vec<u8> = pixels.iter().flat_map(|p| p.to_be_bytes()[1..].to_vec()).collect();
        std::fs::write(of("OUT"), bytes).unwrap();
        println!("{} frames, sound: {}", film.length(), film.sound().is_some());
    }

    /// The same for the sound of a compressed `.wav`: `WAVE=file.wav`. Writes `OUT` as samples of 16 bits.
    #[test]
    #[ignore = "needs a wave of a game"]
    fn write_a_wave() {
        let of = |name| std::env::var(name).unwrap();
        let file = std::fs::read(of("WAVE")).unwrap();
        let part = |wanted: &[u8]| {
            let at = file.windows(4).position(|name| name == wanted).unwrap();
            let size = u32_at(&file, at as u32 + 4).unwrap() as usize;
            &file[at + 8..(at + 8 + size).min(file.len())]
        };
        let sound = Sound::of(part(b"fmt ")[..16].try_into().unwrap(), part(b"data")).unwrap();
        std::fs::write(of("OUT"), sound.samples.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
        println!("{} channels at {} Hz", sound.channels, sound.rate);
    }
}
