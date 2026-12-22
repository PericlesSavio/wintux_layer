//! Which parts of the address space the game reserved with `VirtualAlloc`.

use std::collections::BTreeMap;

pub const PAGE: u32 = 0x1000;
/// Windows starts every reservation at a multiple of 64 KB, and some games rely on it.
pub const GRANULARITY: u32 = 0x1_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub base: u32,
    pub size: u32,
}

#[derive(Debug, Default)]
pub struct Regions {
    sizes: BTreeMap<u32, u32>,
}

impl Regions {
    /// The lowest place between `from` and `limit` with `size` free bytes.
    pub fn find_free(&self, from: u32, limit: u32, size: u32) -> Option<u32> {
        let mut base = from.checked_next_multiple_of(GRANULARITY)?;
        loop {
            let end = base.checked_add(size)?;
            if end > limit {
                return None;
            }
            // The last region that starts before our end is the only one that can be in the way.
            match self.sizes.range(..end).next_back() {
                Some((&start, &size)) if start + size > base => {
                    base = (start + size).checked_next_multiple_of(GRANULARITY)?;
                }
                _ => return Some(base),
            }
        }
    }

    /// Records a region. It must not overlap another one nor pass the end of memory.
    pub fn add(&mut self, region: Region) {
        self.sizes.insert(region.base, region.size);
    }

    pub fn remove(&mut self, base: u32) -> Option<Region> {
        self.sizes.remove(&base).map(|size| Region { base, size })
    }

    /// The region that holds all of the given bytes.
    pub fn containing(&self, address: u32, size: u32) -> Option<Region> {
        let (&base, &region_size) = self.sizes.range(..=address).next_back()?;
        let end = address.checked_add(size)?;
        (end <= base + region_size && address < base + region_size).then_some(Region { base, size: region_size })
    }
}

/// The whole pages that hold the given bytes.
pub fn pages(address: u32, size: u32) -> Option<Region> {
    let base = address - address % PAGE;
    let end = address.checked_add(size)?.checked_next_multiple_of(PAGE)?;
    Some(Region { base, size: end - base })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    const START: u32 = 0x10_0000;

    #[test]
    fn free_place_is_the_lowest_and_aligned() {
        let mut regions = Regions::default();
        regions.add(Region { base: START, size: PAGE });
        assert_eq!(regions.find_free(START, 0x8000_0000, PAGE), Some(START + GRANULARITY));
        assert_eq!(regions.find_free(START - 1, START, PAGE), None);
        assert_eq!(regions.find_free(0, u32::MAX, u32::MAX), None);
    }

    #[test]
    fn only_bytes_inside_one_region_are_contained() {
        let mut regions = Regions::default();
        let region = Region { base: START, size: 2 * PAGE };
        regions.add(region);
        assert_eq!(regions.containing(START + PAGE, PAGE), Some(region));
        for (address, size) in [(START + PAGE, PAGE + 1), (START - 1, 1), (START + 2 * PAGE, 0), (START, u32::MAX)] {
            assert_eq!(regions.containing(address, size), None, "{address:#x} {size:#x}");
        }
    }

    #[test]
    fn pages_cover_every_byte() {
        assert_eq!(pages(0x1FFF, 2), Some(Region { base: 0x1000, size: 2 * PAGE }));
        assert_eq!(pages(0x1000, PAGE), Some(Region { base: 0x1000, size: PAGE }));
        assert_eq!(pages(u32::MAX, 1), None);
    }

    /// Compares with a map of small blocks, where every block is either free or used.
    #[test]
    fn random_use_agrees_with_a_simple_map() {
        const BLOCKS: usize = 24;
        for_each_seed(2_000, |random| {
            let mut regions = Regions::default();
            let mut used = [false; BLOCKS];
            let mut live: Vec<(usize, usize)> = Vec::new();
            for _ in 0..40 {
                if random.below(3) == 0 && !live.is_empty() {
                    let (first, count) = live.swap_remove(random.below(u32::try_from(live.len()).unwrap()) as usize);
                    let base = START + u32::try_from(first).unwrap() * GRANULARITY;
                    assert_eq!(regions.remove(base).map(|region| region.base), Some(base));
                    used[first..first + count].fill(false);
                    continue;
                }
                let size = 1 + random.below(3 * GRANULARITY);
                let count = size.div_ceil(GRANULARITY) as usize;
                let expected = (0..=BLOCKS - count).find(|&first| used[first..first + count].iter().all(|&used| !used));
                let limit = START + u32::try_from(BLOCKS).unwrap() * GRANULARITY;
                let found = regions.find_free(START, limit, size);
                // The last block may take a region that ends before the block does; the simple map agrees.
                assert_eq!(found, expected.map(|first| START + u32::try_from(first).unwrap() * GRANULARITY));
                if let (Some(base), Some(first)) = (found, expected) {
                    regions.add(Region { base, size });
                    used[first..first + count].fill(true);
                    live.push((first, count));
                }
            }
        });
    }
}
