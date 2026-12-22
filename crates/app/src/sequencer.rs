//! The MIDI sequencer of Windows: songs played with the instruments of a SoundFont bank of the system.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use wintux_core::midi::{Event, Song};
use wintux_core::midi_stream::{Stream, Told};
use wintux_core::sound::CHANNELS;
use wintux_core::soundfont::{self, Bank};
use wintux_core::synth::{Player, Samples, Synth};

use crate::guest::Address;
use crate::{music, timers};

/// The device of the sequencer, beside the one of the disc.
pub const DEVICE: u32 = 2;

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

/// A bank, and its samples, read from its file when a note needs them.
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
        let count = usize::try_from(header.end.checked_sub(header.start)?).ok()?;
        let mut bytes = vec![0; count * 2];
        self.file.read_exact_at(&mut bytes, self.samples_at + 2 * u64::from(header.start)).ok()?;
        let data: Arc<[i16]> = bytes.as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
        self.kept.insert(sample, Arc::clone(&data));
        Some(data)
    }
}

impl Instruments {
    fn open() -> Result<Self, String> {
        let path = bank_path().ok_or_else(|| {
            "no SoundFont bank of General MIDI was found: install FluidR3 GM (the package fluid-soundfont-gm, or \
             soundfont-fluid in Arch), or put one in ~/.local/share/soundfonts/default.sf2"
                .to_owned()
        })?;
        let path = path.display();
        let file = File::open(path.to_string()).map_err(|error| format!("{path}: {error}"))?;
        let read = |at: u64, size: usize| {
            let mut data = vec![0; size];
            file.read_exact_at(&mut data, at).ok().map(|()| data)
        };
        let layout = soundfont::layout(read).map_err(|_| format!("{path}: not a SoundFont bank"))?;
        let size = usize::try_from(layout.tables.1).map_err(|_| format!("{path}: too large"))?;
        let tables = read(layout.tables.0, size).ok_or_else(|| format!("{path}: not readable"))?;
        let bank = Bank::read(&tables).map_err(|_| format!("{path}: a damaged SoundFont bank"))?;
        Ok(Self { bank: Arc::new(bank), file, samples_at: layout.samples.0, kept: BTreeMap::new() })
    }

    /// Reads the samples that a song plays, so that the sound does not wait for the disk.
    fn read_for(&mut self, song: &Song) {
        let mut programs = [0u8; 16];
        let mut banks = [0u16; 16];
        for timed in &song.events {
            match timed.event {
                Event::Program { channel, program } => programs[usize::from(channel)] = program,
                Event::Controller { channel, number: 0, value } => banks[usize::from(channel)] = u16::from(value),
                Event::NoteOn { channel, key, velocity } => {
                    let bank = if channel == 9 { 128 } else { banks[usize::from(channel)] };
                    for region in self.bank.regions(bank, programs[usize::from(channel)], key, velocity) {
                        let _ = self.get(region.sample);
                    }
                }
                _ => {}
            }
        }
    }
}

