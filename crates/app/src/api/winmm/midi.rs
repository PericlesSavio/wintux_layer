//! The MIDI sequencer, through the commands of the Media Control Interface (MCI): a song of a `.mid` file is opened,
//! played and stopped. Times are in milliseconds.

use std::sync::Arc;

use wintux_core::midi::Song;
use wintux_core::text::decode;

use crate::api::kernel32::{locate_existing, read_path};
use crate::guest::Address;
use crate::sequencer::{DEVICE, Sequencer};
use crate::state;

use super::cd_audio::{
    BAD_TIME_FORMAT, CLOSE, DEVICE_NOT_INSTALLED, FROM, INVALID_DEVICE_ID, NOTIFY, OPEN_TYPE, OPEN_TYPE_ID,
    OUT_OF_RANGE, PAUSE, PLAY, SET, SET_TIME_FORMAT, STOP, TO, UNSUPPORTED_FUNCTION, WAIT, not_found,
};

const SEEK: u32 = 0x0807;
const STATUS: u32 = 0x0814;

pub const OPEN_ELEMENT: u32 = 0x200;
const SEEK_TO_START: u32 = 0x100;
const STATUS_ITEM: u32 = 0x100;

const SEQUENCER: u32 = 523;
const MILLISECONDS: u32 = 0;
const LENGTH: u32 = 1;
const POSITION: u32 = 2;
pub const MODE: u32 = 4;
const READY: u32 = 7;
const TIME_FORMAT: u32 = 6;
pub const MODE_STOP: u32 = 525;
pub const MODE_PLAY: u32 = 526;
pub const CANNOT_LOAD: u32 = 266;

/// Whether an open is for the sequencer: by the number or the name of its kind, or by a `.mid` file alone.
pub fn is_for_sequencer(flags: u32, kind: u32, element: u32) -> bool {
    match flags & (OPEN_TYPE | OPEN_TYPE_ID) {
        OPEN_TYPE => Address(kind)
            .read_text(64)
            .ok()
            .flatten()
            .is_some_and(|name| decode(&name).eq_ignore_ascii_case("sequencer")),
        both if both == OPEN_TYPE | OPEN_TYPE_ID => kind & 0xFFFF == SEQUENCER,
        _ => {
            flags & OPEN_ELEMENT != 0
                && Address(element).read_text(260).ok().flatten().is_some_and(|name| {
                    let name = decode(&name).to_ascii_lowercase();
                    name.ends_with(".mid") || name.ends_with(".rmi")
                })
        }
    }
}

/// Opens the sequencer, with the song of a file if one is given.
pub fn open(flags: u32, parameters: Address, element: u32) -> Result<(), u32> {
    if let Err(problem) = Sequencer::prepare() {
        state::get().report.add_not_found(format!("MIDI music: {problem}"));
        return Err(DEVICE_NOT_INSTALLED);
    }
    let song = if flags & OPEN_ELEMENT == 0 { None } else { Some(read_song(element)?) };
    let mut sequencer = state::get().sequencer();
    if sequencer.is_open {
        sequencer.stop();
    }
    (sequencer.song, sequencer.stopped_at, sequencer.is_open) = (song, 0, true);
    parameters.after(4).and_then(|to| to.write_numbers(&[DEVICE])).map_err(|_| OUT_OF_RANGE)
}

fn read_song(element: u32) -> Result<Arc<Song>, u32> {
    let data =
        read_path(Address(element)).and_then(|path| Ok(locate_existing(&path)?.read()?)).map_err(|_| CANNOT_LOAD)?;
    Song::read(&data).map(Arc::new).map_err(|_| CANNOT_LOAD)
}

fn microseconds(milliseconds: u32) -> u64 {
    u64::from(milliseconds) * 1000
}

fn milliseconds(microseconds: u64) -> u32 {
    u32::try_from(microseconds / 1000).unwrap_or(u32::MAX)
}

pub fn command(message: u32, flags: u32, parameters: Address) -> Result<(), u32> {
    let mut sequencer = state::get().sequencer();
    if !sequencer.is_open {
        return Err(INVALID_DEVICE_ID);
    }
    let length = sequencer.song.as_ref().map_or(0, |song| song.length);
    match message {
        CLOSE => {
            sequencer.stop();
            *sequencer = Sequencer::default();
        }
        STOP | PAUSE => sequencer.stop(),
        SEEK => {
            let [_, to] = parameters.read_numbers().map_err(|_| OUT_OF_RANGE)?;
            sequencer.stop();
            sequencer.stopped_at = match flags & (SEEK_TO_START | TO) {
                SEEK_TO_START => 0,
                TO => microseconds(to).min(length),
                _ => length,
            };
        }
        SET if flags & !(NOTIFY | WAIT) == SET_TIME_FORMAT => {
            let [_, format] = parameters.read_numbers().map_err(|_| OUT_OF_RANGE)?;
            if format != MILLISECONDS {
                not_found(&format!("the format of times {format} of the sequencer"));
                return Err(BAD_TIME_FORMAT);
            }
        }
        STATUS if flags & STATUS_ITEM != 0 => {
            let [_, _, item] = parameters.read_numbers().map_err(|_| OUT_OF_RANGE)?;
            let value = match item {
                LENGTH => milliseconds(length),
                POSITION => milliseconds(sequencer.time()),
                MODE if sequencer.is_playing() => MODE_PLAY,
                MODE => MODE_STOP,
                READY => 1,
                TIME_FORMAT => MILLISECONDS,
                _ => {
                    not_found(&format!("the state {item} of the sequencer"));
                    return Err(UNSUPPORTED_FUNCTION);
                }
            };
            parameters.after(4).and_then(|to| to.write_numbers(&[value])).map_err(|_| OUT_OF_RANGE)?;
        }
        PLAY if flags & WAIT == 0 => {
            let [window, from, to] = parameters.read_numbers().map_err(|_| OUT_OF_RANGE)?;
            let from = if flags & FROM == 0 { sequencer.stopped_at } else { microseconds(from) };
            let until = if flags & TO == 0 { length } else { microseconds(to) };
            if from > length || until < from {
                return Err(OUT_OF_RANGE);
            }
            sequencer.play(from, until, (flags & NOTIFY != 0).then_some(window)).map_err(|_| DEVICE_NOT_INSTALLED)?;
            drop(sequencer);
            crate::sound::start();
        }
        _ => {
            not_found(&format!("the command {message:#x} with the flags {flags:#x}, for the sequencer"));
            return Err(UNSUPPORTED_FUNCTION);
        }
    }
    Ok(())
}
