// COPIED FROM WINTUX LAYER: crates/core/src/synth.rs, version 0.4.1 (commit ed1b769), 2026-12-25.
// Only the `crate::` paths were changed. Do not edit it here: when this layer becomes a part of WinTux Layer, this file is
// deleted and the original is used in its place.

//! A synthesizer of General MIDI that plays the samples of a SoundFont bank, and a player of MIDI songs on it.

use std::sync::Arc;

use super::{CHANNELS, RATE};
use crate::music::midi::{Event, Song};
use crate::music::soundfont::{Bank, Region};

/// The samples of a bank, which are read when a note needs them.
pub trait Samples {
    fn get(&mut self, sample: usize) -> Option<Arc<[i16]>>;
}

/// The channel of drums, the tenth one, which plays the bank 128.
const DRUMS: u8 = 9;
const DRUM_BANK: u16 = 128;
/// The most notes that sound together: the oldest one is cut for a new one.
const MOST_VOICES: usize = 64;
/// How loud everything is: many notes add up.
const MASTER: f32 = 0.3;
/// A note that is this quiet, in decibels, has ended.
const SILENT: f32 = 96.0;

#[derive(Clone, Copy, Debug)]
struct Channel {
    program: u8,
    bank: u16,
    volume: u8,
    expression: u8,
    pan: u8,
    bend: u16,
    /// Semitones of the whole pitch bend.
    bend_range: u8,
    is_held: bool,
    /// The parameter that the data entry changes, from controllers 101 and 100.
    parameter: (u8, u8),
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            program: 0,
            bank: 0,
            volume: 100,
            expression: 127,
            pan: 64,
            bend: 8192,
            bend_range: 2,
            is_held: false,
            parameter: (127, 127),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Delay,
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
    Done,
}

struct Voice {
    channel: u8,
    key: u8,
    region: Region,
    data: Arc<[i16]>,
    /// The place in the sample, and how far it goes for each frame, at the pitch without the bend.
    position: f64,
    step: f64,
    /// The loudness of the note, without the envelope, and its pan as two gains.
    gain: f32,
    stage: Stage,
    /// Frames in the stage.
    time: u32,
    /// The envelope, as an amount from 0 to 1 in the attack and in decibels below the top after it.
    amount: f32,
    decibels: f32,
    is_held: bool,
}

fn seconds(timecents: i32) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "timecents are small")]
    let timecents = timecents.clamp(-12000, 8000) as f32;
    2f32.powf(timecents / 1200.0)
}

fn frames(timecents: i32) -> u32 {
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "the seconds are positive and small")]
    let frames = (seconds(timecents) * RATE as f32) as u32;
    frames
}

#[expect(clippy::cast_precision_loss, reason = "the values are small")]
fn float(value: i32) -> f32 {
    value as f32
}

/// A part of a whole, which is at least one.
#[expect(clippy::cast_precision_loss, reason = "frames of envelopes are few")]
fn ratio(part: u32, whole: u32) -> f32 {
    part as f32 / whole.max(1) as f32
}

impl Voice {
    /// The gain of the envelope now, and moves it one frame.
    fn envelope(&mut self) -> f32 {
        let [delay, attack, hold, decay, sustain, release] = self.region.envelope;
        let sustain = float(sustain.clamp(0, 1440)) / 10.0;
        self.time += 1;
        let ended = |time: u32, timecents: i32| time >= frames(timecents);
        match self.stage {
            Stage::Delay if ended(self.time, delay) => (self.stage, self.time) = (Stage::Attack, 0),
            Stage::Attack => {
                self.amount = ratio(self.time, frames(attack)).min(1.0);
                if self.amount >= 1.0 {
                    (self.stage, self.time) = (Stage::Hold, 0);
                }
            }
            Stage::Hold if ended(self.time, hold) => (self.stage, self.time) = (Stage::Decay, 0),
            Stage::Decay => {
                self.decibels += 100.0 * ratio(1, frames(decay));
                if self.decibels >= sustain {
                    self.decibels = sustain;
                    self.stage = Stage::Sustain;
                }
            }
            Stage::Release => {
                self.decibels += 100.0 * ratio(1, frames(release));
                if self.decibels >= SILENT {
                    self.stage = Stage::Done;
                }
            }
            _ => {}
        }
        if self.stage == Stage::Sustain && sustain >= SILENT {
            self.stage = Stage::Done;
        }
        match self.stage {
            Stage::Delay | Stage::Done => 0.0,
            Stage::Attack => self.amount,
            _ => decibels(self.decibels) * self.amount,
        }
    }

