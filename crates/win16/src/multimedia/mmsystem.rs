//! MMSYSTEM.DLL: waves that the program sends piece by piece, the clock and files. There are no joysticks, and
//! programs are told so. MIDI is in `midi.rs`.

use crate::api::{Call, Impl, far_to_linear, zero};
use crate::gui::user as user32;
use crate::host::audio;
use crate::kernel::kernel_ext::{dos_close, open_file, read_into, write_from};
use crate::user::{rd32, trans_call, wr16, wr32};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

// ---- waves ----------------------------------------------------------------------------------

/// Out of the ones of WavMix (0 to 7) and SOUND.DRV (100).
const CHANNEL: u32 = 101;
const HANDLE: u16 = 0x5700;

pub(crate) const BAD_DEVICE: u32 = 2;
pub(crate) const IN_USE: u32 = 4;
pub(crate) const BAD_HANDLE: u32 = 5;
const BAD_FORMAT: u32 = 32;

const MM_WOM_OPEN: u16 = 0x3BB;
const MM_WOM_CLOSE: u16 = 0x3BC;
pub(crate) const MM_WOM_DONE: u16 = 0x3BD;

/// WAVEHDR: the data, its length at 4, flags at 16 and loops at 20.
const HEADER_FLAGS: u32 = 16;
pub(crate) const DONE: u32 = 1;
pub(crate) const PREPARED: u32 = 2;
const BEGIN_LOOP: u32 = 4;
const IN_QUEUE: u32 = 0x10;

/// Whom to tell about each piece: a window or a procedure of the program.
#[derive(Clone, Copy)]
pub(crate) struct Callback {
    pub target: u32,
    pub data: u32,
    pub kind: u32,
}

const FUNCTION: u32 = 0x3_0000;

impl Callback {
    pub fn tell(self, handle: u16, message: u16, header: u32) {
        const WINDOW: u32 = 0x1_0000;
        let halves = |v: u32| [(v >> 16) as u16, v as u16];
        match self.kind & 0x7_0000 {
            WINDOW => drop(user32::post_message(self.target & 0xFFFF, message as u32, handle as u32, header)),
            FUNCTION if self.target != 0 => {
                let ([d1, d0], [h1, h0]) = (halves(self.data), halves(header));
                trans_call(self.target, &[handle, message, d1, d0, h1, h0, 0, 0]);
            }
            _ => {}
        }
    }
}

struct Wave {
    format: [u8; 16],
    callback: Callback,
    /// When the last piece ends, in microseconds, and the pieces that did not end yet: (end, far pointer).
    end: u64,
    /// Time of all the pieces since the start, in microseconds.
    total: u64,
    pieces: VecDeque<(u64, u32)>,
}

static WAVE: Mutex<Option<Wave>> = Mutex::new(None);

fn now() -> u64 {
    user32::now_ms() as u64 * 1000
}

/// How long some bytes play, in microseconds.
fn duration(format: &[u8; 16], bytes: u32) -> u64 {
    let rate = u32::from_le_bytes([format[8], format[9], format[10], format[11]]);
    bytes as u64 * 1_000_000 / rate.max(1) as u64
}

pub(crate) fn change_flags(header: u32, clear: u32, set: u32) {
    let p = far_to_linear(header);
    if p != 0 {
        unsafe { wr32(p + HEADER_FLAGS, rd32(p + HEADER_FLAGS) & !clear | set) };
    }
}

/// waveOutOpen(handle, device, format, callback, data, flags)
fn wave_open(c: &mut Call) -> u32 {
    const QUERY: u32 = 1;
    let (format, flags) = (c.ptr(2), c.l(5));
    if format == 0 {
        return BAD_FORMAT;
    }
    let format = unsafe { *(format as usize as *const [u8; 16]) };
    let word = |i: usize| u16::from_le_bytes([format[i], format[i + 1]]);
    if word(0) != 1 || !matches!(word(2), 1 | 2) || !matches!(word(14), 8 | 16) {
        return BAD_FORMAT;
    }
    if flags & QUERY != 0 {
        return 0;
    }
    let callback = Callback { target: c.l(3), data: c.l(4), kind: flags };
    {
        let mut wave = WAVE.lock().unwrap();
        if wave.is_some() {
            return IN_USE;
        }
        *wave = Some(Wave { format, callback, end: 0, total: 0, pieces: VecDeque::new() });
    }
    if c.ptr(0) != 0 {
        unsafe { wr16(c.ptr(0), HANDLE) };
    }
    callback.tell(HANDLE, MM_WOM_OPEN, 0);
    0
}

