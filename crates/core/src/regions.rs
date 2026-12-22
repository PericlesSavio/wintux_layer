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

/// Pages next to each other with the same access, as Linux lists them in `/proc/self/maps`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mapped {
    pub start: u32,
    pub end: u32,
    /// Read, write and execute.
    pub access: [bool; 3],
}

/// Where `address` is, from the text of `/proc/self/maps`: the pages with the same access around it, or, when nothing
/// is there, `Err` with where the next pages start.
pub fn mapped_around(maps: &str, address: u32) -> Result<Mapped, u32> {
    let all: Vec<Mapped> = maps.lines().filter_map(read_mapped).collect();
    let Some(at) = all.iter().position(|mapped| (mapped.start..mapped.end).contains(&address)) else {
        let next = all.iter().map(|mapped| mapped.start).filter(|&start| start > address).min();
        return Err(next.unwrap_or(0));
    };
    let mut found = all[at];
    // Linux may list one piece in several lines.
    for next in &all[at + 1..] {
        if next.start != found.end || next.access != found.access {
            break;
        }
        found.end = next.end;
    }
    for before in all[..at].iter().rev() {
        if before.end != found.start || before.access != found.access {
            break;
        }
        found.start = before.start;
    }
    Ok(found)
}

/// Whether every byte from `address`, for `size` bytes, can be read (0), written (1) or run (2), from the text of
/// `/proc/self/maps`. Nothing to check is allowed; a range past the end of the memory is not.
pub fn allows(maps: &str, address: u32, size: u32, what: usize) -> bool {
    let Some(last) = size.checked_sub(1) else { return true };
    let Some(end) = address.checked_add(last) else { return false };
    let mut at = address;
    loop {
        match mapped_around(maps, at) {
            Ok(mapped) if mapped.access.get(what) == Some(&true) => match mapped.end.checked_sub(1) {
                Some(last_byte) if last_byte >= end => return true,
                _ => at = mapped.end,
            },
            _ => return false,
        }
        if at == 0 {
            return false;
        }
    }
}

/// A line such as `00400000-00401000 r-xp ...`. Addresses beyond 32 bits are not for the game.
fn read_mapped(line: &str) -> Option<Mapped> {
    let (range, rest) = line.split_once(' ')?;
    let (start, end) = range.split_once('-')?;
    let address = |text| u64::from_str_radix(text, 16).ok().and_then(|number| u32::try_from(number).ok());
    let end = address(end).or_else(|| (address(start).is_some()).then_some(u32::MAX))?;
    let flags = rest.as_bytes();
    let access = [(b'r', 0), (b'w', 1), (b'x', 2)].map(|(flag, at)| flags.get(at) == Some(&flag));
    Some(Mapped { start: address(start)?, end, access })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapped_pages_are_found_with_their_neighbours() {
        let maps = "00400000-00401000 r--p 00000000 00:00 0 /game.exe\n\
                    00401000-00500000 r-xp 00001000 00:00 0 /game.exe\n\
                    00800000-00810000 ---p 00000000 00:00 0\n\
                    00810000-00840000 ---p 00000000 00:00 0\n\
                    00840000-00850000 rw-p 00000000 00:00 0\n\
                    7fff00000000-7fff00001000 rw-p 00000000 00:00 0 [stack]";
        let code = Mapped { start: 0x0040_1000, end: 0x0050_0000, access: [true, false, true] };
        assert_eq!(mapped_around(maps, 0x0045_0000), Ok(code));
        let reserved = Mapped { start: 0x0080_0000, end: 0x0084_0000, access: [false; 3] };
        assert_eq!(mapped_around(maps, 0x0083_FFFF), Ok(reserved));
        assert_eq!(mapped_around(maps, 0x0084_0000).map(|mapped| mapped.access), Ok([true, true, false]));
        assert_eq!(mapped_around(maps, 0x0060_0000), Err(0x0080_0000));
        assert_eq!(mapped_around(maps, 0x0090_0000), Err(0));
    }

    #[test]
    fn access_is_checked_over_every_page() {
        let maps = "00400000-00401000 r--p 00000000 00:00 0 /game.exe\n\
                    00401000-00500000 r-xp 00001000 00:00 0 /game.exe\n\
                    00800000-00840000 ---p 00000000 00:00 0\n\
                    00840000-00850000 rw-p 00000000 00:00 0";
        let [read, write, run] = [0, 1, 2];
        assert!(allows(maps, 0x0040_0FF0, 0x100, read), "across two pieces");
        assert!(!allows(maps, 0x0040_0FF0, 0x100, run), "the first one cannot run");
        assert!(allows(maps, 0x0045_0000, 4, run));
        assert!(!allows(maps, 0x0045_0000, 4, write));
        assert!(!allows(maps, 0x004F_FFFF, 2, read), "past the end of the program");
        assert!(!allows(maps, 0x0080_0000, 1, read), "reserved");
        assert!(allows(maps, 0x0084_0000, 0x1_0000, write));
        assert!(!allows(maps, 0x0084_0000, 0x1_0001, write));
        assert!(!allows(maps, 0, 1, read));
        assert!(allows(maps, 0, 0, read), "nothing to check");
        assert!(!allows(maps, 0xFFFF_FFFF, 2, read), "beyond 4 GB");
    }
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
