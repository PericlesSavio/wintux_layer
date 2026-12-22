//! Date and time.

use std::time::{Duration, SystemTime};

use crate::api::error::{Error, success};
use crate::api::{Export, export};
use crate::guest::{Address, BadAddress};
use crate::linux::{self, Date};

pub fn exports() -> Vec<Export> {
    vec![
        export("FileTimeToLocalFileTime", 8, file_time_to_local as extern "stdcall" fn(_, _) -> _),
        export("FileTimeToSystemTime", 8, file_time_to_system_time as extern "stdcall" fn(_, _) -> _),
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
const SECONDS_FROM_1601_TO_1970: u64 = 11_644_473_600;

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
    let convert = || {
        let time = read_file_time(from)?;
        let since_1970 = (time / TICKS_IN_A_SECOND).checked_sub(SECONDS_FROM_1601_TO_1970);
        let east = since_1970.and_then(linux::local_date).map_or(0, |date| date.seconds_east);
        let local = time.checked_add_signed(i64::from(east) * TICKS_IN_A_SECOND.cast_signed());
        Ok(write_file_time(to, local.ok_or(Error::INVALID_PARAMETER)?)?)
    };
    success(convert())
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
