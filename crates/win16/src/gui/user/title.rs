//! The first picture of a screen saver, which stays for a moment. It was there while the disk was read, which took seconds
//! and now takes less than one: nobody would see it.

use super::*;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

const STAYS_MS: u32 = 5000;

/// When the picture may go, or one of the two below.
static UNTIL: AtomicU32 = AtomicU32::new(NOT_YET);
const NOT_YET: u32 = 0;
const GONE: u32 = u32::MAX;

/// A picture was copied to a window. The first one that fills the screen of a screen saver is its title.
pub fn has_shown(width: i32, height: i32, picture: &[u32]) {
    if is_saver() && UNTIL.load(Relaxed) == NOT_YET && !shot_mode() && is_title(width, height, picture) {
        UNTIL.store(now_ms() + STAYS_MS, Relaxed);
    }
}

fn is_title(width: i32, height: i32, picture: &[u32]) -> bool {
    let fills = width as usize >= desktop_w() && height as usize >= desktop_h();
    // the screen is cleared with a copy too
    fills && picture.iter().any(|dot| *dot != picture[0])
}

/// Waits until the title may go, or until the window is told something, such as to close or to skip it.
pub(super) fn wait() {
    while !matches!(UNTIL.load(Relaxed), NOT_YET | GONE) {
        input::pump();
        let is_told = {
            let s = STATE.lock().unwrap();
            s.quit.is_some() || s.queue.iter().any(|m| !mouse::is_hand(m.message) || skip::is_asked(m))
        };
        if is_told || now_ms() >= UNTIL.load(Relaxed) {
            UNTIL.store(GONE, Relaxed);
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_fills_the_screen_and_is_not_of_one_color() {
        let (w, h) = (desktop_w() as i32, desktop_h() as i32);
        assert!(is_title(w, h, &[0, 1]) && is_title(w + 8, h, &[0, 1]));
        assert!(!is_title(w, h, &[7, 7]) && !is_title(w - 1, h, &[0, 1]) && !is_title(w, h, &[]));
    }
}