    fn release(&mut self) {
        if !matches!(self.stage, Stage::Release | Stage::Done) {
            // The release starts from where the attack is.
            if self.stage == Stage::Attack || self.stage == Stage::Delay {
                self.decibels = -20.0 * self.amount.max(1e-5).log10();
                self.amount = 1.0;
            }
            (self.stage, self.time) = (Stage::Release, 0);
        }
    }
}

/// The gain of a loudness below the top, in decibels.
fn decibels(below: f32) -> f32 {
    10f32.powf(-below / 20.0)
}

/// The gain of a value of 0 to 127 of a controller, which is heard as the square of it.
fn controller(value: u8) -> f32 {
    let value = f32::from(value) / 127.0;
    value * value
}

pub struct Synth {
    bank: Arc<Bank>,
    channels: [Channel; 16],
    voices: Vec<Voice>,
}

impl Synth {
    #[must_use]
    pub fn new(bank: Arc<Bank>) -> Self {
        Self { bank, channels: [Channel::default(); 16], voices: Vec::new() }
    }

    /// Every note is let go, as if its key went up, and fades away.
    pub fn release_all(&mut self) {
        for voice in &mut self.voices {
            voice.release();
        }
    }

    /// Every note stops at once, and the channels come back to how they start.
    pub fn reset(&mut self) {
        self.voices.clear();
        self.channels = [Channel::default(); 16];
    }

    pub fn handle(&mut self, event: Event, samples: &mut impl Samples) {
        match event {
            Event::NoteOn { channel, key, velocity } => self.start(channel, key, velocity, samples),
            Event::NoteOff { channel, key } => {
                let is_held = self.channel(channel).is_held;
                for voice in self.voices.iter_mut().filter(|voice| voice.channel == channel && voice.key == key) {
                    if is_held {
                        voice.is_held = true;
                    } else {
                        voice.release();
                    }
                }
            }
            Event::Program { channel, program } => self.channel(channel).program = program,
            Event::PitchBend { channel, value } => self.channel(channel).bend = value,
            Event::Controller { channel, number, value } => self.control(channel, number, value),
        }
    }

    fn channel(&mut self, channel: u8) -> &mut Channel {
        &mut self.channels[usize::from(channel & 0x0F)]
    }

    fn control(&mut self, number_of: u8, number: u8, value: u8) {
        let channel = self.channel(number_of);
        match number {
            0 => channel.bank = u16::from(value),
            6 if channel.parameter == (0, 0) => channel.bend_range = value.min(24),
            7 => channel.volume = value,
            10 => channel.pan = value,
            11 => channel.expression = value,
            64 => {
                channel.is_held = value >= 64;
                if !channel.is_held {
                    for voice in self.voices.iter_mut().filter(|voice| voice.channel == number_of && voice.is_held) {
                        voice.is_held = false;
                        voice.release();
                    }
                }
            }
            100 => channel.parameter.1 = value,
            101 => channel.parameter.0 = value,
            120 => self.voices.retain(|voice| voice.channel != number_of),
            121 => {
                *channel = Channel { program: channel.program, bank: channel.bank, ..Channel::default() };
            }
            123 => self.voices.iter_mut().filter(|voice| voice.channel == number_of).for_each(Voice::release),
            _ => {}
        }
    }

    fn start(&mut self, channel_number: u8, key: u8, velocity: u8, samples: &mut impl Samples) {
        let channel = self.channels[usize::from(channel_number & 0x0F)];
        let bank = if channel_number == DRUMS { DRUM_BANK } else { channel.bank };
        for region in self.bank.regions(bank, channel.program, key, velocity) {
            if region.exclusive != 0 {
                self.voices
                    .retain(|voice| !(voice.channel == channel_number && voice.region.exclusive == region.exclusive));
            }
            let Some(data) = samples.get(region.sample) else { continue };
            if self.voices.len() >= MOST_VOICES {
                let quietest = self.voices.iter().position(|voice| voice.stage == Stage::Release).unwrap_or(0);
                self.voices.remove(quietest);
            }
            let played = i32::from(region.key.unwrap_or(key));
            let cents = (played - region.root) * region.scale + region.tune;
            let step = 2f64.powf(f64::from(cents) / 1200.0) * f64::from(region.rate) / f64::from(RATE);
            let velocity = region.velocity.unwrap_or(velocity);
            // Attenuations of banks are made for synthesizers that apply less of them.
            let gain = controller(velocity) * decibels(float(region.attenuation) * 0.04);
            self.voices.push(Voice {
                channel: channel_number,
                key,
                region,
                data,
                position: f64::from(region.start),
                step,
                gain,
                stage: Stage::Delay,
                time: 0,
                amount: 0.0,
                decibels: 0.0,
                is_held: false,
            });
        }
    }

