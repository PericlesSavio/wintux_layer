//! The precise clock and its timers, the music of the disc, and the joysticks.

mod cd_audio;
mod film;
mod joystick;
mod mci_string;
mod midi;
mod midi_stream;
mod mixer;
mod mmio;
mod play_sound;
mod wave_audio;
mod wave_out;

use std::time::Duration;

use crate::api::{Export, export};
use crate::clock;
use crate::guest::Address;
use crate::state;
use crate::timers::{self, Timer};

pub fn exports() -> Vec<Export> {
    vec![
        export("midiOutGetNumDevs", 0, midi_stream::midi_out_count as extern "stdcall" fn() -> _),
        export("midiOutGetDevCapsA", 12, midi_stream::midi_out_details as extern "stdcall" fn(_, _, _) -> _),
        export("mciGetDeviceIDA", 4, mci_string::mci_get_device_id as extern "stdcall" fn(_) -> _),
        export("PlaySoundA", 12, play_sound::play_sound as extern "stdcall" fn(_, _, _) -> _),
        export("sndPlaySoundA", 8, play_sound::snd_play_sound as extern "stdcall" fn(_, _) -> _),
        export("auxGetDevCapsA", 12, no_device_details as extern "stdcall" fn(_, _, _) -> _),
        export("auxGetNumDevs", 0, no_devices as extern "stdcall" fn() -> _),
        export("auxGetVolume", 8, no_device_volume as extern "stdcall" fn(_, _) -> _),
        export("auxSetVolume", 8, no_device_volume as extern "stdcall" fn(_, _) -> _),
        export("joyGetDevCapsA", 12, joystick::joy_details as extern "stdcall" fn(_, _, _) -> _),
        export("joyGetNumDevs", 0, joystick::joy_count as extern "stdcall" fn() -> _),
        export("joyGetPos", 8, joystick::joy_position as extern "stdcall" fn(_, _) -> _),
        export("joyGetPosEx", 8, joystick::joy_position_and_more as extern "stdcall" fn(_, _) -> _),
        export("joyReleaseCapture", 4, joystick::joy_release_capture as extern "stdcall" fn(_) -> _),
        export("joySetCapture", 16, joystick::joy_set_capture as extern "stdcall" fn(_, _, _, _) -> _),
        export("midiOutClose", 4, midi_stream::midi_stream_close as extern "stdcall" fn(_) -> _),
        export("midiOutGetErrorTextA", 12, midi_stream::midi_out_error_text as extern "stdcall" fn(_, _, _) -> _),
        export("midiOutLongMsg", 12, midi_stream::midi_out_long_msg as extern "stdcall" fn(_, _, _) -> _),
        export("midiOutOpen", 20, midi_stream::midi_out_open as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("midiOutPrepareHeader", 12, midi_stream::midi_out_prepare_header as extern "stdcall" fn(_, _, _) -> _),
        export("midiOutReset", 4, midi_stream::midi_out_reset as extern "stdcall" fn(_) -> _),
        export("midiOutShortMsg", 8, midi_stream::midi_out_short_msg as extern "stdcall" fn(_, _) -> _),
        export(
            "midiOutUnprepareHeader",
            12,
            midi_stream::midi_out_unprepare_header as extern "stdcall" fn(_, _, _) -> _,
        ),
        export("midiStreamClose", 4, midi_stream::midi_stream_close as extern "stdcall" fn(_) -> _),
        export("midiStreamOpen", 24, midi_stream::midi_stream_open as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("midiStreamOut", 12, midi_stream::midi_stream_out as extern "stdcall" fn(_, _, _) -> _),
        export("midiStreamPause", 4, midi_stream::midi_stream_pause as extern "stdcall" fn(_) -> _),
        export("midiStreamPosition", 12, midi_stream::midi_stream_position as extern "stdcall" fn(_, _, _) -> _),
        export("midiStreamProperty", 12, midi_stream::midi_stream_property as extern "stdcall" fn(_, _, _) -> _),
        export("midiStreamRestart", 4, midi_stream::midi_stream_restart as extern "stdcall" fn(_) -> _),
        export("midiStreamStop", 4, midi_stream::midi_stream_stop as extern "stdcall" fn(_) -> _),
        export("mixerGetNumDevs", 0, no_devices as extern "stdcall" fn() -> _),
        export("mixerOpen", 20, mixer::mixer_open as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("mixerClose", 4, mixer::mixer_close as extern "stdcall" fn(_) -> _),
        export("mixerGetDevCapsA", 12, mixer::mixer_details as extern "stdcall" fn(_, _, _) -> _),
        export("mixerGetLineInfoA", 12, mixer::mixer_get_line_info as extern "stdcall" fn(_, _, _) -> _),
        export("mixerGetLineControlsA", 12, mixer::no_control as extern "stdcall" fn(_, _, _) -> _),
        export("mixerGetControlDetailsA", 12, mixer::no_control as extern "stdcall" fn(_, _, _) -> _),
        export("mixerSetControlDetails", 12, mixer::no_control as extern "stdcall" fn(_, _, _) -> _),
        export("mciGetErrorStringA", 12, cd_audio::mci_get_error_string as extern "stdcall" fn(_, _, _) -> _),
        export("mciSendCommandW", 16, cd_audio::mci_send_command as extern "stdcall" fn(_, _, _, _) -> _),
        export("mciSendCommandA", 16, cd_audio::mci_send_command as extern "stdcall" fn(_, _, _, _) -> _),
        export("mciSendStringA", 16, mci_string::mci_send_string as extern "stdcall" fn(_, _, _, _) -> _),
        export("mmioAdvance", 12, mmio::mmio_advance as extern "stdcall" fn(_, _, _) -> _),
        export("mmioAscend", 12, mmio::mmio_ascend as extern "stdcall" fn(_, _, _) -> _),
        export("mmioClose", 8, mmio::mmio_close as extern "stdcall" fn(_, _) -> _),
        export("mmioDescend", 16, mmio::mmio_descend as extern "stdcall" fn(_, _, _, _) -> _),
        export("mmioGetInfo", 12, mmio::mmio_get_info as extern "stdcall" fn(_, _, _) -> _),
        export("mmioOpenA", 12, mmio::mmio_open as extern "stdcall" fn(_, _, _) -> _),
        export("mmioRead", 12, mmio::mmio_read as extern "stdcall" fn(_, _, _) -> _),
        export("mmioSeek", 12, mmio::mmio_seek as extern "stdcall" fn(_, _, _) -> _),
        export("mmioSetBuffer", 16, mmio::mmio_set_buffer as extern "stdcall" fn(_, _, _, _) -> _),
        export("mmioStringToFOURCCA", 8, mmio::mmio_string_to_code as extern "stdcall" fn(_, _) -> _),
        export("mmioSetInfo", 12, mmio::mmio_set_info as extern "stdcall" fn(_, _, _) -> _),
        export("OpenDriver", 12, no_driver as extern "stdcall" fn(_, _, _) -> _),
        export("CloseDriver", 12, no_driver as extern "stdcall" fn(_, _, _) -> _),
        export("SendDriverMessage", 16, ask_no_driver as extern "stdcall" fn(_, _, _, _) -> _),
        export("timeBeginPeriod", 4, time_period as extern "stdcall" fn(_) -> _),
        export("timeEndPeriod", 4, time_period as extern "stdcall" fn(_) -> _),
        export("timeGetDevCaps", 8, time_get_dev_caps as extern "stdcall" fn(_, _) -> _),
        export("timeGetTime", 0, time_get_time as extern "stdcall" fn() -> _),
        export("timeKillEvent", 4, time_kill_event as extern "stdcall" fn(_) -> _),
        export("timeSetEvent", 20, time_set_event as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("waveInAddBuffer", 12, no_input_block as extern "stdcall" fn(_, _, _) -> _),
        export("waveInClose", 4, no_input as extern "stdcall" fn(_) -> _),
        export("waveInOpen", 24, no_input_to_open as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("waveInPrepareHeader", 12, no_input_block as extern "stdcall" fn(_, _, _) -> _),
        export("waveInReset", 4, no_input as extern "stdcall" fn(_) -> _),
        export("waveInStart", 4, no_input as extern "stdcall" fn(_) -> _),
        export("waveInUnprepareHeader", 12, no_input_block as extern "stdcall" fn(_, _, _) -> _),
        export("waveOutGetDevCapsA", 12, wave_out::wave_out_get_dev_caps as extern "stdcall" fn(_, _, _) -> _),
        export("waveInGetDevCapsA", 12, no_input_to_describe as extern "stdcall" fn(_, _, _) -> _),
        export("waveInGetNumDevs", 0, no_devices as extern "stdcall" fn() -> _),
        export("waveOutGetPosition", 12, wave_out::wave_out_get_position as extern "stdcall" fn(_, _, _) -> _),
        export("waveOutGetID", 8, wave_out::wave_out_get_id as extern "stdcall" fn(_, _) -> _),
        export("waveOutGetVolume", 8, wave_out::wave_out_get_volume as extern "stdcall" fn(_, _) -> _),
        export("waveOutSetVolume", 8, wave_out::wave_out_set_volume as extern "stdcall" fn(_, _) -> _),
        export("waveOutGetNumDevs", 0, one_device as extern "stdcall" fn() -> _),
        export("waveOutClose", 4, wave_out::wave_out_close as extern "stdcall" fn(_) -> _),
        export("waveOutOpen", 24, wave_out::wave_out_open as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("waveOutPrepareHeader", 12, wave_out::wave_out_prepare_header as extern "stdcall" fn(_, _, _) -> _),
        export("waveOutMessage", 16, ask_driver as extern "stdcall" fn(_, _, _, _) -> _),
        export("waveOutPause", 4, wave_out::wave_out_pause as extern "stdcall" fn(_) -> _),
        export("waveOutRestart", 4, wave_out::wave_out_restart as extern "stdcall" fn(_) -> _),
        export("waveOutReset", 4, wave_out::wave_out_reset as extern "stdcall" fn(_) -> _),
        export("waveOutUnprepareHeader", 12, wave_out::wave_out_unprepare_header as extern "stdcall" fn(_, _, _) -> _),
        export("waveOutWrite", 12, wave_out::wave_out_write as extern "stdcall" fn(_, _, _) -> _),
    ]
}

/// There are no devices whose volume the game could change: the user changes it for all the sounds in the menu.
extern "stdcall" fn no_devices() -> u32 {
    0
}

/// The one that `waveOutOpen` opens.
extern "stdcall" fn one_device() -> u32 {
    1
}

/// The drivers of Windows, such as `joystick.drv`, that some games open by themselves: there are none.
extern "stdcall" fn no_driver(_driver: u32, _first: u32, _second: u32) -> u32 {
    0
}

extern "stdcall" fn ask_no_driver(_driver: u32, _message: u32, _first: u32, _second: u32) -> u32 {
    0
}

/// `MMSYSERR_BADDEVICEID`, as there are none.
extern "stdcall" fn no_device_volume(_device: u32, _volume: u32) -> u32 {
    2
}

/// `MMSYSERR_BADDEVICEID`: there is no microphone.
extern "stdcall" fn no_input_to_describe(_device: u32, _to: u32, _size: u32) -> u32 {
    2
}

/// The same, to open it.
extern "stdcall" fn no_input_to_open(_: u32, _: u32, _: u32, _: u32, _: u32, _: u32) -> u32 {
    2
}

/// `MMSYSERR_INVALHANDLE`, as none was opened.
extern "stdcall" fn no_input(_device: u32) -> u32 {
    5
}

extern "stdcall" fn no_input_block(_device: u32, _header: u32, _size: u32) -> u32 {
    5
}

extern "stdcall" fn no_device_details(_device: u32, _to: u32, _size: u32) -> u32 {
    2
}

/// The clock is always precise to the millisecond, so asking for it changes nothing.
extern "stdcall" fn time_period(_milliseconds: u32) -> u32 {
    0
}

/// `TIMECAPS`: the shortest and the longest periods of the timers, in milliseconds, as Windows 98 has them.
extern "stdcall" fn time_get_dev_caps(to: Address, size: u32) -> u32 {
    const NO_CAN_DO: u32 = 97;
    if size < 8 {
        return NO_CAN_DO;
    }
    if to.write_numbers(&[1, 1_000_000]).is_ok() { 0 } else { NO_CAN_DO }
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
    if timers::end(number) { DONE } else { INVALID }
}

/// What only the driver of the sound card knows: there is none.
extern "stdcall" fn ask_driver(_device: u32, _what: u32, _first: u32, _second: u32) -> u32 {
    const NOT_SUPPORTED: u32 = 8;
    NOT_SUPPORTED
}
