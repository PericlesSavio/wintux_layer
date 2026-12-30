//! Files seen in memory. To read, the memory gets a copy of the file, which the game may change without changing the
//! file, as with `FILE_MAP_COPY`. To write, the memory is the file itself. Without a file, it is memory that all the
//! views share, and that may have a name.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use wintux_core::text;

use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::file::{Mapping, OpenFile};
use crate::guest::Address;
use crate::linux::Access;
use crate::state::{self, Object};

pub fn exports() -> Vec<Export> {
    vec![
        export("CreateFileMappingA", 24, create_file_mapping as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("OpenFileMappingA", 12, open_file_mapping as extern "stdcall" fn(_, _, _) -> _),
        export("MapViewOfFile", 20, map_view_of_file as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("FlushViewOfFile", 8, flush_view_of_file as extern "stdcall" fn(_, _) -> _),
        export("UnmapViewOfFile", 4, unmap_view_of_file as extern "stdcall" fn(_) -> _),
    ]
}

/// What is written in the memory of a file is already in the file for every program.
extern "stdcall" fn flush_view_of_file(_view: u32, _size: u32) -> i32 {
    1
}

/// Memory that is not of a file. It is given back when no handle and no view has it.
pub struct SharedMemory {
    base: u32,
    size: u32,
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        VIEWS.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.base);
        // It was reserved when this was made.
        let _ = state::get().memory().release(self.base);
    }
}

/// The memory that has a name, while somebody has it.
static NAMED: Mutex<BTreeMap<Vec<u8>, Weak<SharedMemory>>> = Mutex::new(BTreeMap::new());

/// Each view of such memory, by its address, which is the same for all of them.
static SHARED_VIEWS: Mutex<Vec<Arc<SharedMemory>>> = Mutex::new(Vec::new());

fn find_named(name: &[u8]) -> Option<Arc<SharedMemory>> {
    NAMED.lock().unwrap_or_else(PoisonError::into_inner).get(name).and_then(Weak::upgrade)
}

fn read_name(name: Address) -> Result<Option<Vec<u8>>, Error> {
    const LONGEST: u32 = 260;
    if name == Address(0) {
        return Ok(None);
    }
    name.read_text(LONGEST)?.map(Some).ok_or(Error::INVALID_PARAMETER)
}

/// The handle, and whether the name already had memory, which is then the one given.
fn create_shared(size: u64, name: Option<Vec<u8>>) -> Result<(u32, bool), Error> {
    let add = |shared| state::get().objects().add(Object::SharedMemory(shared)).ok_or(Error::NOT_ENOUGH_MEMORY);
    if let Some(shared) = name.as_deref().and_then(find_named) {
        return Ok((add(shared)?, true));
    }
    let size = u32::try_from(size).map_err(|_| Error::NOT_ENOUGH_MEMORY)?;
    if size == 0 {
        return Err(Error::INVALID_PARAMETER);
    }
    let region = {
        let mut memory = state::get().memory();
        let region = memory.reserve(0, size)?;
        if let Err(error) = memory.commit(region.base, region.size, Access::Write) {
            memory.release(region.base)?;
            return Err(error.into());
        }
        region
    };
    let shared = Arc::new(SharedMemory { base: region.base, size: region.size });
    if let Some(name) = name {
        NAMED.lock().unwrap_or_else(PoisonError::into_inner).insert(name, Arc::downgrade(&shared));
    }
    Ok((add(shared)?, false))
}

/// Finds memory that has a name.
extern "stdcall" fn open_file_mapping(_access: u32, _is_inherited: i32, name: Address) -> u32 {
    let open = || {
        let name = read_name(name)?.ok_or(Error::INVALID_PARAMETER)?;
        let shared = find_named(&name).ok_or(Error::FILE_NOT_FOUND)?;
        state::get().objects().add(Object::SharedMemory(shared)).ok_or(Error::NOT_ENOUGH_MEMORY)
    };
    value_or(0, open())
}

fn map_shared(shared: Arc<SharedMemory>, offset: u64, size: u32) -> Result<u32, Error> {
    let offset = u32::try_from(offset).ok().filter(|&offset| offset < shared.size).ok_or(Error::INVALID_PARAMETER)?;
    if size > shared.size - offset {
        return Err(Error::INVALID_PARAMETER);
    }
    let base = shared.base;
    VIEWS.lock().unwrap_or_else(PoisonError::into_inner).insert(base, shared.size);
    SHARED_VIEWS.lock().unwrap_or_else(PoisonError::into_inner).push(shared);
    Ok(base + offset)
}

