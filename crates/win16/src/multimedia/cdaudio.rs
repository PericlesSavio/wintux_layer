//! MMSYSTEM.DLL: the music of the disc, through the `cdaudio` device of the Media Control Interface (MCI). The disc is the
//! image (`.cue` and `.bin`) in the folder that the program sees as `D:`. Without one, there is no such device.

use crate::api::far_to_linear;
use crate::gui::user as user32;
use crate::host::files;
use crate::kernel::text_at;
use crate::multimedia::midi::{
    ABORTED, ALIAS, BAD_TIME_FORMAT, CAPABILITY, CLOSE, FORMAT, FROM, INVALID_DEVICE_NAME, LENGTH, MEDIA, MM_MCINOTIFY,
    MODE, MODE_PLAY, MODE_STOP, NOTIFY, OPEN, OUT_OF_RANGE, PAUSE, PLAY, POSITION, READY, RESUME, SEEK, SET, STATUS,
    STOP, SUCCESSFUL, SUPERSEDED, TIME_FORMAT, TO, TO_START, TRACK, TRACKS, TYPE, TYPE_ID, UNRECOGNIZED_COMMAND,
    UNSUPPORTED_FUNCTION, WAIT,
};
use crate::multimedia::music;
use crate::user::{rd32, wr16, wr32};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// The number of the device; the ones of the songs are counted from 1.
const ID: u16 = 0x40;
const CD_AUDIO: u32 = 516;

// ---- the disc -------------------------------------------------------------------------------

/// Sectors in a second. All the places in a disc are counted in them.
const SECTORS: u32 = 75;
/// The first sector of a disc is said to be at the second 2.
const FIRST: u32 = 2 * SECTORS;
/// The bytes of a sector of music: 588 frames of 44100 Hz.
const SECTOR: u64 = 2352;

#[derive(Debug, PartialEq)]
struct Track {
    is_music: bool,
    start: u32,
    end: u32,
    /// Where it is in the image, and where the image ends for it.
    bytes: std::ops::Range<u64>,
}

struct Disc {
    image: PathBuf,
    tracks: Vec<Track>,
}

/// "minutes:seconds:sectors"
fn sectors(text: &str) -> Option<u32> {
    let mut parts = text.split(':').map(|n| n.parse::<u32>().ok());
    let (m, s, f) = (parts.next()??, parts.next()??, parts.next()??);
    Some((m * 60 + s) * SECTORS + f)
}

/// The tracks of a `.cue` whose image, a single file, has `size` bytes.
fn tracks_of(cue: &str, size: u64) -> Option<Vec<Track>> {
    let mut tracks: Vec<Track> = Vec::new();
    let (mut kind, mut sector) = (false, SECTOR);
    // the last index seen, in sectors and in bytes, and the silence that is in the disc and not in the image
    let (mut index, mut at, mut size_there, mut silence) = (0, 0, SECTOR, 0);
    for line in cue.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["TRACK", _, of] => {
                kind = *of == "AUDIO";
                sector = of.rsplit_once('/').and_then(|(_, n)| n.parse().ok()).unwrap_or(SECTOR);
            }
            ["PREGAP", time] => silence += sectors(time)?,
            ["INDEX", number, time] => {
                let place = sectors(time)?;
                at += u64::from(place.checked_sub(index)?) * size_there;
                (index, size_there) = (place, sector);
                let start = FIRST + place + silence;
                if number.parse() == Ok(0) {
                    // the pause before a track belongs to the one before it
                } else if number.parse() == Ok(1) {
                    if let Some(last) = tracks.last_mut() {
                        (last.end, last.bytes.end) = (start, at);
                    }
                    tracks.push(Track { is_music: kind, start, end: start, bytes: at..size });
                }
            }
            _ => {}
        }
    }
    let last = tracks.last_mut()?;
    last.end = last.start + (size.checked_sub(last.bytes.start)? / sector) as u32;
    Some(tracks)
}

