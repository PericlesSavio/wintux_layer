//! `waveOut`: sound that the game makes itself and gives in blocks, which are played one after the other. The blocks
//! are mixed with the rest by `sound`, which gives them back when they end.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};

use wintux_core::sound::{Voice, WaveFormat};

use crate::guest::{Address, BadAddress};
use crate::sound::{BLOCK_DONE, BLOCK_FLAGS_AT, BLOCK_IN_QUEUE, Block, WaveOut};
use crate::state::{self, Object};

const INVALID_HANDLE: u32 = 5;
const INVALID_FLAG: u32 = 10;
const INVALID_PARAMETER: u32 = 11;
const BAD_FORMAT: u32 = 32;
const STILL_PLAYING: u32 = 33;
const UNPREPARED: u32 = 34;

const WAVE_MAPPER: u32 = u32::MAX;
const CALLBACK_KIND: u32 = 0x7_0000;
const CALLBACK_EVENT: u32 = 0x5_0000;
/// `WHDR_PREPARED`, in the flags of a `WAVEHDR`.
const PREPARED: u32 = 0x02;
/// `WHDR_BEGINLOOP` and `WHDR_ENDLOOP`.
const LOOPS: u32 = 0x0C;

/// The first number given to a device: any that is not zero would do.
const FIRST_DEVICE: u32 = 0x5700;

impl From<BadAddress> for u32 {
    fn from(_: BadAddress) -> Self {
        INVALID_PARAMETER
    }
}

fn not_found(what: &str) {
    state::get().report.add_not_found(format!("winmm.dll: {what}"));
}

/// Without a callback, or with an event that is set when it opens, when it closes and when a block ends.
pub extern "stdcall" fn wave_out_open(
    to: Address,
    device: u32,
    format: Address,
    callback: u32,
    _number: u32,
    flags: u32,
) -> u32 {
    result(open(to, device, format, callback, flags))
}

fn result(result: Result<(), u32>) -> u32 {
    result.err().unwrap_or(0)
}

fn open(to: Address, device: u32, format: Address, callback: u32, flags: u32) -> Result<(), u32> {
    if device != WAVE_MAPPER && device != 0 {
        return Err(INVALID_PARAMETER);
    }
    let mut bytes = [0; 16];
    format.read(&mut bytes)?;
    let Some(format) = WaveFormat::from_bytes(&bytes) else {
        not_found(&format!("waveOutOpen, the format {bytes:02x?}"));
        return Err(BAD_FORMAT);
    };
    let event = match flags {
        0 => None,
        CALLBACK_EVENT => {
            let object = state::get().objects().get(callback);
            match object {
                Some(Object::Event(event)) => Some(event),
                _ => return Err(INVALID_PARAMETER),
            }
        }
        _ => {
            not_found(&format!("waveOutOpen, told by the kind {:#x} with the flags {flags:#x}", flags & CALLBACK_KIND));
            return Err(INVALID_FLAG);
        }
    };
    let mut sound = state::get().sound();
    let handle = sound.wave_outs.last_key_value().map_or(FIRST_DEVICE, |(&last, _)| last + 1);
    to.write_u32(handle)?;
    if let Some(event) = &event {
        event.set();
    }
    sound.wave_outs.insert(handle, WaveOut { format, event, blocks: VecDeque::new() });
    drop(sound);
    crate::sound::start();
    Ok(())
}

/// The blocks must have been given back.
pub extern "stdcall" fn wave_out_close(handle: u32) -> u32 {
    let mut sound = state::get().sound();
    let Some(device) = sound.wave_outs.get(&handle) else { return INVALID_HANDLE };
    if !device.blocks.is_empty() {
        return STILL_PLAYING;
    }
    if let Some(event) = sound.wave_outs.remove(&handle).and_then(|device| device.event) {
        event.set();
    }
    0
}

/// What the game chose, the left side in the low half and the right one in the high half. It is remembered but does not
/// change the sound: the user changes the volume of all of it in the menu.
static VOLUME: AtomicU32 = AtomicU32::new(u32::MAX);

/// Only by the handle of an open device: there are no devices to name by their number.
pub extern "stdcall" fn wave_out_get_volume(handle: u32, to: Address) -> u32 {
    let give = || {
        has_device(handle)?;
        Ok(to.write_u32(VOLUME.load(Ordering::Relaxed))?)
    };
    give().err().unwrap_or(0)
}

pub extern "stdcall" fn wave_out_set_volume(handle: u32, volume: u32) -> u32 {
    has_device(handle).map(|()| VOLUME.store(volume, Ordering::Relaxed)).err().unwrap_or(0)
}

fn flags_of(header: Address) -> Result<(Address, u32), u32> {
    let flags = header.after(BLOCK_FLAGS_AT)?;
    Ok((flags, flags.read_u32()?))
}

fn has_device(handle: u32) -> Result<(), u32> {
    if state::get().sound().wave_outs.contains_key(&handle) { Ok(()) } else { Err(INVALID_HANDLE) }
}

pub extern "stdcall" fn wave_out_prepare_header(handle: u32, header: Address, _size: u32) -> u32 {
    result(has_device(handle).and_then(|()| {
        let (at, flags) = flags_of(header)?;
        Ok(at.write_u32(flags | PREPARED)?)
    }))
}

pub extern "stdcall" fn wave_out_unprepare_header(handle: u32, header: Address, _size: u32) -> u32 {
    result(has_device(handle).and_then(|()| {
        let (at, flags) = flags_of(header)?;
        if flags & BLOCK_IN_QUEUE != 0 {
            return Err(STILL_PLAYING);
        }
        Ok(at.write_u32(flags & !PREPARED)?)
    }))
}

/// Plays the block after the ones before it. Repetitions are not done: the block is played once.
pub extern "stdcall" fn wave_out_write(handle: u32, header: Address, _size: u32) -> u32 {
    result(write(handle, header))
}

fn write(handle: u32, header: Address) -> Result<(), u32> {
    has_device(handle)?;
    let [data, size] = header.read_numbers()?;
    let (at, flags) = flags_of(header)?;
    if flags & PREPARED == 0 {
        return Err(UNPREPARED);
    }
    if flags & LOOPS != 0 {
        not_found("waveOutWrite, a block that repeats");
    }
    let mut sound = state::get().sound();
    let device = sound.wave_outs.get_mut(&handle).ok_or(INVALID_HANDLE)?;
    at.write_u32(flags & !BLOCK_DONE | BLOCK_IN_QUEUE)?;
    let mut voice = Voice::new(device.format, size);
    voice.is_playing = true;
    device.blocks.push_back(Block { header, data: Address(data), voice });
    Ok(())
}

/// Stops, and gives back every block.
pub extern "stdcall" fn wave_out_reset(handle: u32) -> u32 {
    let mut sound = state::get().sound();
    let Some(device) = sound.wave_outs.get_mut(&handle) else { return INVALID_HANDLE };
    while !device.blocks.is_empty() {
        device.give_back();
    }
    0
}
