//! The program itself: command line, folder, last error and end.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use wintux_core::path::WindowsPath;
use wintux_core::text;

use super::files::{locate, read_path};
use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::folder::Place;
use crate::guest::Address;
use crate::modules::{self, Reason};
use crate::report;
use crate::state;
use crate::teb;

pub fn exports() -> Vec<Export> {
    vec![
        export("CreateProcessA", 40, create_process as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _) -> _),
        export("ExitProcess", 4, exit_process as extern "stdcall" fn(_) -> _),
        export("GetCommandLineA", 0, get_command_line as extern "stdcall" fn() -> _),
        export("GetFullPathNameA", 16, get_full_path_name as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetCurrentDirectoryA", 8, get_current_directory as extern "stdcall" fn(_, _) -> _),
        export("GetWindowsDirectoryA", 8, get_windows_directory as extern "stdcall" fn(_, _) -> _),
        export("GetSystemDirectoryA", 8, get_system_directory as extern "stdcall" fn(_, _) -> _),
        export("GetCurrentProcess", 0, get_current_process as extern "stdcall" fn() -> _),
        export("SetPriorityClass", 8, set_priority_class as extern "stdcall" fn(_, _) -> _),
        export("TerminateProcess", 8, terminate_process as extern "stdcall" fn(_, _) -> _),
        export("GetCurrentProcessId", 0, get_current_process_id as extern "stdcall" fn() -> _),
        export("GetLastError", 0, get_last_error as extern "stdcall" fn() -> _),
        export("GetModuleFileNameA", 12, get_module_file_name as extern "stdcall" fn(_, _, _) -> _),
        export("OutputDebugStringA", 4, output_debug_string as extern "stdcall" fn(_) -> _),
        export("SetCurrentDirectoryA", 4, set_current_directory as extern "stdcall" fn(_) -> _),
        export("SetErrorMode", 4, set_error_mode as extern "stdcall" fn(_) -> _),
        export("SetLastError", 4, set_last_error as extern "stdcall" fn(_) -> _),
    ]
}

extern "stdcall" fn exit_process(code: u32) -> u32 {
    exit(code)
}

/// The number that always means the program itself.
pub const THIS_PROCESS: u32 = u32::MAX;

extern "stdcall" fn get_current_process() -> u32 {
    THIS_PROCESS
}

/// Linux decides how long each process runs.
extern "stdcall" fn set_priority_class(process: u32, _class: u32) -> i32 {
    success(if process == THIS_PROCESS { Ok(()) } else { Err(Error::INVALID_HANDLE) })
}

/// Only the program itself can be ended: it runs alone.
extern "stdcall" fn terminate_process(process: u32, code: u32) -> i32 {
    if process == THIS_PROCESS {
        exit(code);
    }
    success(Err(Error::INVALID_HANDLE))
}

/// Ends the program. Must be called in one of its threads.
pub fn exit(code: u32) -> ! {
    static IS_ENDING: AtomicBool = AtomicBool::new(false);
    // A DLL may ask again to end while it is told about the end.
    if !IS_ENDING.swap(true, Ordering::Relaxed) {
        modules::notify(Reason::ProcessEnds);
    }
    report::end(code)
}

extern "stdcall" fn get_current_process_id() -> u32 {
    teb::get(teb::PROCESS_ID)
}

/// What the program wrote for its authors goes to the report.
extern "stdcall" fn output_debug_string(text: Address) {
    const LIMIT: u32 = 1024;
    let report = &state::get().report;
    if report.is_wanted
        && let Ok(Some(text)) = text.read_text(LIMIT)
    {
        report.add_debug(text::decode(&text));
    }
}

/// Which problems open a box. None does here, so the value is only kept.
extern "stdcall" fn set_error_mode(mode: u32) -> u32 {
    static MODE: AtomicU32 = AtomicU32::new(0);
    MODE.swap(mode, Ordering::Relaxed)
}

extern "stdcall" fn get_last_error() -> u32 {
    state::last_error()
}

extern "stdcall" fn set_last_error(code: u32) {
    state::set_last_error(code);
}

extern "stdcall" fn get_command_line() -> Address {
    state::get().program.command_line.get().copied().unwrap_or(Address(0))
}

/// Returns the length of the path or, when it does not fit, the size needed with the final zero.
extern "stdcall" fn get_current_directory(size: u32, buffer: Address) -> u32 {
    let path = ansi(&state::get().current_folder());
    let needed = length(&path);
    if size < needed {
        return needed;
    }
    value_or(0, buffer.write(&path).map(|()| needed - 1).map_err(Error::from))
}

