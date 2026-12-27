// COPIED FROM WINTUX LAYER: crates/core/src/midi.rs, version 0.4.1 (commit ed1b769), 2026-12-25.
// Only the `crate::` paths were changed. Do not edit it here: when this layer becomes a part of WinTux Layer, this file is
// deleted and the original is used in its place.

//! Standard MIDI files: the notes and changes of all their tracks, in one list, at their times.

/// Why a file cannot be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Damaged;

/// What a channel is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    NoteOn {
        channel: u8,
        key: u8,
        velocity: u8,
    },
    NoteOff {
        channel: u8,
        key: u8,
    },
    Controller {
        channel: u8,
        number: u8,
        value: u8,
    },
    Program {
        channel: u8,
        program: u8,
    },
    /// From 0 to 16383, with 8192 in the middle.
    PitchBend {
        channel: u8,
        value: u16,
    },
}

impl Event {
    /// The event of a message to a channel, if it is one that is played.
    #[must_use]
    pub fn of(status: u8, first: u8, second: u8) -> Option<Self> {
        let channel = status & 0x0F;
        let (first, second) = (first & 0x7F, second & 0x7F);
        match status & 0xF0 {
            0x80 => Some(Self::NoteOff { channel, key: first }),
            0x90 if second == 0 => Some(Self::NoteOff { channel, key: first }),
            0x90 => Some(Self::NoteOn { channel, key: first, velocity: second }),
            0xB0 => Some(Self::Controller { channel, number: first, value: second }),
            0xC0 => Some(Self::Program { channel, program: first }),
            0xE0 => Some(Self::PitchBend { channel, value: u16::from(first) | u16::from(second) << 7 }),
            _ => None,
        }
    }
}

/// An event and its time, in microseconds from the start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timed {
    pub at: u64,
    pub event: Event,
}

/// The events of a file, in order, and the time at its end, in microseconds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Song {
    pub events: Vec<Timed>,
    pub length: u64,
}

/// The usual tempo: half a second for each beat.
const USUAL_TEMPO: u64 = 500_000;
const TEMPO: u8 = 0x51;

/// An event of a track, before the times of all of them are known: its tick, the track and its order in it.
struct Raw {
    tick: u64,
    order: (usize, usize),
    what: What,
}

enum What {
    Event(Event),
    /// Microseconds for each beat, from here on.
    Tempo(u64),
    End,
}

impl Song {
    pub fn read(data: &[u8]) -> Result<Self, Damaged> {
        let (division, tracks) = header(data).ok_or(Damaged)?;
        let mut raw = Vec::new();
        let mut at = 14;
        for track in 0..tracks {
            let (id, size) = chunk(data, at).ok_or(Damaged)?;
            let body = data.get(at + 8..at + 8 + size).ok_or(Damaged)?;
            at += 8 + size;
            if &id == b"MTrk" {
                read_track(body, track, &mut raw).ok_or(Damaged)?;
            }
        }
        raw.sort_by_key(|event| (event.tick, event.order));
        Ok(timed(&raw, division))
    }
}

/// The ticks of a beat, or of a second, and how many tracks there are.
fn header(data: &[u8]) -> Option<(Division, usize)> {
    let (id, size) = chunk(data, 0)?;
    if &id != b"MThd" || size < 6 {
        return None;
    }
    let tracks = usize::from(u16::from_be_bytes([*data.get(10)?, *data.get(11)?]));
    let division = u16::from_be_bytes([*data.get(12)?, *data.get(13)?]);
    let division = if division & 0x8000 == 0 {
        Division::Beat(u64::from(division.max(1)))
    } else {
        let [frames, ticks] = division.to_be_bytes();
        let frames = u64::from(frames.cast_signed().unsigned_abs());
        Division::Second((frames * u64::from(ticks)).max(1))
    };
    Some((division, tracks))
}

#[derive(Clone, Copy)]
enum Division {
    Beat(u64),
    Second(u64),
}

fn chunk(data: &[u8], at: usize) -> Option<([u8; 4], usize)> {
    let id = *data.get(at..)?.first_chunk::<4>()?;
    let size = u32::from_be_bytes(*data.get(at + 4..)?.first_chunk::<4>()?);
    Some((id, usize::try_from(size).ok()?))
}

