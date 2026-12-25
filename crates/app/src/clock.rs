//! The time of the game, and the rhythm of its screen.

#![deny(unsafe_code)]

use std::sync::LazyLock;
use std::time::{Duration, Instant};

static START: LazyLock<Instant> = LazyLock::new(Instant::now);

/// How many times the screen is drawn in a second.
pub const REFRESH_RATE: u32 = 60;

/// Milliseconds since the first use. Goes back to zero after 49 days, as in Windows.
#[expect(clippy::cast_possible_truncation, reason = "goes back to zero on purpose")]
pub fn milliseconds() -> u32 {
    START.elapsed().as_millis() as u32
}

/// Counts of `QueryPerformanceCounter` in a second: the timer chip of the PC, as in Windows 9x.
pub const COUNTS_PER_SECOND: u64 = 1_193_182;

/// Counts since the first use, `COUNTS_PER_SECOND` in a second.
pub fn counts() -> u64 {
    let counts = START.elapsed().as_nanos() * u128::from(COUNTS_PER_SECOND) / 1_000_000_000;
    u64::try_from(counts).unwrap_or(u64::MAX)
}

/// Whether the screen is between the end of a picture and the start of the next one: 45 lines of every 525, in the mode
/// of 640x480.
pub fn is_between_pictures() -> bool {
    const LINES: u128 = 525;
    const SHOWN: u128 = 480;
    let frame = 1_000_000_000 / u128::from(REFRESH_RATE);
    START.elapsed().as_nanos() % frame * LINES / frame >= SHOWN
}

/// Sleeps until the screen would start to be drawn again. Games use it to run at the right speed.
pub fn wait_for_screen() {
    let frame = Duration::from_secs(1) / REFRESH_RATE;
    let passed = START.elapsed().as_nanos() % frame.as_nanos();
    std::thread::sleep(frame - Duration::from_nanos(u64::try_from(passed).unwrap_or(0)));
}
