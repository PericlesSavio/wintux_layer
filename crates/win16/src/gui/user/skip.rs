//! Space skips the scene of a screen saver. The window keeps its picture while the program, whose clock goes faster, plays the
//! rest of the scene with no rest, until it reads the files of the next one.

use super::*;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

const SPACE: u32 = 0x20;
/// How much the clock advances each time.
const STEP_MS: u32 = 10;
/// The files that are opened, with no look at the clock between them, for another scene. For more of the same one they are
/// fewer.
const FILES: u32 = 6;
/// The next scene may never come: after some scenes Johnny Castaway stops with its island empty, for a reason not found yet.
const LONGEST_MS: u32 = 5000;

static SKIPPED: AtomicU32 = AtomicU32::new(0);
/// When it started, in real time, or 0.
static SINCE: AtomicU32 = AtomicU32::new(0);
static OPENED: AtomicU32 = AtomicU32::new(0);
/// The picture that stays.
static PICTURE: AtomicU64 = AtomicU64::new(0);

/// What the clock of the program is ahead of the real one.
pub(super) fn skipped_ms() -> u32 {
    SKIPPED.load(Relaxed)
}

/// The version of the picture to be shown, of a window whose last one is `now`.
pub(super) fn picture(now: u64) -> u64 {
    if SINCE.load(Relaxed) == 0 { now } else { PICTURE.load(Relaxed) }
}

pub(super) fn is_asked(m: &Msg) -> bool {
    m.message == WM_KEYDOWN && m.wparam == SPACE
}

pub(super) fn start() {
    if SINCE.load(Relaxed) == 0 {
        PICTURE.store(input::frame_version(), Relaxed);
        OPENED.store(0, Relaxed);
        SINCE.store(real_ms().max(1), Relaxed);
    }
}

/// The program looks at the clock: it is not opening files.
pub(super) fn look() {
    OPENED.store(0, Relaxed);
}

/// The program has nothing to do: if a scene is being skipped, time passes. It never does while the program works, as what it
/// draws in one go has to see one time.
pub(super) fn go_on() -> bool {
    let since = SINCE.load(Relaxed);
    if since == 0 {
        return false;
    }
    if real_ms().wrapping_sub(since) > LONGEST_MS {
        end();
        return false;
    }
    SKIPPED.fetch_add(STEP_MS, Relaxed);
    true
}

pub fn has_opened() {
    if SINCE.load(Relaxed) != 0 && OPENED.fetch_add(1, Relaxed) + 1 >= FILES {
        end();
    }
}

fn end() {
    SINCE.store(0, Relaxed);
    input::touch();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_space_skips_a_scene() {
        let key = |message, wparam| Msg { hwnd: 1, message, wparam, lparam: 0 };
        assert!(is_asked(&key(WM_KEYDOWN, SPACE)));
        assert!(!is_asked(&key(WM_KEYUP, SPACE)) && !is_asked(&key(WM_KEYDOWN, 0x1B)));
    }
}
