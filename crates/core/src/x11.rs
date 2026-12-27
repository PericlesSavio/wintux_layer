//! The messages of the X Window System that a window with pictures needs, without sending them.
//!
//! Numbers from `Xproto.h` and, for the RENDER extension, `renderproto.h`. Everything is little-endian: the client
//! chooses the order of the bytes, and only the images follow the server.

use crate::bytes::{OutOfBounds, slice, u16_at, u32_at};
use crate::input::{self, Written};
use crate::pixels::Picture;

/// A message to the server. `words` is everything after its first four bytes.
#[must_use]
pub fn request(code: u8, detail: u8, words: &[u32]) -> Vec<u8> {
    let mut message = vec![code, detail, 0, 0];
    message.extend(words.iter().flat_map(|word| word.to_le_bytes()));
    finish(message)
}

/// Completes the last word and writes the size, which is counted in words.
#[must_use]
pub fn finish(mut message: Vec<u8>) -> Vec<u8> {
    message.resize(message.len().next_multiple_of(4), 0);
    let size = u16::try_from(message.len() / 4).unwrap_or(0);
    message[2..4].copy_from_slice(&size.to_le_bytes());
    message
}

/// Two numbers of 16 bits in one word.
#[must_use]
pub fn pair(first: u32, second: u32) -> u32 {
    first & 0xFFFF | second << 16
}

/// The password that proves who we are, from the contents of the file `.Xauthority`. Each record has the kind of
/// address, the address, the number of the display, the name of the method and its data, with big-endian sizes.
#[must_use]
pub fn find_password(file: &[u8], display: &str, host: &str) -> Option<Vec<u8>> {
    const LOCAL: u16 = 256;
    const ANY: u16 = 0xFFFF;
    let mut position = 0;
    let number = |at: usize| Some(u16::from_be_bytes(*file.get(at..)?.first_chunk()?));
    loop {
        let kind = number(position)?;
        position += 2;
        let mut texts: [&[u8]; 4] = [&[]; 4];
        for text in &mut texts {
            let size = usize::from(number(position)?);
            *text = file.get(position + 2..position + 2 + size)?;
            position += 2 + size;
        }
        let [address, number, method, data] = texts;
        let is_here = kind == ANY || kind == LOCAL && address == host.as_bytes();
        let is_display = number.is_empty() || number == display.as_bytes();
        if is_here && is_display && method == METHOD {
            return Some(data.to_vec());
        }
    }
}

const METHOD: &[u8] = b"MIT-MAGIC-COOKIE-1";

/// The first message of all.
#[must_use]
pub fn hello(password: Option<&[u8]>) -> Vec<u8> {
    const LITTLE_ENDIAN: u8 = b'l';
    const VERSION: u8 = 11;
    let (method, password) = password.map_or((&[][..], &[][..]), |password| (METHOD, password));
    let size = |text: &[u8]| u16::try_from(text.len()).unwrap_or(0).to_le_bytes();
    let mut message = vec![LITTLE_ENDIAN, 0, VERSION, 0, 0, 0];
    message.extend(size(method));
    message.extend(size(password));
    message.extend([0, 0]);
    for text in [method, password] {
        message.extend(text);
        message.resize(message.len().next_multiple_of(4), 0);
    }
    message
}

/// What the server says about itself when it accepts us.
#[derive(Debug, PartialEq, Eq)]
pub struct Server {
    /// Our objects are numbered from here.
    pub first_id: u32,
    pub root: u32,
    pub depth: u8,
    /// The size of the screen, or of all of them together.
    pub screen: (u32, u32),
    /// Largest message, in bytes.
    pub max_request: usize,
}

impl Server {
    /// Reads the answer after its first eight bytes.
    pub fn read(answer: &[u8]) -> Result<Self, OutOfBounds> {
        const FORMAT_SIZE: u32 = 8;
        let byte_at = |offset| slice(answer, offset, 1).map(|byte| byte[0]);
        let vendor = u32::from(u16_at(answer, 16)?).next_multiple_of(4);
        let screen = 32 + vendor + u32::from(byte_at(21)?) * FORMAT_SIZE;
        Ok(Self {
            first_id: u32_at(answer, 4)?,
            root: u32_at(answer, screen)?,
            depth: byte_at(screen + 38)?,
            screen: (u16_at(answer, screen + 20)?.into(), u16_at(answer, screen + 22)?.into()),
            max_request: usize::from(u16_at(answer, 18)?) * 4,
        })
    }
}

/// The number that RENDER gives to the format of our pictures, with 24 bits as `0x00RRGGBB`, from its answer.
#[must_use]
pub fn find_format(answer: &[u8]) -> Option<u32> {
    const SIZE: usize = 28;
    const DIRECT: u8 = 1;
    let count = u32_at(answer, 8).ok()? as usize;
    // Shift and mask of red, green, blue and alpha.
    let wanted = [16, 0xFF, 8, 0xFF, 0, 0xFF, 0, 0];
    let formats = answer.get(32..)?.as_chunks::<SIZE>().0.iter().take(count);
    let is_it = |format: &&[u8; SIZE]| {
        format[4..6] == [DIRECT, 24]
            && (8..).step_by(2).zip(wanted).all(|(offset, value)| u16_at(&format[..], offset) == Ok(value))
    };
    formats.into_iter().find(is_it).and_then(|format| u32_at(&format[..], 0).ok())
}