fn wave_close(_c: &mut Call) -> u32 {
    tell_ended();
    let mut wave = WAVE.lock().unwrap();
    match wave.as_ref() {
        None => return BAD_HANDLE,
        Some(w) if !w.pieces.is_empty() => return STILL_PLAYING,
        _ => {}
    }
    let callback = wave.take().map(|w| w.callback);
    drop(wave);
    if EVENTS.lock().unwrap().is_empty() {
        stop_ring();
    }
    if let Some(callback) = callback {
        callback.tell(HANDLE, MM_WOM_CLOSE, 0);
    }
    0
}

const STILL_PLAYING: u32 = 33;

pub(crate) fn prepare(c: &mut Call) -> u32 {
    change_flags(c.l(1), 0, PREPARED);
    0
}

pub(crate) fn unprepare(c: &mut Call) -> u32 {
    change_flags(c.l(1), PREPARED, 0);
    0
}

/// waveOutUnprepareHeader: not while the piece waits or plays, as its end is written in the header.
fn wave_unprepare(c: &mut Call) -> u32 {
    tell_ended();
    let header = c.l(1);
    if WAVE.lock().unwrap().as_ref().is_some_and(|wave| wave.pieces.iter().any(|piece| piece.1 == header)) {
        return STILL_PLAYING;
    }
    unprepare(c)
}

/// waveOutWrite(handle, header, size): plays after the previous pieces.
fn wave_write(c: &mut Call) -> u32 {
    let (header, p) = (c.l(1), c.ptr(1));
    let mut wave = WAVE.lock().unwrap();
    let Some(wave) = wave.as_mut().filter(|_| p != 0) else { return BAD_HANDLE };
    let (data, length, flags, loops) =
        unsafe { (far_to_linear(rd32(p)), rd32(p + 4), rd32(p + HEADER_FLAGS), rd32(p + 20)) };
    let times = if flags & BEGIN_LOOP != 0 { loops.max(1) } else { 1 };
    if data != 0 && length != 0 {
        let pcm = unsafe { std::slice::from_raw_parts(data as usize as *const u8, length as usize) };
        audio::play_channel(audio::pcm_to_wav(&wave.format, pcm), CHANNEL, Some(times - 1));
    }
    change_flags(header, DONE, IN_QUEUE);
    if matches!(wave.callback.kind & 0x7_0000, 0 | FUNCTION) {
        start_ring(); // some programs wait in a loop for the end of the first pieces, or for its mark in the header
    }
    let time = duration(&wave.format, length) * times as u64;
    wave.end = wave.end.max(now()) + time;
    wave.total += time;
    wave.pieces.push_back((wave.end, header));
    0
}

/// waveOutGetPosition(handle, time, size): what already played, in milliseconds, samples or bytes.
fn wave_position(c: &mut Call) -> u32 {
    user32::read_clock(); // programs wait in a loop for it to advance
    let (p, wave) = (c.ptr(1), WAVE.lock().unwrap());
    let Some(wave) = wave.as_ref().filter(|_| p != 0) else { return BAD_HANDLE };
    let played = wave.total.saturating_sub(wave.end.saturating_sub(now()));
    let word = |i: usize| u16::from_le_bytes([wave.format[i], wave.format[i + 1]]) as u64;
    let bytes = played * (word(8) | word(10) << 16) / 1_000_000;
    unsafe {
        let value = match rd32(p) as u16 {
            2 => bytes / word(12).max(1),
            4 => bytes,
            _ => {
                wr16(p, 1); // the others do not exist
                played / 1000
            }
        };
        wr32(p + 2, value as u32);
    }
    0
}

/// waveOutReset: silence; the program gets all the pieces back.
fn wave_reset(_c: &mut Call) -> u32 {
    if let Some(wave) = WAVE.lock().unwrap().as_mut() {
        audio::stop_channel(CHANNEL);
        (wave.end, wave.total) = (0, 0);
        wave.pieces.iter_mut().for_each(|piece| piece.0 = 0);
    }
    tell_ended();
    0
}

/// Gives back to the program the pieces that ended.
fn tell_ended() {
    loop {
        let time = now();
        let ended = WAVE.lock().unwrap().as_mut().and_then(|w| {
            let (_, header) = w.pieces.pop_front_if(|piece| piece.0 <= time)?;
            Some((w.callback, header))
        });
        let Some((callback, header)) = ended else { break };
        change_flags(header, IN_QUEUE, DONE);
        callback.tell(HANDLE, MM_WOM_DONE, header);
    }
}

/// Marks the pieces that ended when there is nobody to tell: the program may be waiting for the mark, without calling
/// Windows. Called in a signal.
pub fn mark_ended() {
    user32::tick_virtual(4);
    let is_silent = |w: &Wave| w.callback.kind & 0x7_0000 == 0;
    if WAVE.try_lock().is_ok_and(|w| w.as_ref().is_some_and(is_silent)) {
        tell_ended();
    }
}

