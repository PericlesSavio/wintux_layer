//! What the game is playing, and the thread that takes it to the sound server.

#![deny(unsafe_code)]

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use wintux_core::pulse::{self, COOKIE_SIZE, Message};
use wintux_core::sound::{self, CHANNELS, RATE, Voice, Volume, WaveFormat, WaveVolume};
use wintux_core::wave::Wave;

use crate::guest::Address;
use crate::music::{self, Notice};
use crate::signal::Signal;
use crate::state;
use crate::thread;

/// The objects of DirectSound, by the address that the game has.
#[derive(Default)]
pub struct Sound {
    /// How many users each `IDirectSound` has.
    pub devices: BTreeMap<u32, u32>,
    pub buffers: BTreeMap<u32, Buffer>,
    /// Each `IDirectSoundNotify`: its users and its buffer, which it keeps.
    pub notifiers: BTreeMap<u32, (u32, u32)>,
    /// The one that stands for the speakers, if the game asked for it.
    pub primary: Option<Primary>,
    pub volume: Volume,
    /// The devices of `waveOutOpen`, by their handle.
    pub wave_outs: BTreeMap<u32, WaveOut>,
    /// What the game chose for the whole device of waves, which DirectSound uses too, by its number.
    pub wave_volume: WaveVolume,
    /// The one of `sndPlaySound`.
    pub announced: Option<Wave>,
    /// What the windows are to be told of the devices of `waveOutOpen`, when the sounds are free.
    told: Vec<Notice>,
    /// All that was heard, when it is to be saved.
    heard: Vec<u8>,
}

pub struct Buffer {
    pub users: u32,
    /// What the game asked of it (`DSBCAPS`).
    pub flags: u32,
    /// Where the game writes the sound. Copies made by `DuplicateSoundBuffer` share it.
    pub memory: u32,
    pub size: u32,
    pub voice: Voice,
    pub notices: Vec<Mark>,
}

/// An event that is set when a sound reaches a place, in bytes, or, without a place, when it stops.
pub struct Mark {
    pub place: Option<u32>,
    pub event: Arc<Signal>,
}

impl Buffer {
    fn mix(&mut self, sums: &mut [[f32; CHANNELS]]) {
        let reached = |notice: &&Mark| notice.place.is_some_and(|place| self.voice.will_reach(place, sums.len()));
        self.notices.iter().filter(reached).for_each(|notice| notice.event.set());
        let was_playing = self.voice.is_playing;
        let memory = Address(self.memory);
        self.voice.mix(sums, |offset, into| {
            // The memory is ours and has the size of the voice, so this cannot fail.
            let _ = memory.after(offset).and_then(|from| from.read(into));
        });
        if was_playing && !self.voice.is_playing {
            self.tell_stop();
        }
    }

    pub fn tell_stop(&self) {
        self.notices.iter().filter(|notice| notice.place.is_none()).for_each(|notice| notice.event.set());
    }
}

/// A device of `waveOut`: the blocks that the game wrote, played one after the other.
pub struct WaveOut {
    pub format: WaveFormat,
    pub listener: Listener,
    pub blocks: VecDeque<Block>,
    pub volume: WaveVolume,
    /// Its blocks wait, and nothing of them is heard (`waveOutPause`).
    pub is_paused: bool,
}

/// Who is told that a device opens, closes and finishes a block.
pub enum Listener {
    Nobody,
    /// `CALLBACK_EVENT`: it is set.
    Event(Arc<Signal>),
    /// `CALLBACK_WINDOW`: it receives a message.
    Window(u32),
}

/// What happened to a device, by the message that tells it: `MM_WOM_OPEN`, `MM_WOM_CLOSE` and `MM_WOM_DONE`.
#[derive(Clone, Copy)]
pub enum Moment {
    Opens = 0x3BB,
    Closes = 0x3BC,
    EndsBlock = 0x3BD,
}

impl Listener {
    /// Sets the event, or returns the message, which must be posted with the sounds free.
    #[must_use]
    pub fn tell(&self, moment: Moment, device: u32, block: Address) -> Option<Notice> {
        match self {
            Self::Nobody => None,
            Self::Event(event) => {
                event.set();
                None
            }
            &Self::Window(window) => Some(Notice { window, number: moment as u32, first: device, second: block.0 }),
        }
    }
}

/// A block of `waveOutWrite`: its `WAVEHDR`, and what of it is still to be heard.
pub struct Block {
    pub header: Address,
    pub data: Address,
    pub voice: Voice,
}

/// `WHDR_DONE` and `WHDR_INQUEUE`, in the flags of a `WAVEHDR`.
pub const BLOCK_DONE: u32 = 0x01;
pub const BLOCK_IN_QUEUE: u32 = 0x10;
pub const BLOCK_FLAGS_AT: u32 = 16;

