//! Sounds of `.wav` files, through the commands of the Media Control Interface (MCI). Each one that is open is a device
//! of its own. Times are in milliseconds.

use std::time::Duration;

use wintux_core::text::decode;
use wintux_core::wave::Wave;

use crate::graph::{FIRST_WAVE, LAST_WAVE, Music};
use crate::guest::Address;
use crate::music::{self, Notice};
use crate::state;

use super::cd_audio::{
    BAD_TIME_FORMAT, CLOSE, DEVICE_NOT_INSTALLED, FROM, INVALID_DEVICE_ID, NOTIFY, OPEN_TYPE, OPEN_TYPE_ID,
    OUT_OF_RANGE, PAUSE, PLAY, SEEK, SET, SET_TIME_FORMAT, STATUS, STATUS_ITEM, STOP, TO, UNSUPPORTED_FUNCTION, WAIT,
    not_found,
};
use super::midi::{CANNOT_LOAD, MODE, MODE_PLAY, MODE_STOP, OPEN_ELEMENT, SEEK_TO_START};
use super::play_sound::read_file;

const RESUME: u32 = 0x0855;
const SEEK_TO_END: u32 = 0x200;
const WAVE_AUDIO: u32 = 522;
const MILLISECONDS: u32 = 0;

/// Whether an open is for a sound: by the number or the name of its kind, or by a `.wav` file alone.
pub fn is_for_wave(flags: u32, kind: u32, element: u32) -> bool {
    let read = |place: u32| Address(place).read_text(260).ok().flatten().map(|name| decode(&name).to_ascii_lowercase());
    flags & OPEN_ELEMENT != 0
        && match flags & (OPEN_TYPE | OPEN_TYPE_ID) {
            0 => read(element).is_some_and(|name| name.ends_with(".wav")),
            OPEN_TYPE => read(kind).is_some_and(|name| name == "waveaudio"),
            OPEN_TYPE_ID => false,
            _ => kind & 0xFFFF == WAVE_AUDIO,
        }
}

pub fn is_device(device: u32) -> bool {
    (FIRST_WAVE..=LAST_WAVE).contains(&device)
}

pub fn open(parameters: Address, element: u32) -> Result<(), u32> {
    let file = read_file(Address(element)).ok_or(CANNOT_LOAD)?;
    let Some(wave) = Wave::read(&file) else {
        not_found("a sound that cannot be read");
        return Err(CANNOT_LOAD);
    };
    let mut graphs = state::get().graphs();
    let device = (FIRST_WAVE..=LAST_WAVE).find(|device| !graphs.objects.contains_key(device));
    let device = device.ok_or(DEVICE_NOT_INSTALLED)?;
    let graph = graphs.add();
    graphs.objects.insert(device, (1, graph));
    if let Some(graph) = graphs.of(device) {
        graph.music = Some(Music::Wave(Box::new(wave)));
    }
    parameters.after(4).and_then(|to| to.write_numbers(&[device])).map_err(|_| OUT_OF_RANGE)
}

pub fn command(device: u32, message: u32, flags: u32, parameters: Address) -> Result<(), u32> {
    // The windows are told with the graphs free.
    if let Some(notice) = run(device, message, flags, parameters)? {
        notice.post();
    }
    if matches!(message, PLAY | RESUME) {
        crate::sound::start();
        while flags & WAIT != 0 && state::get().graphs().of(device).is_some_and(|graph| graph.is_playing) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    Ok(())
}

/// Returns what to tell to the window that was waiting for the end of the sound.
fn run(device: u32, message: u32, flags: u32, parameters: Address) -> Result<Option<Notice>, u32> {
    let mut graphs = state::get().graphs();
    let graph = graphs.of(device).ok_or(INVALID_DEVICE_ID)?;
    let Some(Music::Wave(wave)) = &mut graph.music else { return Err(INVALID_DEVICE_ID) };
    let mut told = None;
    match message {
        CLOSE => {
            told = graph.told.take().map(|notice| notice.ending(music::ABORTED));
            graphs.objects.remove(&device);
            graphs.clean();
        }
        STOP | PAUSE => {
            graph.is_playing = false;
            told = graph.told.take().map(|notice| notice.ending(music::ABORTED));
        }
        SEEK => {
            let to = match flags & (SEEK_TO_START | SEEK_TO_END | TO) {
                SEEK_TO_START => 0,
                SEEK_TO_END => wave.length(),
                TO => parameters.read_numbers::<2>().map_err(|_| OUT_OF_RANGE)?[1],
                _ => return Err(UNSUPPORTED_FUNCTION),
            };
            if to > wave.length() {
                return Err(OUT_OF_RANGE);
            }
            wave.go_to(to);
            graph.is_playing = false;
            told = graph.told.take().map(|notice| notice.ending(music::ABORTED));
        }
        SET if flags & !(NOTIFY | WAIT) == SET_TIME_FORMAT => {
            let [_, format] = parameters.read_numbers().map_err(|_| OUT_OF_RANGE)?;
            if format != MILLISECONDS {
                not_found(&format!("the format of times {format} of a sound"));
                return Err(BAD_TIME_FORMAT);
            }
        }
        PLAY | RESUME => {
            let [_, from, to] = if message == PLAY && flags & (FROM | TO) != 0 {
                parameters.read_numbers().map_err(|_| OUT_OF_RANGE)?
            } else {
                [0; 3]
            };
            let start = if flags & FROM == 0 { wave.position() } else { from };
            if message == PLAY {
                if start > wave.length() || flags & TO != 0 && !(start..=wave.length()).contains(&to) {
                    return Err(OUT_OF_RANGE);
                }
                if flags & FROM != 0 {
                    wave.go_to(from);
                }
                if flags & TO != 0 {
                    wave.stop_at(to);
                }
                told = graph.told.take().map(|notice| notice.ending(music::SUPERSEDED));
                if flags & NOTIFY != 0 {
                    let window = parameters.read_u32().map_err(|_| OUT_OF_RANGE)?;
                    graph.told = Some(Notice::of_device(window, music::SUCCESSFUL, device));
                }
            }
            (graph.is_playing, graph.has_ended) = (true, false);
        }
        STATUS if flags & STATUS_ITEM != 0 => {
            const LENGTH: u32 = 1;
            const POSITION: u32 = 2;
            const READY: u32 = 7;
            const TIME_FORMAT: u32 = 6;
            let [_, _, item] = parameters.read_numbers().map_err(|_| OUT_OF_RANGE)?;
            let answer = match item {
                LENGTH => wave.length(),
                POSITION => wave.position(),
                MODE if graph.is_playing => MODE_PLAY,
                MODE => MODE_STOP,
                READY => 1,
                TIME_FORMAT => MILLISECONDS,
                _ => {
                    not_found(&format!("the status {item:#x} of a sound"));
                    return Err(UNSUPPORTED_FUNCTION);
                }
            };
            parameters.after(4).and_then(|to| to.write_numbers(&[answer])).map_err(|_| OUT_OF_RANGE)?;
        }
        _ => {
            not_found(&format!("the command {message:#x} with the flags {flags:#x}, for a sound"));
            return Err(UNSUPPORTED_FUNCTION);
        }
    }
    Ok(told)
}
