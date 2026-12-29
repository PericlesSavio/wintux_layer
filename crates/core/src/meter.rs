//! How fast the game goes and what it takes from the computer, as shown over it.

/// What Linux counts of a program since it started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// The time of the processor, in hundredths of a second.
    pub processor: u64,
    /// The memory in use now, in pages of 4 KiB.
    pub pages: u64,
}

impl Usage {
    /// Reads `/proc/self/stat` and `/proc/self/statm`.
    #[must_use]
    pub fn read(stat: &str, statm: &str) -> Option<Self> {
        // The name of the program is between parentheses and may have anything. After it, the time of the program is the
        // twelfth, and the one of Linux for it the next.
        let (_, numbers) = stat.rsplit_once(')')?;
        let mut times = numbers.split_whitespace().skip(11).map(str::parse::<u64>);
        let processor = times.next()?.ok()?.checked_add(times.next()?.ok()?)?;
        let pages = statm.split_whitespace().nth(1)?.parse().ok()?;
        Some(Self { processor, pages })
    }
}

/// Counts the pictures of the game, and says the speed of each second.
#[derive(Default)]
pub struct Meter {
    /// When this second started, in milliseconds, with what was counted until then.
    start: Option<(u32, u32, Usage)>,
    /// How many times what is on the screen changed since then.
    changes: u32,
    text: String,
}

impl Meter {
    /// Called for each picture of the screen. `flips` is how many the game said that it finished, since it started. The
    /// games that do not say it are measured by what `has_changed`. Returns what to show, which is empty at first.
    pub fn count(&mut self, now: u32, flips: u32, has_changed: bool, usage: impl FnOnce() -> Usage) -> &str {
        const SECOND: u32 = 1000;
        self.changes += u32::from(has_changed);
        let Some((start, flips_before, before)) = self.start else {
            self.start = Some((now, flips, usage()));
            self.changes = 0;
            return &self.text;
        };
        let passed = now.wrapping_sub(start);
        if passed >= SECOND {
            let after = usage();
            let pictures = u64::from(flips.wrapping_sub(flips_before).max(self.changes));
            let rate = |count: u64, of: u64| (count.saturating_mul(of) + u64::from(passed) / 2) / u64::from(passed);
            let speed = rate(pictures, 1000);
            // A hundredth of a second is 10 milliseconds, and this is in percent.
            let processor = rate(after.processor.saturating_sub(before.processor), 1000);
            self.text = format!("{speed} FPS  CPU {processor}%  RAM {} MB", after.pages / 256);
            self.start = Some((now, flips, after));
            self.changes = 0;
        }
        &self.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_of_linux_are_read_whatever_the_name_of_the_program_is() {
        let stat = "42 (a) R (b 1 2) S 1 2 3 4 5 6 7 8 9 10 150 25 0 0 20 0 9";
        assert_eq!(Usage::read(stat, "9000 5120 100 1 0 1 0\n"), Some(Usage { processor: 175, pages: 5120 }));
        for (stat, statm) in [("", "1 2"), ("42 (a) S 1 2", "1 2"), (stat, "1"), (stat, "a b")] {
            assert_eq!(Usage::read(stat, statm), None, "{stat:?} {statm:?}");
        }
    }

    #[test]
    fn each_second_has_its_speed() {
        let mut meter = Meter::default();
        let usage = |processor| move || Usage { processor, pages: 32_768 };
        assert_eq!(meter.count(5000, 100, true, usage(1000)), "");
        assert_eq!(meter.count(5500, 115, false, usage(0)), "");
        assert_eq!(meter.count(6000, 130, false, usage(1073)), "30 FPS  CPU 73%  RAM 128 MB");
        // It stays until the next one, which here takes two seconds.
        assert_eq!(meter.count(6900, 190, false, usage(0)), "30 FPS  CPU 73%  RAM 128 MB");
        assert_eq!(meter.count(8000, 250, false, usage(1373)), "60 FPS  CPU 150%  RAM 128 MB");
    }

    #[test]
    fn game_that_does_not_say_when_it_finished_is_measured_by_its_changes() {
        let mut meter = Meter::default();
        // The clock goes back to zero after 49 days.
        let start = u32::MAX - 500;
        let mut shown = String::new();
        for picture in 0..=60 {
            let now = start.wrapping_add(picture * 20);
            meter.count(now, 0, picture % 2 == 0, Usage::default).clone_into(&mut shown);
        }
        assert_eq!(shown, "25 FPS  CPU 0%  RAM 0 MB");
    }
}