impl WaveOut {
    /// Adds the next moments of the blocks, one after the other, and gives back the ones that end.
    fn mix(&mut self, handle: u32, sums: &mut [[f32; CHANNELS]], told: &mut Vec<Notice>) {
        if self.is_paused {
            return;
        }
        let mut at = 0;
        while at < sums.len() {
            let Some(block) = self.blocks.front_mut() else { return };
            let now = block.voice.frames_left().min(sums.len() - at);
            let data = block.data;
            block.voice.mix(&mut sums[at..at + now], |offset, into| {
                // The game keeps the block until it is given back; if it does not, silence is heard.
                let _ = data.after(offset).and_then(|from| from.read(into));
            });
            at += now;
            if !block.voice.is_playing || now == 0 {
                told.extend(self.give_back(handle));
            }
        }
    }

    /// The first block is done, and the game is told, by an event or by this message.
    #[must_use]
    pub fn give_back(&mut self, handle: u32) -> Option<Notice> {
        let header = self.blocks.pop_front()?.header;
        // The game may have taken the memory back, as it should not: then it cannot be told.
        let _ = mark_done(header);
        self.listener.tell(Moment::EndsBlock, handle, header)
    }
}

fn mark_done(header: Address) -> Result<(), crate::guest::BadAddress> {
    let flags = header.after(BLOCK_FLAGS_AT)?;
    flags.write_u32(flags.read_u32()? & !BLOCK_IN_QUEUE | BLOCK_DONE)
}

pub struct Primary {
    pub object: u32,
    pub users: u32,
    /// Only remembered: we mix everything in our own format, which is at least as good.
    pub format: WaveFormat,
    /// The volume of all the sounds of DirectSound together, in hundredths of decibels, as in the buffers.
    pub volume: i32,
}

impl Sound {
    /// The next moment of all the sounds together, with the music of the disc.
    fn mix(&mut self, frames: usize, music: &[[f32; CHANNELS]]) -> Vec<u8> {
        let mut sums = vec![[0.0; CHANNELS]; frames];
        // `waveOut` is apart from DirectSound and from its volume, as the music.
        let mut waves = vec![[0.0; CHANNELS]; frames];
        for (&handle, device) in &mut self.wave_outs {
            let mut wave = vec![[0.0; CHANNELS]; frames];
            device.mix(handle, &mut wave, &mut self.told);
            device.volume.apply(&mut wave);
            for (all, one) in waves.as_flattened_mut().iter_mut().zip(wave.as_flattened()) {
                *all += one;
            }
        }
        if let Some(Wave { voice, data, .. }) = &mut self.announced {
            voice.mix(&mut waves, |offset, into| {
                let from = data.get(offset as usize..).unwrap_or_default();
                let size = into.len().min(from.len());
                into[..size].copy_from_slice(&from[..size]);
            });
            if !voice.is_playing {
                self.announced = None;
            }
        }
        for buffer in self.buffers.values_mut() {
            buffer.mix(&mut sums);
        }
        let all = sound::gain(self.primary.as_ref().map_or(0, |primary| primary.volume));
        for (sum, wave) in sums.as_flattened_mut().iter_mut().zip(waves.as_flattened()) {
            *sum = *sum * all + wave;
        }
        self.wave_volume.apply(&mut sums);
        // The music of the disc has a volume of its own.
        for (index, sums) in sums.iter_mut().enumerate() {
            let music = music.get(index).copied().unwrap_or_default();
            for (sum, music) in sums.iter_mut().zip(music) {
                *sum += music;
            }
        }
        self.volume.apply(&mut sums);
        sound::to_bytes(&sums)
    }

    /// A WAV file with everything since the start. `None` when the game never used sound.
    pub fn file(&self) -> Option<Vec<u8>> {
        (!self.heard.is_empty()).then(|| sound::wav(&self.heard))
    }
}

/// Starts to play, once. A game without a sound server runs in silence, but its sounds still pass.
pub fn start() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let body = || {
            thread::use_whole_precision();
            if state::get().capture.is_none() {
                let Err(error) = Server::connect().and_then(Server::run);
                eprintln!("wintux: no sound: {error}");
            }
            pass_in_silence()
        };
        if let Err(error) = std::thread::Builder::new().stack_size(0x4_0000).spawn(body) {
            eprintln!("wintux: no sound: {error}");
        }
    });
}

/// How much is mixed at once when nobody asks for an exact amount.
const STEP: usize = RATE as usize / 100;

