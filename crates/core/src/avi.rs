//! Video files of Windows (`.avi`): a `RIFF` file with a header for each stream, of pictures or of sound, and then
//! the pieces of all of them, mixed. A piece of pictures is one frame; the sound is read by its blocks.

use crate::bytes::{u16_at, u32_at};
use crate::riff::{self, Wanted};

const fn name(text: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*text)
}

pub const VIDEO: u32 = name(b"vids");
pub const AUDIO: u32 = name(b"auds");

#[derive(Debug)]
pub struct Stream {
    /// `AVISTREAMHEADER` without its name and size, as `strh` has it.
    pub header: Vec<u8>,
    /// `BITMAPINFOHEADER` for pictures, with the colors after it; `WAVEFORMATEX` for sound.
    pub format: Vec<u8>,
    /// Where each piece is in the file, and its size.
    pieces: Vec<(u32, u32)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReadError {
    /// Nothing at that place.
    NoData,
    /// The place for the data has room for less than this.
    TooSmall(u32),
}

impl Stream {
    pub fn kind(&self) -> u32 {
        u32_at(&self.header, 0).unwrap_or(0)
    }

    /// Sound is counted by its blocks; pictures, by frames.
    fn block(&self) -> u32 {
        if self.kind() == AUDIO { u32::from(u16_at(&self.format, 12).unwrap_or(1)).max(1) } else { 0 }
    }

    /// How many frames, or blocks of sound.
    pub fn length(&self) -> u32 {
        match self.block() {
            0 => u32::try_from(self.pieces.len()).unwrap_or(u32::MAX),
            block => self.pieces.iter().map(|&(_, size)| size).sum::<u32>() / block,
        }
    }

