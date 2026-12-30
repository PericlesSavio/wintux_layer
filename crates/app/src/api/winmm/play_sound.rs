//! `sndPlaySoundA` and `PlaySoundA`: one sound at a time, from a file `.wav` or from the memory of the game.

use wintux_core::riff;
use wintux_core::sound::RATE;
use wintux_core::wave::Wave;

use crate::api::error::{FALSE, TRUE};
use crate::api::kernel32::{locate_existing, read_path};
use crate::guest::Address;
use crate::state;

const ASYNC: u32 = 0x1;
const MEMORY: u32 = 0x4;
const LOOPING: u32 = 0x8;
const NO_STOP: u32 = 0x10;
/// `SND_RESOURCE`, without the bit that it shares with `MEMORY`.
const RESOURCE: u32 = 0x4_0000;

/// The sounds that are resources of the program are not read.
pub extern "stdcall" fn play_sound(name: Address, _module: u32, flags: u32) -> i32 {
    if name != Address(0) && flags & RESOURCE != 0 {
        state::get().report.add_not_found("winmm.dll: PlaySoundA, a sound in the resources".to_owned());
        return FALSE;
    }
    snd_play_sound(name, flags)
}

/// Without a name, only stops the sound of before. The sounds of the desktop, known by a name, do not exist.
pub extern "stdcall" fn snd_play_sound(name: Address, flags: u32) -> i32 {
    if flags & NO_STOP != 0 && state::get().sound().announced.is_some() {
        return FALSE;
    }
    if name == Address(0) {
        state::get().sound().announced = None;
        return TRUE;
    }
    let data = if flags & MEMORY != 0 { read_memory(name) } else { read_file(name) };
    let Some(mut announced) = data.and_then(|data| Wave::read(&data)) else {
        state::get().report.add_not_found("winmm.dll: sndPlaySoundA, a sound that cannot be read".to_owned());
        return FALSE;
    };
    announced.voice.is_playing = true;
    announced.voice.is_looping = flags & ASYNC != 0 && flags & LOOPING != 0;
    let milliseconds = announced.voice.frames_left() as u64 * 1000 / u64::from(RATE);
    state::get().sound().announced = Some(announced);
    crate::sound::start();
    if flags & ASYNC == 0 {
        std::thread::sleep(std::time::Duration::from_millis(milliseconds));
    }
    TRUE
}

/// A whole `RIFF`, whose size comes after its name.
fn read_memory(from: Address) -> Option<Vec<u8>> {
    const LARGEST: u32 = 0x400_0000;
    let [name, size] = from.read_numbers().ok()?;
    if name != riff::RIFF || size > LARGEST {
        return None;
    }
    let mut data = vec![0; size as usize + 8];
    from.read(&mut data).ok()?;
    Some(data)
}

pub fn read_file(name: Address) -> Option<Vec<u8>> {
    locate_existing(&read_path(name).ok()?).ok()?.read().ok()
}
