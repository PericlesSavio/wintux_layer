//! What a program asks about the computer and about how it was started. The computer is one with Windows 98.

use wintux_core::text;

use crate::api::error::{TRUE, success, value_or};
use crate::api::kernel32::files;
use crate::api::{Error, Export, export};
use crate::clock;
use crate::guest::{Address, BadAddress};
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("FreeEnvironmentStringsA", 4, free_environment_strings as extern "stdcall" fn(_) -> _),
        export("FreeEnvironmentStringsW", 4, free_environment_strings as extern "stdcall" fn(_) -> _),
        export("GetEnvironmentStrings", 0, get_environment_strings as extern "stdcall" fn() -> _),
        export("GetProfileIntA", 12, get_profile_int as extern "stdcall" fn(_, _, _) -> _),
        export("GetStartupInfoA", 4, get_startup_info as extern "stdcall" fn(_) -> _),
        export("GetSystemInfo", 4, get_system_info as extern "stdcall" fn(_)),
        export("GetTickCount", 0, get_tick_count as extern "stdcall" fn() -> _),
        export("GetComputerNameA", 8, get_computer_name as extern "stdcall" fn(_, _) -> _),
        export("GetVersion", 0, get_version as extern "stdcall" fn() -> _),
        export("GetVersionExA", 4, get_version_ex as extern "stdcall" fn(_) -> _),
        export("MulDiv", 12, mul_div as extern "stdcall" fn(_, _, _) -> _),
        export("IsProcessorFeaturePresent", 4, is_processor_feature_present as extern "stdcall" fn(_) -> _),
        export("IsDebuggerPresent", 0, is_debugger_present as extern "stdcall" fn() -> _),
        export("EncodePointer", 4, same_pointer as extern "stdcall" fn(_) -> _),
        export("DecodePointer", 4, same_pointer as extern "stdcall" fn(_) -> _),
        export("GlobalMemoryStatus", 4, global_memory_status as extern "stdcall" fn(_)),
        export("QueryPerformanceCounter", 4, query_performance_counter as extern "stdcall" fn(_) -> _),
        export("QueryPerformanceFrequency", 4, query_performance_frequency as extern "stdcall" fn(_) -> _),
        export("SetConsoleCtrlHandler", 8, set_console_ctrl_handler as extern "stdcall" fn(_, _) -> _),
        export("SetHandleCount", 4, set_handle_count as extern "stdcall" fn(_) -> _),
        export("SetEnvironmentVariableA", 8, set_environment_variable as extern "stdcall" fn(_, _) -> _),
    ]
}

/// 4.10. The highest bits say that it is not Windows NT.
extern "stdcall" fn get_version() -> u32 {
    0xC000_0A04
}

/// `OSVERSIONINFOA`: Windows 98, its first edition, which says that it is not Windows NT.
extern "stdcall" fn get_version_ex(to: Address) -> i32 {
    const SIZE: u32 = 148;
    const WINDOWS_95_AND_98: u32 = 1;
    let fill = || {
        if to.read_u32()? != SIZE {
            return Err(Error::INVALID_PARAMETER);
        }
        to.after(4)?.write_numbers(&[4, 10, 0x040A_07CE, WINDOWS_95_AND_98])?;
        // No service pack.
        Ok(to.after(20)?.write(&[0; 128])?)
    };
    success(fill())
}

/// `SYSTEM_INFO`: one Pentium, with the addresses that Windows 98 gives to programs.
extern "stdcall" fn get_system_info(to: Address) {
    const PENTIUM: u32 = 586;
    const FIRST_ADDRESS: u32 = 0x40_0000;
    const LAST_ADDRESS: u32 = 0x7FFF_FFFF;
    let info = [0, 0x1000, FIRST_ADDRESS, LAST_ADDRESS, 1, 1, PENTIUM, 0x1_0000, 5];
    // The function has no way to fail.
    let _ = to.write_numbers(&info);
}

/// `MEMORYSTATUS`: a computer with 128 MB, half of it free. Programs of the time may fail with much more.
extern "stdcall" fn global_memory_status(to: Address) {
    const SIZE: u32 = 32;
    const MB: u32 = 0x10_0000;
    // The function has no way to fail.
    let _ = to.write_numbers(&[SIZE, 50, 128 * MB, 64 * MB, 512 * MB, 448 * MB, 2044 * MB, 1536 * MB]);
}

/// Nobody presses `Ctrl+C` in a game, so the function of the program is never called.
extern "stdcall" fn set_console_ctrl_handler(_function: u32, _must_add: i32) -> i32 {
    TRUE
}

/// Reads a number from `WIN.INI`, the choices of the user in old programs. There is no such file here.
extern "stdcall" fn get_profile_int(section: Address, key: Address, usual: u32) -> u32 {
    const LIMIT: u32 = 256;
    let read = |from: Address| from.read_text(LIMIT).ok().flatten().map(|text| text::decode(&text)).unwrap_or_default();
    state::get().report.add_not_found(format!("WIN.INI: [{}] {}", read(section), read(key)));
    usual
}