/// A number written in groups of seven bits, the highest first.
fn number(data: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for _ in 0..4 {
        let byte = *data.get(*at)?;
        *at += 1;
        value = (value << 7) | u64::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

fn read_track(data: &[u8], track: usize, to: &mut Vec<Raw>) -> Option<()> {
    let mut at = 0;
    let mut tick = 0u64;
    let mut running = None;
    let mut order = 0;
    let mut push = |tick, what| {
        to.push(Raw { tick, order: (track, order), what });
        order += 1;
    };
    while at < data.len() {
        tick = tick.saturating_add(number(data, &mut at)?);
        let mut status = *data.get(at)?;
        if status & 0x80 == 0 {
            status = running?;
        } else {
            at += 1;
        }
        match status {
            0xFF => {
                let kind = *data.get(at)?;
                at += 1;
                let size = usize::try_from(number(data, &mut at)?).ok()?;
                let body = data.get(at..at + size)?;
                at += size;
                match kind {
                    TEMPO if size == 3 => {
                        push(tick, What::Tempo(u64::from(u32::from_be_bytes([0, body[0], body[1], body[2]]))))
                    }
                    0x2F => {
                        push(tick, What::End);
                        return Some(());
                    }
                    _ => {}
                }
            }
            0xF0 | 0xF7 => {
                let size = usize::try_from(number(data, &mut at)?).ok()?;
                at = at.checked_add(size)?;
            }
            0x80..=0xEF => {
                running = Some(status);
                let first = *data.get(at)? & 0x7F;
                let takes_two = !matches!(status & 0xF0, 0xC0 | 0xD0);
                let second = if takes_two { *data.get(at + 1)? & 0x7F } else { 0 };
                at += 1 + usize::from(takes_two);
                if let Some(event) = Event::of(status, first, second) {
                    push(tick, What::Event(event));
                }
            }
            // Other messages of the system have no length in files; nothing more of the track can be read.
            _ => return Some(()),
        }
    }
    Some(())
}

/// Gives each event its time, following the changes of tempo.
fn timed(raw: &[Raw], division: Division) -> Song {
    let mut tempo = USUAL_TEMPO;
    let (mut last_tick, mut microseconds, mut rest) = (0u64, 0u64, 0u64);
    let mut events = Vec::new();
    for event in raw {
        let ticks = event.tick - last_tick;
        last_tick = event.tick;
        // Microseconds of these ticks, with what was left over from the last division.
        let (per_tick, ticks_per) = match division {
            Division::Beat(ticks) => (tempo, ticks),
            Division::Second(ticks) => (1_000_000, ticks),
        };
        let whole = u128::from(ticks) * u128::from(per_tick) + u128::from(rest);
        microseconds = microseconds.saturating_add(u64::try_from(whole / u128::from(ticks_per)).unwrap_or(u64::MAX));
        rest = u64::try_from(whole % u128::from(ticks_per)).unwrap_or(0);
        match event.what {
            What::Event(happens) => events.push(Timed { at: microseconds, event: happens }),
            What::Tempo(new) => tempo = new.max(1),
            What::End => {}
        }
    }
    Song { events, length: microseconds }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music::random::for_each_seed;

    /// A file of format 1: a track of tempo, and one of notes with running status.
    fn file() -> Vec<u8> {
        let tempo = [
            0x00, 0xFF, 0x51, 0x03, 0x0F, 0x42, 0x40, 0x60, 0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20, 0x00, 0xFF, 0x2F, 0x00,
        ];
        let notes = [
            0x00, 0xC1, 0x05, // the instrument
            0x00, 0x91, 0x3C, 0x64, // a note
            0x60, 0x3C, 0x00, // its end, with running status and a velocity of zero
            0x60, 0xF0, 0x02, 0x01, 0xF7, // a message of the system
            0x00, 0xE1, 0x00, 0x40, // the middle of the pitch bend
            0x00, 0xFF, 0x2F, 0x00,
        ];
        let mut data = b"MThd\0\0\0\x06\0\x01\0\x02\0\x60".to_vec();
        for track in [&tempo[..], &notes[..]] {
            data.extend(b"MTrk");
            data.extend(u32::try_from(track.len()).expect("small").to_be_bytes());
            data.extend(track);
        }
        data
    }

    #[test]
    fn events_of_all_tracks_get_their_times() {
        let song = Song::read(&file()).expect("song");
        let at = |at, event| Timed { at, event };
        // A second for each beat at first, and half of it after a beat.
        assert_eq!(
            song.events,
            [
                at(0, Event::Program { channel: 1, program: 5 }),
                at(0, Event::NoteOn { channel: 1, key: 60, velocity: 100 }),
                at(1_000_000, Event::NoteOff { channel: 1, key: 60 }),
                at(1_500_000, Event::PitchBend { channel: 1, value: 8192 }),
            ]
        );
        assert_eq!(song.length, 1_500_000);
    }

    #[test]
    fn damaged_files_never_panic() {
        let file = file();
        let length = u32::try_from(file.len()).expect("small");
        for_each_seed(500, |random| {
            let mut data = file.clone();
            for _ in 0..3 {
                let place = random.below(length) as usize;
                data[place] = random.byte();
            }
            let _ = Song::read(&data[..random.below(length + 1) as usize]);
        });
        assert_eq!(Song::read(b"MThd"), Err(Damaged));
    }
}
