//! The files of pieces (chunks) of Windows, such as `.wav`: each piece is a name of four letters, its size and its
//! data; `RIFF` and `LIST` pieces have a kind of four letters and then pieces inside.

use crate::bytes::u32_at;

/// A piece as `MMCKINFO` describes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Chunk {
    pub id: u32,
    pub size: u32,
    /// The kind of a `RIFF` or `LIST` piece, and zero for the others.
    pub kind: u32,
    /// Where its data starts, after its name and its size.
    pub data: u32,
}

impl Chunk {
    /// Where the next piece starts: pieces of an odd size are followed by one more byte.
    #[must_use]
    pub fn end(&self) -> u32 {
        self.data.saturating_add(self.size).saturating_add(self.size & 1)
    }
}

pub const RIFF: u32 = u32::from_le_bytes(*b"RIFF");
pub const LIST: u32 = u32::from_le_bytes(*b"LIST");

/// What is looked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    Any,
    /// A piece with this name.
    Named(u32),
    /// A `RIFF` piece of this kind.
    Riff(u32),
    /// A `LIST` piece of this kind.
    List(u32),
}

/// Looks for a piece from `from` up to `end`. Returns it and where reading goes on: after the kind of a `RIFF` or
/// `LIST` piece, or at the start of the data of any other.
#[must_use]
pub fn find(data: &[u8], from: u32, end: u32, wanted: Wanted) -> Option<(Chunk, u32)> {
    let end = end.min(u32::try_from(data.len()).unwrap_or(u32::MAX));
    let mut place = from;
    while place.checked_add(8)? <= end {
        let id = u32_at(data, place).ok()?;
        let size = u32_at(data, place + 4).ok()?;
        let is_container = id == RIFF || id == LIST;
        let kind = if is_container { u32_at(data, place + 8).unwrap_or(0) } else { 0 };
        let chunk = Chunk { id, size, kind, data: place + 8 };
        let is_it = match wanted {
            Wanted::Any => true,
            Wanted::Named(name) => id == name,
            Wanted::Riff(wanted) => id == RIFF && kind == wanted,
            Wanted::List(wanted) => id == LIST && kind == wanted,
        };
        if is_it {
            return Some((chunk, chunk.data + if is_container { 4 } else { 0 }));
        }
        place = chunk.end();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &[u8; 4]) -> u32 {
        u32::from_le_bytes(*text)
    }

    #[test]
    fn pieces_are_found_inside_their_parent() {
        let mut wave = b"RIFF\x1F\0\0\0WAVEfmt \x03\0\0\0abc\0data\x04\0\0\0wxyzjunk".to_vec();
        wave.extend(b"\0\0\0\0");
        let (riff, inside) = find(&wave, 0, u32::MAX, Wanted::Riff(name(b"WAVE"))).expect("riff");
        assert_eq!((riff, inside), (Chunk { id: RIFF, size: 0x1F, kind: name(b"WAVE"), data: 8 }, 12));
        let (data, start) = find(&wave, inside, riff.data + riff.size, Wanted::Named(name(b"data"))).expect("data");
        assert_eq!((data.size, start, &wave[start as usize..data.end() as usize]), (4, 32, &b"wxyz"[..]));
        let (format, _) = find(&wave, inside, riff.end(), Wanted::Any).expect("first");
        assert_eq!((format.id, format.end()), (name(b"fmt "), 24));
        assert_eq!(find(&wave, inside, riff.data + riff.size, Wanted::Named(name(b"junk"))), None);
        assert_eq!(find(&wave, 0, u32::MAX, Wanted::List(name(b"WAVE"))), None);
    }
}
