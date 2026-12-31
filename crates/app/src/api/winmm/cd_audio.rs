//! The music of the disc, through the commands of the Media Control Interface (MCI). Only what games ask for.

use std::sync::Arc;

use wintux_core::cue::{SECTORS_IN_A_SECOND, WHOLE, time_in_track, track_time};
use wintux_core::text::decode;

use crate::api::error::{FALSE, TRUE};
use crate::file::Image;
use crate::folder::Disc;
use crate::guest::Address;
use crate::music::{self, DEVICE, Place};
use crate::sequencer;

use super::{film, midi, wave_audio};
use crate::state;

const OPEN: u32 = 0x0803;
pub(super) const CLOSE: u32 = 0x0804;
pub(super) const PLAY: u32 = 0x0806;
pub(super) const SEEK: u32 = 0x0807;
pub(super) const STOP: u32 = 0x0808;
pub(super) const PAUSE: u32 = 0x0809;
pub(super) const SET: u32 = 0x080D;
pub(super) const STATUS: u32 = 0x0814;
pub(super) const STATUS_ITEM: u32 = 0x100;

pub(super) const NOTIFY: u32 = 0x1;
pub(super) const WAIT: u32 = 0x2;
pub(super) const FROM: u32 = 0x4;
pub(super) const TO: u32 = 0x8;
pub(super) const OPEN_TYPE_ID: u32 = 0x1000;
pub(super) const OPEN_TYPE: u32 = 0x2000;
pub(super) const SET_TIME_FORMAT: u32 = 0x400;

const MILLISECONDS: u32 = 0;
/// Minutes, seconds and sectors: the format of a disc that was just opened.
const MINUTES: u32 = 2;
/// The format of times that has the track, then minutes, seconds and sectors in it.
const TRACK_TIMES: u32 = 10;
const CD_AUDIO: u32 = 516;
const ALL_DEVICES: u32 = 0xFFFF;

pub(super) const INVALID_DEVICE_ID: u32 = 257;
pub(super) const UNSUPPORTED_FUNCTION: u32 = 274;
pub(super) const OUT_OF_RANGE: u32 = 282;
pub(super) const BAD_TIME_FORMAT: u32 = 293;
pub(super) const DEVICE_NOT_INSTALLED: u32 = 306;

pub extern "stdcall" fn mci_send_command(device: u32, message: u32, flags: u32, parameters: u32) -> u32 {
    let parameters = Address(parameters);
    match command(device, message, flags, parameters) {
        Ok(()) => {
            // Play tells when it ends; the others, at once.
            if flags & NOTIFY != 0
                && message != PLAY
                && let Ok(window) = parameters.read_u32()
            {
                // What was just opened has its number in the answer.
                let opened = parameters.after(4).and_then(|at| at.read_u32()).ok().filter(|_| message == OPEN);
                music::tell_from(window, music::SUCCESSFUL, opened.unwrap_or(device));
            }
            0
        }
        Err(code) => code,
    }
}

pub(super) fn not_found(what: &str) {
    state::get().report.add_not_found(format!("winmm.dll: mciSendCommandA, {what}"));
}

