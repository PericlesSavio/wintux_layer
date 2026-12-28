//! The functions of `kernel32.dll` for texts of 16 bits.

use super::temporary;
use super::{
    atoms, characters, drives, files, heaps, libraries, mapping, messages, process, profiles, resources, search,
    system, threads, time,
};
use crate::api::error::{Error, FALSE, TRUE, success, value_or};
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
        export("EnumCalendarInfoW", 16, enumerate_calendar as extern "stdcall" fn(_, _, _, _) -> _),
        export("FindResourceW", 12, find_resource as extern "stdcall" fn(_, _, _) -> _),
        export("FormatMessageW", 28, format_message as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
        export("GetDiskFreeSpaceW", 20, get_disk_free_space as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("GetEnvironmentVariableW", 12, get_environment_variable as extern "stdcall" fn(_, _, _) -> _),
        export("GetWindowsDirectoryW", 8, get_windows_directory as extern "stdcall" fn(_, _) -> _),
        export("LoadLibraryExW", 12, load_library_ex as extern "stdcall" fn(_, _, _) -> _),
        export("CopyFileW", 12, copy_file as extern "stdcall" fn(_, _, _) -> _),
        export("GetComputerNameW", 8, get_computer_name as extern "stdcall" fn(_, _) -> _),
        export("GetDateFormatW", 24, get_date_format as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("GetProfileStringW", 20, get_profile_string as extern "stdcall" fn(_, _, _, _, _) -> _),
        export(
            "GetPrivateProfileStringW",
            24,
            get_private_profile_string as extern "stdcall" fn(_, _, _, _, _, _) -> _,
        ),
        export("GetSystemDirectoryW", 8, get_system_directory as extern "stdcall" fn(_, _) -> _),
        export("GlobalAddAtomW", 4, global_add_atom as extern "stdcall" fn(_) -> _),
        export("GlobalFindAtomW", 4, global_find_atom as extern "stdcall" fn(_) -> _),
        export("OpenMutexW", 12, open_mutex as extern "stdcall" fn(_, _, _) -> _),
        export("WritePrivateProfileStringW", 16, write_private_profile_string as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetShortPathNameW", 12, get_short_path_name as extern "stdcall" fn(_, _, _) -> _),
        export("MoveFileExW", 12, move_file_ex as extern "stdcall" fn(_, _, _) -> _),
        export("GetDiskFreeSpaceExW", 16, get_free_space as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetLogicalDriveStringsW", 8, get_logical_drive_strings as extern "stdcall" fn(_, _) -> _),
        export("GetTempFileNameW", 16, get_temp_file_name as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetTempPathW", 8, get_temp_path as extern "stdcall" fn(_, _) -> _),
        export("GetVolumeInformationW", 32, get_volume_information as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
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
    folder: Address,
    start: u32,
    created: Address,
) -> i32 {
    process::create_process(
        narrow(file).at(),
        narrow(command).at(),
        process_security,
        thread_security,
        inherits,
        flags,
        environment,
        narrow(folder).at(),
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

/// There are only the names of the days of the only calendar, which programs know by themselves.
extern "stdcall" fn enumerate_calendar(_procedure: u32, _language: u32, _calendar: u32, _kind: u32) -> i32 {
    success(Err(Error::INVALID_PARAMETER))
}

extern "stdcall" fn find_resource(module: u32, name: Address, kind: Address) -> u32 {
    resources::find_resource_a(module, narrow(name).at(), narrow(kind).at())
}

extern "stdcall" fn format_message(
    flags: u32,
    source: Address,
    code: u32,
    language: u32,
    to: Address,
    size: u32,
    values: Address,
) -> u32 {
    /// The room is made by the function, and only its address is given.
    const ALLOCATES: u32 = 0x100;
    const FROM_STRING: u32 = 0x400;
    const LONGEST: u32 = 0x1000;
    let source = narrow(if flags & FROM_STRING == 0 { Address(0) } else { source });
    let make =
        |place, size| messages::format_message(flags & !ALLOCATES, source.at(), code, language, place, size, values);
    if flags & ALLOCATES == 0 {
        return give(to, size, make);
    }
    let block = heaps::process_heap().and_then(|heap| heaps::allocate(heap, 0, LONGEST * 2)).and_then(|block| {
        to.write_u32(block)?;
        Ok(block)
    });
    match block {
        Ok(block) => give(Address(block), LONGEST, make),
        Err(error) => value_or(0, Err(error)),
    }
}

extern "stdcall" fn get_disk_free_space(
    root: Address,
    sectors_by_cluster: Address,
    bytes_by_sector: Address,
    free_clusters: Address,
    clusters: Address,
) -> i32 {
    drives::get_disk_free_space(narrow(root).at(), sectors_by_cluster, bytes_by_sector, free_clusters, clusters)
}

extern "stdcall" fn get_environment_variable(name: Address, to: Address, size: u32) -> u32 {
    let name = narrow(name);
    give(to, size, |place, size| system::get_environment_variable(name.at(), place, size))
}

extern "stdcall" fn get_windows_directory(to: Address, size: u32) -> u32 {
    give(to, size, |place, size| process::get_windows_directory(place, size))
}

extern "stdcall" fn load_library_ex(name: Address, file: u32, flags: u32) -> u32 {
    libraries::load_library_ex(narrow(name).at(), file, flags)
}

extern "stdcall" fn copy_file(from: Address, to: Address, must_be_new: i32) -> i32 {
    files::copy_file(narrow(from).at(), narrow(to).at(), must_be_new)
}

/// The size is given and returned in characters, without the zero.
extern "stdcall" fn get_computer_name(to: Address, size: Address) -> i32 {
    let Ok(room) = size.read_u32() else { return value_or(FALSE, Err(Error::NOACCESS)) };
    give(to, room, |place, _| system::get_computer_name(place, size).cast_unsigned()).cast_signed()
}

extern "stdcall" fn get_date_format(
    language: u32,
    flags: u32,
    moment: Address,
    model: Address,
    to: Address,
    size: u32,
) -> u32 {
    let model = narrow(model);
    let write = |place, size| time::get_date_format(language, flags, moment, model.at(), place, size);
    // Without room, only the size is asked for.
    if size == 0 { write(Address(0), 0) } else { give(to, size, write) }
}

extern "stdcall" fn get_profile_string(section: Address, name: Address, usual: Address, to: Address, size: u32) -> u32 {
    let [section, name, usual] = [section, name, usual].map(narrow);
    give(to, size, |place, size| profiles::get_profile_string(section.at(), name.at(), usual.at(), place, size))
}

extern "stdcall" fn get_private_profile_string(
    section: Address,
    name: Address,
    usual: Address,
    to: Address,
    size: u32,
    file: Address,
) -> u32 {
    let [section, name, usual, file] = [section, name, usual, file].map(narrow);
    give(to, size, |place, size| {
        profiles::get_private_profile_string(section.at(), name.at(), usual.at(), place, size, file.at())
    })
}

extern "stdcall" fn write_private_profile_string(
    section: Address,
    name: Address,
    value: Address,
    file: Address,
) -> i32 {
    let [section, name, value, file] = [section, name, value, file].map(narrow);
    profiles::write_private_profile_string(section.at(), name.at(), value.at(), file.at())
}

extern "stdcall" fn get_system_directory(to: Address, size: u32) -> u32 {
    give(to, size, |place, size| process::get_system_directory(place, size))
}

extern "stdcall" fn global_add_atom(text: Address) -> u16 {
    atoms::global_add_atom(narrow(text).at())
}

extern "stdcall" fn global_find_atom(text: Address) -> u16 {
    atoms::global_find_atom(narrow(text).at())
}

extern "stdcall" fn open_mutex(access: u32, is_inherited: i32, name: Address) -> u32 {
    threads::open_mutex(access, is_inherited, narrow(name).at())
}

/// The same path: programs of 32 bits accept the long names too.
extern "stdcall" fn get_short_path_name(path: Address, to: Address, size: u32) -> u32 {
    let path = narrow(path);
    if files::get_file_attributes(path.at()) == files::INVALID_FILE_ATTRIBUTES {
        return 0;
    }
    let text = path.at().read_text(files::MAX_PATH).ok().flatten().unwrap_or_default();
    let length = u32::try_from(text.len()).unwrap_or(0);
    if size <= length {
        return length + 1;
    }
    value_or(0, to.write(&widen(&[&text[..], &[0]].concat())).map(|()| length).map_err(Error::from))
}

/// What should wait for the computer to start again is done at once, except the end of a file, which is left there.
extern "stdcall" fn move_file_ex(from: Address, to: Address, flags: u32) -> i32 {
    const REPLACES: u32 = 1;
    if to == Address(0) {
        return TRUE;
    }
    if flags & REPLACES != 0 {
        delete_file(to);
    }
    move_file(from, to)
}

extern "stdcall" fn get_free_space(folder: Address, available: Address, total: Address, free: Address) -> i32 {
    drives::get_free_space(narrow(folder).at(), available, total, free)
}

/// The list has a zero after each root, and another one at its end.
extern "stdcall" fn get_logical_drive_strings(size: u32, to: Address) -> u32 {
    const LONGEST: u32 = 128;
    let list = [0; LONGEST as usize];
    let place = address_of(&list);
    let length = drives::get_logical_drive_strings(LONGEST, place);
    if size <= length {
        return length + 1;
    }
    let mut read = vec![0; length as usize + 1];
    let written = place.read(&mut read).and_then(|()| to.write(&widen(&read)));
    value_or(0, written.map(|()| length).map_err(Error::from))
}

extern "stdcall" fn get_temp_path(size: u32, to: Address) -> u32 {
    give(to, size, |place, size| temporary::get_temp_path(size, place))
}

extern "stdcall" fn get_temp_file_name(folder: Address, prefix: Address, number: u32, to: Address) -> u32 {
    let [folder, prefix] = [folder, prefix].map(narrow);
    give(to, files::MAX_PATH, |place, _| temporary::get_temp_file_name(folder.at(), prefix.at(), number, place))
}

extern "stdcall" fn get_volume_information(
    root: Address,
    name: Address,
    name_size: u32,
    serial: Address,
    longest_name: Address,
    flags: Address,
    system: Address,
    system_size: u32,
) -> i32 {
    let root = narrow(root);
    let ask = |name, name_size, system, system_size| {
        let numbers = (serial, longest_name, flags);
        drives::get_volume_information(root.at(), name, name_size, numbers.0, numbers.1, numbers.2, system, system_size)
    };
    let none = Address(0);
    let mut result = ask(none, 0, none, 0);
    if result != FALSE && name != none {
        result = give(name, name_size, |place, size| ask(place, size, none, 0).cast_unsigned()).cast_signed();
    }
    if result != FALSE && system != none {
        result = give(system, system_size, |place, size| ask(none, 0, place, size).cast_unsigned()).cast_signed();
    }
    result
}
