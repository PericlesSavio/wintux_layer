//! Memory in whole pages.

use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::linux::Access;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("VirtualAlloc", 16, virtual_alloc as extern "stdcall" fn(_, _, _, _) -> _),
        export("VirtualFree", 12, virtual_free as extern "stdcall" fn(_, _, _) -> _),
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
    let mut memory = state::get().memory();
    success(match (kind, size) {
        (MEM_DECOMMIT, _) => memory.decommit(address, size).map_err(Error::from),
        (MEM_RELEASE, 0) => memory.release(address).map_err(Error::from),
        _ => Err(Error::INVALID_PARAMETER),
    })
}