// ---- time -----------------------------------------------------------------------------------

struct Event {
    id: u16,
    due: u32,
    /// 0: only once.
    period: u32,
    procedure: u32,
    data: u32,
}

static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());

fn time_get_time(_c: &mut Call) -> u32 {
    tick(); // programs that wait for a wave or an event may only look at the clock
    user32::read_clock()
}

/// timeSetEvent(delay, resolution, procedure, data, flags)
fn time_set_event(c: &mut Call) -> u32 {
    const PERIODIC: u16 = 1;
    let (delay, procedure) = (c.w(0).max(1) as u32, c.l(2));
    let mut all = EVENTS.lock().unwrap();
    let Some(id) = (1..=16).find(|id| !all.iter().any(|e| e.id == *id)).filter(|_| procedure != 0) else { return 0 };
    let period = if c.w(4) & PERIODIC != 0 { delay } else { 0 };
    start_ring();
    all.push(Event { id, due: user32::now_ms().wrapping_add(delay), period, procedure, data: c.l(3) });
    id as u32
}

static RINGING: AtomicBool = AtomicBool::new(false);

fn start_ring() {
    if !RINGING.swap(true, Ordering::Relaxed) {
        crate::host::ring::start(crate::api::resolve_import(&mut crate::rt().thunks, "MMSYSTEM", 0, Some("RING")));
    }
}

fn stop_ring() {
    if RINGING.swap(false, Ordering::Relaxed) {
        crate::host::ring::stop();
    }
}

fn time_kill_event(c: &mut Call) -> u32 {
    let mut all = EVENTS.lock().unwrap();
    let before = all.len();
    all.retain(|e| e.id != c.w(0));
    let playing = WAVE.lock().unwrap().as_ref().is_some_and(|w| !w.pieces.is_empty());
    if all.is_empty() && !playing {
        stop_ring();
    }
    if all.len() < before { 0 } else { 97 } // TIMERR_NOCANDO
}

/// The next event whose time has come; one that is late by more than some turns forgets the others.
fn due_event(all: &mut Vec<Event>, time: u32) -> Option<(u16, u32, u32)> {
    const LATE: u32 = 10;
    let i = all.iter().position(|e| time.wrapping_sub(e.due) < 0x8000_0000)?;
    let e = &mut all[i];
    let found = (e.id, e.procedure, e.data);
    match time.wrapping_sub(e.due).checked_div(e.period) {
        None => drop(all.remove(i)),
        Some(late) => e.due = if late > LATE { time } else { e.due }.wrapping_add(e.period),
    }
    Some(found)
}

/// Whether the events of now are being told.
static BUSY: AtomicBool = AtomicBool::new(false);

/// The program jumped out of the procedures that were running, maybe one of an event.
pub(crate) fn abandoned() {
    BUSY.store(false, Ordering::Relaxed);
}

/// Called each time the program looks at its messages or at the clock.
pub fn tick() {
    if BUSY.swap(true, Ordering::Relaxed) {
        return; // a procedure called from here looks at the clock
    }
    tell_ended();
    crate::multimedia::midi::tell_ended();
    let time = user32::now_ms();
    loop {
        let event = due_event(&mut EVENTS.lock().unwrap(), time);
        let Some((id, procedure, data)) = event else { break };
        trans_call(procedure, &[id, 0, (data >> 16) as u16, data as u16, 0, 0, 0, 0]);
    }
    BUSY.store(false, Ordering::Relaxed);
}

/// Called in the middle of a program that is computing, see `host::ring`.
fn ring(_c: &mut Call) -> u32 {
    user32::tick_virtual(4);
    tick();
    0
}

// ---- files ----------------------------------------------------------------------------------

/// mmioOpen(name, information, flags): only files of the disk.
fn mmio_open(c: &mut Call) -> u32 {
    const CREATE: u32 = 0x1000;
    let (name, flags) = (crate::kernel::text_at(c.ptr(0)), c.l(2));
    if name.is_empty() {
        return crate::multimedia::mmio::open_memory(c.ptr(1));
    }
    match open_file(&name, flags & CREATE != 0, flags as u16 & 3) {
        0xFFFF => 0,
        h => h,
    }
}

/// mmioRename(old name, new name, MMIOINFO, flags)
fn mmio_rename(c: &mut Call) -> u32 {
    const FILE_NOT_FOUND: u32 = 257;
    let name = |i| crate::kernel::text_at(c.ptr(i));
    if crate::host::files::rename(&name(0), &name(1)) { 0 } else { FILE_NOT_FOUND }
}

