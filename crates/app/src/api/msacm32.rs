//! `msacm32.dll`: turns a sound of one kind into another, a piece at a time. The compressed kinds are the ones of `adpcm`.
//!
//! The order of the fields and the constants are the ones of `msacm.h`.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::adpcm::{HEADER_SIZE, Sound, formats};

use crate::api::{Export, export};
use crate::call::call_game;
use crate::guest::{Address, BadAddress};
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("acmDriverClose", 8, no_driver_2 as extern "stdcall" fn(_, _) -> _),
        export("acmDriverDetailsW", 12, no_driver_3 as extern "stdcall" fn(_, _, _) -> _),
        export("acmDriverEnum", 12, driver_enum as extern "stdcall" fn(_, _, _) -> _),
        export("acmDriverOpen", 12, no_driver_3 as extern "stdcall" fn(_, _, _) -> _),
        export("acmFormatEnumA", 20, format_enum as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("acmMetrics", 12, metrics as extern "stdcall" fn(_, _, _) -> _),
        export("acmFormatSuggest", 20, suggest as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("acmFormatTagDetailsW", 12, no_driver_3 as extern "stdcall" fn(_, _, _) -> _),
        export("acmStreamClose", 8, close as extern "stdcall" fn(_, _) -> _),
        export("acmStreamConvert", 12, convert as extern "stdcall" fn(_, _, _) -> _),
        export("acmStreamOpen", 32, open as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
        export("acmStreamPrepareHeader", 12, prepare as extern "stdcall" fn(_, _, _) -> _),
        export("acmStreamSize", 16, size as extern "stdcall" fn(_, _, _, _) -> _),
        export("acmStreamUnprepareHeader", 12, unprepare as extern "stdcall" fn(_, _, _) -> _),
    ]
}

/// What the functions return: zero, or one of these.
struct Failure(u32);
const INVALID_HANDLE: Failure = Failure(5);
const INVALID_PARAMETER: Failure = Failure(11);
/// `ACMERR_NOTPOSSIBLE`.
const NOT_POSSIBLE: Failure = Failure(512);
/// `ACMERR_UNPREPARED`.
const NOT_PREPARED: Failure = Failure(514);

impl From<BadAddress> for Failure {
    fn from(_: BadAddress) -> Self {
        INVALID_PARAMETER
    }
}

fn code(result: Result<(), Failure>) -> u32 {
    result.err().map_or(0, |failure| failure.0)
}

/// From what and to what each open converter goes, by its handle.
static STREAMS: Mutex<BTreeMap<u32, [Sound; 2]>> = Mutex::new(BTreeMap::new());

fn streams() -> MutexGuard<'static, BTreeMap<u32, [Sound; 2]>> {
    STREAMS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn find(stream: u32) -> Result<[Sound; 2], Failure> {
    streams().get(&stream).copied().ok_or(INVALID_HANDLE)
}

/// Lists the converters that are installed, for the program to choose one: none. The ones of `acmStreamOpen` are found
/// by the formats.
extern "stdcall" fn driver_enum(_callback: u32, _context: u32, _flags: u32) -> u32 {
    0
}

/// The largest format that `acmFormatEnumA` gives.
extern "stdcall" fn metrics(_driver: u32, what: u32, to: Address) -> u32 {
    const LARGEST_FORMAT: u32 = 50;
    /// `MMSYSERR_NOTSUPPORTED`.
    const NOT_SUPPORTED: Failure = Failure(8);
    let measure = || match what {
        LARGEST_FORMAT => {
            let largest = formats().iter().map(Vec::len).max().unwrap_or(0);
            Ok(to.write_u32(u32::try_from(largest).unwrap_or(0))?)
        }
        _ => {
            state::get().report.add_not_found(format!("msacm32.dll: acmMetrics {what}"));
            Err(NOT_SUPPORTED)
        }
    };
    code(measure())
}

/// Tells the program each format that is converted here, until it has the one that it looks for. Choosing only some of
/// them is not done.
extern "stdcall" fn format_enum(_driver: u32, details: Address, callback: u32, value: u32, choice: u32) -> u32 {
    /// As no converter has a number, this one only says that there is one.
    const CONVERTER: u32 = 1;
    /// `ACMDRIVERDETAILS_SUPPORTF_CODEC`.
    const FROM_COMPRESSED: u32 = 1;
    // Where the fields of `ACMFORMATDETAILSA` are.
    const INDEX: u32 = 4;
    const NAME: u32 = 24;
    if choice != 0 {
        state::get().report.add_not_found(format!("msacm32.dll: acmFormatEnumA with the flags {choice:#x}"));
        return code(Err(NOT_POSSIBLE));
    }
    let tell = |index: usize, format: &[u8]| {
        let [_, _, _, _, place, room] = details.read_numbers()?;
        if (room as usize) < format.len() {
            return Err(INVALID_PARAMETER);
        }
        Address(place).write(format)?;
        let kind = u32::from(u16::from_le_bytes([format[0], format[1]]));
        let index = u32::try_from(index).unwrap_or(0);
        details.after(INDEX)?.write_numbers(&[index, kind, FROM_COMPRESSED])?;
        Ok(details.after(NAME)?.write(b"\0")?)
    };
    for (index, format) in formats().iter().enumerate() {
        if let Err(failure) = tell(index, format) {
            return failure.0;
        }
        if call_game(callback, [CONVERTER, details.0, value, FROM_COMPRESSED]) == 0 {
            break;
        }
    }
    0
}

/// As no converter was listed, no number is the one of a converter.
extern "stdcall" fn no_driver_2(_: u32, _: u32) -> u32 {
    code(Err(INVALID_HANDLE))
}

extern "stdcall" fn no_driver_3(_: u32, _: u32, _: u32) -> u32 {
    code(Err(INVALID_HANDLE))
}

/// The plain sound that a compressed one becomes: 16 bits, with the same rate and channels. What the program already
/// chose of it is not looked at.
extern "stdcall" fn suggest(_driver: u32, from: Address, to: Address, _size: u32, _chosen: u32) -> u32 {
    const PLAIN: u16 = 1;
    let suggest = || {
        let mut header = [0; HEADER_SIZE];
        from.read(&mut header)?;
        let source = Sound::read(&header).ok_or(NOT_POSSIBLE)?;
        let channels = u16::from_le_bytes([header[2], header[3]]);
        let block = channels.checked_mul(2).ok_or(INVALID_PARAMETER)?;
        let bytes = source.rate.checked_mul(block.into()).ok_or(INVALID_PARAMETER)?;
        let start = [PLAIN, channels].map(u16::to_le_bytes).concat();
        let middle = [source.rate, bytes].map(u32::to_le_bytes).concat();
        let end = [block, 16].map(u16::to_le_bytes).concat();
        Ok(to.write(&[start, middle, end].concat())?)
    };
    code(suggest())
}

/// The rate has to be the same. With the flag that only asks, no converter is opened.
extern "stdcall" fn open(
    to: Address,
    _driver: u32,
    from_format: Address,
    to_format: Address,
    _filter: u32,
    _callback: u32,
    _context: u32,
    flags: u32,
) -> u32 {
    const ONLY_ASKS: u32 = 1;
    let read = |place: Address| {
        let mut header = [0; HEADER_SIZE];
        place.read(&mut header)?;
        Ok::<_, BadAddress>((Sound::read(&header), header))
    };
    let open = || {
        let ((source, source_header), (target, target_header)) = (read(from_format)?, read(to_format)?);
        let pair = source.zip(target).filter(|(source, target)| target.is_plain() && source.rate == target.rate);
        let Some((source, target)) = pair else {
            let what = format!("a sound converter from {source_header:02x?} to {target_header:02x?}");
            state::get().report.add_not_found(what);
            return Err(NOT_POSSIBLE);
        };
        if flags & ONLY_ASKS != 0 {
            return Ok(());
        }
        let mut streams = streams();
        let handle = streams.last_key_value().map_or(0x7D00_0000, |(last, _)| last + 4);
        streams.insert(handle, [source, target]);
        Ok(to.write_u32(handle)?)
    };
    code(open())
}

extern "stdcall" fn close(stream: u32, _flags: u32) -> u32 {
    code(streams().remove(&stream).map(|_| ()).ok_or(INVALID_HANDLE))
}

/// How much a sound takes on the other side: by default, `size` is of what comes in.
extern "stdcall" fn size(stream: u32, size: u32, to: Address, flags: u32) -> u32 {
    const FROM_TARGET: u32 = 1;
    let measure = || {
        let [source, target] = find(stream)?;
        let answer = if flags & FROM_TARGET == 0 {
            source.size_as(target, size as usize)
        } else {
            source.size_from(target, size as usize)
        };
        // Zero means that not even one block fits.
        if answer == 0 {
            return Err(NOT_POSSIBLE);
        }
        Ok(to.write_u32(u32::try_from(answer).map_err(|_| INVALID_PARAMETER)?)?)
    };
    code(measure())
}

/// Where the state is in `ACMSTREAMHEADER`.
const STATE: u32 = 4;
const DONE: u32 = 0x1_0000;
const PREPARED: u32 = 0x2_0000;

fn mark(stream: u32, header: Address, change: impl FnOnce(u32) -> u32) -> u32 {
    let mark = || {
        find(stream)?;
        let place = header.after(STATE)?;
        Ok(place.write_u32(change(place.read_u32()?))?)
    };
    code(mark())
}

/// The memory of the game is used as it is.
extern "stdcall" fn prepare(stream: u32, header: Address, _flags: u32) -> u32 {
    mark(stream, header, |state| state | PREPARED)
}

extern "stdcall" fn unprepare(stream: u32, header: Address, _flags: u32) -> u32 {
    mark(stream, header, |state| state & !PREPARED)
}

/// Converts the whole blocks at once, and tells how much was read and written.
extern "stdcall" fn convert(stream: u32, header: Address, _flags: u32) -> u32 {
    const SOURCE_USED: u32 = 20;
    const TARGET_USED: u32 = 36;
    let convert = || {
        let [source, target] = find(stream)?;
        let [_, state, _, from, from_size, _, _, to, room] = header.read_numbers()?;
        if state & PREPARED == 0 {
            return Err(NOT_PREPARED);
        }
        /// More than the memory of any game of the time.
        const LARGEST: u32 = 0x1000_0000;
        if from_size > LARGEST {
            return Err(INVALID_PARAMETER);
        }
        let mut data = vec![0; from_size as usize];
        Address(from).read(&mut data)?;
        let (used, written) = source.convert(target, &data, room as usize);
        Address(to).write(&written)?;
        let sizes = [used, written.len()].map(|size| u32::try_from(size).unwrap_or(0));
        header.after(SOURCE_USED)?.write_u32(sizes[0])?;
        header.after(TARGET_USED)?.write_u32(sizes[1])?;
        Ok(header.after(STATE)?.write_u32(state | DONE)?)
    };
    code(convert())
}