/// The whole path of a file, from the current folder, without checking that it exists. The size of the path without its
/// end, or, when it does not fit, the size that it needs with its end. `name_at` receives where the name of the file
/// starts, after the last `\`.
extern "stdcall" fn get_full_path_name(name: Address, size: u32, buffer: Address, name_at: Address) -> u32 {
    let give = || {
        let path = ansi(&read_path(name)?);
        let needed = length(&path);
        if size < needed {
            return Ok(needed);
        }
        buffer.write(&path)?;
        if name_at != Address(0) {
            let start = path.iter().rposition(|&byte| byte == b'\\').map_or(0, |at| at + 1);
            let is_root = start == path.len() - 1;
            name_at.write_u32(if is_root { 0 } else { buffer.0 + length(&path[..start]) })?;
        }
        Ok(needed - 1)
    };
    value_or(0, give())
}

/// The same as in the environment, `windir`.
extern "stdcall" fn get_windows_directory(buffer: Address, size: u32) -> u32 {
    give_folder(b"C:\\WINDOWS\0", buffer, size)
}

/// The folder of the libraries of Windows 95, which we have inside ourselves.
extern "stdcall" fn get_system_directory(buffer: Address, size: u32) -> u32 {
    give_folder(b"C:\\WINDOWS\\SYSTEM\0", buffer, size)
}

/// Writes a folder, or returns the room that it needs, with its end.
fn give_folder(folder: &[u8], buffer: Address, size: u32) -> u32 {
    let needed = length(folder);
    if size < needed {
        return needed;
    }
    value_or(0, buffer.write(folder).map(|()| needed - 1).map_err(Error::from))
}

extern "stdcall" fn set_current_directory(path: Address) -> i32 {
    success(change_folder(path))
}

fn change_folder(path: Address) -> Result<(), Error> {
    let path = read_path(path)?;
    match locate(&path)? {
        Place::Exists(place) if place.is_folder() => *state::get().current_folder() = path,
        Place::Exists(_) => return Err(Error::DIRECTORY),
        Place::Absent(_) => return Err(Error::FILE_NOT_FOUND),
        Place::NoFolder => return Err(Error::PATH_NOT_FOUND),
    }
    Ok(())
}

extern "stdcall" fn get_module_file_name(module: u32, buffer: Address, size: u32) -> u32 {
    let path = {
        let modules = state::get().modules();
        modules.path(if module == 0 { modules.program() } else { module })
    };
    value_or(0, path.ok_or(Error::MOD_NOT_FOUND).and_then(|path| write_cut(&ansi(&path), buffer, size)))
}

/// Writes a text cut to `size`, always with its final zero, and returns the length as Windows Vista and
/// later do: `size` itself when the text did not fit.
fn write_cut(text: &[u8], buffer: Address, size: u32) -> Result<u32, Error> {
    let needed = length(text);
    if size >= needed {
        buffer.write(text)?;
        return Ok(needed - 1);
    }
    let Some(kept) = size.checked_sub(1) else { return Err(Error::INSUFFICIENT_BUFFER) };
    let mut cut = text[..kept as usize].to_vec();
    cut.push(0);
    buffer.write(&cut)?;
    state::set_last_error(Error::INSUFFICIENT_BUFFER.0);
    Ok(size)
}

/// A path as the game reads it, with its final zero.
fn ansi(path: &WindowsPath) -> Vec<u8> {
    let mut bytes = text::encode(&path.to_string()).unwrap_or_default();
    bytes.push(0);
    bytes
}

fn length(text: &[u8]) -> u32 {
    u32::try_from(text.len()).expect("paths are short")
}

/// Only one program runs at a time, so starting another one always fails. Games say so and go on.
extern "stdcall" fn create_process(
    file: Address,
    command: Address,
    _process_security: u32,
    _thread_security: u32,
    _inherits: i32,
    _flags: u32,
    _environment: u32,
    _folder: u32,
    _start: u32,
    _created: u32,
) -> i32 {
    const LONGEST: u32 = 0x8000;
    let name = [command, file].iter().find_map(|text| text.read_text(LONGEST).ok().flatten());
    let name = name.map(|name| text::decode(&name)).unwrap_or_default();
    state::get().report.add_not_found(format!("another program, which is not supported yet: {name}"));
    success(Err(Error::FILE_NOT_FOUND))
}
