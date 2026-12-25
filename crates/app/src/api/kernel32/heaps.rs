//! Memory in small blocks.

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("GlobalCompact", 4, global_compact as extern "stdcall" fn(_) -> _),
        export("GetProcessHeap", 0, get_process_heap as extern "stdcall" fn() -> _),
        export("HeapAlloc", 12, heap_alloc as extern "stdcall" fn(_, _, _) -> _),
        export("HeapCreate", 12, heap_create as extern "stdcall" fn(_, _, _) -> _),
        export("HeapCompact", 8, heap_compact as extern "stdcall" fn(_, _) -> _),
        export("HeapDestroy", 4, heap_destroy as extern "stdcall" fn(_) -> _),
        export("HeapFree", 12, heap_free as extern "stdcall" fn(_, _, _) -> _),
        export("HeapReAlloc", 16, heap_realloc as extern "stdcall" fn(_, _, _, _) -> _),
        export("HeapWalk", 8, heap_walk as extern "stdcall" fn(_, _) -> _),
        export("HeapValidate", 12, heap_validate as extern "stdcall" fn(_, _, _) -> _),
        export("HeapSize", 12, heap_size as extern "stdcall" fn(_, _, _) -> _),
        export("GlobalAlloc", 8, global_alloc as extern "stdcall" fn(_, _) -> _),
        export("GlobalFree", 4, global_free as extern "stdcall" fn(_) -> _),
        export("GlobalHandle", 4, global_handle as extern "stdcall" fn(_) -> _),
        export("GlobalLock", 4, global_handle as extern "stdcall" fn(_) -> _),
        export("GlobalFlags", 4, global_flags as extern "stdcall" fn(_) -> _),
        export("LocalReAlloc", 12, global_realloc as extern "stdcall" fn(_, _, _) -> _),
        export("GlobalReAlloc", 12, global_realloc as extern "stdcall" fn(_, _, _) -> _),
        export("GlobalSize", 4, global_size as extern "stdcall" fn(_) -> _),
        export("GlobalUnlock", 4, global_unlock as extern "stdcall" fn(_) -> _),
        // In 32 bits, the memory "local" to a program is the same as the "global" one, with the same flags.
        export("LocalAlloc", 8, global_alloc as extern "stdcall" fn(_, _) -> _),
        export("LocalFree", 4, global_free as extern "stdcall" fn(_) -> _),
        export("LocalLock", 4, global_handle as extern "stdcall" fn(_) -> _),
        export("LocalUnlock", 4, global_unlock as extern "stdcall" fn(_) -> _),
    ]
}

// Of the flags, only these two change something. The heap is always safe between threads, and a failure is always
// told by the result, never by an exception.
const HEAP_ZERO_MEMORY: u32 = 0x08;
const HEAP_REALLOC_IN_PLACE_ONLY: u32 = 0x10;

extern "stdcall" fn get_process_heap() -> u32 {
    value_or(0, state::get().heaps().process().map_err(Error::from))
}

/// The sizes are only advice: every heap grows when it needs to.
extern "stdcall" fn heap_create(_flags: u32, _initial_size: u32, _maximum_size: u32) -> u32 {
    value_or(0, state::get().heaps().create().map_err(Error::from))
}

/// Our heaps are always compact. Returns the size of the largest block that is free, of which there is always more.
extern "stdcall" fn heap_compact(_heap: u32, _flags: u32) -> u32 {
    0x10_0000
}

extern "stdcall" fn heap_destroy(heap: u32) -> i32 {
    success(state::get().heaps().destroy(heap).ok_or(Error::INVALID_HANDLE))
}

extern "stdcall" fn heap_alloc(heap: u32, flags: u32, size: u32) -> u32 {
    value_or(0, allocate(heap, flags, size))
}

pub fn allocate(heap: u32, flags: u32, size: u32) -> Result<u32, Error> {
    let address = state::get().heaps().allocate(heap, size).ok_or(Error::INVALID_HANDLE)??;
    if flags & HEAP_ZERO_MEMORY != 0 {
        Address(address).clear(size)?;
    }
    Ok(address)
}

extern "stdcall" fn heap_free(heap: u32, _flags: u32, address: u32) -> i32 {
    success(free(heap, address))
}

/// As in C, freeing nothing is not a mistake.
pub fn free(heap: u32, address: u32) -> Result<(), Error> {
    if address == 0 {
        return Ok(());
    }
    let mut heaps = state::get().heaps();
    match heaps.blocks(heap) {
        Some(blocks) => blocks.free(address).then_some(()).ok_or(Error::INVALID_PARAMETER),
        None => Err(Error::INVALID_HANDLE),
    }
}

extern "stdcall" fn heap_size(heap: u32, _flags: u32, address: u32) -> u32 {
    value_or(u32::MAX, size_of_block(heap, address))
}

/// Whether a block is one of the heap or, without a block, whether there is such a heap.
/// Lists the blocks of a heap, for programs that look for their own defects: the list ends at once.
extern "stdcall" fn heap_walk(_heap: u32, _entry: Address) -> i32 {
    success(Err(Error::NO_MORE_ITEMS))
}

