//! MIDI music, played with the instruments of a SoundFont bank of the system. Without a bank, programs are told that there
//! is no MIDI device.

use crate::multimedia::film::Sound;
use std::collections::BTreeMap;
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex, OnceLock};
use wintux_core::midi::{Event, Song};
pub use wintux_core::sound::{CHANNELS, RATE};
use wintux_core::soundfont::{self, Bank};
use wintux_core::synth::{Player, Samples, Synth};

/// How many times louder the music of these programs is than what the synthesizer makes.
const LOUDER: f32 = 5.0 / 3.0;

// ---- the bank -------------------------------------------------------------------------------
// As `sequencer.rs` of the `app` crate, with small changes.

/// The names that the systems give to a bank of General MIDI, in the folders of data: Fedora and Arch use
/// `soundfonts`, Debian and openSUSE `sounds/sf2`.
const BANKS: [&str; 5] = [
    "soundfonts/default.sf2",
    "soundfonts/FluidR3_GM.sf2",
    "sounds/sf2/default-GM.sf2",
    "sounds/sf2/FluidR3_GM.sf2",
    "sounds/sf2/TimGM6mb.sf2",
];

/// The bank of the user, in its folder of data, or else the one of the system, as FluidSynth looks for them.
fn bank_path() -> Option<PathBuf> {
    let variable = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let home = variable("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| variable("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    let system = variable("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let own = home.map(|home| home.join("soundfonts/default.sf2"));
    let shared = std::env::split_paths(&system).flat_map(|folder| BANKS.map(|name| folder.join(name)));
    own.into_iter().chain(shared).find(|path| path.is_file())
}

/// A bank, and its samples, read from its file when a note needs them: a whole one may have more than 100 MB.
struct Instruments {
    bank: Arc<Bank>,
    file: File,
    /// Where the samples start in the file.
    samples_at: u64,
    kept: BTreeMap<usize, Arc<[i16]>>,
}

impl Samples for Instruments {
    fn get(&mut self, sample: usize) -> Option<Arc<[i16]>> {
        if let Some(found) = self.kept.get(&sample) {
            return Some(Arc::clone(found));
        }
        let header = self.bank.samples.get(sample)?;
        let mut bytes = vec![0; header.end.checked_sub(header.start)? as usize * 2];
        self.file.read_exact_at(&mut bytes, self.samples_at + 2 * u64::from(header.start)).ok()?;
        let data: Arc<[i16]> = bytes.as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
        self.kept.insert(sample, Arc::clone(&data));
        Some(data)
    }
}

impl Instruments {
    fn open() -> Result<Self, String> {
        let path = bank_path().ok_or(
            "no SoundFont bank of General MIDI was found: install FluidR3 GM (the package fluid-soundfont-gm, or \
             soundfont-fluid in Arch), or put one in ~/.local/share/soundfonts/default.sf2",
        )?;
        let file = File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let read = |at: u64, size: usize| {
            let mut data = vec![0; size];
            file.read_exact_at(&mut data, at).ok().map(|()| data)
        };
        let damaged = || format!("{}: not a SoundFont bank that can be read", path.display());
        let layout = soundfont::layout(read).map_err(|_| damaged())?;
        let tables = read(layout.tables.0, layout.tables.1 as usize).ok_or_else(damaged)?;
        let bank = Arc::new(Bank::read(&tables).map_err(|_| damaged())?);
        Ok(Self { bank, file, samples_at: layout.samples.0, kept: BTreeMap::new() })
    }

    /// Reads the samples that a song plays, so that the sound does not wait for the disk.
    fn read_for(&mut self, song: &Song) {
        let (mut programs, mut banks) = ([0u8; 16], [0u16; 16]);
        for timed in &song.events {
            match timed.event {
                Event::Program { channel, program } => programs[channel as usize] = program,
                Event::Controller { channel, number: 0, value } => banks[channel as usize] = value.into(),
                Event::NoteOn { channel, key, velocity } => {
                    let bank = if channel == DRUMS { 128 } else { banks[channel as usize] };
                    for region in self.bank.regions(bank, programs[channel as usize], key, velocity) {
                        self.get(region.sample);
                    }
                }
                _ => {}
            }
        }
    }
}

/// The bank of the system, opened once.
fn instruments() -> Option<&'static Mutex<Instruments>> {
    static OPENED: OnceLock<Option<Mutex<Instruments>>> = OnceLock::new();
    let open =
        || Instruments::open().map(Mutex::new).map_err(|e| crate::cpu::journal::warn(&format!("no MIDI: {e}"))).ok();
    OPENED.get_or_init(open).as_ref()
}

/// Whether there is what to play MIDI with.
pub fn is_available() -> bool {
    instruments().is_some()
}

// ---- what is playing (written here) ---------------------------------------------------------

struct Playing {
    /// The notes that a program sends one by one.
    live: Option<Synth>,
    /// Of each side of what the program sends, from 0 to 1.
    volume: [f32; CHANNELS],
    /// The songs of files, by the number of who opened them.
    songs: BTreeMap<u16, (Synth, Player)>,
    disc: Option<Track>,
    /// The sound of the films, by their numbers.
    films: BTreeMap<u16, FilmSound>,
}

static PLAYING: Mutex<Playing> = Mutex::new(Playing {
    live: None,
    volume: [1.0; CHANNELS],
    songs: BTreeMap::new(),
    disc: None,
    films: BTreeMap::new(),
});

pub fn open_live() -> bool {
    let Some(instruments) = instruments() else { return false };
    let synth = Synth::new(Arc::clone(&instruments.lock().unwrap().bank));
    PLAYING.lock().unwrap().live = Some(synth);
    true
}

pub fn close_live() {
    PLAYING.lock().unwrap().live = None;
}

/// All the notes of the program are let go.
pub fn silence_live() {
    if let Some(live) = &mut PLAYING.lock().unwrap().live {
        live.release_all();
    }
}

pub fn set_live_volume(volume: [f32; CHANNELS]) {
    PLAYING.lock().unwrap().volume = volume;
}

/// Plays now the messages in some bytes, as they go through the cable: without the first byte, a message is of the same
/// kind as the one before it. The ones for a brand of synthesizer are jumped over.
pub fn send_live(bytes: &[u8]) {
    let Some(instruments) = instruments() else { return };
    let events = events_of(bytes);
    let mut playing = PLAYING.lock().unwrap();
    let Some(live) = &mut playing.live else { return };
    let mut instruments = instruments.lock().unwrap();
    events.into_iter().for_each(|event| live.handle(event, &mut *instruments));
}

fn events_of(bytes: &[u8]) -> Vec<Event> {
    let (mut events, mut status, mut at) = (Vec::new(), 0, 0);
    while let Some(&byte) = bytes.get(at) {
        if byte >= 0x80 {
            at += 1;
            if byte < 0xF8 {
                status = byte; // the others may come in the middle of a message
            }
            continue;
        }
        let size = match status & 0xF0 {
            0x80..=0xB0 | 0xE0 => 2,
            0xC0 | 0xD0 => 1,
            _ => {
                at += 1; // inside a message of a brand, or lost
                continue;
            }
        };
        let Some(data) = bytes.get(at..at + size) else { break };
        events.extend(Event::of(status, data[0], data.get(1).copied().unwrap_or(0)));
        at += size;
    }
    events
}

/// The channel of the drums.
const DRUMS: u8 = 9;

/// Reads a `.mid` file, or one inside a RIFF (`.rmi`).
pub fn read_song(file: &[u8]) -> Option<Song> {
    let start = if file.starts_with(b"RIFF") { file.windows(4).position(|w| w == b"MThd")? } else { 0 };
    let mut song = Song::read(&file[start..]).ok()?;
    keep_one_version(&mut song);
    Some(song)
}

/// Files made for the Windows of the time have the music twice: complete in the channels 1 to 10, and for small
/// synthesizers in 13 to 16, with the drums in the last one. Windows chose one of them for the sound card.
fn keep_one_version(song: &mut Song) {
    let used = song.events.iter().fold(0u16, |used, timed| match timed.event {
        Event::NoteOn { channel, .. } => used | 1 << channel,
        _ => used,
    });
    const SMALL: u16 = 0xF000;
    const LAST: u8 = 15;
    let has = |channel: u8| used & 1 << channel != 0;
    if !has(LAST) || used & 0x0C00 != 0 {
        return;
    }
    if used & !SMALL == 0 {
        song.events.iter_mut().map(|t| channel_of(&mut t.event)).filter(|c| **c == LAST).for_each(|c| *c = DRUMS);
    } else if has(DRUMS) && used & SMALL & !(1 << LAST) != 0 {
        song.events.retain_mut(|t| *channel_of(&mut t.event) < 12);
    }
}

fn channel_of(event: &mut Event) -> &mut u8 {
    match event {
        Event::NoteOn { channel, .. }
        | Event::NoteOff { channel, .. }
        | Event::Controller { channel, .. }
        | Event::Program { channel, .. }
        | Event::PitchBend { channel, .. } => channel,
    }
}

/// Plays a song from a time to another, in microseconds.
pub fn play_song(id: u16, song: &Arc<Song>, from: u64, until: u64) {
    let Some(instruments) = instruments() else { return };
    let mut instruments = instruments.lock().unwrap();
    instruments.read_for(song);
    let mut synth = Synth::new(Arc::clone(&instruments.bank));
    let player = Player::new(Arc::clone(song), from, until, &mut synth, &mut *instruments);
    drop(instruments); // the sound takes the two locks in the other order
    PLAYING.lock().unwrap().songs.insert(id, (synth, player));
}

pub fn stop_song(id: u16) {
    PLAYING.lock().unwrap().songs.remove(&id);
}

/// What to play of the image of a disc: some bytes of it, and then silence, also in bytes.
pub struct Part {
    pub bytes: std::ops::Range<u64>,
    pub silence: u64,
}

/// The music of a disc. Another thread reads it ahead, so that the sound does not wait for the disk.
struct Track {
    read: Receiver<Vec<u8>>,
    now: Vec<u8>,
    at: usize,
}

impl Track {
    /// Whether there is more to come.
    fn add(&mut self, to: &mut [[f32; CHANNELS]]) -> bool {
        for frame in to {
            if self.at + 4 > self.now.len() {
                match self.read.try_recv() {
                    Ok(next) => (self.now, self.at) = (next, 0),
                    Err(TryRecvError::Empty) => return true, // the disk is late
                    Err(TryRecvError::Disconnected) => return false,
                }
            }
            for (side, pair) in self.now[self.at..self.at + 4].as_chunks::<2>().0.iter().enumerate() {
                frame[side] += f32::from(i16::from_le_bytes(*pair));
            }
            self.at += 4;
        }
        true
    }
}

/// Plays parts of the image of a disc: samples of 16 bits, two sides, 44100 Hz.
pub fn play_disc(image: &Path, parts: Vec<Part>) {
    const PIECE: u64 = 44100 * 4 / 2; // half a second
    let file = match File::open(image) {
        Ok(file) => file,
        Err(e) => return crate::cpu::journal::warn(&format!("{}: {e}", image.display())),
    };
    let (send, read) = sync_channel(4);
    std::thread::spawn(move || {
        for part in parts {
            let mut at = part.bytes.start;
            while at < part.bytes.end {
                let mut piece = vec![0; (part.bytes.end - at).min(PIECE) as usize];
                let from = at;
                at += piece.len() as u64;
                // it also ends when nobody listens any more
                if file.read_exact_at(&mut piece, from).is_err() || send.send(piece).is_err() {
                    return;
                }
            }
            let mut silence = part.silence;
            while silence > 0 {
                let size = silence.min(PIECE);
                silence -= size;
                if send.send(vec![0; size as usize]).is_err() {
                    return;
                }
            }
        }
    });
    PLAYING.lock().unwrap().disc = Some(Track { read, now: Vec::new(), at: 0 });
}

pub fn stop_disc() {
    PLAYING.lock().unwrap().disc = None;
}

/// The sound of a film, between two moments of it.
struct FilmSound {
    sound: Arc<Sound>,
    at: f64,
    until: f64,
    volume: f32,
}

impl FilmSound {
    /// Whether there is more to come.
    fn add(&mut self, to: &mut [[f32; CHANNELS]]) -> bool {
        let Sound { channels, rate, samples } = &*self.sound;
        let step = f64::from(*rate) / f64::from(RATE);
        for frame in to {
            let (now, part) = (self.at as usize, self.at.fract() as f32);
            if self.at >= self.until || (now + 1) * channels > samples.len() {
                return false;
            }
            for (side, value) in frame.iter_mut().enumerate() {
                let of = |moment: usize| samples.get(moment * channels + side.min(channels - 1)).copied();
                let (here, next) = (f32::from(of(now).unwrap_or(0)), of(now + 1).map(f32::from));
                *value += (here + (next.unwrap_or(here) - here) * part) * self.volume;
            }
            self.at += step;
        }
        true
    }
}

/// Plays the sound of a film from a time to another, in milliseconds.
pub fn play_film(id: u16, sound: &Arc<Sound>, [from, until]: [u32; 2], volume: f32) {
    let moment = |time: u32| f64::from(time) * f64::from(sound.rate) / 1000.0;
    let playing = FilmSound { sound: Arc::clone(sound), at: moment(from), until: moment(until), volume };
    PLAYING.lock().unwrap().films.insert(id, playing);
}

pub fn set_film_volume(id: u16, volume: f32) {
    if let Some(film) = PLAYING.lock().unwrap().films.get_mut(&id) {
        film.volume = volume;
    }
}

pub fn stop_film(id: u16) {
    PLAYING.lock().unwrap().films.remove(&id);
}

/// Adds the next frames of all the music to `to`, with samples from -32768 to 32767. Called by the thread of the sound.
pub fn add(to: &mut [[f32; CHANNELS]]) {
    let mut playing = PLAYING.lock().unwrap();
    let Playing { live, volume, songs, disc, films } = &mut *playing;
    films.retain(|_, film| film.add(to));
    if disc.as_mut().is_some_and(|track| !track.add(to)) {
        *disc = None;
    }
    if live.is_none() && songs.is_empty() {
        return;
    }
    if let Some(live) = live {
        let mut own = vec![[0.0; CHANNELS]; to.len()];
        live.render(&mut own);
        for (to, own) in to.iter_mut().zip(own) {
            (0..CHANNELS).for_each(|side| to[side] += own[side] * volume[side] * LOUDER);
        }
    }
    if songs.is_empty() {
        return;
    }
    let Some(instruments) = instruments() else { return };
    let mut instruments = instruments.lock().unwrap();
    let mut own = vec![[0.0; CHANNELS]; to.len()];
    songs.retain(|_, (synth, player)| player.play(synth, &mut *instruments, &mut own));
    to.iter_mut().zip(own).for_each(|(to, own)| (0..CHANNELS).for_each(|side| to[side] += own[side] * LOUDER));
}

#[cfg(test)]
mod tests {
    use super::*;
    use wintux_core::midi::Timed;

    const ON: Event = Event::NoteOn { channel: 0, key: 60, velocity: 100 };

    #[test]
    fn messages_come_with_and_without_their_kind() {
        let bytes = [0x90, 60, 100, 60, 0, 0xF0, 0x41, 0x10, 0xF7, 0xC3, 5, 0x90, 60];
        let off = Event::NoteOff { channel: 0, key: 60 };
        assert_eq!(events_of(&bytes), [ON, off, Event::Program { channel: 3, program: 5 }]);
    }

    #[test]
    fn the_sound_of_a_film_changes_its_rate_and_ends() {
        let sound = Arc::new(Sound { channels: 1, rate: RATE / 2, samples: (0..100).map(|n| n * 10).collect() });
        let mut film = FilmSound { sound, at: 10.0, until: 12.0, volume: 0.5 };
        let mut to = [[1.0; CHANNELS]; 6];
        assert!(!film.add(&mut to));
        assert_eq!(
            to.map(|[left, right]| (left == right, left)),
            [51.0, 53.5, 56.0, 58.5, 1.0, 1.0].map(|v| (true, v))
        );
    }

    #[test]
    fn a_song_written_twice_is_played_once() {
        let song = |channels: &[u8]| {
            let on = |&channel| Timed { at: 0, event: Event::NoteOn { channel, key: 60, velocity: 100 } };
            let mut song = Song { events: channels.iter().map(on).collect(), length: 1 };
            keep_one_version(&mut song);
            let channel = |t: &Timed| if let Event::NoteOn { channel, .. } = t.event { channel } else { 99 };
            song.events.iter().map(channel).collect::<Vec<_>>()
        };
        assert_eq!(song(&[0, 9, 12, 15]), [0, 9]);
        assert_eq!(song(&[12, 15]), [12, 9]);
        assert_eq!(song(&[0, 9, 10, 12, 15]), [0, 9, 10, 12, 15]);
        assert_eq!(song(&[0, 15]), [0, 15]);
    }

    /// Plays a file with the bank of the system: `MIDI_FILE=x.mid cargo test --release -- --ignored a_real_song`.
    #[test]
    #[ignore = "needs a bank and a song"]
    fn a_real_song() {
        let file = std::fs::read(std::env::var("MIDI_FILE").unwrap()).unwrap();
        let song = Arc::new(read_song(&file).unwrap());
        play_song(1, &song, 0, u64::MAX);
        let (start, mut out) = (std::time::Instant::now(), vec![[0.0; CHANNELS]; 30 * RATE as usize]);
        out.chunks_mut(441).for_each(add);
        let loudest = out.iter().flatten().fold(0f32, |a, b| a.max(b.abs()));
        let sum: f64 = out.iter().map(|f| f64::from(f[0]).powi(2)).sum();
        let events = song.events.len();
        println!("{events} events, {} s, 30 s in {:?}", song.length / 1_000_000, start.elapsed());
        println!("loudest {loudest}, mean {}", (sum / out.len() as f64).sqrt());
        if let Ok(to) = std::env::var("MIDI_OUT") {
            let bytes = out.iter().flatten().flat_map(|v| (v.clamp(-32768.0, 32767.0) as i16).to_le_bytes());
            std::fs::write(to, bytes.collect::<Vec<u8>>()).unwrap();
        }
        assert!(loudest > 500.0);
    }
}