/// Follows the clock.
fn pass_in_silence() -> ! {
    let is_kept = state::get().capture.is_some();
    let start = Instant::now();
    let mut steps = 0;
    loop {
        steps += 1;
        std::thread::sleep((start + Duration::from_secs(steps) / 100).saturating_duration_since(Instant::now()));
        let music = music::next(STEP);
        let mut sound = state::get().sound();
        let data = sound.mix(STEP, &music);
        if is_kept {
            sound.heard.extend(data);
        }
        let told = std::mem::take(&mut sound.told);
        drop(sound);
        told.into_iter().for_each(Notice::post);
    }
}

/// The next moments to be heard. The music is read before the sounds are locked, because the disc may be slow.
fn next(frames: usize) -> Vec<u8> {
    let music = music::next(frames);
    let mut sound = state::get().sound();
    let data = sound.mix(frames, &music);
    let told = std::mem::take(&mut sound.told);
    drop(sound);
    told.into_iter().for_each(Notice::post);
    data
}

struct Server {
    stream: UnixStream,
    /// What did not make a whole message yet.
    received: Vec<u8>,
}

fn failure(text: impl Into<String>) -> io::Error {
    io::Error::other(text.into())
}

/// Where the server listens, as its own programs find it.
fn address() -> Option<PathBuf> {
    let variable = |name| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    if let Some(server) = variable("PULSE_SERVER") {
        return Some(server.to_str()?.strip_prefix("unix:")?.into());
    }
    let folder = variable("PULSE_RUNTIME_PATH").or_else(|| Some(variable("XDG_RUNTIME_DIR")?.join("pulse")))?;
    Some(folder.join("native"))
}

/// Zeros when there is no file: many servers accept any program of the same user.
fn cookie() -> [u8; COOKIE_SIZE] {
    let folder = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    let folder = folder.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")));
    let file = folder.and_then(|folder| std::fs::read(folder.join("pulse/cookie")).ok());
    file.and_then(|bytes| bytes.try_into().ok()).unwrap_or([0; COOKIE_SIZE])
}

impl Server {
    fn connect() -> io::Result<Self> {
        let address = address().ok_or_else(|| failure("there is no local sound server"))?;
        let stream = UnixStream::connect(&address)
            .map_err(|error| failure(format!("no sound server at {}: {error}", address.display())))?;
        // Also how long the sounds of the game may stop when the server does not want any.
        stream.set_read_timeout(Some(Duration::from_millis(100)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        Ok(Self { stream, received: Vec::new() })
    }

    /// `None` when nothing arrived in some time.
    fn next(&mut self) -> io::Result<Option<Message>> {
        loop {
            let message = pulse::take(&mut self.received);
            if let Some(message) = message.map_err(|_| failure("the sound server sent an impossible message"))? {
                return Ok(Some(message));
            }
            let mut bytes = [0; 4096];
            match self.stream.read(&mut bytes) {
                Ok(0) => return Err(failure("the sound server closed the connection")),
                Ok(size) => self.received.extend(&bytes[..size]),
                Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => return Ok(None),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }

    /// Sends a request and returns the numbers of its answer.
    fn ask(&mut self, tag: u32, request: &[u8]) -> io::Result<Vec<u32>> {
        const ATTEMPTS: u32 = 50;
        self.stream.write_all(request)?;
        for _ in 0..ATTEMPTS {
            match self.next()? {
                Some(Message::Answer { tag: found, numbers }) if found == tag => return Ok(numbers),
                Some(Message::Refused { tag: found, reason }) if found == tag => {
                    return Err(failure(format!("the sound server refused the request {tag} (error {reason})")));
                }
                _ => {}
            }
        }
        Err(failure("the sound server does not answer"))
    }

    /// Plays until the server fails. It says when it needs more, so the game follows the rhythm of the sound card.
    fn run(mut self) -> io::Result<std::convert::Infallible> {
        const NAME: &str = "WinTux";
        const FRAME: u32 = 4;
        /// The server refuses messages larger than 64 KB.
        const MOST: u32 = 0x4000;
        self.ask(1, &pulse::authenticate(1, &cookie()))?;
        self.ask(2, &pulse::set_name(2, NAME, std::process::id()))?;
        let stream = self.ask(3, &pulse::create_stream(3, NAME))?;
        // The number of the stream, the one of its volume and how much the server wants at first.
        let [channel, _, mut wanted, ..] = stream[..] else {
            return Err(failure("the sound server sent an answer that is too short"));
        };
        loop {
            while wanted >= FRAME {
                let now = wanted.min(MOST) / FRAME;
                let data = next(now as usize);
                self.stream.write_all(&pulse::sound(channel, &data))?;
                wanted -= now * FRAME;
            }
            match self.next()? {
                Some(Message::Wants(size)) => wanted = wanted.saturating_add(size),
                Some(_) => {}
                // The output may be asleep or gone. The game must not wait for it.
                None => drop(next(STEP * 10)),
            }
        }
    }
}