    /// `count` frames or blocks from `start`, with no more than `room` bytes; frames are read one at a time. Returns
    /// the data and how many frames or blocks it has.
    pub fn read(&self, file: &[u8], start: u32, count: u32, room: u32) -> Result<(Vec<u8>, u32), ReadError> {
        let block = self.block();
        if block == 0 {
            let &(place, size) =
                self.pieces.get(usize::try_from(start).unwrap_or(usize::MAX)).ok_or(ReadError::NoData)?;
            if size > room {
                return Err(ReadError::TooSmall(size));
            }
            return Ok((piece(file, place, size).to_vec(), 1));
        }
        let wanted = count.saturating_mul(block).min(room / block * block);
        let mut skip = start.saturating_mul(block);
        let mut data = Vec::new();
        for &(place, size) in &self.pieces {
            let left = wanted - u32::try_from(data.len()).unwrap_or(u32::MAX);
            if left == 0 {
                break;
            }
            if skip >= size {
                skip -= size;
                continue;
            }
            let taken = (size - skip).min(left);
            data.extend_from_slice(piece(file, place + skip, taken));
            skip = 0;
        }
        if data.is_empty() && wanted > 0 {
            return Err(ReadError::NoData);
        }
        let blocks = u32::try_from(data.len()).unwrap_or(u32::MAX) / block;
        Ok((data, blocks))
    }
}

/// Part of the file, and less when it is cut.
fn piece(file: &[u8], place: u32, size: u32) -> &[u8] {
    let start = usize::try_from(place).unwrap_or(usize::MAX).min(file.len());
    let end = start.saturating_add(usize::try_from(size).unwrap_or(usize::MAX)).min(file.len());
    &file[start..end]
}

/// The streams of a file, or `None` when it is not a video.
pub fn read(file: &[u8]) -> Option<Vec<Stream>> {
    let (avi, inside) = riff::find(file, 0, u32::MAX, Wanted::Riff(name(b"AVI ")))?;
    let end = avi.data.saturating_add(avi.size);
    let (headers, mut place) = riff::find(file, inside, end, Wanted::List(name(b"hdrl")))?;
    let mut streams = Vec::new();
    while let Some((list, start)) = riff::find(file, place, headers.end(), Wanted::List(name(b"strl"))) {
        let part = |wanted| {
            riff::find(file, start, list.end(), Wanted::Named(name(wanted)))
                .map(|(chunk, _)| piece(file, chunk.data, chunk.size).to_vec())
        };
        streams.push(Stream { header: part(b"strh")?, format: part(b"strf")?, pieces: Vec::new() });
        place = list.end();
    }
    let (movie, start) = riff::find(file, headers.end(), end, Wanted::List(name(b"movi")))?;
    add_pieces(file, start, movie.end(), &mut streams);
    Some(streams)
}

/// The pieces are named by the number of their stream, in two digits, and then by their kind, such as `00dc`. Some
/// files group them in `rec` lists.
fn add_pieces(file: &[u8], from: u32, end: u32, streams: &mut [Stream]) {
    let mut place = from;
    while let Some((chunk, inside)) = riff::find(file, place, end, Wanted::Any) {
        if chunk.id == riff::LIST {
            add_pieces(file, inside, chunk.end(), streams);
        } else {
            let [tens, units, ..] = chunk.id.to_le_bytes();
            let number = (tens.is_ascii_digit() && units.is_ascii_digit())
                .then(|| usize::from(tens - b'0') * 10 + usize::from(units - b'0'));
            if let Some(stream) = number.and_then(|number| streams.get_mut(number))
                // An empty frame repeats the one before it.
                && (chunk.size > 0 || stream.kind() == VIDEO)
            {
                stream.pieces.push((chunk.data, chunk.size));
            }
        }
        place = chunk.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut all = id.to_vec();
        all.extend(u32::try_from(data.len()).unwrap().to_le_bytes());
        all.extend(data);
        if data.len() % 2 == 1 {
            all.push(0);
        }
        all
    }

    fn list(kind: &[u8; 4], inside: &[Vec<u8>]) -> Vec<u8> {
        let mut data = kind.to_vec();
        data.extend(inside.concat());
        chunk(b"LIST", &data)
    }

    /// A video of 2 frames, and sound of 2 bytes in a block, in 3 pieces of which one is in a `rec` list.
    pub fn video() -> Vec<u8> {
        let mut picture = b"vidsCRAM".to_vec();
        picture.resize(56, 0);
        let mut sound = b"auds".to_vec();
        sound.resize(56, 0);
        let wave = [1, 0, 1, 0, 0x22, 0x56, 0, 0, 0x44, 0xAC, 0, 0, 2, 0, 16, 0];
        let headers = list(
            b"hdrl",
            &[
                chunk(b"avih", &[0; 56]),
                list(b"strl", &[chunk(b"strh", &picture), chunk(b"strf", &[7; 40])]),
                list(b"strl", &[chunk(b"strh", &sound), chunk(b"strf", &wave)]),
            ],
        );
        let movie = list(
            b"movi",
            &[
                chunk(b"00dc", b"one"),
                chunk(b"01wb", b"abcd"),
                list(b"rec ", &[chunk(b"00dc", b"frame two"), chunk(b"01wb", b"ef")]),
                chunk(b"01wb", b""),
                chunk(b"00dc", b""),
            ],
        );
        let mut avi = b"AVI ".to_vec();
        avi.extend([headers, movie, chunk(b"idx1", &[0; 16])].concat());
        chunk(b"RIFF", &avi)
    }

    #[test]
    fn frames_and_sound_are_found() {
        let file = video();
        let streams = read(&file).expect("a video");
        let [picture, sound] = &streams[..] else { panic!("two streams") };
        assert_eq!((picture.kind(), sound.kind()), (VIDEO, AUDIO));
        assert_eq!((picture.format.len(), picture.length(), sound.length()), (40, 3, 3));
        assert_eq!(picture.read(&file, 1, 1, 100), Ok((b"frame two".to_vec(), 1)));
        assert_eq!(picture.read(&file, 1, 1, 8), Err(ReadError::TooSmall(9)));
        assert_eq!(picture.read(&file, 2, 1, 100), Ok((Vec::new(), 1)), "the same frame again");
        assert_eq!(picture.read(&file, 3, 1, 100), Err(ReadError::NoData));
        assert_eq!(sound.read(&file, 1, 2, 100), Ok((b"cdef".to_vec(), 2)), "across pieces");
        assert_eq!(sound.read(&file, 0, 3, 5), Ok((b"abcd".to_vec(), 2)), "whole blocks only");
        assert_eq!(sound.read(&file, 3, 1, 100), Err(ReadError::NoData));
        assert!(read(b"RIFF\x04\0\0\0WAVE").is_none());
    }

    #[test]
    fn damaged_videos_never_panic() {
        let file = video();
        for end in 0..file.len() {
            if let Some(streams) = read(&file[..end]) {
                for stream in &streams {
                    let _ = stream.read(&file[..end], 0, 5, 1000);
                }
            }
        }
    }
}
