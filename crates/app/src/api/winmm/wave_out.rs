//! `waveOut`: sound that the game makes itself and gives in blocks, which are played one after the other. The blocks
//! are mixed with the rest by `sound`, which gives them back when they end.

use std::collections::VecDeque;

use wintux_core::sound::{Voice, WaveFormat, WaveVolume};

use crate::guest::{Address, BadAddress};
use crate::sound::{BLOCK_DONE, BLOCK_FLAGS_AT, BLOCK_IN_QUEUE, Block, Sound, WaveOut};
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
    sound.wave_outs.insert(handle, WaveOut { format, event, blocks: VecDeque::new(), volume: WaveVolume::default() });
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

/// The volume of an open device, by its handle, or the one of all the waves, by the number of the only device.
fn volume_of(sound: &mut Sound, device: u32) -> Result<&mut WaveVolume, u32> {
    const WAVE_MAPPER: u32 = u32::MAX;
    match device {
        0 | WAVE_MAPPER => Ok(&mut sound.wave_volume),
        _ => sound.wave_outs.get_mut(&device).map(|device| &mut device.volume).ok_or(INVALID_HANDLE),
    }
}

/// `WAVEOUTCAPSA`: every usual format, two channels, and a volume for each of them.
pub extern "stdcall" fn wave_out_get_dev_caps(device: u32, to: Address, size: u32) -> u32 {
    const BAD_DEVICE: u32 = 2;
    const SIZE: usize = 52;
    const NAME: &[u8] = b"WinTux";
    const FORMATS: u32 = 0xFFF;
    const VOLUMES: u32 = 0x0C;
    if device != WAVE_MAPPER && device != 0 {
        return BAD_DEVICE;
    }
    let mut caps = [0; SIZE];
    // The maker, the product, and the version 4.0.
    caps[..8].copy_from_slice(&[1, 0, 1, 0, 0, 4, 0, 0]);
    caps[8..8 + NAME.len()].copy_from_slice(NAME);
    caps[40..44].copy_from_slice(&FORMATS.to_le_bytes());
    caps[44] = 2;
    caps[48..].copy_from_slice(&VOLUMES.to_le_bytes());
    let size = usize::try_from(size).unwrap_or(SIZE).min(SIZE);
    result(to.write(&caps[..size]).map_err(u32::from))
}

/// There is only one device, the first.
pub extern "stdcall" fn wave_out_get_id(device: u32, to: Address) -> u32 {
    if !state::get().sound().wave_outs.contains_key(&device) {
        return INVALID_HANDLE;
    }
    result(to.write_u32(0).map_err(u32::from))
}

/// `MMSYSERR_NOTSUPPORTED`: how much was played is only known by the blocks that come back.
pub extern "stdcall" fn wave_out_get_position(_device: u32, _to: Address, _size: u32) -> u32 {
    const NOT_SUPPORTED: u32 = 8;
    not_found("waveOutGetPosition");
    NOT_SUPPORTED
}

pub extern "stdcall" fn wave_out_get_volume(device: u32, to: Address) -> u32 {
    let volume = volume_of(&mut state::get().sound(), device).map(|volume| volume.0);
    result(volume.and_then(|volume| Ok(to.write_u32(volume)?)))
}

pub extern "stdcall" fn wave_out_set_volume(device: u32, volume: u32) -> u32 {
    result(volume_of(&mut state::get().sound(), device).map(|chosen| *chosen = WaveVolume(volume)))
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