    /// Adds the next frames of all the notes to `to`.
    pub fn render(&mut self, to: &mut [[f32; CHANNELS]]) {
        let channels = self.channels;
        for voice in &mut self.voices {
            let channel = channels[usize::from(voice.channel & 0x0F)];
            let bend = f64::from(i32::from(channel.bend) - 8192) / 8192.0 * f64::from(channel.bend_range);
            let step = voice.step * 2f64.powf(bend / 12.0);
            let pan = (float(voice.region.pan) / 500.0 + (f32::from(channel.pan) - 64.0) / 64.0).clamp(-1.0, 1.0);
            let angle = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
            let loudness = voice.gain * controller(channel.volume) * controller(channel.expression) * MASTER;
            let sides = [angle.cos() * loudness, angle.sin() * loudness];
            let region = voice.region;
            let (loop_start, loop_end) = (f64::from(region.loop_start), f64::from(region.loop_end));
            let loops = region.loops && loop_end > loop_start;
            for frame in to.iter_mut() {
                let gain = voice.envelope();
                if voice.stage == Stage::Done {
                    break;
                }
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "the place is positive and inside"
                )]
                let whole = voice.position as usize;
                let Some(&first) = voice.data.get(whole) else {
                    voice.stage = Stage::Done;
                    break;
                };
                let second = voice.data.get(whole + 1).copied().unwrap_or(first);
                #[expect(clippy::cast_possible_truncation, reason = "a part of one sample")]
                let part = voice.position.fract() as f32;
                let value = (f32::from(first) + (f32::from(second) - f32::from(first)) * part) * gain;
                frame[0] += value * sides[0];
                frame[1] += value * sides[1];
                voice.position += step;
                if loops && voice.position >= loop_end {
                    voice.position -= loop_end - loop_start;
                } else if voice.position >= f64::from(region.end) {
                    voice.stage = Stage::Done;
                    break;
                }
            }
        }
        self.voices.retain(|voice| voice.stage != Stage::Done);
    }

    /// How many notes sound.
    #[must_use]
    pub fn voices(&self) -> usize {
        self.voices.len()
    }
}

/// Plays a song on a synthesizer, from a place, frame by frame.
pub struct Player {
    pub song: Arc<Song>,
    /// The next event, and the frame where the song is.
    next: usize,
    frame: u64,
    /// The frame where it stops.
    until: u64,
}

/// The frame of a time in microseconds.
#[must_use]
pub fn frame_of(microseconds: u64) -> u64 {
    u64::try_from(u128::from(microseconds) * u128::from(RATE) / 1_000_000).unwrap_or(u64::MAX)
}

/// The time in microseconds of a frame.
#[must_use]
pub fn time_of(frame: u64) -> u64 {
    u64::try_from(u128::from(frame) * 1_000_000 / u128::from(RATE)).unwrap_or(u64::MAX)
}

impl Player {
    /// Plays from one time to another, in microseconds: the notes before the start are not heard, but their
    /// instruments and controllers are set.
    pub fn new(song: Arc<Song>, from: u64, until: u64, synth: &mut Synth, samples: &mut impl Samples) -> Self {
        synth.reset();
        let next = song.events.partition_point(|timed| timed.at < from);
        for timed in &song.events[..next] {
            if !matches!(timed.event, Event::NoteOn { .. } | Event::NoteOff { .. }) {
                synth.handle(timed.event, samples);
            }
        }
        Self { until: frame_of(until.min(song.length)), song, next, frame: frame_of(from) }
    }

    /// The time where the song is, in microseconds.
    #[must_use]
    pub fn time(&self) -> u64 {
        time_of(self.frame)
    }