impl Disc {
    fn open() -> Option<Self> {
        let cue = std::fs::read(files::image_file("cue")?).ok()?;
        let cue = String::from_utf8_lossy(&cue);
        let image = ["bin", "img"].into_iter().find_map(files::image_file)?;
        let tracks = tracks_of(&cue, std::fs::metadata(&image).ok()?.len())?;
        tracks.iter().any(|t| t.is_music).then_some(Self { image, tracks })
    }

    fn start(&self) -> u32 {
        self.tracks[0].start
    }

    fn end(&self) -> u32 {
        self.tracks[self.tracks.len() - 1].end
    }

    fn track(&self, number: u32) -> Option<&Track> {
        self.tracks.get((number as usize).checked_sub(1)?)
    }

    /// The number of the track at a place.
    fn number_at(&self, place: u32) -> u32 {
        self.tracks.iter().filter(|t| t.start <= place).count().max(1) as u32
    }

    /// Where to read from an image what is between two places: only music, never the data.
    fn parts(&self, from: u32, to: u32) -> Vec<music::Part> {
        let mut parts = Vec::new();
        for track in &self.tracks {
            let (start, end) = (from.max(track.start), to.min(track.end));
            if start >= end {
                continue;
            }
            let whole = u64::from(end - start) * SECTOR;
            let at = track.bytes.start + u64::from(start - track.start) * SECTOR;
            let there = if track.is_music { track.bytes.end.saturating_sub(at).min(whole) } else { 0 };
            parts.push(music::Part { bytes: at..at + there, silence: whole - there });
        }
        parts
    }
}

/// The disc in the drive, read once.
fn disc() -> Option<&'static Disc> {
    static DISC: OnceLock<Option<Disc>> = OnceLock::new();
    DISC.get_or_init(Disc::open).as_ref()
}

// ---- times ----------------------------------------------------------------------------------

/// How a program says the times: a number in milliseconds, or bytes with minutes, seconds and sectors, and in the last one
/// with the track before them.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Format {
    Milliseconds = 0,
    Disc = 2,
    Track = 10,
}

fn format_of(number: u32) -> Result<Format, u32> {
    [Format::Milliseconds, Format::Disc, Format::Track].into_iter().find(|f| *f as u32 == number).ok_or(BAD_TIME_FORMAT)
}

fn packed(sectors: u32) -> u32 {
    let (minutes, seconds) = (sectors / SECTORS / 60, sectors / SECTORS % 60);
    minutes | seconds << 8 | (sectors % SECTORS) << 16
}

fn unpacked(time: u32) -> u32 {
    let [minutes, seconds, sectors, _] = time.to_le_bytes().map(u32::from);
    (minutes * 60 + seconds) * SECTORS + sectors
}

impl Format {
    fn length(self, sectors: u32) -> u32 {
        if self == Self::Milliseconds { (u64::from(sectors) * 1000 / 75) as u32 } else { packed(sectors) }
    }

    fn place(self, disc: &Disc, place: u32) -> u32 {
        if self != Self::Track {
            return self.length(place);
        }
        let number = disc.number_at(place);
        number | packed(place.saturating_sub(disc.tracks[number as usize - 1].start)) << 8
    }

    fn read(self, disc: &Disc, time: u32) -> Result<u32, u32> {
        Ok(match self {
            Self::Milliseconds => (u64::from(time) * 75).div_ceil(1000) as u32,
            Self::Disc => unpacked(time),
            // the one after the last is the end
            Self::Track if time & 0xFF == disc.tracks.len() as u32 + 1 => disc.end(),
            Self::Track => disc.track(time & 0xFF).ok_or(OUT_OF_RANGE)?.start + unpacked(time >> 8),
        })
    }
}

// ---- the device -----------------------------------------------------------------------------

/// The device, while somebody has it open. Its place comes from the clock, as the one of the songs.
struct Device {
    /// How each one that opened it calls it.
    names: Vec<String>,
    format: Format,
    at: u32,
    playing: Option<Playing>,
}

#[derive(Clone, Copy)]
struct Playing {
    since: u32,
    until: u32,
    window: Option<u16>,
}

static DEVICE: Mutex<Device> = Mutex::new(Device { names: Vec::new(), format: Format::Disc, at: FIRST, playing: None });