/// The bank of the system, opened once.
fn instruments() -> Result<&'static Mutex<Instruments>, String> {
    static OPENED: OnceLock<Result<Mutex<Instruments>, String>> = OnceLock::new();
    OPENED
        .get_or_init(|| {
            Instruments::open().map(Mutex::new).inspect_err(|problem| eprintln!("wintux: no MIDI music: {problem}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// A stream of MIDI that the game sends in parts, and the function that it wants called about them.
pub struct Live {
    pub stream: Stream,
    pub synth: Synth,
    /// The function, and the number given to it.
    pub callback: Option<(u32, u32)>,
}

/// The handle of the only stream.
pub const STREAM: u32 = 0x5C00_0001;

/// What the function is told: a part was played or taken back, an event that asked for it was played.
const DONE: u32 = 0x3C9;
const POSITION: u32 = 0x3CA;

/// The flags of a part, and where its words are.
pub const PART_DONE: u32 = 0x01;
pub const IN_QUEUE: u32 = 0x10;
pub const FLAGS_AT: u32 = 16;
const OFFSET_AT: u32 = 28;

impl Live {
    pub fn open(callback: Option<(u32, u32)>) -> Result<Self, String> {
        let bank = Arc::clone(&instruments()?.lock().unwrap_or_else(PoisonError::into_inner).bank);
        Ok(Self { stream: Stream::default(), synth: Synth::new(bank), callback })
    }

    /// Plays an event now.
    pub fn send(&mut self, message: u32) -> Result<(), String> {
        let Some(event) = self.stream.message(message) else { return Ok(()) };
        let mut instruments = instruments()?.lock().unwrap_or_else(PoisonError::into_inner);
        self.synth.handle(event, &mut *instruments);
        Ok(())
    }

    /// Marks the parts as played, and has the function told. The parts are where the game keeps them.
    pub fn tell(&self, told: &[Told]) {
        for &told in told {
            let (header, message) = match told {
                Told::Done(header) => {
                    let flags = Address(header + FLAGS_AT);
                    let _ = flags.read_u32().and_then(|old| flags.write_u32(old & !IN_QUEUE | PART_DONE));
                    (header, DONE)
                }
                Told::Reached { part, offset } => {
                    let _ = Address(part + OFFSET_AT).write_u32(offset);
                    (part, POSITION)
                }
            };
            if let Some((function, number)) = self.callback {
                timers::call_soon(function, [STREAM, message, number, header, 0]);
            }
        }
    }
}

#[derive(Default)]
pub struct Sequencer {
    pub is_open: bool,
    /// The song that is open, and where it stopped, in microseconds.
    pub song: Option<Arc<Song>>,
    pub stopped_at: u64,
    playing: Option<(Synth, Player)>,
    /// The window that is told when the song ends.
    window: Option<u32>,
    pub live: Option<Live>,
}

impl Sequencer {
    /// Opens the bank of the system, if it is not open yet.
    pub fn prepare() -> Result<(), String> {
        instruments().map(|_| ())
    }

    /// Plays the open song between two times, in microseconds, and tells a window at the end, if there is one.
    pub fn play(&mut self, from: u64, until: u64, window: Option<u32>) -> Result<(), String> {
        let Some(song) = self.song.clone() else { return Ok(()) };
        self.tell(music::SUPERSEDED);
        let mut instruments = instruments()?.lock().unwrap_or_else(PoisonError::into_inner);
        instruments.read_for(&song);
        let mut synth = Synth::new(Arc::clone(&instruments.bank));
        let player = Player::new(song, from, until, &mut synth, &mut *instruments);
        (self.playing, self.window) = (Some((synth, player)), window);
        Ok(())
    }

    /// Where the song is, in microseconds.
    pub fn time(&self) -> u64 {
        self.playing.as_ref().map_or(self.stopped_at, |(_, player)| player.time())
    }

    pub fn is_playing(&self) -> bool {
        self.playing.is_some()
    }

    /// Stops where it is.
    pub fn stop(&mut self) {
        self.stopped_at = self.time();
        self.playing = None;
        self.tell(music::ABORTED);
    }

    fn tell(&mut self, how: u32) {
        if let Some(window) = self.window.take() {
            music::tell_from(window, how, DEVICE);
        }
    }

    /// Adds the next frames of the song and of the stream to `to`.
    pub fn add(&mut self, to: &mut [[f32; CHANNELS]]) {
        let Ok(instruments) = instruments() else { return };
        let mut instruments = instruments.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(live) = &mut self.live {
            let mut told = Vec::new();
            live.stream.play(&mut live.synth, &mut *instruments, to, &mut told);
            live.tell(&told);
        }
        let Some((synth, player)) = self.playing.as_mut() else { return };
        if !player.play(synth, &mut *instruments, to) {
            self.stopped_at = player.time();
            self.playing = None;
            self.tell(music::SUCCESSFUL);
        }
    }
}
