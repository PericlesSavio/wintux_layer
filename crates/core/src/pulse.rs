//! The messages of the sound server of Linux: PulseAudio, or PipeWire in its place.
//!
//! Every message is a header of five numbers and a body. In the ones that are not sound, the body is a list of
//! values, each one after a letter that says its kind. Numbers have the highest byte first.

use crate::bytes::{OutOfBounds, slice};
use crate::sound::RATE;

/// The version of the protocol that we speak. The server also speaks the old ones.
const VERSION: u32 = 13;
pub const HEADER_SIZE: usize = 20;
/// The size of the proof that we are the user of the server.
pub const COOKIE_SIZE: usize = 256;
/// Bodies of the server larger than this mean that something is wrong.
const MAX_BODY: usize = 0x10_0000;
const NONE: u32 = u32::MAX;
/// How much sound waits in the server: less would fail when the computer is busy, and more would be heard late.
const BUFFERED: u32 = RATE * 4 / 20;
const REQUEST_AT_LEAST: u32 = RATE * 4 / 100;

const ERROR: u32 = 0;
const REPLY: u32 = 2;
const CREATE_PLAYBACK_STREAM: u32 = 3;
const AUTH: u32 = 8;
const SET_CLIENT_NAME: u32 = 9;
const REQUEST: u32 = 61;

struct Body(Vec<u8>);

impl Body {
    /// Starts a request. The answer comes with the same `tag`.
    fn new(command: u32, tag: u32) -> Self {
        let mut body = Self(Vec::new());
        body.number(command);
        body.number(tag);
        body
    }

    fn number(&mut self, value: u32) {
        self.0.push(b'L');
        self.0.extend(value.to_be_bytes());
    }

    fn text(&mut self, text: &str) {
        self.0.push(b't');
        self.0.extend(text.as_bytes());
        self.0.push(0);
    }

    fn bytes(&mut self, bytes: &[u8]) {
        self.0.push(b'x');
        self.0.extend(size_of(bytes).to_be_bytes());
        self.0.extend(bytes);
    }

    fn flags(&mut self, flags: &[bool]) {
        self.0.extend(flags.iter().map(|&flag| if flag { b'1' } else { b'0' }));
    }

    fn properties(&mut self, properties: &[(&str, &str)]) {
        self.0.push(b'P');
        for (name, value) in properties {
            let value = [value.as_bytes(), &[0]].concat();
            self.text(name);
            self.number(size_of(&value));
            self.bytes(&value);
        }
        self.0.push(b'N');
    }

    fn finish(self) -> Vec<u8> {
        packet(NONE, &self.0)
    }
}

fn size_of(bytes: &[u8]) -> u32 {
    u32::try_from(bytes.len()).expect("our messages are small")
}

fn packet(channel: u32, body: &[u8]) -> Vec<u8> {
    let header = [size_of(body), channel, 0, 0, 0];
    header.iter().flat_map(|number| number.to_be_bytes()).chain(body.iter().copied()).collect()
}

/// The first message.
#[must_use]
pub fn authenticate(tag: u32, cookie: &[u8; COOKIE_SIZE]) -> Vec<u8> {
    let mut body = Body::new(AUTH, tag);
    body.number(VERSION);
    body.bytes(cookie);
    body.finish()
}

/// How the user will see us in the volume control. With the number of the process, the desktop finds our window and lets
/// the user mute it there.
#[must_use]
pub fn set_name(tag: u32, name: &str, process: u32) -> Vec<u8> {
    let mut body = Body::new(SET_CLIENT_NAME, tag);
    let process = process.to_string();
    body.properties(&[
        ("application.name", name),
        ("media.role", "game"),
        ("application.process.id", &process),
        ("application.process.binary", "wintux"),
    ]);
    body.finish()
}

/// Asks for a place to send sound, with the format of `sound::to_bytes`.
#[must_use]
pub fn create_stream(tag: u32, name: &str) -> Vec<u8> {
    const SIGNED_16_BITS: u8 = 3;
    const LEFT: u8 = 1;
    const RIGHT: u8 = 2;
    const FULL_VOLUME: u32 = 0x1_0000;
    let mut body = Body::new(CREATE_PLAYBACK_STREAM, tag);
    body.0.extend([b'a', SIGNED_16_BITS, 2]);
    body.0.extend(RATE.to_be_bytes());
    body.0.extend([b'm', 2, LEFT, RIGHT]);
    // The output that the user chose.
    body.number(NONE);
    body.0.push(b'N');
    // The most that it keeps, whether it starts stopped, how much it keeps, how much it waits for before it starts and
    // the least that it asks for. The last number would join it to another one.
    body.number(NONE);
    body.flags(&[false]);
    for number in [BUFFERED, 0, REQUEST_AT_LEAST, 0] {
        body.number(number);
    }
    body.0.extend([b'v', 2]);
    body.0.extend([FULL_VOLUME.to_be_bytes(); 2].as_flattened());
    // Seven ways of not following the output, whether it starts silent and whether the delay is the one we asked for.
    body.flags(&[false, false, false, false, false, false, false, false, true]);
    body.properties(&[("media.name", name)]);
    body.finish()
}