impl Device {
    fn place(&self) -> u32 {
        let gone = |p: Playing| u64::from(user32::now_ms().wrapping_sub(p.since)) * u64::from(SECTORS) / 1000;
        self.playing.map_or(self.at, |p| (self.at + gone(p) as u32).min(p.until))
    }

    fn stop(&mut self, how: u32) {
        self.at = self.place();
        music::stop_disc();
        if let Some(window) = self.playing.take().and_then(|p| p.window) {
            user32::post_message(window as u32, MM_MCINOTIFY, how, ID as u32);
        }
    }

    fn play(&mut self, disc: &Disc, from: Option<u32>, to: Option<u32>, window: Option<u16>) -> Result<(), u32> {
        let read = |time: Option<u32>| time.map(|t| self.format.read(disc, t)).transpose();
        let (from, until) = (read(from)?.unwrap_or(self.place()), read(to)?.unwrap_or(disc.end()).min(disc.end()));
        if from > until {
            return Err(OUT_OF_RANGE);
        }
        self.stop(SUPERSEDED);
        music::play_disc(&disc.image, disc.parts(from, until));
        (self.at, self.playing) = (from, Some(Playing { since: user32::now_ms(), until, window }));
        Ok(())
    }

    fn seek(&mut self, disc: &Disc, to: u32) -> Result<(), u32> {
        if to > disc.end() {
            return Err(OUT_OF_RANGE);
        }
        self.stop(ABORTED);
        self.at = to;
        Ok(())
    }

    /// The state of the device or, for some of the items, of a track.
    fn status(&self, disc: &Disc, item: u32, track: Option<u32>, from_start: bool) -> Result<u32, u32> {
        const TYPE: u32 = 0x4001;
        const MUSIC: u32 = 1088;
        const OTHER: u32 = 1089;
        let track = track.map(|n| disc.track(n).ok_or(OUT_OF_RANGE)).transpose()?;
        Ok(match item {
            LENGTH => self.format.length(track.map_or(disc.end() - disc.start(), |t| t.end - t.start)),
            POSITION => {
                let place = track.map_or(if from_start { disc.start() } else { self.place() }, |t| t.start);
                self.format.place(disc, place)
            }
            TRACKS => disc.tracks.len() as u32,
            TRACK => disc.number_at(self.place()),
            MODE => {
                if self.playing.is_some() {
                    MODE_PLAY
                } else {
                    MODE_STOP
                }
            }
            MEDIA | READY => 1,
            FORMAT => self.format as u32,
            TYPE => {
                if track.is_none_or(|t| t.is_music) {
                    MUSIC
                } else {
                    OTHER
                }
            }
            _ => return Err(UNSUPPORTED_FUNCTION),
        })
    }

    fn open(&mut self, name: &str) {
        if self.names.is_empty() {
            (self.format, self.at) = (Format::Disc, FIRST);
        }
        self.names.push(name.into());
    }

    /// The music stops when nobody has it open.
    fn close(&mut self, name: Option<&str>) {
        let which = name.and_then(|name| self.names.iter().position(|n| n.eq_ignore_ascii_case(name)));
        self.names.remove(which.unwrap_or(self.names.len() - 1));
        if self.names.is_empty() {
            self.stop(ABORTED);
        }
    }
}

/// Tells the window when the music ended.
pub(crate) fn tell_ended() {
    let mut device = DEVICE.lock().unwrap();
    if device.playing.is_some_and(|p| device.place() >= p.until) {
        device.stop(SUCCESSFUL);
    }
}

/// Waits for the end of the music, with the program stopped, as it asked.
fn wait() {
    while DEVICE.lock().unwrap().playing.is_some() {
        if !user32::shot_mode() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        user32::tick_virtual(5);
        tell_ended();
    }
}

fn capability(item: u32) -> Result<u32, u32> {
    Ok(match item {
        2 | 7 | 8 => 1, // has sound, ejects, plays
        4 => CD_AUDIO,
        1 | 3 | 5 | 6 | 9 => 0, // records, has video, uses files, is made of parts, saves
        _ => return Err(UNSUPPORTED_FUNCTION),
    })
}