/// The messages that put a picture in a drawable, in pieces that the server accepts.
pub fn put_picture(picture: &Picture, to: u32, context: u32, max_request: usize) -> impl Iterator<Item = Vec<u8>> {
    const PUT_IMAGE: u8 = 72;
    const WHOLE_PIXELS: u8 = 2;
    const DEPTH: u32 = 24;
    const HEADER: usize = 24;
    let width = picture.width.max(1) as usize;
    let rows = (max_request.saturating_sub(HEADER) / (width * 4)).max(1);
    let mut y = 0;
    picture.colors.chunks(width * rows).map(move |piece| {
        let height = u32::try_from(piece.len() / width).unwrap_or(0);
        let mut words = vec![to, context, pair(picture.width, height), pair(0, y), DEPTH << 8];
        words.extend(piece);
        y += height;
        request(PUT_IMAGE, WHOLE_PIXELS, &words)
    })
}

/// What each key writes alone and with Shift, from the answer about the keyboard, which starts at the key 8.
/// Only the characters of Latin-1, whose numbers are the same.
#[must_use]
pub fn characters(answer: &[u8]) -> Vec<Written> {
    let size = usize::from(answer.get(1).copied().unwrap_or(0)).max(1);
    let symbols = answer.get(32..).unwrap_or_default().chunks_exact(size * 4);
    symbols
        .map(|symbols| {
            let character =
                |at| u32_at(symbols, at).ok().and_then(|symbol| input::accent(symbol).or(u8::try_from(symbol).ok()));
            let alone = character(0).filter(|&character| character != 0);
            let with_shift = if size > 1 { character(4).filter(|&character| character != 0) } else { None };
            input::written(alone, with_shift)
        })
        .collect()
}

/// Takes away the releases of a key that is only being repeated: the same key is pressed again at the same moment.
#[must_use]
pub fn without_repeated_releases(events: &[[u8; 32]]) -> Vec<[u8; 32]> {
    let is_repetition = |event: &[u8; 32], next: Option<&[u8; 32]>| {
        let same = |next: &[u8; 32]| next[0] == KEY_PRESS && next[1] == event[1] && next[4..8] == event[4..8];
        event[0] == KEY_RELEASE && next.is_some_and(same)
    };
    let nexts = events.iter().skip(1).map(Some).chain([None]);
    events.iter().zip(nexts).filter(|(event, next)| !is_repetition(event, *next)).map(|(event, _)| *event).collect()
}

pub const KEY_PRESS: u8 = 2;
pub const KEY_RELEASE: u8 = 3;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_counts_its_words() {
        assert_eq!(request(8, 1, &[0x0102_0304]), [8, 1, 2, 0, 4, 3, 2, 1]);
        assert_eq!(finish(vec![9, 0, 0, 0, 7]), [9, 0, 2, 0, 7, 0, 0, 0]);
        assert_eq!(pair(1, 2), 0x0002_0001);
    }

    fn record(kind: u16, texts: [&[u8]; 4]) -> Vec<u8> {
        let mut record = kind.to_be_bytes().to_vec();
        for text in texts {
            record.extend(u16::try_from(text.len()).unwrap().to_be_bytes());
            record.extend(text);
        }
        record
    }

    #[test]
    fn password_is_the_one_of_this_display() {
        let file = [
            record(256, [b"other", b"0", METHOD, b"1"]),
            record(256, [b"here", b"5", METHOD, b"2"]),
            record(256, [b"here", b"0", b"OTHER", b"3"]),
            record(256, [b"here", b"0", METHOD, b"4"]),
            record(0xFFFF, [b"", b"", METHOD, b"5"]),
        ]
        .concat();
        assert_eq!(find_password(&file, "0", "here"), Some(b"4".to_vec()));
        assert_eq!(find_password(&file, "9", "here"), Some(b"5".to_vec()));
        assert_eq!(find_password(&file[..file.len() - 1], "9", "here"), None);
        assert_eq!(hello(Some(b"abcde")).len(), 12 + 20 + 8);
    }

    #[test]
    fn picture_is_sent_in_pieces_that_fit() {
        let picture = Picture { width: 2, height: 5, colors: (0..10).collect() };
        let pieces: Vec<_> = put_picture(&picture, 1, 2, 24 + 16).collect();
        assert_eq!(pieces.iter().map(Vec::len).collect::<Vec<_>>(), [40, 40, 32]);
        // The last piece has one row, the fifth one.
        assert_eq!(pieces[2][12..24], [2, 0, 1, 0, 0, 0, 4, 0, 0, 24, 0, 0]);
        assert_eq!(pieces[2][24..], [8, 0, 0, 0, 9, 0, 0, 0]);
    }

    #[test]
    fn keys_have_characters_and_repeat_without_releases() {
        let mut answer = vec![0; 32];
        answer[1] = 2;
        for symbol in [0x61_u32, 0x41, 0xFF1B, 0] {
            answer.extend(symbol.to_le_bytes());
        }
        assert_eq!(characters(&answer), [[Some(b'a'), Some(b'A')], [None, None]]);
        answer[36..40].fill(0);
        assert_eq!(characters(&answer)[0], [Some(b'a'), Some(b'A')]);
        let event = |kind: u8, key: u8, time: u8| {
            let mut event = [0; 32];
            (event[0], event[1], event[4]) = (kind, key, time);
            event
        };
        let events = [event(3, 9, 1), event(2, 9, 1), event(3, 9, 2), event(2, 9, 3), event(3, 8, 3)];
        assert_eq!(without_repeated_releases(&events), events[1..]);
    }

    #[test]
    fn short_answers_are_errors() {
        assert!(Server::read(&[0; 20]).is_err());
        assert_eq!(find_format(&[0; 40]), None);
    }
}
