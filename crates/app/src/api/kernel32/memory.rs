//! Memory in whole pages.

use std::fs;

use wintux_core::regions::{self, PAGE};

use crate::api::error::{Error, success, value_or};
use crate::api::kernel32::mapping;
use crate::api::{Export, export};
use crate::guest::Address;
use crate::linux::Access;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("VirtualLock", 8, virtual_lock as extern "stdcall" fn(_, _) -> _),
        export("VirtualUnlock", 8, virtual_lock as extern "stdcall" fn(_, _) -> _),
        export("IsBadCodePtr", 4, is_bad_code_ptr as extern "stdcall" fn(_) -> _),
        export("IsBadReadPtr", 8, is_bad_read_ptr as extern "stdcall" fn(_, _) -> _),
        export("IsBadWritePtr", 8, is_bad_write_ptr as extern "stdcall" fn(_, _) -> _),
        export("VirtualAlloc", 16, virtual_alloc as extern "stdcall" fn(_, _, _, _) -> _),
        export("VirtualFree", 12, virtual_free as extern "stdcall" fn(_, _, _) -> _),
        export("VirtualProtect", 16, virtual_protect as extern "stdcall" fn(_, _, _, _) -> _),
        export("VirtualQueryEx", 16, virtual_query_ex as extern "stdcall" fn(_, _, _, _) -> _),
        export("VirtualQuery", 12, virtual_query as extern "stdcall" fn(_, _, _) -> _),
    ]
}

const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const MEM_DECOMMIT: u32 = 0x4000;
const MEM_RELEASE: u32 = 0x8000;
/// Asks for high addresses. Low ones are always given, which is what old games expect.
const MEM_TOP_DOWN: u32 = 0x10_0000;

extern "stdcall" fn virtual_alloc(address: u32, size: u32, kind: u32, protection: u32) -> u32 {
    value_or(0, allocate(address, size, kind, protection))
}

fn allocate(address: u32, size: u32, kind: u32, protection: u32) -> Result<u32, Error> {
    let access = access(protection).ok_or(Error::INVALID_PARAMETER)?;
    let kind = kind & !MEM_TOP_DOWN;
    if size == 0 || kind == 0 || kind & !(MEM_COMMIT | MEM_RESERVE) != 0 {
        return Err(Error::INVALID_PARAMETER);
    }
    let mut memory = state::get().memory();
    // Committing without an address reserves too.
    if kind & MEM_RESERVE == 0 && address != 0 {
        return Ok(memory.commit(address, size, access)?.base);
    }
    let region = memory.reserve(address, size)?;
    if kind & MEM_COMMIT != 0 {
        // All of it: the region may start before the address, which Windows rounds down to 64 KB.
        if let Err(error) = memory.commit(region.base, region.size, access) {
            memory.release(region.base)?;
            return Err(error.into());
        }
    }
    Ok(region.base)
}

/// The `PAGE_` constants. Guard pages and the cache modifiers are not supported.
fn access(protection: u32) -> Option<Access> {
    match protection {
        0x01 => Some(Access::None),
        0x02 | 0x10 | 0x20 => Some(Access::Read),
        0x04 | 0x08 | 0x40 | 0x80 => Some(Access::Write),
        _ => None,
    }
}

extern "stdcall" fn virtual_free(address: u32, size: u32, kind: u32) -> i32 {
    // Age of Empires asks it of pieces of its data files, which Windows refuses.
    if mapping::is_in_view(address) {
        return success(Err(Error::INVALID_PARAMETER));
    }
    let mut memory = state::get().memory();
    success(match (kind, size) {
        (MEM_DECOMMIT, _) => memory.decommit(address, size).map_err(Error::from),
        (MEM_RELEASE, 0) => memory.release(address).map_err(Error::from),
        _ => Err(Error::INVALID_PARAMETER),
    })
}

