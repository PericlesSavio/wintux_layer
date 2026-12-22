//! The time of the game, and the rhythm of its screen.

#![deny(unsafe_code)]

use std::sync::LazyLock;
use std::time::{Duration, Instant};

static START: LazyLock<Instant> = LazyLock::new(Instant::now);

/// How many times the screen is drawn in a second.
const REFRESH_RATE: u32 = 60;

/// Milliseconds since the first use. Goes back to zero after 49 days, as in Windows.
#[expect(clippy::cast_possible_truncation, reason = "goes back to zero on purpose")]
pub fn milliseconds() -> u32 {
    START.elapsed().as_millis() as u32
}

/// Sleeps until the screen would start to be drawn again. Games use it to run at the right speed.
pub fn wait_for_screen() {
    let frame = Duration::from_secs(1) / REFRESH_RATE;
    let passed = START.elapsed().as_nanos() % frame.as_nanos();
    std::thread::sleep(frame - Duration::from_nanos(u64::try_from(passed).unwrap_or(0)));
}