fn command(device: u32, message: u32, flags: u32, parameters: Address) -> Result<(), u32> {
    if message == OPEN {
        return open(flags, parameters);
    }
    if device == sequencer::DEVICE {
        return midi::command(message, flags, parameters);
    }
    if device == film::DEVICE {
        return film::command(message, flags, parameters);
    }
    if wave_audio::is_device(device) {
        return wave_audio::command(device, message, flags, parameters);
    }
    let mut player = state::get().music();
    if !(player.is_open && (device == DEVICE || device == ALL_DEVICES && message == CLOSE)) {
        return Err(INVALID_DEVICE_ID);
    }
    match message {
        CLOSE => {
            player.stop();
            player.is_open = false;
        }
        STOP | PAUSE => player.stop(),
        SET if flags & !(NOTIFY | WAIT) == SET_TIME_FORMAT => {
            let [_, format] = parameters.read_numbers().map_err(|_| OUT_OF_RANGE)?;
            if !matches!(format, MILLISECONDS | TRACK_TIMES) {
                not_found(&format!("the format of times {format} of the music of the disc"));
                return Err(BAD_TIME_FORMAT);
            }
            player.has_track_times = format == TRACK_TIMES;
            player.has_milliseconds = format == MILLISECONDS;
        }
        PLAY if flags & WAIT == 0 => {
            if !player.has_track_times {
                not_found("the music of the disc, with times that are not in tracks");
                return Err(BAD_TIME_FORMAT);
            }
            let disc = music_disc()?;
            let [window, from, to] = parameters.read_numbers().map_err(|_| OUT_OF_RANGE)?;
            let from = if flags & FROM == 0 { player.place(&disc).unwrap_or_default() } else { place(&disc, from)? };
            let until = if flags & TO == 0 { end(&disc) } else { place(&disc, to)? };
            if from > until {
                return Err(OUT_OF_RANGE);
            }
            player.play(disc, from, until, (flags & NOTIFY != 0).then_some(window));
            crate::sound::start();
        }
        // The game is not told when it is there: it is there at once.
        SEEK if flags & !(WAIT | NOTIFY) == TO => {
            let disc = music_disc()?;
            let [_, to] = parameters.read_numbers().map_err(|_| OUT_OF_RANGE)?;
            player.seek(Arc::clone(&disc), place(&disc, to)?);
        }
        STATUS if flags & STATUS_ITEM != 0 => {
            const LENGTH: u32 = 1;
            const POSITION: u32 = 2;
            const OF_TRACK: u32 = 0x10;
            const NUMBER_OF_TRACKS: u32 = 3;
            const MODE: u32 = 4;
            const HAS_DISC: u32 = 5;
            const TIME_FORMAT: u32 = 6;
            const READY: u32 = 7;
            const CURRENT_TRACK: u32 = 8;
            const STOPPED: u32 = 525;
            const PLAYING: u32 = 526;
            const KIND_OF_TRACK: u32 = 0x4001;
            const MUSIC: u32 = 1088;
            const NOT_MUSIC: u32 = 1089;
            let [_, _, item, track] = parameters.read_numbers().map_err(|_| OUT_OF_RANGE)?;
            let answer = match item {
                LENGTH => {
                    let sectors = if flags & OF_TRACK != 0 { length(track)? } else { whole_length()? };
                    if player.has_milliseconds { in_milliseconds(sectors) } else { in_minutes(sectors) }
                }
                POSITION if player.has_milliseconds => {
                    not_found("the place in the disc, in milliseconds");
                    return Err(BAD_TIME_FORMAT);
                }
                // Before anything was played, the start of the music.
                POSITION if flags & OF_TRACK == 0 => {
                    let disc = music_disc()?;
                    let at = player.place(&disc).unwrap_or_default();
                    let number = disc.music.get(at.track).map_or(0, |track| track.number);
                    track_time(number, at.byte)
                }
                // The start of a track, which must exist.
                POSITION => {
                    length(track)?;
                    track_time(u8::try_from(track).map_err(|_| OUT_OF_RANGE)?, 0)
                }
                KIND_OF_TRACK if flags & OF_TRACK != 0 => {
                    length(track)?;
                    let disc = state::get().folder.disc();
                    let is_music = matches!(disc.as_deref(), Some(Disc::Image(image))
                        if image.music.iter().any(|music| u32::from(music.number) == track));
                    if is_music { MUSIC } else { NOT_MUSIC }
                }
                // The data track is the first one, and the music comes after it.
                NUMBER_OF_TRACKS => match state::get().folder.disc().as_deref() {
                    Some(Disc::Image(image)) => image.music.last().map_or(1, |track| track.number.into()),
                    _ => 1,
                },
                MODE if player.is_playing() => PLAYING,
                MODE => STOPPED,
                HAS_DISC => state::get().folder.disc().is_some().into(),
                CURRENT_TRACK => {
                    let disc = music_disc()?;
                    let at = player.place(&disc).unwrap_or_default();
                    disc.music.get(at.track).map_or(0, |track| track.number.into())
                }
                TIME_FORMAT if player.has_track_times => TRACK_TIMES,
                TIME_FORMAT if player.has_milliseconds => MILLISECONDS,
                TIME_FORMAT => MINUTES,
                READY => TRUE.cast_unsigned(),
                _ => {
                    not_found(&format!(
                        "the status {item:#x} with the flags {flags:#x}, of the track {track}, of the disc"
                    ));
                    return Err(UNSUPPORTED_FUNCTION);
                }
            };
            parameters.after(4).and_then(|to| to.write_numbers(&[answer])).map_err(|_| OUT_OF_RANGE)?;
        }
        _ => {
            not_found(&format!("the command {message:#x} with the flags {flags:#x}, for the music of the disc"));
            return Err(UNSUPPORTED_FUNCTION);
        }
    }
    Ok(())
}

/// Whether the program gave a file in the place of the kind of device, which its extension then tells.
fn is_file_as_kind(flags: u32, kind: u32) -> bool {
    flags & (OPEN_TYPE | OPEN_TYPE_ID | midi::OPEN_ELEMENT) == OPEN_TYPE
        && Address(kind).read_text(260).ok().flatten().is_some_and(|name| name.contains(&b'.'))
}

/// Only the drive of music is there.
fn open(flags: u32, parameters: Address) -> Result<(), u32> {
    let [_, _, kind, element] = parameters.read_numbers().map_err(|_| OUT_OF_RANGE)?;
    let (flags, element) =
        if is_file_as_kind(flags, kind) { (flags & !OPEN_TYPE | midi::OPEN_ELEMENT, kind) } else { (flags, element) };
    if midi::is_for_sequencer(flags, kind, element) {
        return midi::open(flags, parameters, element);
    }
    if film::is_for_film(flags, kind, element) {
        return film::open(flags, parameters, element);
    }
    if wave_audio::is_for_wave(flags, kind, element) {
        return wave_audio::open(parameters, element);
    }
    // The number counts only with the name, which it replaces.
    let name = match flags & (OPEN_TYPE | OPEN_TYPE_ID) {
        OPEN_TYPE => Address(kind).read_text(64).ok().flatten().map(|name| decode(&name)),
        both if both == OPEN_TYPE | OPEN_TYPE_ID && kind & 0xFFFF == CD_AUDIO => Some("cdaudio".to_owned()),
        _ => None,
    };
    if !name.as_deref().is_some_and(|name| name.eq_ignore_ascii_case("cdaudio")) {
        let name = name.unwrap_or_else(|| format!("of the kind {kind:#x}"));
        not_found(&format!("the device {name}"));
        return Err(DEVICE_NOT_INSTALLED);
    }
    parameters.after(4).and_then(|to| to.write_numbers(&[DEVICE])).map_err(|_| OUT_OF_RANGE)?;
    open_drive();
    Ok(())
}

