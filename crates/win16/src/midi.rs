//! MMSYSTEM.DLL: MIDI. The notes that a program sends one by one, and the songs of `.mid` files, through the sequencer of
//! the Media Control Interface (MCI). There are no other MCI devices. The sound is made in `music.rs`.

use super::api::{Call, Impl, far_to_linear};
use super::kernel::{put_text, text_at};
use super::mmsystem::{BAD_DEVICE, BAD_HANDLE, Callback, DONE, IN_USE, change_flags, prepare, unprepare};
use super::user::{rd32, wr16, wr32};
use crate::gui::user as user32;
use crate::host::files;
use crate::music::{self, midi::Song};
use std::sync::{Arc, Mutex};

// ---- notes ----------------------------------------------------------------------------------

const HANDLE: u16 = 0x5800;
/// The device that sends the notes to the one chosen in the Control Panel.
const MAPPER: u16 = 0xFFFF;

const MM_MOM_OPEN: u16 = 0x3C7;
const MM_MOM_CLOSE: u16 = 0x3C8;
const MM_MOM_DONE: u16 = 0x3C9;

/// The program that opened the device.
static OPENED: Mutex<Option<Callback>> = Mutex::new(None);
/// As the program gave it: the left side in the low half.
static VOLUME: Mutex<u32> = Mutex::new(0xFFFF_FFFF);

fn is_device(id: u16) -> bool {
    matches!(id, 0 | MAPPER) && music::is_available()
}

fn count(_c: &mut Call) -> u32 {
    music::is_available() as u32
}

