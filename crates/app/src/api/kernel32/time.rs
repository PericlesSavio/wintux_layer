//! Date and time.

use std::time::{Duration, SystemTime};

use wintux_core::calendar;
use wintux_core::text::{ENGLISH, decode, encode_known, windows_language};

use super::characters::write_converted;
use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::guest::{Address, BadAddress};
use crate::linux::{self, Date};

pub fn exports() -> Vec<Export> {
    vec![
        export("DosDateTimeToFileTime", 12, dos_to_file_time as extern "stdcall" fn(_, _, _) -> _),
        export("FileTimeToDosDateTime", 12, file_time_to_dos as extern "stdcall" fn(_, _, _) -> _),
        export("CompareFileTime", 8, compare_file_time as extern "stdcall" fn(_, _) -> _),
        export("SystemTimeToFileTime", 8, system_time_to_file_time as extern "stdcall" fn(_, _) -> _),
        export("FileTimeToLocalFileTime", 8, file_time_to_local as extern "stdcall" fn(_, _) -> _),
        export("LocalFileTimeToFileTime", 8, local_to_file_time as extern "stdcall" fn(_, _) -> _),
        export("SetLocalTime", 4, set_local_time as extern "stdcall" fn(_) -> _),
        export("FileTimeToSystemTime", 8, file_time_to_system_time as extern "stdcall" fn(_, _) -> _),
        export("GetDateFormatA", 24, get_date_format as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("GetTimeFormatA", 24, get_time_format as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("GetLocalTime", 4, get_local_time as extern "stdcall" fn(_) -> _),
        export("GetSystemTime", 4, get_system_time as extern "stdcall" fn(_) -> _),
        export("GetSystemTimeAsFileTime", 4, get_system_time_as_file_time as extern "stdcall" fn(_) -> _),
        export("GetTimeZoneInformation", 4, get_time_zone_information as extern "stdcall" fn(_) -> _),
    ]
}

fn since_1970() -> Duration {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default()
}

/// Writes a `SYSTEMTIME`.
fn write_date(to: Address, date: Option<Date>, milliseconds: u32) -> Result<(), BadAddress> {
    let Some(date) = date else { return to.clear(16) };
    let [year, month, week_day, day, hour, minute, second] =
        [date.year, date.month, date.week_day, date.day, date.hour, date.minute, date.second];
    let milliseconds = i32::try_from(milliseconds).unwrap_or(0);
    let fields = [year, month, week_day, day, hour, minute, second, milliseconds];
    let bytes: Vec<u8> = fields.iter().flat_map(|&field| u16::try_from(field).unwrap_or(0).to_le_bytes()).collect();
    to.write(&bytes)
}

/// `FILETIME` counts tenths of microseconds since 1601.
const TICKS_IN_A_SECOND: u64 = 10_000_000;
pub const SECONDS_FROM_1601_TO_1970: u64 = 11_644_473_600;

fn read_file_time(from: Address) -> Result<u64, BadAddress> {
    let [low, high] = from.read_numbers()?;
    Ok(u64::from(high) << 32 | u64::from(low))
}

fn write_file_time(to: Address, time: u64) -> Result<(), BadAddress> {
    #[expect(clippy::cast_possible_truncation, reason = "the two halves")]
    to.write_numbers(&[time as u32, (time >> 32) as u32])
}

/// Moves a time by the difference of the local time to the universal one at that moment.
extern "stdcall" fn file_time_to_local(from: Address, to: Address) -> i32 {
    move_time(from, to, 1)
}

extern "stdcall" fn local_to_file_time(from: Address, to: Address) -> i32 {
    move_time(from, to, -1)
}

/// The clock is the one of the user, which a game does not change.
extern "stdcall" fn set_local_time(_time: Address) -> i32 {
    success(Err(Error::ACCESS_DENIED))
}

/// To the local time when `way` is one, and from it when it is minus one.
fn move_time(from: Address, to: Address, way: i64) -> i32 {
    let convert = || {
        let time = read_file_time(from)?;
        let since_1970 = (time / TICKS_IN_A_SECOND).checked_sub(SECONDS_FROM_1601_TO_1970);
        let east = since_1970.and_then(linux::local_date).map_or(0, |date| date.seconds_east);
        let local = time.checked_add_signed(way * i64::from(east) * TICKS_IN_A_SECOND.cast_signed());
        Ok(write_file_time(to, local.ok_or(Error::INVALID_PARAMETER)?)?)
    };
    success(convert())
}

pub extern "stdcall" fn get_date_format(
    language: u32,
    flags: u32,
    moment: Address,
    model: Address,
    to: Address,
    size: u32,
) -> u32 {
    const LONG: u32 = 2;
    let usual = match (flags & LONG != 0, language_or_default(language)) {
        (true, ENGLISH) => "dddd, MMMM dd, yyyy",
        (true, _) => "dddd, d MMMM yyyy",
        (false, ENGLISH) => "M/d/yy",
        (false, GERMAN) => "dd.MM.yyyy",
        (false, _) => "dd/MM/yyyy",
    };
    write_moment(moment, model, usual, to, size)
}

extern "stdcall" fn get_time_format(
    language: u32,
    flags: u32,
    moment: Address,
    model: Address,
    to: Address,
    size: u32,
) -> u32 {
    const NO_SECONDS: u32 = 2;
    let usual = match (flags & NO_SECONDS != 0, language_or_default(language)) {
        (true, ENGLISH) => "h:mm tt",
        (true, _) => "HH:mm",
        (false, ENGLISH) => "h:mm:ss tt",
        (false, _) => "HH:mm:ss",
    };
    write_moment(moment, model, usual, to, size)
}

const GERMAN: u32 = 0x0407;

/// Zero, `LOCALE_USER_DEFAULT` and `LOCALE_SYSTEM_DEFAULT` are the language of the user.
fn language_or_default(language: u32) -> u32 {
    if [0, 0x400, 0x800].contains(&language) { windows_language(&crate::window::language()) } else { language }
}

/// Writes a `SYSTEMTIME`, or now without one, as a model says. Returns how many characters, with the zero.
fn write_moment(moment: Address, model: Address, usual: &str, to: Address, size: u32) -> u32 {
    const LONGEST: u32 = 1024;
    let write = || {
        let mut fields = [0; 14];
        if moment == Address(0) {
            let date = linux::local_date(since_1970().as_secs()).ok_or(Error::INVALID_PARAMETER)?;
            let now = [date.year, date.month, date.week_day, date.day, date.hour, date.minute, date.second];
            for (place, value) in fields.as_chunks_mut::<2>().0.iter_mut().zip(now) {
                *place = u16::try_from(value).unwrap_or(0).to_le_bytes();
            }
        } else {
            moment.read(&mut fields)?;
        }
        let mut values = [0; 7];
        for (value, bytes) in values.iter_mut().zip(fields.as_chunks::<2>().0) {
            *value = u16::from_le_bytes(*bytes);
        }
        let model = if model == Address(0) {
            usual.to_owned()
        } else {
            decode(&model.read_text(LONGEST)?.ok_or(Error::INVALID_PARAMETER)?)
        };
        let mut text = encode_known(&calendar::write(&model, values)).0;
        text.push(0);
        write_converted(to, size, &text, 1)
    };
    value_or(0, write())
}

/// The date of a time, as it is: without a time zone. Times before 1970 are refused.
extern "stdcall" fn file_time_to_system_time(from: Address, to: Address) -> i32 {
    let convert = || {
        let time = read_file_time(from)?;
        let seconds =
            (time / TICKS_IN_A_SECOND).checked_sub(SECONDS_FROM_1601_TO_1970).ok_or(Error::INVALID_PARAMETER)?;
        let date = linux::universal_date(seconds).ok_or(Error::INVALID_PARAMETER)?;
        let milliseconds = u32::try_from(time % TICKS_IN_A_SECOND / 10_000).unwrap_or(0);
        Ok(write_date(to, Some(date), milliseconds)?)
    };
    success(convert())
}

/// The day of the week is not looked at.
extern "stdcall" fn system_time_to_file_time(from: Address, to: Address) -> i32 {
    let convert = || {
        let mut fields = [0; 16];
        from.read(&mut fields)?;
        let mut values = [0; 8];
        for (value, bytes) in values.iter_mut().zip(fields.as_chunks::<2>().0) {
            *value = u16::from_le_bytes(*bytes);
        }
        let [year, month, week_day, day, hour, minute, second, milliseconds] = values;
        let seconds = calendar::seconds_since_1601([year, month, week_day, day, hour, minute, second])
            .filter(|_| milliseconds < 1000)
            .ok_or(Error::INVALID_PARAMETER)?;
        Ok(write_file_time(to, seconds * TICKS_IN_A_SECOND + u64::from(milliseconds) * 10_000)?)
    };
    success(convert())
}

/// Minus one, zero or one, when the first is earlier, the same or later.
extern "stdcall" fn compare_file_time(first: Address, second: Address) -> i32 {
    let order = read_file_time(first).and_then(|first| Ok(first.cmp(&read_file_time(second)?)));
    order.map_or(0, |order| order as i32)
}

// These functions have no way to fail.

extern "stdcall" fn get_local_time(to: Address) {
    let now = since_1970();
    let _ = write_date(to, linux::local_date(now.as_secs()), now.subsec_millis());
}

extern "stdcall" fn get_system_time(to: Address) {
    let now = since_1970();
    let _ = write_date(to, linux::universal_date(now.as_secs()), now.subsec_millis());
}

/// The universal time, in tenths of microseconds since 1601.
extern "stdcall" fn get_system_time_as_file_time(to: Address) {
    let _ = write_file_time(to, super::search::file_time(SystemTime::now()));
}

/// Gives the difference to the universal time, without the rules of daylight saving: today's difference already
/// includes it.
extern "stdcall" fn get_time_zone_information(to: Address) -> u32 {
    const SIZE: u32 = 172;
    const UNKNOWN: u32 = 0;
    const FAILED: u32 = u32::MAX;
    let east = linux::local_date(since_1970().as_secs()).map_or(0, |date| date.seconds_east);
    let written = to.clear(SIZE).and_then(|()| to.write_u32((-east / 60).cast_unsigned()));
    if written.is_ok() { UNKNOWN } else { FAILED }
}

/// The date and the time of the files of MS-DOS, of 16 bits each: `yyyyyyym mmmddddd` from 1980, and
/// `hhhhhmmm mmmsssss` with the seconds in pairs.
extern "stdcall" fn dos_to_file_time(date: u32, time: u32, to: Address) -> i32 {
    let part = |of: u32, from: u32, bits: u32| u16::try_from(of >> from & ((1 << bits) - 1)).unwrap_or(0);
    let moment = [
        1980 + part(date, 9, 7),
        part(date, 5, 4),
        0,
        part(date, 0, 5),
        part(time, 11, 5),
        part(time, 5, 6),
        part(time, 0, 5) * 2,
    ];
    let seconds = calendar::seconds_since_1601(moment).ok_or(Error::INVALID_PARAMETER);
    success(seconds.and_then(|seconds| Ok(write_file_time(to, seconds * TICKS_IN_A_SECOND)?)))
}

/// The other way. The seconds are rounded up to a pair, as in Windows.
extern "stdcall" fn file_time_to_dos(from: Address, date_to: Address, time_to: Address) -> i32 {
    let convert = || {
        let seconds = read_file_time(from)?.div_ceil(2 * TICKS_IN_A_SECOND) * 2;
        let seconds = seconds.checked_sub(SECONDS_FROM_1601_TO_1970).ok_or(Error::INVALID_PARAMETER)?;
        let date = linux::universal_date(seconds).ok_or(Error::INVALID_PARAMETER)?;
        let year = date.year - 1980;
        if !(0..128).contains(&year) {
            return Err(Error::INVALID_PARAMETER);
        }
        let word = |word: i32| u16::try_from(word).unwrap_or(0).to_le_bytes();
        date_to.write(&word((year << 9) | (date.month << 5) | date.day))?;
        Ok(time_to.write(&word((date.hour << 11) | (date.minute << 5) | (date.second / 2)))?)
    };
    success(convert())
}
