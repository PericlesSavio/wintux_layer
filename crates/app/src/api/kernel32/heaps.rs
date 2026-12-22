//! Memory in small blocks.

use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("GetProcessHeap", 0, get_process_heap as extern "stdcall" fn() -> _),
        export("HeapAlloc", 12, heap_alloc as extern "stdcall" fn(_, _, _) -> _),
        export("HeapCreate", 12, heap_create as extern "stdcall" fn(_, _, _) -> _),
        export("HeapDestroy", 4, heap_destroy as extern "stdcall" fn(_) -> _),
        export("HeapFree", 12, heap_free as extern "stdcall" fn(_, _, _) -> _),
        export("HeapReAlloc", 16, heap_realloc as extern "stdcall" fn(_, _, _, _) -> _),
        export("HeapSize", 12, heap_size as extern "stdcall" fn(_, _, _) -> _),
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

extern "stdcall" fn heap_destroy(heap: u32) -> i32 {
    success(state::get().heaps().destroy(heap).ok_or(Error::INVALID_HANDLE))
}

extern "stdcall" fn heap_alloc(heap: u32, flags: u32, size: u32) -> u32 {
    value_or(0, allocate(heap, flags, size))
}

fn allocate(heap: u32, flags: u32, size: u32) -> Result<u32, Error> {
    let address = state::get().heaps().allocate(heap, size).ok_or(Error::INVALID_HANDLE)??;
    if flags & HEAP_ZERO_MEMORY != 0 {
        Address(address).clear(size)?;
    }
    Ok(address)
}

extern "stdcall" fn heap_free(heap: u32, _flags: u32, address: u32) -> i32 {
    // As in C, freeing nothing is not a mistake.
    if address == 0 {
        return success(Ok(()));
    }
    let mut heaps = state::get().heaps();
    success(match heaps.blocks(heap) {
        Some(blocks) => blocks.free(address).then_some(()).ok_or(Error::INVALID_PARAMETER),
        None => Err(Error::INVALID_HANDLE),
    })
}

extern "stdcall" fn heap_size(heap: u32, _flags: u32, address: u32) -> u32 {
    value_or(u32::MAX, size_of_block(heap, address))
}

fn size_of_block(heap: u32, address: u32) -> Result<u32, Error> {
    let mut heaps = state::get().heaps();
    heaps.blocks(heap).ok_or(Error::INVALID_HANDLE)?.size(address).ok_or(Error::INVALID_PARAMETER)
}

extern "stdcall" fn heap_realloc(heap: u32, flags: u32, address: u32, size: u32) -> u32 {
    value_or(0, reallocate(heap, flags, address, size))
}

fn reallocate(heap: u32, flags: u32, address: u32, size: u32) -> Result<u32, Error> {
    let old_size = size_of_block(heap, address)?;
    let stays = state::get().heaps().blocks(heap).is_some_and(|blocks| blocks.resize(address, size));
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
