//! The MIDI streams of Windows: a song that the game sends in parts while it plays. Each part is a list of
//! events, each with the ticks to wait before it.

use std::collections::VecDeque;

use crate::midi::Event;
use crate::sound::{CHANNELS, RATE};
use crate::synth::{Samples, Synth};

/// Kinds of events, in the high byte of their word.
const SHORT: u32 = 0x00;
const TEMPO: u32 = 0x01;
/// An event with parameters after it, whose size is in the other bytes.
const LONG: u32 = 0x8000_0000;
/// The game wants to know when the event is played.
const CALLBACK: u32 = 0x4000_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    /// A message to a channel: its status and up to two values, from the lowest byte.
    Short(u32),
    /// Microseconds for each beat, from here on.
    Tempo(u32),
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Item {
    delta: u32,
    what: What,
    /// Where the event starts in its part.
    offset: u32,
    calls_back: bool,
}

/// The events of a part: three words each, and the parameters of long ones. What a damaged end holds is left out.
fn items(data: &[u8]) -> Vec<Item> {
    let word = |at: usize| Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?));
    let mut items = Vec::new();
    let mut at = 0usize;
    while let (Some(delta), Some(event)) = (word(at), word(at.saturating_add(8))) {
        // The high byte also holds the flags.
        let what = match event >> 24 & 0x3F {
            _ if event & LONG != 0 => What::Nothing,
            SHORT => What::Short(event & 0xFF_FFFF),
            TEMPO => What::Tempo(event & 0xFF_FFFF),
            _ => What::Nothing,
        };
        let offset = u32::try_from(at).unwrap_or(u32::MAX);
        items.push(Item { delta, what, offset, calls_back: event & CALLBACK != 0 });
        at = at.saturating_add(12);
        if event & LONG != 0 {
            let size = usize::try_from(event & 0xFF_FFFF).unwrap_or(usize::MAX);
            at = at.saturating_add(size.div_ceil(4).saturating_mul(4));
        }
    }
    items
}

/// What the game is told while the stream plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    /// A part was played to its end, or taken back.
    Done(u32),
    /// An event that asked for it was played: its part and where it is in it.
    Reached { part: u32, offset: u32 },
}

struct Part {
    id: u32,
    items: Vec<Item>,
    next: usize,
}

pub struct Stream {
    parts: VecDeque<Part>,
    /// Ticks for each beat.
    pub division: u32,
    /// Microseconds for each beat.
    pub tempo: u32,
    pub is_paused: bool,
    /// The status of the last message, which the next ones may leave out.
    running: Option<u8>,
    /// What is left to wait before the next event, in parts of a frame: a frame is division × 1 000 000.
    left: Option<u128>,
    /// The ticks of the events played, and the frames since the start.
    ticks: u64,
    frames: u64,
}

impl Default for Stream {
    /// The usual values of Windows: 96 ticks and half a second for each beat, and paused until the game starts it.
    fn default() -> Self {
        Self {
            parts: VecDeque::new(),
            division: 96,
            tempo: 500_000,
            is_paused: true,
            running: None,
            left: None,
            ticks: 0,
            frames: 0,
        }
    }
}

impl Stream {
    /// Adds a part, to be played after the others.
    pub fn add(&mut self, id: u32, data: &[u8]) {
        self.parts.push_back(Part { id, items: items(data), next: 0 });
    }

    /// The event of a message, which may leave out its status if it is the one of the message before.
    pub fn message(&mut self, message: u32) -> Option<Event> {
        let [status, first, second, _] = message.to_le_bytes();
        let (status, first, second) =
            if status & 0x80 == 0 { (self.running?, status, first) } else { (status, first, second) };
        // Messages of the system end the running status.
        self.running = (status < 0xF0).then_some(status);
        Event::of(status, first, second)
    }

    /// Takes back every part, and goes back to the start, paused.
    pub fn stop(&mut self) -> Vec<Told> {
        self.is_paused = true;
        (self.left, self.ticks, self.frames) = (None, 0, 0);
        self.parts.drain(..).map(|part| Told::Done(part.id)).collect()
    }

    /// The ticks played since the start.
    #[must_use]
    pub fn ticks(&self) -> u64 {
        let waiting = self.parts.front().and_then(|part| part.items.get(part.next));
        let passed = match (self.left, waiting) {
            (Some(left), Some(item)) => {
                let tick = u128::from(self.tempo.max(1)) * u128::from(RATE);
                u64::from(item.delta).saturating_sub(u64::try_from(left.div_ceil(tick)).unwrap_or(u64::MAX))
            }
            _ => 0,
        };
        self.ticks + passed
    }

    /// The frames played since the start.
    #[must_use]
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Adds the next frames of the stream to `to`, and says what the game is to be told.
    pub fn play(
        &mut self,
        synth: &mut Synth,
        samples: &mut impl Samples,
        to: &mut [[f32; CHANNELS]],
        told: &mut Vec<Told>,
    ) {
        let frame = u128::from(self.division.max(1)) * 1_000_000;
        let mut done = 0;
        while done < to.len() {
            let mut count = to.len() - done;
            if !self.is_paused {
                if let Some(wait) = self.due(synth, samples, frame, told) {
                    count = count.min(wait);
                }
                self.frames += count as u64;
                if let Some(left) = &mut self.left {
                    *left = left.saturating_sub(frame * count as u128);
                }
            }
            synth.render(&mut to[done..done + count]);
            done += count;
        }
    }