#[must_use]
pub fn sound(channel: u32, data: &[u8]) -> Vec<u8> {
    packet(channel, data)
}

/// What the server says.
#[derive(Debug, PartialEq, Eq)]
pub enum Message {
    /// The numbers at the start of an answer.
    Answer {
        tag: u32,
        numbers: Vec<u32>,
    },
    Refused {
        tag: u32,
        reason: u32,
    },
    /// The server has space for this many bytes of sound.
    Wants(u32),
    Other,
}

fn big_u32(bytes: &[u8], offset: u32) -> Result<u32, OutOfBounds> {
    let bytes = slice(bytes, offset, 4)?;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// Takes the first message out of what was received. `None` when it did not arrive whole yet.
pub fn take(received: &mut Vec<u8>) -> Result<Option<Message>, OutOfBounds> {
    if received.len() < HEADER_SIZE {
        return Ok(None);
    }
    let size = big_u32(received, 0)? as usize;
    if size > MAX_BODY {
        return Err(OutOfBounds { offset: 0, size: big_u32(received, 0)? });
    }
    let end = HEADER_SIZE + size;
    if received.len() < end {
        return Ok(None);
    }
    let message = read(big_u32(received, 4)?, &received[HEADER_SIZE..end]);
    received.drain(..end);
    Ok(Some(message))
}

fn read(channel: u32, body: &[u8]) -> Message {
    // Only the numbers at the start matter, and the first two are the command and the tag.
    let numbers: Vec<u32> = body
        .as_chunks::<5>()
        .0
        .iter()
        .map_while(|value| match value {
            [b'L', number @ ..] => Some(u32::from_be_bytes(*number)),
            _ => None,
        })
        .collect();
    match numbers[..] {
        _ if channel != NONE => Message::Other,
        [REPLY, tag, ref numbers @ ..] => Message::Answer { tag, numbers: numbers.to_vec() },
        [ERROR, tag, reason, ..] => Message::Refused { tag, reason },
        [REQUEST, _, _, size, ..] => Message::Wants(size),
        _ => Message::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(numbers: &[u32]) -> Vec<u8> {
        let mut body = Body(Vec::new());
        numbers.iter().for_each(|&number| body.number(number));
        body.finish()
    }

    #[test]
    fn values_have_their_letters() {
        let name = set_name(7, "a", 5);
        let size = u32::try_from(name.len() - HEADER_SIZE).unwrap().to_be_bytes();
        assert_eq!(name[..HEADER_SIZE], [&size, &[0xFF; 4][..], &[0; 12]].concat());
        let process = b"tapplication.process.id\0L\0\0\0\x02x\0\0\0\x025\0";
        assert!(name.windows(process.len()).any(|part| part == process));
        assert_eq!(name[HEADER_SIZE..HEADER_SIZE + 11], *b"L\0\0\0\x09L\0\0\0\x07P");
        assert_eq!(name[HEADER_SIZE + 11..HEADER_SIZE + 41], *b"tapplication.name\0L\0\0\0\x02x\0\0\0\x02a\0");
        assert_eq!(name.last(), Some(&b'N'));
        assert_eq!(sound(3, &[9, 8]), [&[0, 0, 0, 2, 0, 0, 0, 3], &[0; 12][..], &[9, 8]].concat());
    }

    #[test]
    fn messages_are_taken_one_by_one_and_whole() {
        let mut stream = message(&[REPLY, 5, 1, 2, 3]);
        stream.extend(message(&[ERROR, 6, 1]));
        stream.extend(message(&[REQUEST, NONE, 0, 4096]));
        stream.extend(message(&[66]));
        stream.extend(sound(0, b"L\0\0\0\x02L\0\0\0\x05"));
        let mut received = Vec::new();
        let mut messages = Vec::new();
        for byte in stream {
            received.push(byte);
            messages.extend(take(&mut received).unwrap());
        }
        let expected = [
            Message::Answer { tag: 5, numbers: vec![1, 2, 3] },
            Message::Refused { tag: 6, reason: 1 },
            Message::Wants(4096),
            Message::Other,
            Message::Other,
        ];
        assert_eq!(messages, expected);
        assert!(received.is_empty());
    }

    #[test]
    fn impossible_size_is_refused() {
        assert!(take(&mut vec![0xFF; HEADER_SIZE]).is_err());
    }
}
