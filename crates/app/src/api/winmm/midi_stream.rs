//! The MIDI streams: the game sends a song in parts, each a header over a list of events, and is told when each one
//! was played. The instruments are the ones of the sequencer.

use wintux_core::midi_stream::Told;

use crate::guest::Address;
use crate::sequencer::{FLAGS_AT, IN_QUEUE, Live, PART_DONE, STREAM};
use crate::state;
use crate::timers;

const ALLOCATED: u32 = 4;
const INVALID_HANDLE: u32 = 5;
const NO_DRIVER: u32 = 6;
const INVALID_FLAG: u32 = 10;
const INVALID_PARAMETER: u32 = 11;
const UNPREPARED: u32 = 64;
const STILL_PLAYING: u32 = 65;

const PREPARED: u32 = 0x02;
const CALLBACK_KIND: u32 = 0x7_0000;
const CALLBACK_FUNCTION: u32 = 0x3_0000;
/// What the function is told when the stream opens and closes.
const OPENED: u32 = 0x3C7;
const CLOSED: u32 = 0x3C8;

/// The words of a header: where the events are, and the size that they take.
const DATA_AT: u32 = 0;
const RECORDED_AT: u32 = 8;

/// One stream at a time, of one part.
pub extern "stdcall" fn midi_stream_open(
    to: Address,
    _device: Address,
    count: u32,
    function: u32,
    number: u32,
    flags: u32,
) -> u32 {
    if count != 1 {
        return INVALID_PARAMETER;
    }
    let callback = match flags & CALLBACK_KIND {
        0 => None,
        CALLBACK_FUNCTION => Some((function, number)),
        kind => {
            state::get().report.add_not_found(format!("winmm.dll: midiStreamOpen, told by the kind {kind:#x}"));
            return INVALID_FLAG;
        }
    };
    if state::get().sequencer().live.is_some() {
        return ALLOCATED;
    }
    let Ok(live) = Live::open(callback) else { return NO_DRIVER };
    if to.write_u32(STREAM).is_err() {
        return INVALID_PARAMETER;
    }
    state::get().sequencer().live = Some(live);
    crate::sound::start();
    if let Some((function, number)) = callback {
        timers::call_soon(function, [STREAM, OPENED, number, 0, 0]);
    }
    0
}

/// A device that receives its notes one by one, at the moment in which they sound, is a stream without parts.
pub extern "stdcall" fn midi_out_open(to: Address, device: u32, function: u32, number: u32, flags: u32) -> u32 {
    midi_stream_open(to, Address(device), 1, function, number, flags)
}

/// A message for the device itself, such as the one that puts it as it was in the beginning. None is understood, and
/// each is given back at once.
pub extern "stdcall" fn midi_out_long_msg(stream: u32, header: Address, _size: u32) -> u32 {
    with_live(stream, |live| match Address(header.0 + FLAGS_AT).read_u32() {
        Ok(flags) if flags & PREPARED == 0 => UNPREPARED,
        Ok(_) => {
            live.tell(&[Told::Done(header.0)]);
            0
        }
        Err(_) => INVALID_PARAMETER,
    })
}

/// The parts that are left are given back first.
pub extern "stdcall" fn midi_stream_close(stream: u32) -> u32 {
    let taken = state::get().sequencer().live.take_if(|_| stream == STREAM);
    let Some(mut live) = taken else { return INVALID_HANDLE };
    stop(&mut live);
    if let Some((function, number)) = live.callback {
        timers::call_soon(function, [STREAM, CLOSED, number, 0, 0]);
    }
    0
}

/// Does something with the stream, if it is the one that is open.
fn with_live(stream: u32, action: impl FnOnce(&mut Live) -> u32) -> u32 {
    match state::get().sequencer().live.as_mut().filter(|_| stream == STREAM) {
        Some(live) => action(live),
        None => INVALID_HANDLE,
    }
}

fn stop(live: &mut Live) {
    let told = live.stream.stop();
    live.synth.release_all();
    live.tell(&told);
}

pub extern "stdcall" fn midi_out_prepare_header(stream: u32, header: Address, _size: u32) -> u32 {
    with_live(stream, |_| {
        let flags = Address(header.0 + FLAGS_AT);
        flags.read_u32().and_then(|old| flags.write_u32(old | PREPARED)).map_or(INVALID_PARAMETER, |()| 0)
    })
}

pub extern "stdcall" fn midi_out_unprepare_header(stream: u32, header: Address, _size: u32) -> u32 {
    with_live(stream, |_| {
        let flags = Address(header.0 + FLAGS_AT);
        match flags.read_u32() {
            Ok(old) if old & IN_QUEUE != 0 => STILL_PLAYING,
            Ok(old) => flags.write_u32(old & !PREPARED).map_or(INVALID_PARAMETER, |()| 0),
            Err(_) => INVALID_PARAMETER,
        }
    })
}

