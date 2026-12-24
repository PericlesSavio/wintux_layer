//! Decides where each block of a heap goes. What it knows is kept outside the memory of the game, so a game that
//! writes past the end of a block cannot damage it. Adapted from winlayer's `lowmem.rs`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Windows aligns to 8 bytes.
const ALIGNMENT: u32 = 8;
/// Left unused after each block, for games that write a few bytes too many, or that read one item after the last one:
/// enough for a text of the C++ library.
const GAP: u32 = 32;

#[derive(Clone, Copy)]
struct Block {
    /// What the game asked for.
    size: u32,
    /// What it takes, with the gap.
    room: u32,
}

#[derive(Default)]
pub struct Heap {
    /// Size of each free piece, by address. Two free pieces never touch.
    free: BTreeMap<u32, u32>,
    /// The same pieces, as size and address.
    free_by_size: BTreeSet<(u32, u32)>,
    used: HashMap<u32, Block>,
}

/// How much memory a block takes. `None` when it is impossibly large.
pub fn room_for(size: u32) -> Option<u32> {
    size.max(1).checked_next_multiple_of(ALIGNMENT)?.checked_add(GAP)
}

impl Heap {
    /// Gives more memory to the heap. The address must be aligned, and the memory must not be in the heap yet.
    pub fn grow(&mut self, address: u32, size: u32) {
        self.add_free(address, size);
    }

    /// Takes the smallest free piece that is large enough. `None` when the heap must grow.
    pub fn allocate(&mut self, size: u32) -> Option<u32> {
        let room = room_for(size)?;
        let &(piece, address) = self.free_by_size.range((room, 0)..).next()?;
        self.remove_free(address, piece);
        if piece > room {
            self.add_free(address + room, piece - room);
        }
        self.used.insert(address, Block { size, room });
        Some(address)
    }

    /// `false` when the address is not the start of a block.
    pub fn free(&mut self, address: u32) -> bool {
        let block = self.used.remove(&address);
        if let Some(block) = block {
            self.add_free(address, block.room);
        }
        block.is_some()
    }

    /// The size that the game asked for.
    pub fn size(&self, address: u32) -> Option<u32> {
        self.used.get(&address).map(|block| block.size)
    }

    /// Changes the size of a block without moving it. `false` when it does not fit, and then nothing changes.
    pub fn resize(&mut self, address: u32, size: u32) -> bool {
        let (Some(&block), Some(room)) = (self.used.get(&address), room_for(size)) else { return false };
        let end = address + block.room;
        let after = self.free.get(&end).copied().unwrap_or(0);
        // The sum is memory that exists, so it does not overflow.
        let available = block.room + after;
        if room > available {
            return false;
        }
        if after > 0 {
            self.remove_free(end, after);
        }
        if available > room {
            self.add_free(address + room, available - room);
        }
        self.used.insert(address, Block { size, room });
        true
    }

    /// Adds a free piece, joined to the ones that touch it.
    fn add_free(&mut self, mut address: u32, mut size: u32) {
        if let Some((&before, &before_size)) = self.free.range(..address).next_back()
            && before + before_size == address
        {
            self.remove_free(before, before_size);
            address = before;
            size += before_size;
        }
        if let Some(&after) = self.free.get(&(address + size)) {
            self.remove_free(address + size, after);
            size += after;
        }
        self.free.insert(address, size);
        self.free_by_size.insert((size, address));
    }

    fn remove_free(&mut self, address: u32, size: u32) {
        self.free.remove(&address);
        self.free_by_size.remove(&(size, address));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    const START: u32 = 0x10_0000;

    #[test]
    fn freed_neighbours_become_one_piece() {
        let mut heap = Heap::default();
        heap.grow(START, 3 * room_for(100).unwrap());
        let blocks: Vec<u32> = (0..3).map(|_| heap.allocate(100).unwrap()).collect();
        assert_eq!(heap.allocate(1), None);
        for index in [0, 2, 1] {
            assert!(heap.free(blocks[index]));
            assert!(!heap.free(blocks[index]));
        }
        assert_eq!(heap.allocate(3 * room_for(100).unwrap() - GAP), Some(START));
    }

    #[test]
    fn impossible_sizes_are_refused() {
        let mut heap = Heap::default();
        heap.grow(START, 0x1000);
        assert_eq!(heap.allocate(u32::MAX), None);
        let block = heap.allocate(8).unwrap();
        assert!(!heap.resize(block, u32::MAX) && !heap.resize(block + 8, 8));
        assert_eq!(heap.size(block), Some(8));
    }

    /// Compares with a map where every 8 bytes belong to a block or to nobody.
    #[test]
    fn random_use_never_overlaps_nor_loses_memory() {
        const UNITS: u32 = 512;
        for_each_seed(1_000, |random| {
            let mut heap = Heap::default();
            heap.grow(START, UNITS * ALIGNMENT);
            let mut live: BTreeMap<u32, u32> = BTreeMap::new();
            for _ in 0..60 {
                let size = random.below(300);
                let chosen = live.keys().nth(random.below(8) as usize).copied();
                match (random.below(3), chosen) {
                    (0, Some(address)) => {
                        assert!(heap.free(address));
                        live.remove(&address);
                    }
                    (1, Some(address)) => {
                        if heap.resize(address, size) {
                            live.insert(address, size);
                        }
                    }
                    _ => {
                        if let Some(address) = heap.allocate(size) {
                            live.insert(address, size);
                        }
                    }
                }
                let mut end = START;
                for (&address, &size) in &live {
                    assert!(address >= end && address % ALIGNMENT == 0, "blocks overlap");
                    assert_eq!(heap.size(address), Some(size));
                    end = address + room_for(size).unwrap();
                }
                assert!(end <= START + UNITS * ALIGNMENT);
                let free: u32 = heap.free.values().sum();
                let used: u32 = live.values().map(|&size| room_for(size).unwrap()).sum();
                assert_eq!(free + used, UNITS * ALIGNMENT);
                assert_eq!(heap.free.len(), heap.free_by_size.len());
            }
        });
    }
}