extern "stdcall" fn get_tick_count() -> u32 {
    clock::milliseconds()
}

extern "stdcall" fn query_performance_counter(to: Address) -> i32 {
    write_counts(to, clock::counts())
}

extern "stdcall" fn query_performance_frequency(to: Address) -> i32 {
    write_counts(to, clock::COUNTS_PER_SECOND)
}

fn write_counts(to: Address, counts: u64) -> i32 {
    let (low, high) = files::halves(counts);
    success(to.write_numbers(&[low, high]).map_err(Error::from))
}

/// There has been no limit to change since Windows 3.1.
extern "stdcall" fn set_handle_count(count: u32) -> u32 {
    count
}

/// `STARTUPINFOA`, which says that the program was started without any special wish.
extern "stdcall" fn get_startup_info(to: Address) {
    const SIZE: u32 = 68;
    // The function has no way to fail.
    let _ = to.clear(SIZE).and_then(|()| to.write_u32(SIZE));
}

/// Nothing of the user goes to the game.
const ENVIRONMENT: &[u8] = b"PATH=C:\\WINDOWS\0TEMP=C:\\TEMP\0TMP=C:\\TEMP\0windir=C:\\WINDOWS\0\0";

extern "stdcall" fn get_environment_strings() -> u32 {
    let size = u32::try_from(ENVIRONMENT.len()).unwrap_or(0);
    let place = state::get().heaps().take(size).map_err(Error::from);
    value_or(
        0,
        place.and_then(|place| {
            Address(place).write(ENVIRONMENT).map_err(|BadAddress| Error::NOT_ENOUGH_MEMORY)?;
            Ok(place)
        }),
    )
}

/// Accepted and forgotten: `_putenv` of the C library of the game calls it, and keeps its own copy, which is the one
/// that the game reads. Nothing here reads a variable by its name.
extern "stdcall" fn set_environment_variable(_name: Address, _value: Address) -> i32 {
    TRUE
}

extern "stdcall" fn free_environment_strings(strings: u32) -> i32 {
    state::get().heaps().give_back(strings);
    TRUE
}

/// The same name for every computer: games only show it, or use it in their network games.
extern "stdcall" fn get_computer_name(to: Address, size: Address) -> i32 {
    success(give_name(b"WINTUX", to, size, false, Error::BUFFER_OVERFLOW))
}

/// Writes a name and its size, which counts its end or not. When it does not fit, only the size it needs.
pub fn give_name(name: &[u8], to: Address, size: Address, counts_end: bool, too_small: Error) -> Result<(), Error> {
    let needed = u32::try_from(name.len() + 1).map_err(|_| Error::INVALID_PARAMETER)?;
    if size.read_u32()? < needed {
        size.write_u32(needed)?;
        return Err(too_small);
    }
    to.write(name)?;
    to.after(needed - 1)?.write(&[0])?;
    Ok(size.write_u32(if counts_end { needed } else { needed - 1 })?)
}

/// `a * b / c` without overflow in the middle, rounded half away from zero. -1 when it does not fit or `c` is zero.
extern "stdcall" fn mul_div(a: i32, b: i32, c: i32) -> i32 {
    if c == 0 {
        return -1;
    }
    let (product, divisor) = (i64::from(a) * i64::from(b), i64::from(c));
    let half = divisor.abs() / 2;
    let rounded = if (product < 0) == (divisor < 0) {
        product + half * divisor.signum()
    } else {
        product - half * divisor.signum()
    };
    i32::try_from(rounded / divisor).unwrap_or(-1)
}

/// What every processor that runs Linux in 64 bits has: compare and exchange of 64 bits, MMX, SSE, the time stamp
/// counter and SSE2.
const PRESENT_FEATURES: [u32; 5] = [2, 3, 6, 8, 10];

extern "stdcall" fn is_processor_feature_present(feature: u32) -> i32 {
    PRESENT_FEATURES.contains(&feature).into()
}

extern "stdcall" fn is_debugger_present() -> i32 {
    0
}

/// Hiding pointers protects from attacks, which a game does not need: they stay as they are, so either function
/// undoes the other.
extern "stdcall" fn same_pointer(pointer: u32) -> u32 {
    pointer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mul_div_rounds_half_away_from_zero() {
        assert_eq!(mul_div(10, 96, 72), 13);
        assert_eq!(mul_div(3, 1, 2), 2);
        assert_eq!(mul_div(-3, 1, 2), -2);
        assert_eq!(mul_div(3, 1, -2), -2);
        assert_eq!(mul_div(5, 1, 4), 1);
        assert_eq!(mul_div(i32::MAX, 2, 2), i32::MAX);
        assert_eq!(mul_div(i32::MAX, 4, 2), -1);
        assert_eq!(mul_div(1, 1, 0), -1);
    }
}