/// The events are copied: the game may not change them while they wait.
pub extern "stdcall" fn midi_stream_out(stream: u32, header: Address, _size: u32) -> u32 {
    with_live(stream, |live| {
        let flags = Address(header.0 + FLAGS_AT);
        let read = || -> Option<(u32, Vec<u8>)> {
            let flags = flags.read_u32().ok()?;
            let size = Address(header.0 + RECORDED_AT).read_u32().ok()?;
            let mut data = vec![0; usize::try_from(size).ok()?];
            Address(Address(header.0 + DATA_AT).read_u32().ok()?).read(&mut data).ok()?;
            Some((flags, data))
        };
        match read() {
            Some((old, _)) if old & PREPARED == 0 => UNPREPARED,
            Some((old, data)) => {
                live.stream.add(header.0, &data);
                flags.write_u32(old & !PART_DONE | IN_QUEUE).map_or(INVALID_PARAMETER, |()| 0)
            }
            None => INVALID_PARAMETER,
        }
    })
}

pub extern "stdcall" fn midi_stream_restart(stream: u32) -> u32 {
    with_live(stream, |live| {
        live.stream.is_paused = false;
        0
    })
}

/// The notes that sound are let go.
pub extern "stdcall" fn midi_stream_pause(stream: u32) -> u32 {
    with_live(stream, |live| {
        live.stream.is_paused = true;
        live.synth.release_all();
        0
    })
}

/// Gives back every part and goes back to the start.
pub extern "stdcall" fn midi_stream_stop(stream: u32) -> u32 {
    with_live(stream, |live| {
        stop(live);
        0
    })
}

/// The same as stopping, for a stream.
pub extern "stdcall" fn midi_out_reset(stream: u32) -> u32 {
    midi_stream_stop(stream)
}

pub extern "stdcall" fn midi_out_short_msg(stream: u32, message: u32) -> u32 {
    with_live(stream, |live| live.send(message).map_or(NO_DRIVER, |()| 0))
}

/// In milliseconds or in ticks; any other kind of time is given in milliseconds.
pub extern "stdcall" fn midi_stream_position(stream: u32, time: Address, _size: u32) -> u32 {
    const MILLISECONDS: u32 = 0x01;
    const TICKS: u32 = 0x20;
    with_live(stream, |live| {
        let Ok(kind) = time.read_u32() else { return INVALID_PARAMETER };
        let (kind, value) = if kind == TICKS {
            (TICKS, live.stream.ticks())
        } else {
            (MILLISECONDS, wintux_core::synth::time_of(live.stream.frames()) / 1000)
        };
        let value = u32::try_from(value).unwrap_or(u32::MAX);
        time.write_u32(kind).and_then(|()| Address(time.0 + 4).write_u32(value)).map_or(INVALID_PARAMETER, |()| 0)
    })
}

/// The ticks of a beat, or the microseconds of a beat, which the game reads or changes.
pub extern "stdcall" fn midi_stream_property(stream: u32, data: Address, flags: u32) -> u32 {
    const GET: u32 = 0x4000_0000;
    const SET: u32 = 0x8000_0000;
    const DIVISION: u32 = 0x01;
    const TEMPO: u32 = 0x02;
    with_live(stream, |live| {
        let value = Address(data.0 + 4);
        let property = match flags & !(GET | SET) {
            DIVISION => &mut live.stream.division,
            TEMPO => &mut live.stream.tempo,
            _ => return INVALID_FLAG,
        };
        let result = match flags & (GET | SET) {
            GET => value.write_u32(*property),
            SET => match value.read_u32() {
                // Divisions in frames of film are not known.
                Ok(new) if flags & DIVISION != 0 && (new == 0 || new & 0x8000 != 0) => return INVALID_PARAMETER,
                Ok(new) => {
                    *property = new;
                    Ok(())
                }
                Err(error) => Err(error),
            },
            _ => return INVALID_FLAG,
        };
        result.map_or(INVALID_PARAMETER, |()| 0)
    })
}

/// The one that `midiOutOpen` opens.
pub extern "stdcall" fn midi_out_count() -> u32 {
    1
}

/// `MIDIOUTCAPSA`: a synthesizer with every channel.
pub extern "stdcall" fn midi_out_details(device: u32, to: Address, size: u32) -> u32 {
    const MAPPER: u32 = u32::MAX;
    const BAD_DEVICE: u32 = 2;
    const SIZE: usize = 52;
    const NAME: &[u8] = b"WinTux";
    if device != 0 && device != MAPPER {
        return BAD_DEVICE;
    }
    let mut details = [0; SIZE];
    // The maker, the product, and the version 4.0.
    details[..8].copy_from_slice(&[1, 0, 1, 0, 0, 4, 0, 0]);
    details[8..8 + NAME.len()].copy_from_slice(NAME);
    // A synthesizer, its voices, its notes at once and its channels.
    details[40..48].copy_from_slice(&[2, 0, 32, 0, 32, 0, 0xFF, 0xFF]);
    let size = usize::try_from(size).unwrap_or(SIZE).min(SIZE);
    if to.write(&details[..size]).is_ok() { 0 } else { INVALID_PARAMETER }
}

/// Only says which number the error has: the texts of Windows are not known here.
pub extern "stdcall" fn midi_out_error_text(error: u32, to: Address, size: u32) -> u32 {
    const INVALID_PARAMETER: u32 = 11;
    let mut text = format!("MIDI error {error}").into_bytes();
    let Some(room) = (size as usize).checked_sub(1) else { return INVALID_PARAMETER };
    text.truncate(room);
    text.push(0);
    if to.write(&text).is_ok() { 0 } else { INVALID_PARAMETER }
}
