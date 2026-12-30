//! The sounds that programs play: each one becomes an event ("play sound N") with a whole WAV file, that `pulse.rs` mixes.

use super::pulse::log_on;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct State {
    sounds: BTreeMap<usize, Arc<Vec<u8>>>,
    next_id: usize,
    /// Pending events for the mixer: (sequence, line).
    events: VecDeque<(u64, String)>,
    seq: u64,
}

static STATE: Mutex<State> = Mutex::new(State { sounds: BTreeMap::new(), next_id: 1, events: VecDeque::new(), seq: 0 });

/// How many sounds to keep before discarding the oldest.
const SOUNDS_KEPT: usize = 128;

fn is_wav(b: &[u8]) -> bool {
    b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WAVE"
}

fn push_event(s: &mut State, line: String) {
    s.seq += 1;
    let seq = s.seq;
    s.events.push_back((seq, line));
    while s.events.len() > 512 {
        s.events.pop_front();
    }
}

/// Keeps a WAV file; the same one again is still the same sound.
fn register(bytes: Vec<u8>) -> Option<usize> {
    if !is_wav(&bytes) {
        return None;
    }
    let mut s = STATE.lock().unwrap();
    if let Some((&id, _)) = s.sounds.iter().find(|(_, b)| ***b == bytes) {
        return Some(id);
    }
    let id = s.next_id;
    s.next_id += 1;
    s.sounds.insert(id, Arc::new(bytes));
    while s.sounds.len() > SOUNDS_KEPT {
        s.sounds.pop_first();
    }
    Some(id)
}

/// Approximate duration in ms of a WAV (`avgBytesPerSec` field and size of the `data` chunk).
pub fn duration_ms(wav: &[u8]) -> u32 {
    let (mut avg, mut data) = (0u32, 0u32);
    let mut p = 12;
    while p + 8 <= wav.len() {
        let size = u32::from_le_bytes([wav[p + 4], wav[p + 5], wav[p + 6], wav[p + 7]]) as usize;
        match &wav[p..p + 4] {
            b"fmt " if p + 20 <= wav.len() => {
                avg = u32::from_le_bytes([wav[p + 16], wav[p + 17], wav[p + 18], wav[p + 19]])
            }
            b"data" => data = size as u32,
            _ => {}
        }
        p = p.saturating_add(8 + (size & 1)).saturating_add(size);
    }
    if avg == 0 { 0 } else { (data as u64 * 1000 / avg as u64) as u32 }
}

/// Plays a WAV. `looped` repeats until `stop`.
pub fn play(bytes: Vec<u8>, looped: bool) -> bool {
    match register(bytes) {
        Some(id) => {
            emit(id, if looped { "loop" } else { "once" });
            true
        }
        None => false,
    }
}

/// Plays a WAV after what its channel is already playing. `loops`: how many times it repeats (`None` = until stopped).
pub fn play_channel(bytes: Vec<u8>, channel: u32, loops: Option<u32>) -> bool {
    let Some(id) = register(bytes) else { return false };
    emit(id, &format!("channel|{channel}|{}", loops.map_or("*".into(), |n| n.to_string())));
    true
}

pub fn stop_channel(channel: u32) {
    push_event(&mut STATE.lock().unwrap(), format!("stopchannel|{channel}"));
}

fn emit(id: usize, mode: &str) {
    let mut s = STATE.lock().unwrap();
    if log_on() {
        let dur = s.sounds.get(&id).map_or(0, |b| duration_ms(b));
        eprintln!("[audio] {mode} #{id} ({dur} ms)");
    }
    push_event(&mut s, format!("play|{id}|{mode}"));
}

pub fn stop() {
    let mut s = STATE.lock().unwrap();
    if log_on() {
        eprintln!("[audio] stop");
    }
    push_event(&mut s, "stop|0|once".into());
}

/// Short synthesized beep (MessageBeep).
pub fn beep() {
    let rate = 22050u32;
    let n = (rate as usize * 120) / 1000;
    let mut pcm = Vec::with_capacity(n * 2);
    for i in 0..n {
        let env = 1.0 - i as f32 / n as f32;
        let v = (f32::sin(i as f32 * 880.0 * std::f32::consts::TAU / rate as f32) * 9000.0 * env) as i16;
        pcm.extend_from_slice(&v.to_le_bytes());
    }
    let mut fmt = Vec::new();
    for v in [1u16, 1] {
        fmt.extend_from_slice(&v.to_le_bytes());
    }
    fmt.extend_from_slice(&rate.to_le_bytes());
    fmt.extend_from_slice(&(rate * 2).to_le_bytes());
    fmt.extend_from_slice(&2u16.to_le_bytes());
    fmt.extend_from_slice(&16u16.to_le_bytes());
    play(pcm_to_wav(&fmt, &pcm), false);
}

/// Builds a WAV from a WAVEFORMAT/WAVEFORMATEX (uses the first 16 bytes) and PCM data.
pub fn pcm_to_wav(fmt: &[u8], pcm: &[u8]) -> Vec<u8> {
    let fmt = &fmt[..fmt.len().min(16)];
    let mut w = Vec::with_capacity(44 + pcm.len());
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&((36 + pcm.len()) as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    w.extend_from_slice(fmt);
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    w.extend_from_slice(pcm);
    w
}

// ---- for the mixer -------------------------------------------------------------------------------

pub fn wav_bytes(id: usize) -> Option<Arc<Vec<u8>>> {
    STATE.lock().unwrap().sounds.get(&id).cloned()
}

pub fn seq() -> u64 {
    STATE.lock().unwrap().seq
}

/// Events with sequence > `since`, one line per event in the format `seq|op|id|mode`.
pub fn events_since(since: u64) -> String {
    let s = STATE.lock().unwrap();
    s.events.iter().filter(|(q, _)| *q > since).map(|(q, l)| format!("{q}|{l}\n")).collect()
}

/// When the last sound of `sndPlaySound` ends (none = nothing is playing).
static PLAYING_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

/// `sndPlaySound`: `name` is the linear address of a file name (or of a whole WAV with SND_MEMORY); 0 stops the sound.
/// `available` is how many bytes there are from there to the end of the segment.
pub unsafe fn play_sound(name: u32, available: usize, flags: u32) -> u32 {
    unsafe {
        const SND_MEMORY: u32 = 0x4;
        const SND_LOOP: u32 = 0x8;
        const SND_NOSTOP: u32 = 0x10;
        let mut until = PLAYING_UNTIL.lock().unwrap();
        if flags & SND_NOSTOP != 0 && until.is_some_and(|t| t > Instant::now()) {
            return 0; // does not interrupt the sound that is playing
        }
        *until = None;
        if name == 0 {
            stop();
            return 1;
        }
        let looped = flags & SND_LOOP != 0;
        let wav = if flags & SND_MEMORY != 0 {
            let p = name as usize as *const u8;
            if available < 12 || std::slice::from_raw_parts(p, 4) != b"RIFF" {
                return 0;
            }
            let size = u32::from_le_bytes([*p.add(4), *p.add(5), *p.add(6), *p.add(7)]) as usize;
            std::slice::from_raw_parts(p, size.saturating_add(8).min(available)).to_vec()
        } else {
            let path = crate::kernel::text_at(name);
            std::fs::read(super::files::host_path(&path)).unwrap_or_default()
        };
        // a sound that repeats does not end by itself
        let ms = if looped { u32::MAX } else { duration_ms(&wav) };
        let plays = play(wav, looped);
        *until = plays.then(|| Instant::now() + Duration::from_millis(ms as u64));
        plays as u32
    }
}
