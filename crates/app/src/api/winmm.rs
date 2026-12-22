//! The precise clock and its timers, and the joysticks, of which there is none.

use std::time::Duration;

use crate::api::{Export, export};
use crate::clock;
use crate::state;
use crate::timers::{self, Timer};

pub fn exports() -> Vec<Export> {
    vec![
        export("joyGetDevCapsA", 12, no_joystick as extern "stdcall" fn(_, _, _) -> _),
        export("joyGetPosEx", 8, no_joystick_position as extern "stdcall" fn(_, _) -> _),
        export("joyReleaseCapture", 4, joy_release_capture as extern "stdcall" fn(_) -> _),
        export("joySetCapture", 16, joy_set_capture as extern "stdcall" fn(_, _, _, _) -> _),
        export("mciSendCommandA", 16, mci_send_command as extern "stdcall" fn(_, _, _, _) -> _),
        export("timeGetTime", 0, time_get_time as extern "stdcall" fn() -> _),
        export("timeKillEvent", 4, time_kill_event as extern "stdcall" fn(_) -> _),
        export("timeSetEvent", 20, time_set_event as extern "stdcall" fn(_, _, _, _, _) -> _),
    ]
}

/// The music of the disc is not played yet: as in a Windows without a device for it, which games accept.
extern "stdcall" fn mci_send_command(_device: u32, message: u32, _flags: u32, _parameters: u32) -> u32 {
    const OPEN: u32 = 0x0803;
    const DEVICE_NOT_INSTALLED: u32 = 306;
    const INVALID_DEVICE: u32 = 257;
    if message == OPEN {
        state::get().report.add_not_found("winmm.dll: mciSendCommandA, the music of the disc".to_owned());
        DEVICE_NOT_INSTALLED
    } else {
        INVALID_DEVICE
    }
}

/// What Windows says of a joystick that is not connected.
const JOYSTICK_UNPLUGGED: u32 = 167;

extern "stdcall" fn no_joystick(_joystick: u32, _to: u32, _size: u32) -> u32 {
    JOYSTICK_UNPLUGGED
}

extern "stdcall" fn no_joystick_position(_joystick: u32, _to: u32) -> u32 {
    JOYSTICK_UNPLUGGED
}

extern "stdcall" fn joy_set_capture(_window: u32, _joystick: u32, _period: u32, _changed: u32) -> u32 {
    JOYSTICK_UNPLUGGED
}

/// Nothing was captured, which is not an error.
extern "stdcall" fn joy_release_capture(_joystick: u32) -> u32 {
    0
}

extern "stdcall" fn time_get_time() -> u32 {
    clock::milliseconds()
}

/// Returns the number of the timer, or zero. The precision that the program accepts makes no difference to ours.
extern "stdcall" fn time_set_event(delay: u32, _precision: u32, function: u32, user: u32, flags: u32) -> u32 {
    const ONCE: u32 = 0;
    const PERIODIC: u32 = 1;
    // Windows goes up to 1000 seconds.
    if !(1..=1_000_000).contains(&delay) || function == 0 {
        return 0;
    }
    let delay = Duration::from_millis(delay.into());
    let period = match flags {
        ONCE => None,
        PERIODIC => Some(delay),
        _ => {
            state::get().report.add_not_found(format!("winmm.dll: timeSetEvent with the flags {flags:#x}"));
            return 0;
        }
    };
    timers::add(delay, Timer { period, function, user })
}

extern "stdcall" fn time_kill_event(number: u32) -> u32 {
    const DONE: u32 = 0;
    const INVALID: u32 = 11;
    if state::get().timers().remove(number) { DONE } else { INVALID }
}
