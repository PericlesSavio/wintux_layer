//! What a program asks about the computer and about how it was started. The computer is one with Windows 98.

use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use wintux_core::text;

use crate::api::error::{TRUE, success, value_or};
use crate::api::kernel32::{files, libraries};
use crate::api::{Error, Export, export};
use crate::clock;
use crate::guest::{Address, BadAddress};
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("FreeEnvironmentStringsA", 4, free_environment_strings as extern "stdcall" fn(_) -> _),
        export("FreeEnvironmentStringsW", 4, free_environment_strings as extern "stdcall" fn(_) -> _),
        export("GetEnvironmentStrings", 0, get_environment_strings as extern "stdcall" fn() -> _),
        export("GetEnvironmentVariableA", 12, get_environment_variable as extern "stdcall" fn(_, _, _) -> _),
        export("GetProfileIntA", 12, get_profile_int as extern "stdcall" fn(_, _, _) -> _),
        export("GetStartupInfoA", 4, get_startup_info as extern "stdcall" fn(_) -> _),
        export("GetSystemInfo", 4, get_system_info as extern "stdcall" fn(_)),
        export("GetTickCount", 0, get_tick_count as extern "stdcall" fn() -> _),
        export("GlobalMemoryStatusEx", 4, global_memory_status_ex as extern "stdcall" fn(_) -> _),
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

/// Whether the program was made with the tools of 2003 (Visual C++ 7.1) or later, by the number that they leave in it, or
/// asks for a later Windows than the 98, which would refuse to open it. Its time already had Windows XP, whose memory
/// these programs count on.
pub fn is_for_windows_xp() -> bool {
    const HEADER: u32 = 60;
    const TOOLS: u32 = 26;
    const WINDOWS: u32 = 72;
    let read = || -> Result<bool, Error> {
        let program = Address(libraries::get_module_handle(Address(0)));
        let header = program.after(program.after(HEADER)?.read_u32()?)?;
        let (mut tools, mut windows) = ([0; 2], [0; 2]);
        header.after(TOOLS)?.read(&mut tools)?;
        header.after(WINDOWS)?.read(&mut windows)?;
        Ok(tools >= [7, 10] || u16::from_le_bytes(windows) >= 5)
    };
    read().unwrap_or(false)
}

/// 5.1, of Windows XP, or 4.10, of Windows 98, where the highest bits say that it is not Windows NT.
extern "stdcall" fn get_version() -> u32 {
    if is_for_windows_xp() { 0x0A28_0105 } else { 0xC000_0A04 }
}

/// `OSVERSIONINFOA`: Windows 98, its first edition, which says that it is not Windows NT; or Windows XP.
extern "stdcall" fn get_version_ex(to: Address) -> i32 {
    const SIZE: u32 = 148;
    const WINDOWS_95_AND_98: u32 = 1;
    let fill = || {
        if is_for_windows_xp() {
            return write_windows_xp(to, (SIZE, SIZE + 8), b"Service Pack 2\0");
        }
        if to.read_u32()? != SIZE {
            return Err(Error::INVALID_PARAMETER);
        }
        to.after(4)?.write_numbers(&[4, 10, 0x040A_07CE, WINDOWS_95_AND_98])?;
        // No service pack.
        Ok(to.after(20)?.write(&[0; 128])?)
    };
    success(fill())
}