pub(crate) fn has_name(name: &str) -> Option<u16> {
    DEVICE.lock().unwrap().names.iter().any(|n| n.eq_ignore_ascii_case(name)).then_some(ID)
}

/// Stops and closes it for everybody.
pub(crate) fn close_all() {
    let mut device = DEVICE.lock().unwrap();
    device.stop(ABORTED);
    device.names.clear();
}

/// mciSendCommand, when it is for this device: its error, or 0.
pub(crate) fn send_command(id: u16, message: u16, flags: u32, p: u32) -> Option<u32> {
    let disc = disc()?;
    let done = if message == OPEN {
        open_command(flags, p)?;
        Ok(())
    } else if id == ID && !DEVICE.lock().unwrap().names.is_empty() {
        command(disc, message, flags, p)
    } else {
        return None;
    };
    Some(done.err().unwrap_or(0))
}

/// The parameters are the ones of the sequencer, in `midi.rs`.
fn open_command(flags: u32, p: u32) -> Option<()> {
    if p == 0 {
        return None;
    }
    let (kind, alias) = unsafe { (rd32(p + 8), rd32(p + 16)) };
    let is_this = match flags & (TYPE | TYPE_ID) {
        0 => false,
        TYPE => text_at(far_to_linear(kind)).eq_ignore_ascii_case("cdaudio"),
        _ => kind & 0xFFFF == CD_AUDIO,
    };
    is_this.then(|| {
        let name = if flags & ALIAS != 0 { text_at(far_to_linear(alias)) } else { "cdaudio".into() };
        DEVICE.lock().unwrap().open(&name);
        unsafe { wr16(p + 4, ID) };
    })
}

fn command(disc: &Disc, message: u16, flags: u32, p: u32) -> Result<(), u32> {
    const OF_TRACK: u32 = 0x10;
    const FROM_START: u32 = 0x200;
    let number = |at: u32| if p == 0 { 0 } else { unsafe { rd32(p + at) } };
    let given = |flag: u32, at: u32| (flags & flag != 0).then(|| number(at));
    let window = given(NOTIFY, 0).map(|w| w as u16);
    if message == STATUS {
        // some programs only ask, in a loop, until it ends: it counts as a look at the clock
        user32::read_clock();
        tell_ended();
    }
    let mut device = DEVICE.lock().unwrap();
    match message {
        PLAY => {
            device.play(disc, given(FROM, 4), given(TO, 8), window)?;
            drop(device);
            if flags & WAIT != 0 {
                wait();
            }
            return Ok(());
        }
        CLOSE => device.close(None),
        STOP | PAUSE => device.stop(ABORTED),
        RESUME => device.play(disc, None, None, None)?,
        SEEK => {
            let to = match flags & (TO_START | TO) {
                TO_START => disc.start(),
                TO => device.format.read(disc, number(4))?,
                _ => disc.end(),
            };
            device.seek(disc, to)?;
        }
        SET if flags & TIME_FORMAT != 0 => device.format = format_of(number(4))?,
        SET => {} // the door and the sides of the sound
        STATUS if p != 0 => {
            let value = device.status(disc, number(8), given(OF_TRACK, 12), flags & FROM_START != 0)?;
            unsafe { wr32(p + 4, value) };
        }
        CAPABILITY if p != 0 => unsafe { wr32(p + 4, capability(number(8))?) },
        _ => return Err(UNSUPPORTED_FUNCTION),
    }
    if let Some(window) = window {
        user32::post_message(window as u32, MM_MCINOTIFY, SUCCESSFUL, ID as u32);
    }
    Ok(())
}

// ---- commands as text -----------------------------------------------------------------------

/// A time as text: its parts between colons, or a number, which with tracks is the one of a track.
fn time_of(text: &str) -> Result<u32, u32> {
    if !text.contains(':') {
        return text.parse().map_err(|_| OUT_OF_RANGE);
    }
    let parts: Result<Vec<u8>, _> = text.split(':').map(str::parse).collect();
    let mut bytes = [0; 4];
    let parts = parts.ok().filter(|p| p.len() <= 4).ok_or(OUT_OF_RANGE)?;
    bytes[..parts.len()].copy_from_slice(&parts);
    Ok(u32::from_le_bytes(bytes))
}

