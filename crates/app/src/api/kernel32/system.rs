//! What a program asks about the computer and about how it was started. The computer is one with Windows 98.

use wintux_core::text;

use crate::api::error::{TRUE, success, value_or};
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
        export("GlobalMemoryStatus", 4, global_memory_status as extern "stdcall" fn(_)),
        export("SetConsoleCtrlHandler", 8, set_console_ctrl_handler as extern "stdcall" fn(_, _) -> _),
        export("SetHandleCount", 4, set_handle_count as extern "stdcall" fn(_) -> _),
    ]
}

/// 4.10. The highest bits say that it is not Windows NT.
extern "stdcall" fn get_version() -> u32 {
    0xC000_0A04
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
