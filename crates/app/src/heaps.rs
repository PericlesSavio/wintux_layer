//! The heaps of the game: small blocks of memory, in pieces taken from Linux.

#![deny(unsafe_code)]

use std::collections::BTreeMap;

use wintux_core::heap::{Heap, room_for};
use wintux_core::regions::GRANULARITY;

use crate::guest::Address;
use crate::linux::Access;
use crate::memory;
use crate::state;

/// A heap grows by this much, or more for a larger block.
const CHUNK: u32 = 0x10_0000;
/// The start of the first chunk, whose address is the handle of the heap and never the one of a block.
const HEADER: u32 = 16;

#[derive(Default)]
pub struct Heaps {
    heaps: BTreeMap<u32, GameHeap>,
    /// The handle of the heap that every program has.
    process: Option<u32>,
}

struct GameHeap {
    blocks: Heap,
    chunks: Vec<u32>,
}

fn take_chunk(size: u32) -> Result<(u32, u32), memory::Error> {
    let size = size.max(CHUNK).checked_next_multiple_of(GRANULARITY).ok_or(memory::Error::NoMemory)?;
    let mut memory = state::get().memory();
    let base = memory.reserve(0, size)?.base;
    memory.commit(base, size, Access::Write)?;
    Ok((base, size))
}

impl Heaps {
    pub fn create(&mut self) -> Result<u32, memory::Error> {
        let (base, size) = take_chunk(CHUNK)?;
        let mut blocks = Heap::default();
        blocks.grow(base + HEADER, size - HEADER);
        self.heaps.insert(base, GameHeap { blocks, chunks: vec![base] });
        Ok(base)
    }

    pub fn process(&mut self) -> Result<u32, memory::Error> {
        if let Some(handle) = self.process {
            return Ok(handle);
        }
        let handle = self.create()?;
        self.process = Some(handle);
        Ok(handle)
    }

    /// `None` when there is no such heap. The heap of the process cannot be destroyed.
    pub fn destroy(&mut self, handle: u32) -> Option<()> {
        if self.process == Some(handle) {
            return None;
        }
        let heap = self.heaps.remove(&handle)?;
        let mut memory = state::get().memory();
        for chunk in heap.chunks {
            // The chunks are ours, so giving them back cannot fail.
            let _ = memory.release(chunk);
        }
        Some(())
    }

    /// Memory of ours that the game must reach, in the heap of the process.
    pub fn take(&mut self, size: u32) -> Result<u32, memory::Error> {
        let handle = self.process()?;
        self.allocate(handle, size).unwrap_or(Err(memory::Error::NoMemory))
    }

    /// Gives back what `take` returned.
    pub fn give_back(&mut self, address: u32) {
        if let Some(blocks) = self.process.and_then(|handle| self.blocks(handle)) {
            blocks.free(address);
        }
    }

    /// The blocks of a heap, to free, resize or measure one.
    pub fn blocks(&mut self, handle: u32) -> Option<&mut Heap> {
        self.heaps.get_mut(&handle).map(|heap| &mut heap.blocks)
    }

    /// Changes the size of a block where it is, if it fits.
    pub fn resize(&mut self, handle: u32, address: u32, size: u32) -> bool {
        let is_done = self.blocks(handle).is_some_and(|blocks| blocks.resize(address, size));
        if is_done {
            clear_gap(address, size);
        }
        is_done
    }

    /// `None` when there is no such heap.
    pub fn allocate(&mut self, handle: u32, size: u32) -> Option<Result<u32, memory::Error>> {
        self.heaps.get_mut(&handle).map(|heap| heap.allocate(size))
    }
}

/// What a game reads after the end of a block is always zero. In Windows it is almost always, so some games never
/// noticed that they do it.
fn clear_gap(address: u32, size: u32) {
    if let Some(room) = room_for(size) {
        // The memory is of the heap, which can always be written.
        let _ = Address(address).after(size).and_then(|end| end.clear(room - size));
    }
}

impl GameHeap {
    fn allocate(&mut self, size: u32) -> Result<u32, memory::Error> {
        if let Some(address) = self.blocks.allocate(size) {
            clear_gap(address, size);
            return Ok(address);
        }
        let (base, size_taken) = take_chunk(room_for(size).ok_or(memory::Error::NoMemory)?)?;
        self.chunks.push(base);
        self.blocks.grow(base, size_taken);
        self.blocks.allocate(size).ok_or(memory::Error::NoMemory)
    }
}
