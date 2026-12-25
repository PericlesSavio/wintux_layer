//! The functions of `kernel32.dll` for texts of 16 bits.

use super::{characters, drives, files, libraries, mapping, process, search, system};
use crate::api::error::{Error, FALSE, success, value_or};
use crate::api::wide::{address_of, give, narrow, widen};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state::FIND_DATA_SIZE;

pub fn exports() -> Vec<Export> {
    vec![
        export("CreateDirectoryW", 8, create_directory as extern "stdcall" fn(_, _) -> _),
        export(
            "CreateFileMappingW",
            24,
            mapping::create_file_mapping_wide as extern "stdcall" fn(_, _, _, _, _, _) -> _,
        ),
        export("CreateFileW", 28, create_file as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
        export("CreateProcessW", 40, create_process as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _) -> _),
        export("DeleteFileW", 4, delete_file as extern "stdcall" fn(_) -> _),
        export("FindFirstFileW", 8, find_first_file as extern "stdcall" fn(_, _) -> _),
        export("FindNextFileW", 8, find_next_file as extern "stdcall" fn(_, _) -> _),
        export("GetCurrentDirectoryW", 8, get_current_directory as extern "stdcall" fn(_, _) -> _),
        export("GetDriveTypeW", 4, get_drive_type as extern "stdcall" fn(_) -> _),
        export("GetFileAttributesW", 4, get_file_attributes as extern "stdcall" fn(_) -> _),
        export("GetFullPathNameW", 16, get_full_path_name as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetModuleFileNameW", 12, get_module_file_name as extern "stdcall" fn(_, _, _) -> _),
        export("GetModuleHandleW", 4, get_module_handle as extern "stdcall" fn(_) -> _),
        export("GetVersionExW", 4, get_version_ex as extern "stdcall" fn(_) -> _),
        export("LoadLibraryW", 4, load_library as extern "stdcall" fn(_) -> _),
        export("MoveFileW", 8, move_file as extern "stdcall" fn(_, _) -> _),
        export("OutputDebugStringW", 4, output_debug_string as extern "stdcall" fn(_)),
        export("RemoveDirectoryW", 4, remove_directory as extern "stdcall" fn(_) -> _),
        export("SetCurrentDirectoryW", 4, set_current_directory as extern "stdcall" fn(_) -> _),
        export("SetEnvironmentVariableW", 8, set_environment_variable as extern "stdcall" fn(_, _) -> _),
        export("SetFileAttributesW", 8, set_file_attributes as extern "stdcall" fn(_, _) -> _),
        export("lstrcmpW", 8, lstrcmp as extern "stdcall" fn(_, _) -> _),
        export("lstrcmpiW", 8, lstrcmpi as extern "stdcall" fn(_, _) -> _),
        export("lstrcpyW", 8, lstrcpy as extern "stdcall" fn(_, _) -> _),
        export("lstrcpynW", 12, lstrcpyn as extern "stdcall" fn(_, _, _) -> _),
    ]
}

extern "stdcall" fn create_directory(path: Address, security: Address) -> i32 {
    files::create_directory(narrow(path).at(), security)
}

extern "stdcall" fn create_file(
    path: Address,
    access: u32,
    share: u32,
    security: Address,
    disposition: u32,
    flags: u32,
    template: u32,
) -> u32 {
    files::create_file(narrow(path).at(), access, share, security, disposition, flags, template)
}

extern "stdcall" fn create_process(
    file: Address,
    command: Address,
    process_security: u32,
    thread_security: u32,
    inherits: i32,
    flags: u32,
    environment: u32,
    folder: u32,
    start: u32,
    created: u32,
) -> i32 {
    process::create_process(
        narrow(file).at(),
        narrow(command).at(),
        process_security,
        thread_security,
        inherits,
        flags,
        environment,
        folder,
        start,
        created,
    )
}

extern "stdcall" fn delete_file(path: Address) -> i32 {
    files::delete_file(narrow(path).at())
}

/// `WIN32_FIND_DATAW` is `WIN32_FIND_DATAA` with longer characters in its two names.
fn widen_found(found: &[u8; FIND_DATA_SIZE]) -> Vec<u8> {
    const SIZE: usize = 592;
    const NAME: usize = 44;
    let (fields, name) = found.split_at(NAME);
    let name = name.split(|&byte| byte == 0).next().unwrap_or_default();
    let mut data = [fields, &widen(name)].concat();
    data.resize(SIZE, 0);
    data
}

/// Room for the function that ends with `A` to write what it found.
fn with_found(action: impl FnOnce(Address) -> u32) -> (u32, [u8; FIND_DATA_SIZE]) {
    let mut place = vec![0u8; FIND_DATA_SIZE];
    let at = Address(u32::try_from(place.as_mut_ptr().expose_provenance()).unwrap_or(0));
    let result = action(at);
    let mut found = [0; FIND_DATA_SIZE];
    // It is our own memory.
    let _ = at.read(&mut found);
    drop(place);
    (result, found)
}

extern "stdcall" fn find_first_file(path: Address, data: Address) -> u32 {
    let (handle, found) = with_found(|place| search::find_first_file(narrow(path).at(), place));
    if handle == files::INVALID_HANDLE_VALUE {
        return handle;
    }
    value_or(files::INVALID_HANDLE_VALUE, data.write(&widen_found(&found)).map(|()| handle).map_err(Error::from))
}

extern "stdcall" fn find_next_file(handle: u32, data: Address) -> i32 {
    let (result, found) = with_found(|place| search::find_next_file(handle, place).cast_unsigned());
    if result == 0 { FALSE } else { success(data.write(&widen_found(&found)).map_err(Error::from)) }
}

extern "stdcall" fn get_current_directory(size: u32, to: Address) -> u32 {
    give(to, size, |place, size| process::get_current_directory(size, place))
}

extern "stdcall" fn get_drive_type(root: Address) -> u32 {
    drives::get_drive_type(narrow(root).at())
}

extern "stdcall" fn get_file_attributes(path: Address) -> u32 {
    files::get_file_attributes(narrow(path).at())
}

extern "stdcall" fn get_full_path_name(name: Address, size: u32, to: Address, name_at: Address) -> u32 {
    let name = narrow(name);
    let last = [0u8; 4];
    let mut start = 0;
    let result = give(to, size, |place, size| {
        let last_at = address_of(&last);
        let length = process::get_full_path_name(name.at(), size, place, last_at);
        let last = last_at.read_u32().unwrap_or(0);
        start = last.checked_sub(place.0).filter(|&start| start < size).map_or(0, |start| to.0 + start * 2);
        length
    });
    if name_at != Address(0) && result != 0 && result < size && name_at.write_u32(start).is_err() {
        return value_or(0, Err(Error::NOACCESS));
    }
    result
}

extern "stdcall" fn get_module_file_name(module: u32, to: Address, size: u32) -> u32 {
    give(to, size, |place, size| process::get_module_file_name(module, place, size))
}

extern "stdcall" fn get_module_handle(name: Address) -> u32 {
    libraries::get_module_handle(narrow(name).at())
}

/// `OSVERSIONINFOW`: Windows XP. A program that asks this way was not made for Windows 98, where the function always
/// fails, and may refuse to run in it.
extern "stdcall" fn get_version_ex(to: Address) -> i32 {
    success(system::write_windows_xp(to, (276, 284), &widen(b"Service Pack 2")))
}

extern "stdcall" fn load_library(name: Address) -> u32 {
    libraries::load_library(narrow(name).at())
}

extern "stdcall" fn move_file(from: Address, to: Address) -> i32 {
    files::move_file(narrow(from).at(), narrow(to).at())
}

extern "stdcall" fn output_debug_string(text: Address) {
    process::output_debug_string(narrow(text).at());
}

extern "stdcall" fn remove_directory(path: Address) -> i32 {
    files::remove_directory(narrow(path).at())
}

extern "stdcall" fn set_current_directory(path: Address) -> i32 {
    process::set_current_directory(narrow(path).at())
}

extern "stdcall" fn set_environment_variable(name: Address, value: Address) -> i32 {
    system::set_environment_variable(narrow(name).at(), narrow(value).at())
}

extern "stdcall" fn set_file_attributes(path: Address, attributes: u32) -> i32 {
    files::set_file_attributes(narrow(path).at(), attributes)
}

extern "stdcall" fn lstrcmp(first: Address, second: Address) -> i32 {
    characters::lstrcmp(narrow(first).at(), narrow(second).at())
}

extern "stdcall" fn lstrcmpi(first: Address, second: Address) -> i32 {
    characters::lstrcmpi(narrow(first).at(), narrow(second).at())
}

extern "stdcall" fn lstrcpy(to: Address, from: Address) -> Address {
    lstrcpyn(to, from, i32::MAX)
}

/// Copies at most `size` characters with the zero, which is always written. Returns `to`, or null if it is not
/// possible. The characters stay as they are, also the ones that the code page does not have.
extern "stdcall" fn lstrcpyn(to: Address, from: Address, size: i32) -> Address {
    let Some(count) = usize::try_from(size).ok().and_then(|size| size.checked_sub(1)) else { return to };
    let copied = from.read_wide_text().and_then(|text| {
        let units = text.encode_utf16().take(count).chain([0]);
        to.write(&units.flat_map(u16::to_le_bytes).collect::<Vec<_>>())
    });
    value_or(Address(0), copied.map(|()| to).map_err(|_| Error::INVALID_PARAMETER))
}
