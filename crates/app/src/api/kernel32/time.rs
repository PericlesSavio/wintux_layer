//! Date and time.

use std::time::{Duration, SystemTime};

use crate::api::{Export, export};
use crate::guest::{Address, BadAddress};
use crate::linux::{self, Date};

pub fn exports() -> Vec<Export> {
    vec![
        export("GetLocalTime", 4, get_local_time as extern "stdcall" fn(_) -> _),
        export("GetSystemTime", 4, get_system_time as extern "stdcall" fn(_) -> _),
        export("GetTimeZoneInformation", 4, get_time_zone_information as extern "stdcall" fn(_) -> _),
    ]
}

fn since_1970() -> Duration {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default()
}

/// Writes a `SYSTEMTIME`.
fn write_date(to: Address, date: Option<Date>) -> Result<(), BadAddress> {
    let Some(date) = date else { return to.clear(16) };
    let [year, month, week_day, day, hour, minute, second] =
        [date.year, date.month, date.week_day, date.day, date.hour, date.minute, date.second];
    let milliseconds = i32::try_from(since_1970().subsec_millis()).unwrap_or(0);
    let fields = [year, month, week_day, day, hour, minute, second, milliseconds];
    let bytes: Vec<u8> = fields.iter().flat_map(|&field| u16::try_from(field).unwrap_or(0).to_le_bytes()).collect();
    to.write(&bytes)
}

// These functions have no way to fail.

extern "stdcall" fn get_local_time(to: Address) {
    let _ = write_date(to, linux::local_date(since_1970().as_secs()));
}

extern "stdcall" fn get_system_time(to: Address) {
    let _ = write_date(to, linux::universal_date(since_1970().as_secs()));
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
