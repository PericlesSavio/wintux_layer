//! Files seen in memory. Only to read: the memory gets a copy of the file, which the game may change without changing
//! the file, as with `FILE_MAP_COPY`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::file::Mapping;
use crate::guest::Address;
use crate::linux::Access;
use crate::state::{self, Object};

pub fn exports() -> Vec<Export> {
    vec![
        export("CreateFileMappingA", 24, create_file_mapping as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("MapViewOfFile", 20, map_view_of_file as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("UnmapViewOfFile", 4, unmap_view_of_file as extern "stdcall" fn(_) -> _),
    ]
}

/// Where the views are, and their sizes: only they are given back by `UnmapViewOfFile`, and `VirtualFree` leaves them
/// alone.
static VIEWS: Mutex<BTreeMap<u32, u32>> = Mutex::new(BTreeMap::new());

/// Whether the address is in a view of a file.
pub fn is_in_view(address: u32) -> bool {
    let views = VIEWS.lock().unwrap_or_else(PoisonError::into_inner);
    views.range(..=address).next_back().is_some_and(|(&base, &size)| address - base < size)
}

const PAGE_READONLY: u32 = 0x02;
const PAGE_WRITECOPY: u32 = 0x08;
const FILE_MAP_COPY: u32 = 0x01;
const FILE_MAP_READ: u32 = 0x04;

pub extern "stdcall" fn create_file_mapping(
    file: u32,
    _security: u32,
    protection: u32,
    high: u32,
    low: u32,
    name: u32,
) -> u32 {
    value_or(0, create(file, protection, u64::from(high) << 32 | u64::from(low), name))
}

fn create(file: u32, protection: u32, size: u64, name: u32) -> Result<u32, Error> {
    let not_supported = |what: &str| {
        state::get().report.add_not_found(format!("kernel32.dll: CreateFileMappingA, {what}"));
        Err(Error::CALL_NOT_IMPLEMENTED)
    };
    if name != 0 {
        return not_supported("with a name");
    }
    if !matches!(protection & 0xFF, PAGE_READONLY | PAGE_WRITECOPY) {
        return not_supported(&format!("with the protection {protection:#x}"));
    }
    let object = state::get().objects().get(file);
    let Some(Object::File(file)) = object else {
        return if file == u32::MAX { not_supported("of memory alone") } else { Err(Error::INVALID_HANDLE) };
    };
    let length = file.size().map_err(Error::from)?;
    let size = if size == 0 { length } else { size };
    if size == 0 {
        return Err(Error::INVALID_PARAMETER);
    }
    let mapping = Object::Mapping(Arc::new(Mapping { file, size }));
    state::get().objects().add(mapping).ok_or(Error::NOT_ENOUGH_MEMORY)
}

extern "stdcall" fn map_view_of_file(mapping: u32, access: u32, high: u32, low: u32, size: u32) -> u32 {
    value_or(0, map(mapping, access, u64::from(high) << 32 | u64::from(low), size))
}

fn map(mapping: u32, access: u32, offset: u64, size: u32) -> Result<u32, Error> {
    let object = state::get().objects().get(mapping);
    let Some(Object::Mapping(mapping)) = object else { return Err(Error::INVALID_HANDLE) };
    if access & !(FILE_MAP_COPY | FILE_MAP_READ) != 0 {
        state::get().report.add_not_found(format!("kernel32.dll: MapViewOfFile, with the access {access:#x}"));
        return Err(Error::ACCESS_DENIED);
    }
    let left = mapping.size.checked_sub(offset).filter(|&left| left > 0).ok_or(Error::INVALID_PARAMETER)?;
    let size = if size == 0 { u32::try_from(left).map_err(|_| Error::NOT_ENOUGH_MEMORY)? } else { size };
    if u64::from(size) > left {
        return Err(Error::INVALID_PARAMETER);
    }
    let mut memory = state::get().memory();
    let region = memory.reserve(0, size)?;
    let mut data = vec![0; size as usize];
    let filled = memory
        .commit(region.base, region.size, Access::Write)
        .map_err(Error::from)
        .and_then(|_| mapping.file.read_at(&mut data, offset).map_err(Error::from))
        .and_then(|_| Address(region.base).write(&data).map_err(Error::from));
    if let Err(error) = filled {
        memory.release(region.base)?;
        return Err(error);
    }
    VIEWS.lock().unwrap_or_else(PoisonError::into_inner).insert(region.base, region.size);
    Ok(region.base)
}

extern "stdcall" fn unmap_view_of_file(base: u32) -> i32 {
    let was_view = VIEWS.lock().unwrap_or_else(PoisonError::into_inner).remove(&base).is_some();
    success(if was_view {
        state::get().memory().release(base).map_err(Error::from)
    } else {
        Err(Error::INVALID_ADDRESS)
    })
}