    /// Plays the events whose time has come, and returns the frames until the next one, if there is one.
    fn due(
        &mut self,
        synth: &mut Synth,
        samples: &mut impl Samples,
        frame: u128,
        told: &mut Vec<Told>,
    ) -> Option<usize> {
        loop {
            let part = self.parts.front_mut()?;
            let Some(&item) = part.items.get(part.next) else {
                told.push(Told::Done(part.id));
                self.parts.pop_front();
                continue;
            };
            let left = *self.left.get_or_insert(u128::from(item.delta) * u128::from(self.tempo) * u128::from(RATE));
            if left >= frame {
                return Some(usize::try_from(left / frame).unwrap_or(usize::MAX));
            }
            (self.left, part.next) = (None, part.next + 1);
            self.ticks += u64::from(item.delta);
            if item.calls_back {
                told.push(Told::Reached { part: part.id, offset: item.offset });
            }
            match item.what {
                What::Short(message) => {
                    if let Some(event) = self.message(message) {
                        synth.handle(event, samples);
                    }
                }
                What::Tempo(tempo) => self.tempo = tempo,
                What::Nothing => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::random::for_each_seed;
    use crate::soundfont::tests::{bank, read};
    use crate::synth::tests::square;

    fn event(delta: u32, event: u32) -> Vec<u8> {
        [delta, 0, event].iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    #[test]
    fn parts_play_at_their_ticks_and_are_given_back() {
        let mut synth = Synth::new(Arc::new(read(&bank())));
        let mut samples = square();
        let mut stream = Stream { division: 10, ..Stream::default() };
        // The note, a tempo twice as fast after one beat, a long event that is passed over, and the end of the note.
        let mut first = event(0, 0x7F_4590);
        first.extend(event(10, 0x0100_0000 | 250_000));
        first.extend(event(0, LONG | 5));
        first.extend([1, 2, 3, 4, 5, 0, 0, 0]);
        let second = [event(10, CALLBACK | 0x45), event(0, 0x0200_0000)].concat();
        stream.add(1, &first);
        stream.add(2, &second);
        let mut told = Vec::new();
        let mut out = vec![[0.0; CHANNELS]; 4410];
        stream.play(&mut synth, &mut samples, &mut out, &mut told);
        assert!(out.iter().all(|frame| frame[0] == 0.0) && told.is_empty(), "paused");

        stream.is_paused = false;
        stream.play(&mut synth, &mut samples, &mut out, &mut told);
        assert!(out[100][0] != 0.0);
        assert_eq!((stream.ticks(), stream.frames(), synth.voices()), (2, 4410, 1));
        // The beat of half a second, then one of a quarter, ends the note by running status.
        let mut out = vec![[0.0; CHANNELS]; 22_050 + 11_025 - 4410 - 1];
        stream.play(&mut synth, &mut samples, &mut out, &mut told);
        assert_eq!((told.as_slice(), stream.ticks(), synth.voices()), (&[Told::Done(1)][..], 19, 1));
        let mut out = vec![[0.0; CHANNELS]; 2];
        stream.play(&mut synth, &mut samples, &mut out, &mut told);
        assert_eq!(told, [Told::Done(1), Told::Reached { part: 2, offset: 0 }, Told::Done(2)]);
        assert_eq!((stream.ticks(), stream.tempo), (20, 250_000));
        // The note was let go: it fades in less than a tenth of a second.
        let mut out = vec![[0.0; CHANNELS]; 4410];
        stream.play(&mut synth, &mut samples, &mut out, &mut told);
        assert_eq!(synth.voices(), 0);

        stream.add(3, &first);
        stream.play(&mut synth, &mut samples, &mut out, &mut told);
        assert_eq!(stream.stop(), [Told::Done(3)]);
        assert!(stream.is_paused && stream.ticks() == 0 && stream.frames() == 0);
    }

    #[test]
    fn messages_keep_their_status() {
        let mut stream = Stream::default();
        assert_eq!(stream.message(0x45), None);
        assert_eq!(stream.message(0x40_4591), Some(Event::NoteOn { channel: 1, key: 0x45, velocity: 0x40 }));
        assert_eq!(stream.message(0x48), Some(Event::NoteOff { channel: 1, key: 0x48 }));
        assert_eq!(stream.message(0xF8), None);
        assert_eq!(stream.message(0x45), None);
    }

    #[test]
    fn damaged_parts_never_panic() {
        for_each_seed(300, |random| {
            let data: Vec<u8> = (0..random.below(80)).map(|_| random.byte()).collect();
            let mut stream =
                Stream { is_paused: false, tempo: random.below(1000), division: random.below(3), ..Stream::default() };
            stream.add(1, &data);
            let mut synth = Synth::new(Arc::new(read(&bank())));
            let (mut out, mut told) = (vec![[0.0; CHANNELS]; 100], Vec::new());
            stream.play(&mut synth, &mut square(), &mut out, &mut told);
            let _ = stream.ticks();
        });
    }
}
