//! WAVMIX16.DLL (WaveMix), which plays up to eight waves at the same time: each channel has its own queue.

use crate::api::{Call, Impl, far};
use crate::gui::user as user32;
use crate::host::audio;
use crate::kernel::kernel_ext::{key_of_far, resource_bytes};
use crate::kernel::{global_alloc, global_free, text_at};
use crate::program::ne::ResKey;
use crate::user::{rd32, rdu16};
use std::collections::BTreeMap;
use std::sync::Mutex;

pub const MODULE: &str = "WAVMIX16";
const SESSION: u32 = 0x5758;
const ERROR: u32 = 1;
const CHANNELS: usize = 8;
const ALL: u32 = 1;

/// Waves opened: the selector of the handle given to the program -> the whole .WAV file.
static WAVES: Mutex<BTreeMap<u16, Vec<u8>>> = Mutex::new(BTreeMap::new());
/// When the queue of each channel ends, in ms.
static BUSY: Mutex<[u64; CHANNELS]> = Mutex::new([0; CHANNELS]);
/// Notices to be sent when a wave ends: (time, channel, window, wave).
static NOTICES: Mutex<Vec<(u64, u32, u32, u16)>> = Mutex::new(Vec::new());

const FOREVER: u64 = u64::MAX;

fn now() -> u64 {
    user32::now_ms() as u64
}

fn init(_c: &mut Call) -> u32 {
    SESSION
}

fn ok(_c: &mut Call) -> u32 {
    0
}

/// WaveMixActivate(session, on)
fn activate(c: &mut Call) -> u32 {
    if c.w(1) == 0 {
        silence(None);
    }
    0
}

/// WaveMixOpenWave(session, name, instance, flags): from a file, a resource of type WAVE or the memory of the program.
fn open_wave(c: &mut Call) -> u32 {
    const RESOURCE: u32 = 2;
    const MEMORY: u32 = 4;
    let flags = c.l(3);
    let wav = if flags & RESOURCE != 0 {
        resource_bytes(c.w(2), &ResKey::Name("WAVE".into()), &key_of_far(c.l(1)))
    } else if flags & MEMORY != 0 {
        None
    } else {
        std::fs::read(crate::host::files::host_path(&text_at(c.ptr(1)))).ok()
    };
    let Some(wav) = wav else { return 0 };
    let Some(block) = global_alloc(32) else { return 0 };
    WAVES.lock().unwrap().insert(block, wav);
    far(block, 0)
}

fn free_wave(c: &mut Call) -> u32 {
    let block = (c.l(1) >> 16) as u16;
    if WAVES.lock().unwrap().remove(&block).is_none() {
        return ERROR;
    }
    global_free(block);
    0
}

/// Stops one channel, or all of them. Nobody is told about waves cut short.
fn silence(channel: Option<u32>) {
    for i in 0..CHANNELS as u32 {
        if channel.is_none_or(|c| c == i) {
            BUSY.lock().unwrap()[i as usize] = 0;
            audio::stop_channel(i);
        }
    }
    NOTICES.lock().unwrap().retain(|n| channel.is_some_and(|c| c != n.1));
}

/// WaveMixFlushChannel and WaveMixCloseChannel (session, channel, flags).
fn flush(c: &mut Call) -> u32 {
    silence(if c.l(2) & ALL != 0 { None } else { Some(c.w(1) as u32) });
    0
}

fn close_session(_c: &mut Call) -> u32 {
    silence(None);
    0
}

/// WaveMixPlay: MIXPLAYPARAMS has size, session, channel, wave (far), window, flags (dword) and loops.
fn play(c: &mut Call) -> u32 {
    const CLEAR_QUEUE: u32 = 1;
    const USE_LRU: u32 = 2;
    let p = c.ptr(0);
    if p == 0 {
        return ERROR;
    }
    let (channel, wave, window, flags, loops) =
        unsafe { (rdu16(p + 4) as u32, rd32(p + 6), rdu16(p + 10) as u32, rd32(p + 12), rdu16(p + 16)) };
    let block = (wave >> 16) as u16;
    let Some(wav) = WAVES.lock().unwrap().get(&block).cloned() else { return ERROR };
    let channel = if flags & USE_LRU != 0 {
        let busy = BUSY.lock().unwrap();
        (0..CHANNELS).min_by_key(|&i| busy[i]).unwrap_or(0) as u32
    } else {
        channel
    };
    if channel as usize >= CHANNELS {
        return ERROR;
    }
    if flags & CLEAR_QUEUE != 0 {
        silence(Some(channel));
    }
    let length = audio::duration_ms(&wav) as u64;
    let end = {
        let mut busy = BUSY.lock().unwrap();
        let start = busy[channel as usize].max(now());
        let end = if loops == 0xFFFF || start == FOREVER { FOREVER } else { start + length * (loops as u64 + 1) };
        busy[channel as usize] = end;
        end
    };
    let loops = if loops == 0xFFFF { None } else { Some(loops as u32) };
    if !audio::play_channel(wav, channel, loops) {
        return ERROR;
    }
    if window != 0 && end != FOREVER {
        NOTICES.lock().unwrap().push((end, channel, window, block));
    }
    0
}

/// Tells the program which waves ended (MM_WOM_DONE).
pub fn tell_ended() {
    let mut all = NOTICES.lock().unwrap();
    if all.is_empty() {
        return;
    }
    let time = now();
    let (ended, left) = all.drain(..).partition(|n: &(u64, u32, u32, u16)| n.0 <= time);
    *all = left;
    drop(all);
    for (_, channel, window, block) in ended {
        user32::post_message(
            window,
            crate::multimedia::mmsystem::MM_WOM_DONE as u32,
            0,
            (block as u32) << 16 | channel,
        );
    }
}

/// WaveMixGetInfo: size, version, date and formats.
fn get_info(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    if p == 0 {
        return ERROR;
    }
    unsafe { crate::user::wr16(p + 2, 0x0203) };
    0
}

pub static IMPLS: &[Impl] = &[
    Impl { module: MODULE, name: "WAVEMIXINIT", sig: "", f: init },
    Impl { module: MODULE, name: "WAVEMIXACTIVATE", sig: "ww", f: activate },
    Impl { module: MODULE, name: "WAVEMIXOPENWAVE", sig: "wlwl", f: open_wave },
    Impl { module: MODULE, name: "WAVEMIXOPENCHANNEL", sig: "wwl", f: ok }, // WaveMixOpenChannel
    Impl { module: MODULE, name: "WAVEMIXPLAY", sig: "p", f: play },
    Impl { module: MODULE, name: "WAVEMIXFLUSHCHANNEL", sig: "wwl", f: flush },
    Impl { module: MODULE, name: "WAVEMIXCLOSECHANNEL", sig: "wwl", f: flush },
    Impl { module: MODULE, name: "WAVEMIXFREEWAVE", sig: "wl", f: free_wave },
    Impl { module: MODULE, name: "WAVEMIXCLOSESESSION", sig: "w", f: close_session },
    Impl { module: MODULE, name: "WAVEMIXPUMP", sig: "", f: ok }, // WaveMixPump
    Impl { module: MODULE, name: "WAVEMIXGETINFO", sig: "p", f: get_info },
    Impl { module: MODULE, name: "WAVEMIXCONFIGUREINIT", sig: "p", f: init },
];