/// `OSVERSIONINFO` with this size, or `OSVERSIONINFOEX` with the longer one, which also tells the parts of the service
/// pack and which edition it is.
pub fn write_windows_xp(to: Address, (short, long): (u32, u32), pack: &[u8]) -> Result<(), Error> {
    const WINDOWS_NT: u32 = 2;
    const WORKSTATION: u32 = 1;
    let size = to.read_u32()?;
    if size != short && size != long {
        return Err(Error::INVALID_PARAMETER);
    }
    to.clear(size)?;
    to.write_numbers(&[size, 5, 1, 2600, WINDOWS_NT])?;
    to.after(20)?.write(pack)?;
    if size == long {
        to.after(short)?.write_numbers(&[2, WORKSTATION << 16])?;
    }
    Ok(())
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

/// The variables of the environment, as `NAME=value`.
struct Environment(Vec<Vec<u8>>);

/// The environment of the game, which it can change. Nothing of the user goes to it.
fn environment() -> MutexGuard<'static, Environment> {
    static ENVIRONMENT: LazyLock<Mutex<Environment>> = LazyLock::new(|| Mutex::new(Environment::new()));
    ENVIRONMENT.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Environment {
    fn new() -> Self {
        let first: [&[u8]; 4] = [b"PATH=C:\\WINDOWS", b"TEMP=C:\\TEMP", b"TMP=C:\\TEMP", b"windir=C:\\WINDOWS"];
        Self(first.map(<[u8]>::to_vec).to_vec())
    }

    /// Names are the same in capitals or not.
    fn position(&self, name: &[u8]) -> Option<usize> {
        self.0.iter().position(|line| {
            line.split_at_checked(name.len())
                .is_some_and(|(key, rest)| key.eq_ignore_ascii_case(name) && rest.starts_with(b"="))
        })
    }

    fn get(&self, name: &[u8]) -> Option<&[u8]> {
        self.0.get(self.position(name)?)?.get(name.len() + 1..)
    }

    /// Without a value, removes the variable.
    fn set(&mut self, name: &[u8], value: Option<&[u8]>) -> Result<(), Error> {
        // The folder of each drive is kept as `=C:`, by the libraries of C.
        if name.is_empty() || name[1..].contains(&b'=') {
            return Err(Error::INVALID_PARAMETER);
        }
        match (self.position(name), value.map(|value| [name, b"=", value].concat())) {
            (Some(at), Some(line)) => self.0[at] = line,
            (None, Some(line)) => self.0.push(line),
            (Some(at), None) => drop(self.0.remove(at)),
            (None, None) => return Err(Error::ENVVAR_NOT_FOUND),
        }
        Ok(())
    }

    /// Each variable ends with a zero, and one more ends them all.
    fn block(&self) -> Vec<u8> {
        let mut block = self.0.iter().flat_map(|line| [line, &b"\0"[..]].concat()).collect::<Vec<u8>>();
        block.push(0);
        block
    }
}

pub fn environment_variable(name: &[u8]) -> Option<Vec<u8>> {
    environment().get(name).map(<[u8]>::to_vec)
}

/// The longest name or value of a variable.
const VARIABLE_LIMIT: u32 = 32_767;

fn read_variable(from: Address) -> Result<Vec<u8>, Error> {
    from.read_text(VARIABLE_LIMIT)?.ok_or(Error::INVALID_PARAMETER)
}

extern "stdcall" fn get_environment_strings() -> u32 {
    let block = environment().block();
    let size = u32::try_from(block.len()).unwrap_or(0);
    let place = state::get().heaps().take(size).map_err(Error::from);
    value_or(
        0,
        place.and_then(|place| {
            Address(place).write(&block).map_err(|BadAddress| Error::NOT_ENOUGH_MEMORY)?;
            Ok(place)
        }),
    )
}

/// A null value removes the variable.
pub extern "stdcall" fn set_environment_variable(name: Address, value: Address) -> i32 {
    let change = || {
        let name = read_variable(name)?;
        let value = if value == Address(0) { None } else { Some(read_variable(value)?) };
        environment().set(&name, value.as_deref())
    };
    success(change())
}

/// The size of the value without its end, or, when it does not fit, the size that it needs with its end.
pub extern "stdcall" fn get_environment_variable(name: Address, to: Address, size: u32) -> u32 {
    let give = || {
        let name = read_variable(name)?;
        let value = environment().get(&name).ok_or(Error::ENVVAR_NOT_FOUND)?.to_vec();
        let length = u32::try_from(value.len()).map_err(|_| Error::INVALID_PARAMETER)?;
        if size <= length {
            return Ok(length + 1);
        }
        to.write(&value)?;
        to.after(length)?.write(&[0])?;
        Ok(length)
    };
    value_or(0, give())
}

extern "stdcall" fn free_environment_strings(strings: u32) -> i32 {
    state::get().heaps().give_back(strings);
    TRUE
}

/// The same name for every computer: games only show it, or use it in their network games.
pub extern "stdcall" fn get_computer_name(to: Address, size: Address) -> i32 {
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

/// `MEMORYSTATUSEX`: the same as in `GlobalMemoryStatus`, with sizes of 64 bits.
extern "stdcall" fn global_memory_status_ex(to: Address) -> i32 {
    const SIZE: u32 = 64;
    const MB: u32 = 0x10_0000;
    let sizes = [128, 64, 512, 448, 2044, 1536, 0].map(|size| [size * MB, 0]);
    let status = [&[SIZE, 50][..], sizes.as_flattened()].concat();
    success(to.write_numbers(&status).map_err(Error::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_are_found_by_their_name_in_capitals_or_not() {
        let environment = Environment::new();
        assert_eq!(environment.get(b"TEMP"), Some(&b"C:\\TEMP"[..]));
        assert_eq!(environment.get(b"windir"), Some(&b"C:\\WINDOWS"[..]));
        assert_eq!(environment.get(b"WINDIR"), Some(&b"C:\\WINDOWS"[..]));
        assert_eq!(environment.get(b"TEM"), None);
        assert_eq!(environment.get(b"__MSVCRT_HEAP_SELECT"), None);
        assert_eq!(environment.get(b""), None);
    }

    #[test]
    fn variables_are_added_changed_and_removed() {
        let mut environment = Environment::new();
        assert_eq!(environment.set(b"Game", Some(b"a=b")), Ok(()));
        assert_eq!(environment.get(b"GAME"), Some(&b"a=b"[..]));
        assert_eq!(environment.set(b"temp", Some(b"")), Ok(()));
        assert_eq!(environment.get(b"TEMP"), Some(&b""[..]));
        assert_eq!(environment.set(b"PATH", None), Ok(()));
        assert_eq!(environment.set(b"PATH", None), Err(Error::ENVVAR_NOT_FOUND));
        assert_eq!(environment.set(b"", Some(b"x")), Err(Error::INVALID_PARAMETER));
        assert_eq!(environment.set(b"a=b", Some(b"x")), Err(Error::INVALID_PARAMETER));
        assert_eq!(environment.block(), b"temp=\0TMP=C:\\TEMP\0windir=C:\\WINDOWS\0Game=a=b\0\0");
    }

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