    /// Adds the next frames of the song to `to`. Returns whether it goes on after them.
    pub fn play(&mut self, synth: &mut Synth, samples: &mut impl Samples, to: &mut [[f32; CHANNELS]]) -> bool {
        let mut done = 0;
        while done < to.len() {
            while let Some(timed) = self.song.events.get(self.next).filter(|timed| frame_of(timed.at) <= self.frame) {
                synth.handle(timed.event, samples);
                self.next += 1;
            }
            let next_event = self.song.events.get(self.next).map_or(u64::MAX, |timed| frame_of(timed.at));
            let wanted = u64::try_from(to.len() - done).unwrap_or(u64::MAX);
            let count = wanted.min(next_event - self.frame).min(self.until.saturating_sub(self.frame)).max(1);
            let count = usize::try_from(count).unwrap_or(1).min(to.len() - done);
            synth.render(&mut to[done..done + count]);
            done += count;
            self.frame += count as u64;
            if self.frame >= self.until {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::music::midi::Timed;
    use crate::music::soundfont::tests::{bank, read};

    /// The samples of the bank of the tests.
    pub struct Square(Arc<[i16]>);

    impl Samples for Square {
        fn get(&mut self, sample: usize) -> Option<Arc<[i16]>> {
            (sample == 0).then(|| Arc::clone(&self.0))
        }
    }

    pub fn square() -> Square {
        Square((0..146).map(|index| if index % 20 < 10 { 8000 } else { -8000 }).collect())
    }

    fn song() -> Arc<Song> {
        let at = |at, event| Timed { at, event };
        Arc::new(Song {
            events: vec![
                at(0, Event::Controller { channel: 0, number: 7, value: 127 }),
                at(0, Event::NoteOn { channel: 0, key: 69, velocity: 127 }),
                at(100_000, Event::NoteOff { channel: 0, key: 69 }),
            ],
            length: 200_000,
        })
    }

    #[test]
    fn notes_sound_on_the_left_while_they_are_down() {
        let mut synth = Synth::new(Arc::new(read(&bank())));
        let mut samples = square();
        let mut player = Player::new(song(), 0, u64::MAX, &mut synth, &mut samples);
        let mut out = vec![[0.0; CHANNELS]; 4410];
        assert!(player.play(&mut synth, &mut samples, &mut out));
        // The pan of the instrument puts it all on the left, and the loop keeps it going. The zone of high keys takes
        // 2.4 decibels away: 8000 × 0.3 × 0.76.
        let loudest = out.iter().map(|frame| frame[0].abs()).fold(0.0, f32::max);
        assert!((1800.0..1840.0).contains(&loudest) && out.iter().all(|frame| frame[1].abs() < 1.0), "{loudest}");
        assert!(out[4000..].iter().any(|frame| frame[0].abs() > 1000.0));
        assert_eq!(synth.voices(), 1);
        // After the end of the note and its release, nothing; the song ends at its length.
        let mut rest = vec![[0.0; CHANNELS]; 8820];
        assert!(!player.play(&mut synth, &mut samples, &mut rest));
        assert_eq!(synth.voices(), 0);
        assert_eq!(player.time(), 200_000);
        assert!(rest[5000..].iter().all(|frame| frame[0] == 0.0));
    }

    #[test]
    fn the_pitch_follows_the_key_and_the_bend() {
        let mut synth = Synth::new(Arc::new(read(&bank())));
        let mut samples = square();
        let crossings = |synth: &mut Synth| {
            let mut out = vec![[0.0; CHANNELS]; 4410];
            synth.render(&mut out);
            out.windows(2).filter(|pair| (pair[0][0] > 0.0) != (pair[1][0] > 0.0)).count()
        };
        synth.handle(Event::NoteOn { channel: 0, key: 69, velocity: 127 }, &mut samples);
        let usual = crossings(&mut synth);
        synth.reset();
        synth.handle(Event::NoteOn { channel: 0, key: 81, velocity: 127 }, &mut samples);
        let octave = crossings(&mut synth);
        synth.reset();
        synth.handle(Event::PitchBend { channel: 0, value: 16383 }, &mut samples);
        synth.handle(Event::NoteOn { channel: 0, key: 69, velocity: 127 }, &mut samples);
        let bent = crossings(&mut synth);
        // A square of 20 samples at 44000 is 2200 Hz: 440 crossings in a tenth of a second.
        assert!((435..=445).contains(&usual), "{usual}");
        assert!((860..=890).contains(&octave), "{octave}");
        // Two semitones up.
        assert!((485..=500).contains(&bent), "{bent}");
    }
}