extern "stdcall" fn heap_validate(heap: u32, _flags: u32, address: u32) -> i32 {
    match state::get().heaps().blocks(heap) {
        Some(blocks) => (address == 0 || blocks.size(address).is_some()).into(),
        None => 0,
    }
}

fn size_of_block(heap: u32, address: u32) -> Result<u32, Error> {
    let mut heaps = state::get().heaps();
    heaps.blocks(heap).ok_or(Error::INVALID_HANDLE)?.size(address).ok_or(Error::INVALID_PARAMETER)
}

extern "stdcall" fn heap_realloc(heap: u32, flags: u32, address: u32, size: u32) -> u32 {
    value_or(0, reallocate(heap, flags, address, size))
}

pub fn reallocate(heap: u32, flags: u32, address: u32, size: u32) -> Result<u32, Error> {
    let old_size = size_of_block(heap, address)?;
    let stays = state::get().heaps().resize(heap, address, size);
    let new_address = if stays {
        address
    } else if flags & HEAP_REALLOC_IN_PLACE_ONLY != 0 {
        return Err(Error::NOT_ENOUGH_MEMORY);
    } else {
        let new_address = allocate(heap, 0, size)?;
        Address(new_address).copy_from(Address(address), old_size.min(size))?;
        if let Some(blocks) = state::get().heaps().blocks(heap) {
            blocks.free(address);
        }
        new_address
    };
    if flags & HEAP_ZERO_MEMORY != 0 && size > old_size {
        Address(new_address).after(old_size)?.clear(size - old_size)?;
    }
    Ok(new_address)
}
// The memory of Windows 3.1, in the heap of the process. Its handles are the addresses of its blocks, which
// never move while they are locked, since locking changes nothing.
const GMEM_MOVEABLE: u32 = 0x02;
const GMEM_ZEROINIT: u32 = 0x40;
const GMEM_MODIFY: u32 = 0x80;

/// The blocks made with `GMEM_MOVEABLE`, which may move when their size changes.
static MOVEABLE: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());

fn moveable() -> MutexGuard<'static, BTreeSet<u32>> {
    MOVEABLE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn process_heap() -> Result<u32, Error> {
    Ok(state::get().heaps().process()?)
}

extern "stdcall" fn global_alloc(flags: u32, size: u32) -> u32 {
    let zero = if flags & GMEM_ZEROINIT == 0 { 0 } else { HEAP_ZERO_MEMORY };
    let made = process_heap().and_then(|heap| allocate(heap, zero, size));
    if let Ok(block) = made
        && flags & GMEM_MOVEABLE != 0
    {
        moveable().insert(block);
    }
    value_or(0, made)
}

/// Returns zero, or the handle when it fails.
extern "stdcall" fn global_free(handle: u32) -> u32 {
    let heap = get_process_heap();
    if heap_free(heap, 0, handle) == 0 {
        return handle;
    }
    moveable().remove(&handle);
    0
}

/// The handle of a block, its address, and the address of a handle are all the same.
extern "stdcall" fn global_handle(handle: u32) -> u32 {
    value_or(0, process_heap().and_then(|heap| size_of_block(heap, handle)).map(|_| handle))
}

/// Returns zero when the block is no longer locked, which here is always.
extern "stdcall" fn global_unlock(handle: u32) -> i32 {
    let found = process_heap().and_then(|heap| size_of_block(heap, handle));
    state::set_last_error(found.map_or_else(|error| error.0, |_| 0));
    0
}

/// Returns zero when the handle is not of a block.
extern "stdcall" fn global_size(handle: u32) -> u32 {
    value_or(0, process_heap().and_then(|heap| size_of_block(heap, handle)))
}

/// A block that was not made `GMEM_MOVEABLE` only changes in its place, unless the flag is given now.
/// No block is locked or thrown away.
extern "stdcall" fn global_flags(_handle: u32) -> u32 {
    0
}

extern "stdcall" fn global_realloc(handle: u32, size: u32, flags: u32) -> u32 {
    if flags & GMEM_MODIFY != 0 {
        return global_handle(handle);
    }
    let zero = if flags & GMEM_ZEROINIT == 0 { 0 } else { HEAP_ZERO_MEMORY };
    let was_moveable = moveable().contains(&handle);
    let in_place = if flags & GMEM_MOVEABLE == 0 && !was_moveable { HEAP_REALLOC_IN_PLACE_ONLY } else { 0 };
    let changed = process_heap().and_then(|heap| reallocate(heap, zero | in_place, handle, size));
    if let Ok(block) = changed
        && was_moveable
    {
        let mut moveable = moveable();
        moveable.remove(&handle);
        moveable.insert(block);
    }
    value_or(0, changed)
}

/// As `HeapCompact`.
extern "stdcall" fn global_compact(_wanted: u32) -> u32 {
    heap_compact(0, 0)
}
