//! SOUND.DRV: the notes of the PC speaker.

use super::api::{Call, Impl};
use crate::host::audio;
use std::sync::Mutex;

const RATE: u32 = 22050;
/// Out of the ones that WavMix has.
const CHANNEL: u32 = 100;

/// A sound of some seconds with a frequency in Hz (0 = silence).
type Note = (f64, f64);

/// Notes waiting for StartSound.
static NOTES: Mutex<Vec<Note>> = Mutex::new(Vec::new());

/// How SetVoiceNote plays: quarter notes in a minute, part of the time that a note sounds, and semitones to add.
struct Accent {
    tempo: u16,
    sounds: f64,
    pitch: i16,
}

static ACCENT: Mutex<Accent> = Mutex::new(Accent { tempo: 120, sounds: 7.0 / 8.0, pitch: 0 });

/// The notes as a square wave, 8 bits.
fn render(notes: &[Note]) -> Vec<u8> {
    const LONGEST: usize = RATE as usize * 60;
    let mut pcm = Vec::new();
    for &(frequency, seconds) in notes {
        let step = frequency / RATE as f64;
        let n = ((seconds * RATE as f64) as usize).min(LONGEST.saturating_sub(pcm.len()));
        pcm.extend((0..n).map(|i| match (step * i as f64).fract() {
            _ if step == 0.0 => 128,
            half if half < 0.5 => 152,
            _ => 104,
        }));
    }
    pcm
}

/// A musical note and the silence after it. `value`: 1 to 84, from the C of 65 Hz (0 = only silence). `length`: 4 is a
/// quarter note. Each dot adds half of the length.
fn note(accent: &Accent, value: u16, length: u16, dots: u16) -> [Note; 2] {
    const LOWEST: f64 = 65.406;
    let whole = 240.0 / accent.tempo.clamp(32, 255) as f64;
    let seconds = whole / length.clamp(1, 64) as f64 * 1.5f64.powi(dots.min(4) as i32);
    if value == 0 {
        return [(0.0, seconds), (0.0, 0.0)];
    }
    let semitones = value as i32 - 1 + accent.pitch as i32;
    let frequency = LOWEST * 2f64.powf(semitones as f64 / 12.0);
    [(frequency, seconds * accent.sounds), (0.0, seconds * (1.0 - accent.sounds))]
}

/// SetVoiceNote(voice, value, length, dots)
fn set_voice_note(c: &mut Call) -> u32 {
    let new = note(&ACCENT.lock().unwrap(), c.w(1), c.w(2), c.w(3));
    NOTES.lock().unwrap().extend(new);
    0
}

/// SetVoiceAccent(voice, tempo, volume, mode, pitch): the mode is normal, legato or staccato.
fn set_voice_accent(c: &mut Call) -> u32 {
    let sounds = match c.w(3) {
        1 => 1.0,
        2 => 3.0 / 4.0,
        _ => 7.0 / 8.0,
    };
    *ACCENT.lock().unwrap() = Accent { tempo: c.w(1), sounds, pitch: c.s(4) };
    0
}

/// CountVoiceNotes: the ones that StartSound did not take yet.
fn count_voice_notes(_c: &mut Call) -> u32 {
    NOTES.lock().unwrap().iter().filter(|n| n.0 != 0.0).count() as u32
}

/// OpenSound: how many voices there are.
fn open_sound(_c: &mut Call) -> u32 {
    1
}

fn stop_sound(_c: &mut Call) -> u32 {
    NOTES.lock().unwrap().clear();
    audio::stop_channel(CHANNEL);
    0
}

/// SetVoiceSound(voice, frequency in 1/65536 Hz, length in clock ticks, 18.2 to the second): adds a note.
fn set_voice_sound(c: &mut Call) -> u32 {
    NOTES.lock().unwrap().push((c.l(1) as f64 / 65536.0, c.w(2) as f64 / 18.2));
    0
}

fn start_sound(_c: &mut Call) -> u32 {
    let pcm = render(&std::mem::take(&mut *NOTES.lock().unwrap()));
    if !pcm.is_empty() {
        let mut format = vec![1, 0, 1, 0]; // PCM, one channel
        format.extend([RATE.to_le_bytes(), RATE.to_le_bytes()].concat());
        format.extend([1, 0, 8, 0]);
        audio::play_channel(audio::pcm_to_wav(&format, &pcm), CHANNEL, Some(0));
    }
    0
}

fn zero(_c: &mut Call) -> u32 {
    0
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "SOUND", name: "ORD1", sig: "", f: open_sound },
    Impl { module: "SOUND", name: "ORD2", sig: "", f: stop_sound }, // CloseSound
    Impl { module: "SOUND", name: "ORD3", sig: "ww", f: zero },     // SetVoiceQueueSize: it has no limit
    Impl { module: "SOUND", name: "ORD4", sig: "wwww", f: set_voice_note },
    Impl { module: "SOUND", name: "ORD5", sig: "wwwww", f: set_voice_accent },
    Impl { module: "SOUND", name: "ORD13", sig: "w", f: count_voice_notes },
    Impl { module: "SOUND", name: "ORD8", sig: "wlw", f: set_voice_sound },
    Impl { module: "SOUND", name: "ORD9", sig: "", f: start_sound },
    Impl { module: "SOUND", name: "ORD10", sig: "", f: stop_sound },
    Impl { module: "SOUND", name: "ORD11", sig: "w", f: zero }, // WaitSoundState: does not wait
    Impl { module: "SOUND", name: "ORD12", sig: "", f: zero },  // SyncAllVoices: there is only one
    Impl { module: "SOUND", name: "ORD15", sig: "", f: zero },  // GetThresholdStatus
    Impl { module: "SOUND", name: "ORD16", sig: "ww", f: zero }, // SetVoiceThreshold
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_have_their_length_and_frequency() {
        let pcm = render(&[(440.0, 5.0), (0.0, 0.989)]); // 5 seconds and a pause
        assert_eq!(pcm.len(), 110_250 + 21_807);
        let rises = pcm[..110_250].windows(2).filter(|w| w[0] < w[1]).count();
        assert!((2198..=2200).contains(&rises), "{rises}");
        assert!(pcm[110_250..].iter().all(|v| *v == 128));
    }

    #[test]
    fn musical_notes_follow_the_tempo() {
        let accent = Accent { tempo: 120, sounds: 0.5, pitch: 0 };
        let [(a, sounds), (_, rest)] = note(&accent, 34, 4, 0);
        assert!((a - 440.0).abs() < 0.1, "{a}");
        assert_eq!((sounds, rest), (0.25, 0.25));
        assert_eq!(note(&accent, 0, 2, 1)[0], (0.0, 1.5));
    }
}
