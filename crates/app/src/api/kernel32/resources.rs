//! What the program carries inside its own file.

use wintux_core::resources::Name;
use wintux_core::text;

use crate::api::error::{Error, FALSE, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("FindResourceExA", 16, find_resource_ex as extern "stdcall" fn(_, _, _, _) -> _),
        export("FindResourceA", 12, find_resource_a as extern "stdcall" fn(_, _, _) -> _),
        export("FreeResource", 4, free_resource as extern "stdcall" fn(_) -> _),
        export("LoadResource", 8, load_resource as extern "stdcall" fn(_, _) -> _),
        export("LockResource", 4, lock_resource as extern "stdcall" fn(_) -> _),
        export("SizeofResource", 8, size_of_resource as extern "stdcall" fn(_, _) -> _),
    ]
}

/// Finds the description of a resource: where its data is, relative to the module, and its size.
pub fn find_resource(module: u32, kind: &Name, name: &Name) -> Result<Address, Error> {
    let place = state::get().modules().resource(module, kind, name);
    place.ok_or_else(|| {
        state::get().report.add_not_found(format!("resource {name:?} of the kind {kind:?}"));
        Error::RESOURCE_NAME_NOT_FOUND
    })
}

/// Where the data of a resource is in memory, and its size, from its description.
pub fn resource_data(module: u32, description: Address) -> Result<(Address, u32), Error> {
    let base = if module == 0 { state::get().modules().program() } else { module };
    let [start, size] = description.read_numbers()?;
    Ok((Address(base).after(start)?, size))
}

/// Numbers are given in the place of the address, or as a text after `#`.
pub fn read_name(name: Address) -> Result<Name, Error> {
    const LONGEST: u32 = 256;
    if u16::try_from(name.0).is_ok() {
        return Ok(Name::Number(name.0));
    }
    let name = text::decode(&name.read_text(LONGEST)?.ok_or(Error::RESOURCE_NAME_NOT_FOUND)?);
    match name.strip_prefix('#').map(str::parse) {
        Some(number) => number.map(Name::Number).map_err(|_| Error::RESOURCE_NAME_NOT_FOUND),
        None => Ok(Name::Text(name)),
    }
}

pub extern "stdcall" fn find_resource_a(module: u32, name: Address, kind: Address) -> u32 {
    let found = read_name(kind).and_then(|kind| find_resource(module, &kind, &read_name(name)?));
    value_or(0, found.map(|found| found.0))
}

/// Everything is already in memory.
extern "stdcall" fn load_resource(module: u32, found: Address) -> u32 {
    value_or(0, resource_data(module, found).map(|(place, _)| place.0))
}

extern "stdcall" fn lock_resource(loaded: u32) -> u32 {
    loaded
}

/// Zero, as Windows says that nothing was wrong here.
extern "stdcall" fn free_resource(_loaded: u32) -> i32 {
    FALSE
}

extern "stdcall" fn size_of_resource(module: u32, found: Address) -> u32 {
    value_or(0, resource_data(module, found).map(|(_, size)| size))
}

/// The kind comes before the name. The language is not chosen: the resource is the one that `FindResourceA` gives.
extern "stdcall" fn find_resource_ex(module: u32, kind: Address, name: Address, _language: u32) -> u32 {
    find_resource_a(module, name, kind)
}
