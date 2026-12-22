//! What the system is like for all programs: its colors and its settings.

use crate::api::error::{Error, FALSE, TRUE, success};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("GetSysColor", 4, get_sys_color as extern "stdcall" fn(_) -> _),
        export("SystemParametersInfoA", 16, system_parameters_info as extern "stdcall" fn(_, _, _, _) -> _),
    ]
}

/// The colors of Windows 98 as it is installed, as `0x00bbggrr`, from `COLOR_SCROLLBAR` to `COLOR_GRADIENTINACTIVECAPTION`.
const COLORS: [u32; 29] = [
    0xC0C0C0, 0x808000, 0x800000, 0x808080, 0xC0C0C0, 0xFFFFFF, 0x000000, 0x000000, 0x000000, 0xFFFFFF, 0xC0C0C0,
    0xC0C0C0, 0x808080, 0x800000, 0xFFFFFF, 0xC0C0C0, 0x808080, 0x808080, 0x000000, 0xC0C0C0, 0xFFFFFF, 0x000000,
    0xDFDFDF, 0x000000, 0xE1FFFF, 0xC0C0C0, 0x800000, 0xD08410, 0xB5B5B5,
];

/// Black for a number that does not exist, as Windows answers.
pub fn system_color(index: u32) -> u32 {
    COLORS.get(index as usize).copied().unwrap_or(0)
}

extern "stdcall" fn get_sys_color(index: u32) -> u32 {
    system_color(index)
}

/// Games turn the screen saver and the saving of energy off while they run, and back on at the end. Those of Linux are
/// not changed: they are said to be off, and the changes are accepted.
extern "stdcall" fn system_parameters_info(action: u32, _number: u32, data: u32, _change: u32) -> i32 {
    const GET_SCREEN_SAVER: u32 = 0x10;
    const SET_SCREEN_SAVER: u32 = 0x11;
    const GET_LOW_POWER: u32 = 0x53;
    const SET_LOW_POWER: u32 = 0x55;
    const GET_WORK_AREA: u32 = 0x30;
    match action {
        // The whole screen: there is no bar of Windows on it.
        GET_WORK_AREA => {
            let mode = state::get().display().mode;
            success(Address(data).write_numbers(&[0, 0, mode.width, mode.height]).map_err(Error::from))
        }
        GET_SCREEN_SAVER | GET_LOW_POWER => success(Address(data).write_numbers(&[0]).map_err(Error::from)),
        SET_SCREEN_SAVER | SET_LOW_POWER => TRUE,
        _ => {
            state::get().report.add_not_found(format!("user32.dll: SystemParametersInfoA {action:#x}"));
            FALSE
        }
    }
}
