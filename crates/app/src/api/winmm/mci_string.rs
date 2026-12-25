//! `mciSendStringA`: the commands of the music of the disc written as text. Each one is turned into the one of
//! `mciSendCommandA`, with its numbers in a block of the memory of the game, and its answer into text.

use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::api::kernel32::heaps;
use crate::guest::Address;
use crate::music::DEVICE;
use crate::state;

use super::cd_audio::{
    self, CLOSE, FROM, NOTIFY, OUT_OF_RANGE, PAUSE, PLAY, SET, SET_TIME_FORMAT, STATUS, STATUS_ITEM, STOP, TO,
    UNSUPPORTED_FUNCTION, WAIT, mci_send_command,
};

const INVALID_DEVICE_NAME: u32 = 263;
const MISSING_PARAMETER: u32 = 273;
const PARAMETER_OVERFLOW: u32 = 299;

/// The name that the game gave to the drive when it opened it: `cdaudio` without an alias.
static NAME: Mutex<Option<String>> = Mutex::new(None);

fn name() -> MutexGuard<'static, Option<String>> {
    NAME.lock().unwrap_or_else(PoisonError::into_inner)
}

fn not_found(what: &str) {
    state::get().report.add_not_found(format!("winmm.dll: mciSendStringA, {what}"));
}

/// Gives the answer in `to`, when there is a place for it. `window` is told when it ends, with `notify`.
pub extern "stdcall" fn mci_send_string(command: Address, to: Address, size: u32, window: u32) -> u32 {
    let Some(text) = command.read_text(1024).ok().flatten() else { return MISSING_PARAMETER };
    let text = String::from_utf8_lossy(&text).to_ascii_lowercase();
    let words: Vec<&str> = text.split_ascii_whitespace().collect();
    match run(&words, window) {
        Ok(answer) => {
            if to == Address(0) {
                return 0;
            }
            let Some(room) = (size as usize).checked_sub(1) else { return PARAMETER_OVERFLOW };
            if answer.len() > room {
                return PARAMETER_OVERFLOW;
            }
            let bytes = [answer.as_bytes(), &[0]].concat();
            if to.write(&bytes).is_ok() { 0 } else { OUT_OF_RANGE }
        }
        Err(code) => code,
    }
}

fn run(words: &[&str], window: u32) -> Result<String, u32> {
    let (Some(&verb), Some(&device)) = (words.first(), words.get(1)) else { return Err(MISSING_PARAMETER) };
    let has = |word: &str| words[2..].contains(&word);
    let after = |word: &str| words.iter().position(|&found| found == word).and_then(|at| words.get(at + 1)).copied();
    let mut flags = if has("notify") { NOTIFY } else { 0 } | if has("wait") { WAIT } else { 0 };
    if verb == "open" {
        return open(device, after("type"), after("alias"));
    }
    if verb == "status" && device == "cdaudio" && name().is_none() {
        return status_of_closed(&words[2..], flags, window);
    }
    let is_ours = name().as_deref() == Some(device) || verb == "close" && device == "all";
    if !is_ours {
        return Err(INVALID_DEVICE_NAME);
    }
    match verb {
        "close" | "stop" | "pause" => {
            let message = match verb {
                "close" => CLOSE,
                "stop" => STOP,
                _ => PAUSE,
            };
            send(message, flags, [window, 0, 0, 0])?;
            if verb == "close" {
                *name() = None;
            }
            Ok(String::new())
        }
        "set" if words.get(2..4) == Some(&["time", "format"][..]) => {
            const FORMATS: [(&str, u32); 4] = [("milliseconds", 0), ("ms", 0), ("msf", 2), ("tmsf", 10)];
            let format = words.get(4).and_then(|word| FORMATS.iter().find(|(name, _)| name == word));
            let Some(&(_, format)) = format else { return Err(MISSING_PARAMETER) };
            send(SET, flags | SET_TIME_FORMAT, [window, format, 0, 0]).map(|_| String::new())
        }
        "play" => {
            let mut times = [window, 0, 0, 0];
            for (word, flag, at) in [("from", FROM, 1), ("to", TO, 2)] {
                if let Some(time) = after(word) {
                    times[at] = track_time(time).ok_or(OUT_OF_RANGE)?;
                    flags |= flag;
                }
            }
            send(PLAY, flags, times).map(|_| String::new())
        }
        "status" => status(&words[2..], flags, window),
        _ => {
            not_found(&words.join(" "));
            Err(UNSUPPORTED_FUNCTION)
        }
    }
}

/// Only the drive of music: its number is the answer.
fn open(element: &str, kind: Option<&str>, alias: Option<&str>) -> Result<String, u32> {
    let kind = kind.unwrap_or(element);
    if kind != "cdaudio" {
        not_found(&format!("the device {kind}"));
        return Err(cd_audio::DEVICE_NOT_INSTALLED);
    }
    cd_audio::open_drive();
    *name() = Some(alias.unwrap_or("cdaudio").to_owned());
    Ok(DEVICE.to_string())
}

