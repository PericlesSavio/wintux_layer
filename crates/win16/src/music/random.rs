// COPIED FROM WINTUX LAYER: crates/core/src/random.rs, version 0.4.1 (commit ed1b769), 2026-12-25.
// Only the `crate::` paths were changed. Do not edit it here: when this layer becomes a part of WinTux Layer, this file is
// deleted and the original is used in its place.

//! Random input for tests. Each case has its own seed, so a failure can be repeated.

/// SplitMix64: small, and good enough for test data.
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    /// A number from 0 to `limit - 1`.
    pub fn below(&mut self, limit: u32) -> u32 {
        let value = self.next() % u64::from(limit);
        u32::try_from(value).expect("smaller than a u32 limit")
    }

    pub fn byte(&mut self) -> u8 {
        self.next().to_le_bytes()[0]
    }

    /// An offset or size: usually small, sometimes close to the 32-bit limit, where overflows hide.
    pub fn size(&mut self) -> u32 {
        match self.below(4) {
            0 => u32::MAX - self.below(80),
            _ => self.below(80),
        }
    }
}

/// Runs `case` once per seed and prints the seed when it fails.
pub fn for_each_seed(cases: u64, case: impl Fn(&mut Random)) {
    struct ShowSeed(u64);
    impl Drop for ShowSeed {
        fn drop(&mut self) {
            if std::thread::panicking() {
                eprintln!("failed with Random::new({})", self.0);
            }
        }
    }
    for seed in 0..cases {
        let _show_seed = ShowSeed(seed);
        case(&mut Random::new(seed));
    }
}
