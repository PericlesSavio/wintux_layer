//! `shell32.dll`: of the desktop of Windows, only opening documents, which a game asks for its site or its manual.

#![deny(unsafe_code)]

use wintux_core::text;

use crate::api::error::{TRUE, success};
use crate::api::kernel32::make_folders;
use crate::api::user32::tell_about;
use crate::api::wide::{narrow, widen};
use crate::api::{Error, Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("ShellAboutA", 16, shell_about as extern "stdcall" fn(_, _, _, _) -> _),
        export("SHChangeNotify", 16, change_notify as extern "stdcall" fn(_, _, _, _)),
        export("SHGetFileInfoW", 20, get_file_info as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("SHGetFolderPathA", 20, get_folder as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("SHGetFolderPathW", 20, get_wide_folder as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("ShellExecuteW", 24, shell_execute_wide as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("DragAcceptFiles", 8, drag_accept_files as extern "stdcall" fn(_, _) -> _),
        export("DragQueryFileA", 16, drag_query_file as extern "stdcall" fn(_, _, _, _) -> _),
        export("SHGetFolderPathW", 20, get_folder_path as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("ShellExecuteA", 24, shell_execute as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("ShellExecuteExA", 4, shell_execute_ex as extern "stdcall" fn(_) -> _),
        export("ShellExecuteExW", 4, shell_execute_ex_wide as extern "stdcall" fn(_) -> _),
    ]
}

/// The box that tells what a program is: its name, up to a `#`, and what it says of itself.
extern "stdcall" fn shell_about(window: u32, title: Address, text: Address, _icon: u32) -> i32 {
    const LONGEST: u32 = 4096;
    let read =
        |from: Address| from.read_text(LONGEST).ok().flatten().map(|text| text::decode(&text)).unwrap_or_default();
    let (title, text) = (read(title), read(text));
    tell_about(window, title.split('#').next().unwrap_or_default(), &text);
    TRUE
}

/// `E_FAIL`: the game only has its own folder.
extern "stdcall" fn get_folder_path(_window: u32, folder: u32, _user: u32, _flags: u32, to: Address) -> u32 {
    const NOT_THERE: u32 = 0x8000_4005;
    state::get().report.add_not_found(format!("shell32.dll: the folder {:#x} of the user", folder & 0xFF));
    // An address that is not good changes nothing: there is no folder anyway.
    let _ = to.write(&[0; 2]);
    NOT_THERE
}

/// No file is ever dropped on the window.
extern "stdcall" fn drag_accept_files(_window: u32, _accepts: i32) {}

/// There are no files.
extern "stdcall" fn drag_query_file(_drop: u32, _index: u32, _to: Address, _size: u32) -> u32 {
    0
}

/// The same with `SHELLEXECUTEINFO`, which has the file at the place 16 and the answer at 32.
extern "stdcall" fn shell_execute_ex(info: Address) -> i32 {
    answer_execution(info, |file| shell_execute(0, Address(0), file, Address(0), Address(0), 0))
}

extern "stdcall" fn shell_execute_ex_wide(info: Address) -> i32 {
    answer_execution(info, |file| shell_execute_wide(0, Address(0), file, Address(0), Address(0), 0))
}

fn answer_execution(info: Address, execute: impl Fn(Address) -> u32) -> i32 {
    let ask = || {
        let answer = execute(Address(info.after(16)?.read_u32()?));
        info.after(32)?.write_u32(answer)?;
        Err(Error::NO_ASSOCIATION)
    };
    success(ask())
}

/// `SE_ERR_NOASSOC`: no program opens it. Nothing leaves the game, which only says that it could not open it.
pub extern "stdcall" fn shell_execute(
    _window: u32,
    _verb: Address,
    file: Address,
    _parameters: Address,
    _folder: Address,
    _show: i32,
) -> u32 {
    const NO_ASSOCIATION: u32 = 31;
    const LIMIT: u32 = 2048;
    let file = file.read_text(LIMIT).ok().flatten().map(|bytes| text::decode(&bytes)).unwrap_or_default();
    state::get().report.add_not_found(format!("shell32.dll: a program to open {file}"));
    NO_ASSOCIATION
}

extern "stdcall" fn shell_execute_wide(
    window: u32,
    verb: Address,
    file: Address,
    parameters: Address,
    folder: Address,
    show: i32,
) -> u32 {
    shell_execute(window, verb, narrow(file).at(), parameters, folder, show)
}

/// No desktop shows the files.
extern "stdcall" fn change_notify(_what: u32, _flags: u32, _first: u32, _second: u32) {}

/// Where the folders that Windows has for its programs are, by their number (`CSIDL`), as in Windows 98.
fn folder_of(number: u32) -> Option<&'static str> {
    Some(match number {
        0x00 | 0x10 | 0x19 => "C:\\WINDOWS\\Desktop",
        0x02 | 0x17 => "C:\\WINDOWS\\Start Menu\\Programs",
        0x05 | 0x2E => "C:\\My Documents",
        0x07 | 0x18 => "C:\\WINDOWS\\Start Menu\\Programs\\StartUp",
        0x08 => "C:\\WINDOWS\\Recent",
        0x09 => "C:\\WINDOWS\\SendTo",
        0x0B | 0x16 => "C:\\WINDOWS\\Start Menu",
        0x14 => "C:\\WINDOWS\\Fonts",
        0x15 | 0x2D => "C:\\WINDOWS\\ShellNew",
        0x06 | 0x1F => "C:\\WINDOWS\\Favorites",
        0x1A | 0x23 => "C:\\WINDOWS\\Application Data",
        0x1C => "C:\\WINDOWS\\Local Settings\\Application Data",
        0x24 => "C:\\WINDOWS",
        0x25 => "C:\\WINDOWS\\SYSTEM",
        0x26 => "C:\\Program Files",
        0x2B => "C:\\Program Files\\Common Files",
        _ => return None,
    })
}

/// The folder is made when the program asks for that.
fn find_folder(number: u32) -> Result<&'static str, u32> {
    const CREATES: u32 = 0x8000;
    const NO_FOLDER: u32 = 0x8007_0057;
    let found = folder_of(number & 0xFF).ok_or_else(|| {
        state::get().report.add_not_found(format!("shell32.dll: the folder {:#x}", number & 0xFF));
        NO_FOLDER
    })?;
    if number & CREATES != 0 {
        make_folders(found).map_err(|_| NO_FOLDER)?;
    }
    Ok(found)
}

fn give_folder(number: u32, to: Address, turn: fn(&[u8]) -> Vec<u8>) -> u32 {
    const NO_ACCESS: u32 = 0x8007_03E6;
    let given =
        find_folder(number).and_then(|folder| to.write(&turn(format!("{folder}\0").as_bytes())).map_err(|_| NO_ACCESS));
    given.err().unwrap_or(0)
}

extern "stdcall" fn get_folder(_window: u32, number: u32, _token: u32, _flags: u32, to: Address) -> u32 {
    give_folder(number, to, <[u8]>::to_vec)
}

extern "stdcall" fn get_wide_folder(_window: u32, number: u32, _token: u32, _flags: u32, to: Address) -> u32 {
    give_folder(number, to, widen)
}

/// `SHFILEINFOW`: the icon of a file, which is the usual one, and nothing in its names.
extern "stdcall" fn get_file_info(_path: Address, _attributes: u32, to: Address, size: u32, _wanted: u32) -> u32 {
    const SIZE: u32 = 692;
    const USUAL_ICON: u32 = 0x7F00;
    if size < SIZE || to.clear(SIZE).and_then(|()| to.write_u32(USUAL_ICON)).is_err() {
        return 0;
    }
    1
}