/// Windows opens the drive by itself for a command that names it, and closes it after. Atria II asks how the music goes
/// before it opens the drive, and never plays it without an answer.
fn status_of_closed(item: &[&str], flags: u32, window: u32) -> Result<String, u32> {
    /// `MCIERR_NOTIFY_ON_AUTO_OPEN`: nothing would be open to tell.
    const NOTIFY_OF_CLOSED: u32 = 300;
    if flags & NOTIFY != 0 {
        return Err(NOTIFY_OF_CLOSED);
    }
    let was_open = state::get().music().is_open;
    if !was_open {
        cd_audio::open_drive();
    }
    let answer = status(item, flags, window);
    state::get().music().is_open = was_open;
    answer
}

fn status(item: &[&str], flags: u32, window: u32) -> Result<String, u32> {
    const LENGTH: u32 = 1;
    const POSITION: u32 = 2;
    const NUMBER_OF_TRACKS: u32 = 3;
    const MODE: u32 = 4;
    const READY: u32 = 7;
    const CURRENT_TRACK: u32 = 8;
    const KIND_OF_TRACK: u32 = 0x4001;
    const MUSIC: u32 = 1088;
    const OF_TRACK: u32 = 0x10;
    const STOPPED: u32 = 525;
    let (asked, track) = match item {
        ["mode", ..] => (MODE, None),
        ["ready", ..] => (READY, None),
        ["number", "of", "tracks", ..] => (NUMBER_OF_TRACKS, None),
        ["current", "track", ..] => (CURRENT_TRACK, None),
        ["type", "track", number, ..] => (KIND_OF_TRACK, Some(number.parse().map_err(|_| OUT_OF_RANGE)?)),
        ["position", "track", number, ..] => (POSITION, Some(number.parse().map_err(|_| OUT_OF_RANGE)?)),
        ["position", ..] => (POSITION, None),
        ["length", "track", number, ..] => (LENGTH, Some(number.parse().map_err(|_| OUT_OF_RANGE)?)),
        _ => {
            not_found(&format!("status {}", item.join(" ")));
            return Err(UNSUPPORTED_FUNCTION);
        }
    };
    let flags = flags | STATUS_ITEM | if track.is_some() { OF_TRACK } else { 0 };
    let [_, answer, ..] = send(STATUS, flags, [window, 0, asked, track.unwrap_or(0)])?;
    let [first, second, third, fourth] = answer.to_le_bytes();
    Ok(match asked {
        MODE if answer == STOPPED => "stopped".to_owned(),
        MODE => "playing".to_owned(),
        READY => if answer == 0 { "false" } else { "true" }.to_owned(),
        KIND_OF_TRACK => if answer == MUSIC { "audio" } else { "other" }.to_owned(),
        // Track, minutes, seconds and sectors, from the lowest byte.
        POSITION => format!("{first:02}:{second:02}:{third:02}:{fourth:02}"),
        LENGTH if state::get().music().has_milliseconds => answer.to_string(),
        LENGTH => format!("{first:02}:{second:02}:{third:02}"),
        _ => answer.to_string(),
    })
}

/// A time in a track, as `track:minutes:seconds:sectors`, where the parts at the end may be missing.
fn track_time(text: &str) -> Option<u32> {
    let mut time = 0;
    for (index, part) in text.split(':').enumerate() {
        let part: u8 = part.parse().ok()?;
        time |= u32::from(part) << (8 * u32::try_from(index).ok().filter(|&index| index < 4)?);
    }
    Some(time)
}

/// Sends the command with its numbers, and gives them back as the command left them.
fn send(message: u32, flags: u32, numbers: [u32; 4]) -> Result<[u32; 4], u32> {
    let heap = heaps::process_heap().map_err(|_| OUT_OF_RANGE)?;
    let block = heaps::allocate(heap, 0, 16).map_err(|_| OUT_OF_RANGE)?;
    let result =
        Address(block).write_numbers(&numbers).map_err(|_| OUT_OF_RANGE).and_then(|()| {
            match mci_send_command(DEVICE, message, flags, block) {
                0 => Address(block).read_numbers().map_err(|_| OUT_OF_RANGE),
                code => Err(code),
            }
        });
    // It was just made.
    let _ = heaps::free(heap, block);
    result
}

/// The number of the drive, by the name that the game gave to it, or zero.
pub extern "stdcall" fn mci_get_device_id(name_at: Address) -> u32 {
    let text = name_at.read_text(260).ok().flatten().unwrap_or_default();
    let text = String::from_utf8_lossy(&text).to_ascii_lowercase();
    if name().as_deref() == Some(text.as_str()) { crate::music::DEVICE } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_in_tracks_are_read_as_text() {
        assert_eq!(track_time("3"), Some(3));
        assert_eq!(track_time("2:01:30:05"), Some(0x051E_0102));
        assert_eq!(track_time("1:2:3:4:5"), None);
        assert_eq!(track_time("x"), None);
    }
}