/// Changes what can be done with pages of the game, which must have memory behind them, and tells what could be
/// done with the first one before.
extern "stdcall" fn virtual_protect(address: u32, size: u32, protection: u32, old: Address) -> i32 {
    let change = || {
        let access = access(protection).ok_or(Error::INVALID_PARAMETER)?;
        let maps = fs::read_to_string("/proc/self/maps")?;
        let before = regions::mapped_around(&maps, address).map_err(|_| Error::INVALID_ADDRESS)?;
        old.write_u32(self::protection(before.access))?;
        state::get().memory().protect(&maps, address, size, access)?;
        Ok(())
    };
    success(change())
}

/// Fills `MEMORY_BASIC_INFORMATION` for the pages from `address` that are alike. Linux says how each page can be used:
/// pages of a region that nothing can use are only reserved, as `VirtualAlloc` leaves them. Returns the size written.
/// Whether some bytes cannot be used in this way: read (0), written (1) or run (2).
fn is_bad(address: u32, size: u32, what: usize) -> i32 {
    let maps = fs::read_to_string("/proc/self/maps").unwrap_or_default();
    (!regions::allows(&maps, address, size, what)).into()
}

extern "stdcall" fn is_bad_read_ptr(address: u32, size: u32) -> i32 {
    is_bad(address, size, 0)
}

extern "stdcall" fn is_bad_write_ptr(address: u32, size: u32) -> i32 {
    is_bad(address, size, 1)
}

/// Memory that can be read can run, as in the Windows of the time.
extern "stdcall" fn is_bad_code_ptr(address: u32) -> i32 {
    is_bad(address, 1, 0)
}

/// Only of this process.
extern "stdcall" fn virtual_query_ex(_process: u32, address: u32, to: Address, size: u32) -> u32 {
    virtual_query(address, to, size)
}

extern "stdcall" fn virtual_query(address: u32, to: Address, size: u32) -> u32 {
    const INFORMATION: u32 = 28;
    const MEM_FREE: u32 = 0x1_0000;
    const MEM_PRIVATE: u32 = 0x2_0000;
    const MEM_MAPPED: u32 = 0x4_0000;
    let query = || {
        if size < INFORMATION {
            return Err(Error::BAD_LENGTH);
        }
        let maps = fs::read_to_string("/proc/self/maps")?;
        let page = address - address % PAGE;
        let region = state::get().memory().region_of(address);
        let information = match (regions::mapped_around(&maps, address), region) {
            (Ok(mapped), region) => {
                let (start, end) = region.map_or((mapped.start, mapped.end), |region| {
                    (mapped.start.max(region.base), mapped.end.min(region.base + region.size))
                });
                let protection = protection(mapped.access);
                let is_reserved = region.is_some() && mapped.access == [false; 3];
                let (state, protection) = if is_reserved { (MEM_RESERVE, 0) } else { (MEM_COMMIT, protection) };
                [
                    page,
                    region.map_or(start, |region| region.base),
                    protection,
                    end - page,
                    state,
                    protection,
                    if mapping::is_in_view(address) { MEM_MAPPED } else { MEM_PRIVATE },
                ]
            }
            (Err(next), _) => [page, 0, 0, next.wrapping_sub(page), MEM_FREE, 0, 0],
        };
        Ok(to.write_numbers(&information)?)
    };
    value_or(0, query().map(|()| INFORMATION))
}

/// The `PAGE_` constant of what can be done with a page: read, write and execute. Memory that can be written can
/// always run, as in the Windows of the time, so it is only said to be for reading and writing.
fn protection(access: [bool; 3]) -> u32 {
    match access {
        [false, false, false] => 0x01,
        [true, false, false] => 0x02,
        [true, true, _] => 0x04,
        [true, false, true] => 0x20,
        [false, ..] => 0x10,
    }
}

/// The memory of the game is not taken to the disk in a way that it could notice.
extern "stdcall" fn virtual_lock(_place: u32, _size: u32) -> i32 {
    1
}