pub(super) fn open_drive() {
    let mut player = state::get().music();
    player.is_open = true;
    player.has_milliseconds = false;
}

/// A time in a track, which must be one of music.
fn place(disc: &Image, time: u32) -> Result<Place, u32> {
    let (number, byte) = time_in_track(time);
    let track = disc.music.iter().position(|track| track.number == number).ok_or(OUT_OF_RANGE)?;
    let length = disc.music[track].end.saturating_sub(disc.music[track].start);
    if byte > length {
        return Err(OUT_OF_RANGE);
    }
    Ok(Place { track, byte })
}

/// The image of the disc, when it has music.
fn music_disc() -> Result<Arc<Image>, u32> {
    match state::get().folder.disc().as_deref() {
        Some(Disc::Image(image)) if !image.music.is_empty() => Ok(Arc::clone(image)),
        _ => {
            not_found("the music of the disc, which has none: only a sheet .cue tells where it is");
            Err(OUT_OF_RANGE)
        }
    }
}

/// The length of the disc, in sectors.
fn whole_length() -> Result<u64, u32> {
    match state::get().folder.disc().as_deref() {
        Some(Disc::Image(image)) => {
            let music = image.music.iter().map(|track| track.end.saturating_sub(track.start) / u64::from(WHOLE));
            let has_data = image.music.iter().all(|track| track.number != 1);
            Ok(music.sum::<u64>() + if has_data { image.sectors } else { 0 })
        }
        _ => Err(OUT_OF_RANGE),
    }
}

/// The length of a track, in sectors.
/// The one of the data, the first, has a length too: Icarus asks for all of them, and stops at an error.
fn length(number: u32) -> Result<u64, u32> {
    match state::get().folder.disc().as_deref() {
        Some(Disc::Image(image)) if number == 1 && image.music.iter().all(|track| track.number != 1) => {
            Some(image.sectors)
        }
        Some(Disc::Image(image)) => image
            .music
            .iter()
            .find(|track| u32::from(track.number) == number)
            .map(|track| track.end.saturating_sub(track.start) / u64::from(WHOLE)),
        _ => None,
    }
    .ok_or(OUT_OF_RANGE)
}

fn in_milliseconds(sectors: u64) -> u32 {
    u32::try_from(sectors * 1000 / SECTORS_IN_A_SECOND).unwrap_or(u32::MAX)
}

/// Minutes, seconds and sectors, from the lowest byte.
fn in_minutes(sectors: u64) -> u32 {
    let seconds = sectors / SECTORS_IN_A_SECOND;
    let [minutes, seconds, sectors] = [seconds / 60, seconds % 60, sectors % SECTORS_IN_A_SECOND]
        .map(|part| u32::try_from(part).unwrap_or(0xFF).min(0xFF));
    minutes | seconds << 8 | sectors << 16
}

/// The end of the last track.
fn end(disc: &Image) -> Place {
    let last = disc.music.len().saturating_sub(1);
    let byte = disc.music.last().map_or(0, |track| track.end.saturating_sub(track.start));
    Place { track: last, byte: byte - byte % u64::from(WHOLE) }
}

/// The text of an error of `mci_send_command`, cut to the size of the place. `FALSE` for an unknown error.
pub extern "stdcall" fn mci_get_error_string(error: u32, to: Address, size: u32) -> i32 {
    let text: &[u8] = match error {
        INVALID_DEVICE_ID => b"Invalid device ID.",
        UNSUPPORTED_FUNCTION => b"The device does not do what was asked.",
        midi::CANNOT_LOAD => b"The file cannot be loaded.",
        OUT_OF_RANGE => b"The value is out of range.",
        BAD_TIME_FORMAT => b"The time format is not valid.",
        DEVICE_NOT_INSTALLED => b"The device is not installed.",
        _ => return FALSE,
    };
    let Some(room) = (size as usize).checked_sub(1) else { return FALSE };
    let mut text = text[..text.len().min(room)].to_vec();
    text.push(0);
    if to.write(&text).is_ok() { TRUE } else { FALSE }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_are_given_in_both_formats() {
        // Two minutes, three seconds and 15 sectors.
        let sectors = (2 * 60 + 3) * SECTORS_IN_A_SECOND + 15;
        assert_eq!(in_milliseconds(sectors), 123_200);
        assert_eq!(in_minutes(sectors), 0x000F_0302);
    }
}
