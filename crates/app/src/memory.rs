//! Memory that the game asks for with `VirtualAlloc`.

use std::collections::BTreeSet;
use std::fs::File;
use std::io;

use wintux_core::regions::{self, GRANULARITY, PAGE, Region, Regions, pages};

use crate::linux::{self, Access};

/// Where to look for free memory, in order. Low addresses first: Windows 9x used them, and BHunter crashes on
/// purpose with addresses above 256 MB. The gaps keep free the usual addresses of programs (4 MB) and of DLLs
/// (256 MB), `wintux` itself (128 MB) and the heap that grows after it.
const PLACES: [(u32, u32); 3] = [(0x0080_0000, 0x0800_0000), (0x0A00_0000, 0x1000_0000), (0x1100_0000, 0x8000_0000)];

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidAddress,
    NoMemory,
}

#[derive(Default)]
pub struct Memory {
    regions: Regions,
    /// The pages with memory behind them that nothing can use, which for Linux are like the ones only reserved.
    closed: BTreeSet<u32>,
}

impl Memory {
    /// Takes addresses without memory behind them. Zero as `address` means anywhere.
    pub fn reserve(&mut self, address: u32, size: u32) -> Result<Region, Error> {
        let region = if address == 0 { self.reserve_anywhere(size)? } else { reserve_at(address, size)? };
        self.regions.add(region);
        Ok(region)
    }

    fn reserve_anywhere(&self, size: u32) -> Result<Region, Error> {
        let size = pages(0, size).ok_or(Error::NoMemory)?.size;
        for (start, limit) in PLACES {
            let mut from = start;
            while let Some(base) = self.regions.find_free(from, limit, size) {
                if linux::map_at(base, size, Access::None).is_ok() {
                    return Ok(Region { base, size });
                }
                // Something that did not come from here is in the way, such as the program itself.
                from = base + GRANULARITY;
            }
        }
        Err(Error::NoMemory)
    }

    /// Puts memory behind reserved addresses. What was already there keeps its contents.
    pub fn commit(&mut self, address: u32, size: u32, access: Access) -> Result<Region, Error> {
        let pages = self.reserved_pages(address, size)?;
        // SAFETY: the pages are inside a region that belongs to the game.
        unsafe { linux::protect(pages.base, pages.size, access) }.map_err(|error| describe(&error))?;
        self.open(pages);
        if matches!(access, Access::None) {
            self.closed.extend((pages.base..pages.base + pages.size).step_by(PAGE as usize));
        }
        Ok(pages)
    }

    /// Changes what can be done with pages that have memory behind them, by what `/proc/self/maps` says.
    pub fn protect(&mut self, maps: &str, address: u32, size: u32, access: Access) -> Result<(), Error> {
        let pages = self.reserved_pages(address, size)?;
        let has_memory = |page| self.closed.contains(&page) || regions::allows(maps, page, 1, 0);
        if !(pages.base..pages.base + pages.size).step_by(PAGE as usize).all(has_memory) {
            return Err(Error::InvalidAddress);
        }
        self.commit(address, size, access).map(|_| ())
    }

    fn open(&mut self, pages: Region) {
        self.closed.retain(|page| !(pages.base..pages.base + pages.size).contains(page));
    }

    /// Takes the memory away and keeps the addresses. Size zero means the whole region.
    pub fn decommit(&mut self, address: u32, size: u32) -> Result<(), Error> {
        let pages = match size {
            0 => self
                .regions
                .containing(address, 1)
                .filter(|region| region.base == address)
                .ok_or(Error::InvalidAddress)?,
            _ => self.reserved_pages(address, size)?,
        };
        self.open(pages);
        // SAFETY: as in `commit`.
        unsafe { linux::discard(pages.base, pages.size) }.map_err(|error| describe(&error))
    }

    /// Reserves a region that is a part of a file, to read and to write.
    pub fn reserve_file(&mut self, size: u32, file: &File, offset: u64) -> Result<Region, Error> {
        let region = self.reserve(0, size)?;
        // SAFETY: the region was just reserved, for the game.
        if let Err(error) = unsafe { linux::map_file(region.base, region.size, file, offset) } {
            self.release(region.base)?;
            return Err(describe(&error));
        }
        Ok(region)
    }

    /// Gives back a whole region, by its first address.
    pub fn release(&mut self, base: u32) -> Result<(), Error> {
        let region = self.regions.remove(base).ok_or(Error::InvalidAddress)?;
        self.open(region);
        // SAFETY: the region belonged to the game, which has just given it up.
        unsafe { linux::unmap(region.base, region.size) }.map_err(|error| describe(&error))
    }

    /// The region of `VirtualAlloc` that holds an address.
    pub fn region_of(&self, address: u32) -> Option<Region> {
        self.regions.containing(address, 1)
    }

    fn reserved_pages(&self, address: u32, size: u32) -> Result<Region, Error> {
        let pages = pages(address, size).ok_or(Error::InvalidAddress)?;
        self.regions.containing(pages.base, pages.size).ok_or(Error::InvalidAddress)?;
        Ok(pages)
    }
}

fn reserve_at(address: u32, size: u32) -> Result<Region, Error> {
    let base = address - address % GRANULARITY;
    let end = pages(address, size).map(|pages| pages.base + pages.size).ok_or(Error::InvalidAddress)?;
    let region = Region { base, size: end - base };
    linux::map_at(region.base, region.size, Access::None).map_err(|_| Error::InvalidAddress)?;
    Ok(region)
}

fn describe(error: &io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::OutOfMemory => Error::NoMemory,
        _ => Error::InvalidAddress,
    }
}