/// Forgets one view of shared memory. Returns whether there was one there.
fn unmap_shared(address: u32) -> bool {
    let mut views = SHARED_VIEWS.lock().unwrap_or_else(PoisonError::into_inner);
    let found = views.iter().position(|view| address.checked_sub(view.base).is_some_and(|offset| offset < view.size));
    let gone = found.map(|index| views.swap_remove(index));
    drop(views);
    gone.is_some()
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
const PAGE_READWRITE: u32 = 0x04;
const PAGE_WRITECOPY: u32 = 0x08;
const FILE_MAP_COPY: u32 = 0x01;
const FILE_MAP_READ: u32 = 0x04;
/// `STANDARD_RIGHTS_REQUIRED` and all that may be done with a mapping.
const FILE_MAP_ALL_ACCESS: u32 = 0xF_001F;

pub extern "stdcall" fn create_file_mapping(
    file: u32,
    _security: u32,
    protection: u32,
    high: u32,
    low: u32,
    name: Address,
) -> u32 {
    value_or(0, read_name(name).and_then(|name| create(file, protection, u64::from(high) << 32 | u64::from(low), name)))
}

/// The name has characters of 16 bits.
pub extern "stdcall" fn create_file_mapping_wide(
    file: u32,
    _security: u32,
    protection: u32,
    high: u32,
    low: u32,
    name: Address,
) -> u32 {
    let create = || {
        let name = if name == Address(0) { None } else { Some(text::encode_known(&name.read_wide_text()?).0) };
        create(file, protection, u64::from(high) << 32 | u64::from(low), name)
    };
    value_or(0, create())
}

fn create(file: u32, protection: u32, size: u64, name: Option<Vec<u8>>) -> Result<u32, Error> {
    let not_supported = |what: &str| {
        state::get().report.add_not_found(format!("kernel32.dll: CreateFileMappingA, {what}"));
        Err(Error::CALL_NOT_IMPLEMENTED)
    };
    if file == u32::MAX {
        let (handle, existed) = create_shared(size, name)?;
        state::set_last_error(if existed { Error::ALREADY_EXISTS.0 } else { 0 });
        return Ok(handle);
    }
    if name.is_some() {
        return not_supported("with a name");
    }
    let is_writable = protection & 0xFF == PAGE_READWRITE;
    if !is_writable && !matches!(protection & 0xFF, PAGE_READONLY | PAGE_WRITECOPY) {
        return not_supported(&format!("with the protection {protection:#x}"));
    }
    let object = state::get().objects().get(file);
    let Some(Object::File(file)) = object else {
        return Err(Error::INVALID_HANDLE);
    };
    let length = file.size().map_err(Error::from)?;
    let size = if size == 0 { length } else { size };
    if size == 0 {
        return Err(Error::INVALID_PARAMETER);
    }
    if is_writable && size > length {
        // The file grows to the size of its mapping.
        let OpenFile::Linux(file) = &*file else { return Err(Error::ACCESS_DENIED) };
        file.set_len(size)?;
    }
    let mapping = Object::Mapping(Arc::new(Mapping { file, size, is_writable }));
    state::get().objects().add(mapping).ok_or(Error::NOT_ENOUGH_MEMORY)
}

extern "stdcall" fn map_view_of_file(mapping: u32, access: u32, high: u32, low: u32, size: u32) -> u32 {
    value_or(0, map(mapping, access, u64::from(high) << 32 | u64::from(low), size))
}

fn map(mapping: u32, access: u32, offset: u64, size: u32) -> Result<u32, Error> {
    let object = state::get().objects().get(mapping);
    if let Some(Object::SharedMemory(shared)) = object {
        return map_shared(shared, offset, size);
    }
    let Some(Object::Mapping(mapping)) = object else { return Err(Error::INVALID_HANDLE) };
    let is_the_file = mapping.is_writable && access != FILE_MAP_COPY;
    let allowed = if is_the_file { FILE_MAP_ALL_ACCESS } else { FILE_MAP_COPY | FILE_MAP_READ };
    if access & !allowed != 0 {
        state::get().report.add_not_found(format!("kernel32.dll: MapViewOfFile, with the access {access:#x}"));
        return Err(Error::ACCESS_DENIED);
    }
    let left = mapping.size.checked_sub(offset).filter(|&left| left > 0).ok_or(Error::INVALID_PARAMETER)?;
    let size = if size == 0 { u32::try_from(left).map_err(|_| Error::NOT_ENOUGH_MEMORY)? } else { size };
    if u64::from(size) > left {
        return Err(Error::INVALID_PARAMETER);
    }
    let mut memory = state::get().memory();
    if is_the_file {
        let OpenFile::Linux(file) = &*mapping.file else { return Err(Error::ACCESS_DENIED) };
        let region = memory.reserve_file(size, file, offset)?;
        VIEWS.lock().unwrap_or_else(PoisonError::into_inner).insert(region.base, region.size);
        return Ok(region.base);
    }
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
    if unmap_shared(base) {
        return success(Ok(()));
    }
    let was_view = VIEWS.lock().unwrap_or_else(PoisonError::into_inner).remove(&base).is_some();
    success(if was_view {
        state::get().memory().release(base).map_err(Error::from)
    } else {
        Err(Error::INVALID_ADDRESS)
    })
}