fn time_text(format: Format, is_place: bool, time: u32) -> String {
    let [a, b, c, d] = time.to_le_bytes();
    match format {
        Format::Milliseconds => time.to_string(),
        Format::Track if is_place => format!("{a:02}:{b:02}:{c:02}:{d:02}"),
        _ => format!("{a:02}:{b:02}:{c:02}"),
    }
}

/// mciSendString, when it is for this device. `words` are the ones of the command, in lower case.
pub(crate) fn text_command(words: &[String], window: u16) -> Option<Result<String, u32>> {
    let disc = disc()?;
    let word = |i: usize| words.get(i).map_or("", String::as_str);
    let after = |key: &str| words.iter().skip(2).position(|w| w == key).and_then(|i| words.get(i + 3));
    if word(0) == "sysinfo" && word(1) == "cdaudio" {
        return Some(if word(2) == "quantity" { Ok("1".into()) } else { Err(UNSUPPORTED_FUNCTION) });
    }
    if word(0) == "open" {
        let is_this = word(1) == "cdaudio" || word(1).starts_with("cdaudio!");
        if !is_this && after("type").is_none_or(|kind| kind != "cdaudio") {
            return None;
        }
        let name = after("alias").map_or(if is_this { "cdaudio" } else { word(1) }, String::as_str);
        DEVICE.lock().unwrap().open(name);
        return Some(Ok(ID.to_string()));
    }
    if has_name(word(1)).is_none() {
        return (word(1) == "cdaudio").then_some(Err(INVALID_DEVICE_NAME));
    }
    Some(open_text_command(disc, words, window))
}

