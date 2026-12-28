//! DLLs that the program loads by itself.

use wintux_core::pe::Function;
use wintux_core::text;

use super::files::read_path_text;
use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::modules;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("DisableThreadLibraryCalls", 4, disable_thread_library_calls as extern "stdcall" fn(_) -> _),
        export("FreeLibrary", 4, free_library as extern "stdcall" fn(_) -> _),
        export("GetModuleHandleA", 4, get_module_handle as extern "stdcall" fn(_) -> _),
        export("GetProcAddress", 8, get_proc_address as extern "stdcall" fn(_, _) -> _),
        export("LoadLibraryExA", 12, load_library_ex as extern "stdcall" fn(_, _, _) -> _),
        export("LoadLibraryA", 4, load_library as extern "stdcall" fn(_) -> _),
    ]
}

/// Longest name of a function.
const MAX_NAME: u32 = 4096;

pub extern "stdcall" fn load_library(name: Address) -> u32 {
    value_or(
        0,
        read_path_text(name).and_then(|name| {
            modules::load_library(&name).map_err(|error| {
                state::get().report.add_not_found(format!("{name}: {}", error.text));
                error.code
            })
        }),
    )
}

/// The flags say to only read the DLL, or where to look for the others that it needs: it is loaded as any other.
pub extern "stdcall" fn load_library_ex(name: Address, _file: u32, _flags: u32) -> u32 {
    load_library(name)
}

extern "stdcall" fn free_library(module: u32) -> i32 {
    success(modules::free_library(module).then_some(()).ok_or(Error::INVALID_HANDLE))
}

pub extern "stdcall" fn get_module_handle(name: Address) -> u32 {
    if name == Address(0) {
        return state::get().modules().program();
    }
    value_or(0, read_path_text(name).and_then(|name| state::get().modules().handle(&name).ok_or(Error::MOD_NOT_FOUND)))
}

extern "stdcall" fn disable_thread_library_calls(module: u32) -> i32 {
    success(state::get().modules().ignore_threads(module).then_some(()).ok_or(Error::INVALID_HANDLE))
}

extern "stdcall" fn get_proc_address(module: u32, name: Address) -> u32 {
    value_or(0, find_function(module, name))
}

fn find_function(module: u32, name: Address) -> Result<u32, Error> {
    // Small numbers are not addresses: they ask for a function by its number.
    let function = match u16::try_from(name.0) {
        Ok(ordinal) => Function::Ordinal(ordinal),
        Err(_) => Function::Name(text::decode(&name.read_text(MAX_NAME)?.ok_or(Error::PROC_NOT_FOUND)?)),
    };
    let mut modules = state::get().modules();
    let module = if module == 0 { modules.program() } else { module };
    let found = modules.function(module, &function).ok_or(Error::INVALID_HANDLE)?;
    found.ok_or_else(|| {
        let path = modules.path(module).map(|path| path.to_string()).unwrap_or_default();
        state::get().report.add_not_found(format!("{path}: {function}"));
        Error::PROC_NOT_FOUND
    })
}