/// midiOutGetDevCaps(device, MIDIOUTCAPS, size)
fn capabilities(c: &mut Call) -> u32 {
    const SYNTHESIZER: u16 = 2;
    const OF_MAPPER: u16 = 5;
    const VOICES: u16 = 64;
    const BOTH_VOLUMES: u16 = 3;
    let (device, p, size) = (c.w(0), c.ptr(1), c.w(2) as usize);
    if !is_device(device) {
        return BAD_DEVICE;
    }
    let (name, kind): (&[u8], _) = if device == MAPPER { (b"MIDI Mapper", OF_MAPPER) } else { (b"MIDI", SYNTHESIZER) };
    let mut caps = [0u8; 50];
    caps[0..6].copy_from_slice(&[1, 0, 1, 0, 0x0A, 3]); // Microsoft, version 3.10
    caps[6..6 + name.len()].copy_from_slice(name);
    for (at, value) in [(38, kind), (40, VOICES), (42, VOICES), (44, 0xFFFF), (46, BOTH_VOLUMES)] {
        caps[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }
    if p != 0 {
        let size = size.min(caps.len());
        unsafe { std::ptr::copy_nonoverlapping(caps.as_ptr(), p as usize as *mut u8, size) };
    }
    0
}

/// midiOutOpen(handle, device, callback, data, flags)
fn open(c: &mut Call) -> u32 {
    if !is_device(c.w(1)) {
        return BAD_DEVICE;
    }
    let callback = Callback { target: c.l(2), data: c.l(3), kind: c.l(4) };
    {
        let mut opened = OPENED.lock().unwrap();
        if opened.is_some() {
            return IN_USE;
        }
        *opened = Some(callback);
    }
    music::open_live();
    if c.ptr(0) != 0 {
        unsafe { wr16(c.ptr(0), HANDLE) };
    }
    callback.tell(HANDLE, MM_MOM_OPEN, 0);
    0
}

fn close(_c: &mut Call) -> u32 {
    let Some(callback) = OPENED.lock().unwrap().take() else { return BAD_HANDLE };
    music::close_live();
    callback.tell(HANDLE, MM_MOM_CLOSE, 0);
    0
}

fn reset(_c: &mut Call) -> u32 {
    if OPENED.lock().unwrap().is_none() {
        return BAD_HANDLE;
    }
    music::silence_live();
    0
}

fn short_message(c: &mut Call) -> u32 {
    if OPENED.lock().unwrap().is_none() {
        return BAD_HANDLE;
    }
    let [status, first, second, _] = c.l(1).to_le_bytes();
    music::send_live(&[status, first, second]);
    0
}

/// midiOutLongMsg(handle, header, size): the header has the data and its length at 4, and the flags where a wave has them.
fn long_message(c: &mut Call) -> u32 {
    let (header, p) = (c.l(1), c.ptr(1));
    let Some(callback) = *OPENED.lock().unwrap() else { return BAD_HANDLE };
    if p != 0 {
        let (data, length) = unsafe { (far_to_linear(rd32(p)), rd32(p + 4) as usize) };
        if data != 0 {
            music::send_live(unsafe { std::slice::from_raw_parts(data as usize as *const u8, length) });
        }
        change_flags(header, 0, DONE);
        callback.tell(HANDLE, MM_MOM_DONE, header);
    }
    0
}

fn set_volume(c: &mut Call) -> u32 {
    if !music::is_available() {
        return BAD_DEVICE;
    }
    let volume = c.l(1);
    *VOLUME.lock().unwrap() = volume;
    music::set_live_volume([volume as u16, (volume >> 16) as u16].map(|side| side as f32 / 65535.0));
    0
}

fn get_volume(c: &mut Call) -> u32 {
    if !music::is_available() || c.ptr(1) == 0 {
        return BAD_DEVICE;
    }
    unsafe { wr32(c.ptr(1), *VOLUME.lock().unwrap()) };
    0
}

/// midiOutMessage, for the driver itself, and the ones that tell the instruments to come, which are always ready.
fn nothing_to_do(_c: &mut Call) -> u32 {
    const NOT_SUPPORTED: u32 = 8;
    NOT_SUPPORTED
}

// ---- songs ----------------------------------------------------------------------------------

const OPEN: u16 = 0x803;
const CLOSE: u16 = 0x804;
const PLAY: u16 = 0x806;
const SEEK: u16 = 0x807;
const STOP: u16 = 0x808;
const PAUSE: u16 = 0x809;
const CAPABILITY: u16 = 0x80B;
const SET: u16 = 0x80D;
const STATUS: u16 = 0x814;
const RESUME: u16 = 0x855;

const NOTIFY: u32 = 1;
const WAIT: u32 = 2;
const FROM: u32 = 4;
const TO: u32 = 8;

const INVALID_DEVICE_ID: u32 = 257;
const UNRECOGNIZED_COMMAND: u32 = 261;
const INVALID_DEVICE_NAME: u32 = 263;
const UNSUPPORTED_FUNCTION: u32 = 274;
const FILE_NOT_FOUND: u32 = 275;
const OUT_OF_RANGE: u32 = 282;
const DUPLICATE_ALIAS: u32 = 289;
const BAD_TIME_FORMAT: u32 = 293;
const INVALID_FILE: u32 = 296;

const MM_MCINOTIFY: u32 = 0x3B9;
/// How a song ended.
const SUCCESSFUL: u32 = 1;
const SUPERSEDED: u32 = 2;
const ABORTED: u32 = 4;

const MODE_STOP: u32 = 525;
const MODE_PLAY: u32 = 526;
const SEQUENCER: u32 = 523;

/// A song that is open. Its place comes from the clock, so it advances without a sound server as well.
struct Open {
    id: u16,
    /// How the commands written as text call it: the name given to it, or its file.
    name: String,
    song: Arc<Song>,
    /// Where it stopped, or started to play, in milliseconds.
    at: u32,
    playing: Option<Playing>,
}

#[derive(Clone, Copy)]
struct Playing {
    since: u32,
    until: u32,
    window: Option<u16>,
}

static SONGS: Mutex<Vec<Open>> = Mutex::new(Vec::new());

impl Open {
    fn length(&self) -> u32 {
        (self.song.length / 1000) as u32
    }

    fn place(&self, now: u32) -> u32 {
        self.playing.map_or(self.at, |p| (self.at + now.wrapping_sub(p.since)).min(p.until))
    }

    /// Stops where it is, and tells the window how.
    fn stop(&mut self, how: u32) {
        self.at = self.place(user32::now_ms());
        music::stop_song(self.id);
        if let Some(window) = self.playing.take().and_then(|p| p.window) {
            user32::post_message(window as u32, MM_MCINOTIFY, how, self.id as u32);
        }
    }

    fn play(&mut self, from: Option<u32>, to: Option<u32>, window: Option<u16>) -> Result<(), u32> {
        let (from, until) = (from.unwrap_or(self.place(user32::now_ms())), to.unwrap_or(self.length()));
        if from > until || until > self.length() {
            return Err(OUT_OF_RANGE);
        }
        self.stop(SUPERSEDED);
        music::play_song(self.id, &self.song, from as u64 * 1000, until as u64 * 1000);
        (self.at, self.playing) = (from, Some(Playing { since: user32::now_ms(), until, window }));
        Ok(())
    }
}

/// Tells the windows about the songs that ended. Called each time the program looks at its messages or at the clock.
pub fn tell_ended() {
    let now = user32::now_ms();
    for song in SONGS.lock().unwrap().iter_mut() {
        if song.playing.is_some_and(|p| song.place(now) >= p.until) {
            song.stop(SUCCESSFUL);
        }
    }
}

fn open_song(path: &str, name: &str) -> Result<u16, u32> {
    let mut songs = SONGS.lock().unwrap();
    if songs.iter().any(|s| s.name.eq_ignore_ascii_case(name)) {
        return Err(DUPLICATE_ALIAS);
    }
    let place = files::host_path(&files::find(path).unwrap_or_else(|| path.into()));
    let song = music::read_song(&std::fs::read(place).map_err(|_| FILE_NOT_FOUND)?).ok_or(INVALID_FILE)?;
    let id = (1..).find(|id| !songs.iter().any(|s| s.id == *id)).unwrap_or(1);
    songs.push(Open { id, name: name.into(), song: Arc::new(song), at: 0, playing: None });
    Ok(id)
}

fn with_song<T>(id: u16, action: impl FnOnce(&mut Open) -> Result<T, u32>) -> Result<T, u32> {
    SONGS.lock().unwrap().iter_mut().find(|s| s.id == id).map_or(Err(INVALID_DEVICE_ID), action)
}

fn close_song(id: u16) -> Result<(), u32> {
    with_song(id, |song| {
        song.stop(ABORTED);
        Ok(())
    })?;
    SONGS.lock().unwrap().retain(|s| s.id != id);
    Ok(())
}

/// Waits for the end of a song, with the program stopped, as it asked.
fn wait_for(id: u16) {
    while with_song(id, |song| Ok(song.playing.is_some())) == Ok(true) {
        if !user32::shot_mode() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        user32::tick_virtual(5);
        tell_ended();
    }
}

fn is_song(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.ends_with(".mid") || path.ends_with(".rmi")
}

/// mciSendCommand(device, message, flags, parameters). The other devices do nothing, and say that they did it.
fn send_command(c: &mut Call) -> u32 {
    if !music::is_available() {
        return 0;
    }
    let (id, message, flags, p) = (c.w(0), c.w(1), c.l(2), c.ptr(3));
    match message {
        OPEN => open_command(flags, p),
        _ if with_song(id, |_| Ok(())).is_err() => Ok(()),
        _ => command(id, message, flags, p),
    }
    .err()
    .unwrap_or(0)
}

/// MCI_OPEN_PARMS: the number of the device at 4, its type at 8, the file at 12 and the name at 16.
fn open_command(flags: u32, p: u32) -> Result<(), u32> {
    const ELEMENT: u32 = 0x200;
    const ALIAS: u32 = 0x400;
    const TYPE_ID: u32 = 0x1000;
    const TYPE: u32 = 0x2000;
    if p == 0 {
        return Ok(());
    }
    let (kind, file) = unsafe { (rd32(p + 8), rd32(p + 12)) };
    let text = |flag: u32, far: u32| if flags & flag != 0 { text_at(far_to_linear(far)) } else { String::new() };
    let file = text(ELEMENT, file);
    let is_sequencer = match flags & (TYPE | TYPE_ID) {
        0 => is_song(&file),
        TYPE => text(TYPE, kind).eq_ignore_ascii_case("sequencer"),
        _ => kind & 0xFFFF == SEQUENCER,
    };
    if !is_sequencer {
        return Ok(());
    }
    if file.is_empty() {
        return Ok(()); // the device alone, which some programs open just to see whether it is there
    }
    let alias = text(ALIAS, unsafe { rd32(p + 16) });
    // through this function, the same file may be open twice
    let name = if alias.is_empty() { format!("{file}#{}", user32::now_ms()) } else { alias };
    let id = open_song(&file, &name)?;
    unsafe { wr16(p + 4, id) };
    Ok(())
}

/// The parameters start with the window to be told.
fn command(id: u16, message: u16, flags: u32, p: u32) -> Result<(), u32> {
    const TO_START: u32 = 0x100;
    const TIME_FORMAT: u32 = 0x400;
    let number = |at: u32| if p == 0 { 0 } else { unsafe { rd32(p + at) } };
    let window = (flags & NOTIFY != 0).then_some(number(0) as u16);
    match message {
        PLAY => {
            let given = |flag: u32, at: u32| (flags & flag != 0).then(|| number(at));
            with_song(id, |song| song.play(given(FROM, 4), given(TO, 8), window))?;
            if flags & WAIT != 0 {
                wait_for(id);
            }
            return Ok(());
        }
        CLOSE => close_song(id)?,
        STOP | PAUSE => with_song(id, |song| {
            song.stop(ABORTED);
            Ok(())
        })?,
        RESUME => with_song(id, |song| song.play(None, None, None))?,
        SEEK => with_song(id, |song| {
            let to = match flags & (TO_START | TO) {
                TO_START => 0,
                TO => number(4),
                _ => song.length(),
            };
            seek(song, to)
        })?,
        SET if flags & TIME_FORMAT != 0 && number(4) != 0 => return Err(BAD_TIME_FORMAT),
        SET => {}
        STATUS | CAPABILITY if p != 0 => {
            let item = number(8);
            let value = if message == STATUS { ask(id, item)? } else { capability(item)? };
            unsafe { wr32(p + 4, value) };
        }
        _ => return Err(UNSUPPORTED_FUNCTION),
    }
    if let Some(window) = window {
        user32::post_message(window as u32, MM_MCINOTIFY, SUCCESSFUL, id as u32);
    }
    Ok(())
}

fn seek(song: &mut Open, to: u32) -> Result<(), u32> {
    if to > song.length() {
        return Err(OUT_OF_RANGE);
    }
    song.stop(ABORTED);
    song.at = to;
    Ok(())
}

const LENGTH: u32 = 1;
const POSITION: u32 = 2;
const TRACKS: u32 = 3;
const MODE: u32 = 4;
const MEDIA: u32 = 5;
const FORMAT: u32 = 6;
const READY: u32 = 7;
const TRACK: u32 = 8;
/// MCI_SEQ_STATUS_PORT: where the notes go. Programs check that it is the MIDI Mapper.
const PORT: u32 = 0x4003;

/// The state of a song now. Some programs only ask for it, in a loop, until the song ends: it counts as a look at the
/// clock.
fn ask(id: u16, item: u32) -> Result<u32, u32> {
    user32::read_clock();
    tell_ended();
    with_song(id, |song| status(song, item))
}

fn status(song: &Open, item: u32) -> Result<u32, u32> {
    Ok(match item {
        LENGTH => song.length(),
        POSITION => song.place(user32::now_ms()),
        TRACKS | TRACK | MEDIA | READY => 1,
        MODE if song.playing.is_some() => MODE_PLAY,
        MODE => MODE_STOP,
        FORMAT => 0, // milliseconds
        PORT => MAPPER as u32,
        _ => return Err(UNSUPPORTED_FUNCTION),
    })
}

fn capability(item: u32) -> Result<u32, u32> {
    Ok(match item {
        2 | 5 | 8 => 1, // has sound, uses files, plays
        4 => SEQUENCER,
        1 | 3 | 6 | 7 | 9 => 0, // records, has video, is made of parts, ejects, saves
        _ => return Err(UNSUPPORTED_FUNCTION),
    })
}

/// The words of a command, where one between quotes may have spaces.
fn words(command: &str) -> Vec<String> {
    let (mut all, mut word, mut quoted) = (Vec::new(), String::new(), false);
    for letter in command.chars().chain([' ']) {
        match letter {
            '"' => quoted = !quoted,
            ' ' | '\t' if !quoted => all.extend((!word.is_empty()).then(|| std::mem::take(&mut word))),
            _ => word.push(letter),
        }
    }
    all
}

/// mciSendString(command, answer, size, window)
fn send_string(c: &mut Call) -> u32 {
    let (result, answer) = match text_command(&super::kernel_ext::path_arg(c, 0), c.w(3)) {
        Ok(answer) => (0, answer),
        Err(error) => (error, String::new()),
    };
    put_text(c.ptr(1), c.w(2) as usize, answer.as_bytes());
    result
}

fn text_command(command: &str, window: u16) -> Result<String, u32> {
    let all = words(command);
    let lower: Vec<String> = all.iter().map(|w| w.to_ascii_lowercase()).collect();
    let word = |i: usize| lower.get(i).map_or("", String::as_str);
    let after = |key: &str| lower.iter().skip(2).position(|w| w == key).and_then(|i| all.get(i + 3));
    let has = |key: &str| lower.iter().skip(2).any(|w| w == key);
    if (word(0), word(2)) == ("sysinfo", "quantity") {
        let one = word(1) == "waveaudio" || word(1) == "sequencer" && music::is_available();
        return Ok(if one { "1" } else { "0" }.into());
    }
    if !music::is_available() {
        return Err(INVALID_DEVICE_NAME);
    }
    if word(0) == "open" {
        let file = all.get(1).ok_or(INVALID_DEVICE_NAME)?;
        let (named, file) = match file.split_once('!') {
            Some((kind, file)) => (Some(kind), file),
            None => (after("type").map(String::as_str), file.as_str()),
        };
        if !named.map_or(is_song(file), |kind| kind.eq_ignore_ascii_case("sequencer")) {
            return Err(INVALID_DEVICE_NAME);
        }
        return open_song(file, after("alias").map_or(file, String::as_str)).map(|id| id.to_string());
    }
    if (word(0), word(1)) == ("close", "all") {
        let ids: Vec<u16> = SONGS.lock().unwrap().iter().map(|s| s.id).collect();
        return ids.into_iter().try_for_each(close_song).map(|()| String::new());
    }
    let name = all.get(1).ok_or(INVALID_DEVICE_NAME)?;
    let (id, is_new) = match id_of(name) {
        Some(id) => (id, false),
        // a file that is not open is opened just to be played
        None if word(0) == "play" && is_song(name) => (open_song(name, name)?, true),
        None => return Err(INVALID_DEVICE_NAME),
    };
    let number = |key: &str| after(key).map(|n| n.parse().map_err(|_| OUT_OF_RANGE)).transpose();
    let flags = if has("notify") { NOTIFY } else { 0 };
    let simple = |message: u16| command_for_text(id, message, flags, window);
    match word(0) {
        "play" => {
            let (from, to) = (number("from")?, number("to")?);
            let from = from.or(is_new.then_some(0));
            with_song(id, |song| song.play(from, to, has("notify").then_some(window)))?;
            if has("wait") {
                wait_for(id);
            }
        }
        "stop" => simple(STOP)?,
        "pause" => simple(PAUSE)?,
        "resume" => simple(RESUME)?,
        "close" => simple(CLOSE)?,
        "seek" => with_song(id, |song| {
            let to = match after("to").map(|w| w.to_ascii_lowercase()).as_deref() {
                Some("start") => 0,
                Some("end") => song.length(),
                Some(n) => n.parse().map_err(|_| OUT_OF_RANGE)?,
                None => return Err(OUT_OF_RANGE),
            };
            seek(song, to)
        })?,
        "set" if has("format") && !(has("ms") || has("milliseconds")) => return Err(BAD_TIME_FORMAT),
        "set" => {}
        "status" => {
            let item = match (word(2), word(3)) {
                ("length", _) => LENGTH,
                ("position", _) => POSITION,
                ("mode", _) => MODE,
                ("ready", _) => READY,
                ("media", _) => MEDIA,
                ("time", "format") => FORMAT,
                ("number", _) => TRACKS,
                ("current", _) => TRACK,
                ("port", _) => PORT,
                _ => return Err(UNSUPPORTED_FUNCTION),
            };
            let value = ask(id, item)?;
            return Ok(match item {
                MODE => if value == MODE_PLAY { "playing" } else { "stopped" }.into(),
                READY | MEDIA => "true".into(),
                FORMAT => "milliseconds".into(),
                PORT => "mapper".into(),
                _ => value.to_string(),
            });
        }
        _ => return Err(UNRECOGNIZED_COMMAND),
    }
    Ok(String::new())
}

/// A command without parameters, which only has a window to tell.
fn command_for_text(id: u16, message: u16, flags: u32, window: u16) -> Result<(), u32> {
    let parameters = [window as u32, 0, 0, 0];
    command(id, message, flags, parameters.as_ptr() as usize as u32)
}

fn id_of(name: &str) -> Option<u16> {
    SONGS.lock().unwrap().iter().find(|s| s.name.eq_ignore_ascii_case(name)).map(|s| s.id)
}

fn get_device_id(c: &mut Call) -> u32 {
    id_of(&super::kernel_ext::path_arg(c, 0)).unwrap_or(0) as u32
}

/// mciExecute(command): whether it was done.
fn execute(c: &mut Call) -> u32 {
    text_command(&super::kernel_ext::path_arg(c, 0), 0).is_ok() as u32
}

fn error_text(c: &mut Call) -> u32 {
    let text: &[u8] = match c.l(0) {
        FILE_NOT_FOUND => b"The file was not found.",
        INVALID_FILE => b"The file cannot be played.",
        OUT_OF_RANGE => b"The number is out of range.",
        UNRECOGNIZED_COMMAND | UNSUPPORTED_FUNCTION => b"The device does not know this command.",
        _ => b"This device is not available.",
    };
    put_text(c.ptr(1), c.w(2) as usize, text);
    1
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "MMSYSTEM", name: "MIDIOUTGETNUMDEVS", sig: "", f: count },
    Impl { module: "MMSYSTEM", name: "MIDIOUTGETDEVCAPS", sig: "wpw", f: capabilities },
    Impl { module: "MMSYSTEM", name: "MIDIOUTOPEN", sig: "pwlll", f: open },
    Impl { module: "MMSYSTEM", name: "MIDIOUTCLOSE", sig: "w", f: close },
    Impl { module: "MMSYSTEM", name: "MIDIOUTRESET", sig: "w", f: reset },
    Impl { module: "MMSYSTEM", name: "MIDIOUTSHORTMSG", sig: "wl", f: short_message },
    Impl { module: "MMSYSTEM", name: "MIDIOUTLONGMSG", sig: "wpw", f: long_message },
    Impl { module: "MMSYSTEM", name: "MIDIOUTPREPAREHEADER", sig: "wpw", f: prepare },
    Impl { module: "MMSYSTEM", name: "MIDIOUTUNPREPAREHEADER", sig: "wpw", f: unprepare },
    Impl { module: "MMSYSTEM", name: "MIDIOUTSETVOLUME", sig: "wl", f: set_volume },
    Impl { module: "MMSYSTEM", name: "MIDIOUTGETVOLUME", sig: "wp", f: get_volume },
    Impl { module: "MMSYSTEM", name: "MIDIOUTMESSAGE", sig: "wwll", f: nothing_to_do },
    Impl { module: "MMSYSTEM", name: "MIDIOUTCACHEPATCHES", sig: "wwpw", f: nothing_to_do },
    Impl { module: "MMSYSTEM", name: "MIDIOUTCACHEDRUMPATCHES", sig: "wwpw", f: nothing_to_do },
    Impl { module: "MMSYSTEM", name: "MCISENDCOMMAND", sig: "wwll", f: send_command },
    Impl { module: "MMSYSTEM", name: "MCISENDSTRING", sig: "ppww", f: send_string },
    Impl { module: "MMSYSTEM", name: "MCIEXECUTE", sig: "p", f: execute },
    Impl { module: "MMSYSTEM", name: "MCIGETDEVICEID", sig: "p", f: get_device_id },
    Impl { module: "MMSYSTEM", name: "MCIGETERRORSTRING", sig: "lpw", f: error_text },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_between_quotes_is_one_word() {
        assert_eq!(words(r#"open "C:\MY SONG.MID"  type sequencer"#), ["open", "C:\\MY SONG.MID", "type", "sequencer"]);
    }

    #[test]
    fn a_song_advances_with_the_clock() {
        let song = Arc::new(Song { events: Vec::new(), length: 9_000_000 });
        let playing = Some(Playing { since: 100, until: 5000, window: None });
        let mut open = Open { id: 1, name: "x".into(), song, at: 2000, playing };
        assert_eq!([open.place(100), open.place(1100), open.place(9000)], [2000, 3000, 5000]);
        open.playing = None;
        assert_eq!(open.place(9000), 2000);
        assert_eq!(status(&open, LENGTH), Ok(9000));
        assert_eq!(status(&open, PORT), Ok(0xFFFF));
    }

    #[test]
    fn a_song_that_is_only_asked_about_ends() {
        let song = Arc::new(Song { events: Vec::new(), length: 0 });
        let playing = Some(Playing { since: user32::now_ms(), until: 0, window: None });
        SONGS.lock().unwrap().push(Open { id: 900, name: "asked".into(), song, at: 0, playing });
        assert_eq!(ask(900, MODE), Ok(MODE_STOP));
        SONGS.lock().unwrap().retain(|s| s.id != 900);
    }
}