fn open_text_command(disc: &Disc, words: &[String], window: u16) -> Result<String, u32> {
    let word = |i: usize| words.get(i).map_or("", String::as_str);
    let has = |key: &str| words.iter().skip(2).any(|w| w == key);
    let after = |key: &str| words.iter().skip(2).position(|w| w == key).and_then(|i| words.get(i + 3));
    let time = |key: &str| after(key).map(|t| time_of(t)).transpose();
    user32::read_clock();
    tell_ended();
    let mut device = DEVICE.lock().unwrap();
    let window = has("notify").then_some(window);
    match word(0) {
        "play" => {
            device.play(disc, time("from")?, time("to")?, window)?;
            drop(device);
            if has("wait") {
                wait();
            }
            return Ok(String::new());
        }
        "stop" | "pause" => device.stop(ABORTED),
        "resume" => device.play(disc, None, None, None)?,
        "close" => device.close(Some(word(1))),
        "seek" => {
            let to = match after("to").map(String::as_str) {
                Some("start") => disc.start(),
                Some("end") => disc.end(),
                Some(time) => device.format.read(disc, time_of(time)?)?,
                None => return Err(OUT_OF_RANGE),
            };
            device.seek(disc, to)?;
        }
        "set" => {
            if let Some(name) = after("format") {
                device.format = match name.as_str() {
                    "ms" | "milliseconds" => Format::Milliseconds,
                    "msf" => Format::Disc,
                    "tmsf" => Format::Track,
                    _ => return Err(BAD_TIME_FORMAT),
                };
            }
        }
        "status" => {
            // "track" with a number after it is the one asked about; "current track" is an item
            let track = after("track").and_then(|n| n.parse().ok());
            let item = match word(2) {
                "length" => LENGTH,
                "position" | "start" => POSITION,
                "mode" => MODE,
                "ready" => READY,
                "media" => MEDIA,
                "time" => FORMAT,
                "number" => TRACKS,
                "current" => TRACK,
                "type" => 0x4001,
                _ => return Err(UNSUPPORTED_FUNCTION),
            };
            let value = device.status(disc, item, track, word(2) == "start")?;
            return Ok(match item {
                LENGTH | POSITION => time_text(device.format, item == POSITION, value),
                MODE => if value == MODE_PLAY { "playing" } else { "stopped" }.into(),
                READY | MEDIA => "true".into(),
                FORMAT => match device.format {
                    Format::Milliseconds => "milliseconds",
                    Format::Disc => "msf",
                    Format::Track => "tmsf",
                }
                .into(),
                0x4001 => if value == 1088 { "audio" } else { "other" }.into(),
                _ => value.to_string(),
            });
        }
        "capability" => {
            let can = has("eject") || has("play") || has("audio");
            return Ok(if word(2) == "device" {
                "cdaudio"
            } else if can {
                "true"
            } else {
                "false"
            }
            .into());
        }
        _ => return Err(UNRECOGNIZED_COMMAND),
    }
    if let Some(window) = window {
        user32::post_message(window as u32, MM_MCINOTIFY, SUCCESSFUL, ID as u32);
    }
    Ok(String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUE: &str = "FILE \"GAME.bin\" BINARY\r\n  TRACK 01 MODE1/2352\r\n    INDEX 01 00:00:00\r\n  TRACK 02 AUDIO\r\n    \
                       INDEX 00 00:04:00\r\n    INDEX 01 00:06:00\r\n  TRACK 03 AUDIO\r\n    INDEX 01 01:06:10\r\n";

    fn disc() -> Disc {
        let tracks = tracks_of(CUE, u64::from(sectors("02:00:00").unwrap()) * SECTOR).unwrap();
        Disc { image: PathBuf::new(), tracks }
    }

    #[test]
    fn the_tracks_of_a_disc() {
        let disc = disc();
        assert_eq!(disc.tracks.iter().map(|t| t.is_music).collect::<Vec<_>>(), [false, true, true]);
        assert_eq!((disc.start(), disc.tracks[1].start), (FIRST, FIRST + 6 * SECTORS));
        assert_eq!(disc.tracks[1].end - disc.tracks[1].start, 60 * SECTORS + 10);
        assert_eq!((disc.end(), disc.tracks[2].bytes.start), (FIRST + 120 * SECTORS, (66 * 75 + 10) * SECTOR));
        assert_eq!((disc.number_at(FIRST), disc.number_at(disc.end())), (1, 3));
    }

    #[test]
    fn sectors_of_data_may_be_smaller_and_a_pause_may_not_be_in_the_image() {
        let cue = "TRACK 01 MODE1/2048\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nPREGAP 00:02:00\nINDEX 01 00:01:00";
        let tracks = tracks_of(cue, 75 * 2048 + 750 * SECTOR).unwrap();
        assert_eq!(tracks[1].bytes, 75 * 2048..75 * 2048 + 750 * SECTOR);
        assert_eq!((tracks[1].start, tracks[1].end), (FIRST + 75 + 150, FIRST + 75 + 150 + 750));
    }

    #[test]
    fn times_in_each_format() {
        let disc = disc();
        let start = disc.tracks[1].start;
        assert_eq!(Format::Track.read(&disc, 2 | 5 << 16), Ok(start + 5 * SECTORS));
        assert_eq!(Format::Track.place(&disc, start + 5 * SECTORS), 2 | 5 << 16);
        assert_eq!(Format::Track.read(&disc, 4), Ok(disc.end()));
        assert_eq!(Format::Track.read(&disc, 9), Err(OUT_OF_RANGE));
        assert_eq!(Format::Disc.place(&disc, start), 8 << 8);
        assert_eq!(Format::Milliseconds.read(&disc, Format::Milliseconds.place(&disc, start + 1)), Ok(start + 1));
        assert_eq!((time_of("2:0:5"), time_of("3")), (Ok(2 | 5 << 16), Ok(3)));
        assert_eq!(time_text(Format::Track, true, 2 | 5 << 16), "02:00:05:00");
    }

    #[test]
    fn data_is_never_played() {
        let disc = disc();
        let parts = disc.parts(FIRST, disc.tracks[1].start + 10);
        assert_eq!(parts[0].bytes.end - parts[0].bytes.start, 0);
        assert_eq!(parts[0].silence, 450 * SECTOR);
        assert_eq!((parts[1].bytes.clone(), parts[1].silence), (450 * SECTOR..460 * SECTOR, 0));
    }
}
