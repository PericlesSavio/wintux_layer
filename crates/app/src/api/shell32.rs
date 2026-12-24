//! `shell32.dll`: of the desktop of Windows, only opening documents, which a game asks for its site or its manual.

#![deny(unsafe_code)]

use wintux_core::text;

use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("DragAcceptFiles", 8, drag_accept_files as extern "stdcall" fn(_, _) -> _),
        export("DragQueryFileA", 16, drag_query_file as extern "stdcall" fn(_, _, _, _) -> _),
        export("ShellExecuteA", 24, shell_execute as extern "stdcall" fn(_, _, _, _, _, _) -> _),
    ]
}

/// No file is ever dropped on the window.
extern "stdcall" fn drag_accept_files(_window: u32, _accepts: i32) {}

/// There are no files.
extern "stdcall" fn drag_query_file(_drop: u32, _index: u32, _to: Address, _size: u32) -> u32 {
    0
}

/// `SE_ERR_NOASSOC`: no program opens it. Nothing leaves the game, which only says that it could not open it.
extern "stdcall" fn shell_execute(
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
