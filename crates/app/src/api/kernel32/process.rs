//! The program itself: command line, folder, last error and end.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use wintux_core::path::WindowsPath;
use wintux_core::text;

use super::child::Child;
use super::files::{locate, read_path, read_path_text};
use super::threads::add;
use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::folder::Place;
use crate::guest::Address;
use crate::modules::{self, Reason};
use crate::report;
use crate::state::{self, Object};
use crate::teb;

pub fn exports() -> Vec<Export> {
    vec![
        export("OpenProcess", 12, open_process as extern "stdcall" fn(_, _, _) -> _),
        export("GetProcessVersion", 4, get_process_version as extern "stdcall" fn(_) -> _),
        export("CreateProcessA", 40, create_process as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _) -> _),
        export("FatalAppExitA", 8, fatal_app_exit as extern "stdcall" fn(_, _) -> _),
        export("LoadModule", 8, load_module as extern "stdcall" fn(_, _) -> _),
        export("WinExec", 8, win_exec as extern "stdcall" fn(_, _) -> _),
        export("ExitProcess", 4, exit_process as extern "stdcall" fn(_) -> _),
        export("GetCommandLineA", 0, get_command_line as extern "stdcall" fn() -> _),
        export("SearchPathA", 24, search_path as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("GetExitCodeProcess", 8, get_exit_code_process as extern "stdcall" fn(_, _) -> _),
        export("GetFullPathNameA", 16, get_full_path_name as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetCurrentDirectoryA", 8, get_current_directory as extern "stdcall" fn(_, _) -> _),
        export("GetWindowsDirectoryA", 8, get_windows_directory as extern "stdcall" fn(_, _) -> _),
        export("GetSystemDirectoryA", 8, get_system_directory as extern "stdcall" fn(_, _) -> _),
        export("GetCurrentProcess", 0, get_current_process as extern "stdcall" fn() -> _),
        export("SetProcessWorkingSetSize", 12, set_memory_in_use as extern "stdcall" fn(_, _, _) -> _),
        export("SetProcessAffinityMask", 8, set_priority_class as extern "stdcall" fn(_, _) -> _),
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

/// How much of the memory of a program stays in the one of the computer: Linux knows better.
extern "stdcall" fn set_memory_in_use(_process: u32, _least: u32, _most: u32) -> i32 {
    1
}

/// Which processors of the computer it uses, and how much of them, is up to Linux.
extern "stdcall" fn set_priority_class(process: u32, _class: u32) -> i32 {
    success(if process == THIS_PROCESS { Ok(()) } else { Err(Error::INVALID_HANDLE) })
}

/// This process did not end; the others are the ones that it started.
extern "stdcall" fn get_exit_code_process(process: u32, code: Address) -> i32 {
    const STILL_ACTIVE: u32 = 0x103;
    let objects = state::get().objects();
    let other = if let Some(Object::Process(other)) = objects.get(process) { Some(other.code()) } else { None };
    drop(objects);
    let found = if process == THIS_PROCESS { Some(STILL_ACTIVE) } else { other };
    success(found.ok_or(Error::INVALID_HANDLE).and_then(|found| Ok(code.write_u32(found)?)))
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
pub extern "stdcall" fn output_debug_string(text: Address) {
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
pub extern "stdcall" fn get_current_directory(size: u32, buffer: Address) -> u32 {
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
/// The last name may be a pattern, such as `*.DAT`: MFC asks for the whole path of what it searches for.
pub extern "stdcall" fn get_full_path_name(name: Address, size: u32, buffer: Address, name_at: Address) -> u32 {
    let find = || {
        let text = read_path_text(name)?;
        let current = state::get().current_folder();
        let path = WindowsPath::parse(&text, &current).or_else(|error| {
            let (mut path, pattern) = WindowsPath::parse_search(&text, &current)?;
            if !pattern.contains(['*', '?']) {
                return Err(error);
            }
            path.parts.push(pattern.to_owned());
            Ok(path)
        });
        give_path(&path?, size, buffer, name_at)
    };
    value_or(0, find())
}

/// Writes a path and where its last name starts, or returns the room that it needs, with its end.
fn give_path(path: &WindowsPath, size: u32, buffer: Address, name_at: Address) -> Result<u32, Error> {
    let path = ansi(path);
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
}

/// Looks for a file in folders separated by `;` or, without them, where Windows looks for programs. The ending is for
/// a name without one.
extern "stdcall" fn search_path(
    folders: Address,
    name: Address,
    ending: Address,
    size: u32,
    buffer: Address,
    name_at: Address,
) -> u32 {
    let search = || {
        let mut name = read_path_text(name)?;
        if ending != Address(0) && !name.rsplit(['\\', '/']).next().is_some_and(|last| last.contains('.')) {
            name.push_str(&read_path_text(ending)?);
        }
        let current = state::get().current_folder().clone();
        let folders = if folders == Address(0) {
            let program = {
                let modules = state::get().modules();
                modules.path(modules.program())
            };
            let program = program.map(|mut path| {
                path.parts.pop();
                path
            });
            let windows = ["C:\\WINDOWS\\SYSTEM", "C:\\WINDOWS"].map(|path| WindowsPath::parse(path, &current).ok());
            program.into_iter().chain([current.clone()]).chain(windows.into_iter().flatten()).collect()
        } else {
            const LONGEST: u32 = 0x8000;
            let list = folders.read_text(LONGEST)?.ok_or(Error::FILENAME_EXCED_RANGE)?;
            let list = text::decode(&list);
            list.split(';').filter_map(|folder| WindowsPath::parse(folder, &current).ok()).collect::<Vec<_>>()
        };
        for folder in folders {
            let path = WindowsPath::parse(&name, &folder)?;
            if matches!(locate(&path), Ok(Place::Exists(_))) {
                return give_path(&path, size, buffer, name_at);
            }
        }
        Err(Error::FILE_NOT_FOUND)
    };
    value_or(0, search())
}

/// The same as in the environment, `windir`.
pub extern "stdcall" fn get_windows_directory(buffer: Address, size: u32) -> u32 {
    give_folder(b"C:\\WINDOWS\0", buffer, size)
}

/// The folder of the libraries of Windows 95, which we have inside ourselves.
pub extern "stdcall" fn get_system_directory(buffer: Address, size: u32) -> u32 {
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

pub extern "stdcall" fn set_current_directory(path: Address) -> i32 {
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

pub extern "stdcall" fn get_module_file_name(module: u32, buffer: Address, size: u32) -> u32 {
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

/// Starts another program of the folder of the game.
pub extern "stdcall" fn create_process(
    file: Address,
    command: Address,
    _process_security: u32,
    _thread_security: u32,
    _inherits: i32,
    _flags: u32,
    _environment: u32,
    folder: Address,
    _start: u32,
    created: Address,
) -> i32 {
    let start = || {
        let child = start_program(file, command, folder)?;
        let id = child.id;
        let handles = [Object::Process(Arc::clone(&child)), Object::Process(child)].map(add);
        let [process, thread] = handles;
        // `PROCESS_INFORMATION`.
        Ok(created.write_numbers(&[process?, thread?, id, id])?)
    };
    success(start())
}

/// Starts the program that `file` names or, without it, the first word of the command line.
fn start_program(file: Address, command: Address, folder: Address) -> Result<Arc<Child>, Error> {
    const LONGEST: u32 = 0x8000;
    let read = |text: Address| text.read_text(LONGEST).ok().flatten().map(|text| text::decode(&text));
    let line = read(command).filter(|line| !line.is_empty());
    let name = read(file).or_else(|| line.as_deref().map(first_word)).ok_or(Error::FILE_NOT_FOUND)?;
    let current = if folder == Address(0) { state::get().current_folder().clone() } else { read_path(folder)? };
    let program = WindowsPath::parse(&name, &state::get().current_folder().clone())?;
    Child::start(&program, line.as_deref().unwrap_or(&name), &current).inspect_err(|_| {
        state::get().report.add_not_found(format!("another program: {name}"));
    })
}

/// The name of the program in a command line, with or without quotes.
fn first_word(line: &str) -> String {
    let end = |rest: &str, mark: char| rest.split(mark).next().unwrap_or_default().to_owned();
    line.strip_prefix('"').map_or_else(|| end(line, ' '), |rest| end(rest, '"'))
}

/// The oldest way to start another program, for the ones that do not wait for its end. Its answers below 32 are errors.
extern "stdcall" fn win_exec(command: Address, _shown: u32) -> u32 {
    const STARTED: u32 = 33;
    match start_program(Address(0), command, Address(0)) {
        Ok(_) => STARTED,
        Err(error) if error.0 < 32 => error.0,
        Err(_) => Error::FILE_NOT_FOUND.0,
    }
}

/// The same, from the time of the programs of 16 bits.
extern "stdcall" fn load_module(name: Address, _parameters: Address) -> u32 {
    win_exec(name, 0)
}

/// Tells the user why the program cannot go on, and ends it.
extern "stdcall" fn fatal_app_exit(_action: u32, message: Address) -> u32 {
    const LONGEST: u32 = 4096;
    const CODE: u32 = 3;
    let message = message.read_text(LONGEST).ok().flatten().unwrap_or_default();
    report::fail(&text::decode(&message));
    report::end(CODE)
}

/// The version of Windows that a program was made for: 4.0, as all those of the time.
extern "stdcall" fn get_process_version(_process: u32) -> u32 {
    4 << 16
}

/// Other programs are only known by the handle that `CreateProcessA` gave.
extern "stdcall" fn open_process(_access: u32, _is_inherited: i32, id: u32) -> u32 {
    value_or(0, if id == std::process::id() { Ok(THIS_PROCESS) } else { Err(Error::INVALID_PARAMETER) })
}