fn mmio_close(c: &mut Call) -> u32 {
    crate::multimedia::mmio::closed(c.w(0));
    if dos_close(c.w(0)) { 0 } else { BAD_HANDLE }
}

fn mmio_read(c: &mut Call) -> u32 {
    if c.ptr(1) == 0 { u32::MAX } else { read_into(c.w(0), c.ptr(1), c.l(2)).unwrap_or(u32::MAX) }
}

fn mmio_write(c: &mut Call) -> u32 {
    if c.ptr(1) == 0 { u32::MAX } else { write_from(c.w(0), c.ptr(1), c.l(2)).unwrap_or(u32::MAX) }
}

// ---- devices that do not exist --------------------------------------------------------------

fn no_joystick(_c: &mut Call) -> u32 {
    const JOYERR_UNPLUGGED: u32 = 167;
    JOYERR_UNPLUGGED
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "MMSYSTEM", name: "WAVEOUTGETPOSITION", sig: "wpw", f: wave_position },
    Impl { module: "MMSYSTEM", name: "WAVEOUTOPEN", sig: "pwplll", f: wave_open },
    Impl { module: "MMSYSTEM", name: "WAVEOUTCLOSE", sig: "w", f: wave_close },
    Impl { module: "MMSYSTEM", name: "WAVEOUTPREPAREHEADER", sig: "wpw", f: prepare },
    Impl { module: "MMSYSTEM", name: "WAVEOUTUNPREPAREHEADER", sig: "wpw", f: wave_unprepare },
    Impl { module: "MMSYSTEM", name: "WAVEOUTWRITE", sig: "wpw", f: wave_write },
    Impl { module: "MMSYSTEM", name: "WAVEOUTRESET", sig: "w", f: wave_reset },
    Impl { module: "MMSYSTEM", name: "WAVEOUTSETVOLUME", sig: "wl", f: zero }, // the volume is the one of --volume
    Impl { module: "MMSYSTEM", name: "TIMEGETTIME", sig: "", f: time_get_time },
    Impl { module: "MMSYSTEM", name: "TIMEBEGINPERIOD", sig: "w", f: zero },
    Impl { module: "MMSYSTEM", name: "TIMEENDPERIOD", sig: "w", f: zero },
    Impl { module: "MMSYSTEM", name: "RING", sig: "", f: ring },
    Impl { module: "MMSYSTEM", name: "TIMESETEVENT", sig: "wwllw", f: time_set_event },
    Impl { module: "MMSYSTEM", name: "TIMEKILLEVENT", sig: "w", f: time_kill_event },
    Impl { module: "MMSYSTEM", name: "MMIOOPEN", sig: "ppl", f: mmio_open },
    Impl { module: "MMSYSTEM", name: "MMIORENAME", sig: "pppl", f: mmio_rename },
    Impl { module: "MMSYSTEM", name: "MMIOCLOSE", sig: "ww", f: mmio_close },
    Impl { module: "MMSYSTEM", name: "MMIOREAD", sig: "wpl", f: mmio_read },
    Impl { module: "MMSYSTEM", name: "MMIOWRITE", sig: "wpl", f: mmio_write },
    Impl { module: "MMSYSTEM", name: "JOYGETNUMDEVS", sig: "", f: zero },
    Impl { module: "MMSYSTEM", name: "JOYGETDEVCAPS", sig: "wpw", f: no_joystick },
    Impl { module: "MMSYSTEM", name: "JOYGETPOS", sig: "wp", f: no_joystick },
    Impl { module: "MMSYSTEM", name: "JOYSETCAPTURE", sig: "wwww", f: no_joystick },
    Impl { module: "MMSYSTEM", name: "JOYRELEASECAPTURE", sig: "w", f: no_joystick },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_repeat_and_catch_up() {
        let event = |id, period| Event { id, due: 100, period, procedure: 1, data: 7 };
        let mut all = vec![event(1, 0), event(2, 20)];
        assert_eq!(due_event(&mut all, 99), None);
        let ids =
            |all: &mut Vec<Event>, time| std::iter::from_fn(|| due_event(all, time)).map(|e| e.0).collect::<Vec<_>>();
        assert_eq!(ids(&mut all, 145), [1, 2, 2, 2]); // at 100, 120 and 140
        assert_eq!(ids(&mut all, 10_000), [2]); // the ones lost are not repeated
        assert_eq!(all[0].due, 10_020);
    }

    #[test]
    fn pieces_last_what_their_format_says() {
        let mut format = [0u8; 16];
        format[8..12].copy_from_slice(&22050u32.to_le_bytes());
        assert_eq!(duration(&format, 11025), 500_000);
    }
}
