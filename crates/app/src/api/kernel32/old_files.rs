//! The functions of files of Windows 3.1, which still exist: their handles are the ones of `CreateFileA`.

use super::files::{
    close_handle, delete_file, open, read_into, read_path_text, set_end_of_file, set_file_pointer, write_from,
};
use crate::api::error::{Error, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("_lcreat", 8, create_old as extern "stdcall" fn(_, _) -> _),
        export("OpenFile", 12, open_file as extern "stdcall" fn(_, _, _) -> _),
        export("_hread", 12, read as extern "stdcall" fn(_, _, _) -> _),
        export("_lclose", 4, close as extern "stdcall" fn(_) -> _),
        export("_llseek", 12, seek as extern "stdcall" fn(_, _, _) -> _),
        export("_lopen", 8, open_old as extern "stdcall" fn(_, _) -> _),
        export("_hwrite", 12, write as extern "stdcall" fn(_, _, _) -> _),
        export("_lwrite", 12, write as extern "stdcall" fn(_, _, _) -> _),
        export("_lread", 12, read as extern "stdcall" fn(_, _, _) -> _),
    ]
}

/// What the old functions return when they fail.
const HFILE_ERROR: u32 = u32::MAX;

const OPEN_EXISTING: u32 = 3;

/// To read, to write or both, from the lowest bits.
const fn access_of(style: u32) -> u32 {
    const OF_WRITE: u32 = 0x1;
    const OF_READWRITE: u32 = 0x2;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    match style & 3 {
        OF_WRITE => GENERIC_WRITE,
        OF_READWRITE => GENERIC_READ | GENERIC_WRITE,
        _ => GENERIC_READ,
    }
}

/// Opens a file that exists.
extern "stdcall" fn open_old(path: Address, style: u32) -> u32 {
    value_or(HFILE_ERROR, open(path, access_of(style), OPEN_EXISTING))
}

/// Opens, makes, deletes or looks for a file, and writes in `OFSTRUCT` its full path or why it failed.
extern "stdcall" fn open_file(path: Address, details: Address, style: u32) -> u32 {
    const OF_DELETE: u32 = 0x200;
    const OF_CREATE: u32 = 0x1000;
    const OF_EXIST: u32 = 0x4000;
    const CREATE_ALWAYS: u32 = 2;
    const SIZE: u8 = 136;
    let done = || {
        if style & OF_DELETE != 0 {
            return if delete_file(path) == 0 { Err(Error(state::last_error())) } else { Ok(1) };
        }
        let access = access_of(style);
        let disposition = if style & OF_CREATE == 0 { OPEN_EXISTING } else { CREATE_ALWAYS };
        let handle = open(path, access, disposition)?;
        // Only looking: the file is closed again, and the answer is not a handle.
        if style & OF_EXIST != 0 {
            close_handle(handle);
            return Ok(1);
        }
        Ok(handle)
    };
    let result = done();
    // Size, a fixed disk, the error, two reserved numbers and the path.
    let error = result.as_ref().err().map_or(0, |error| u16::try_from(error.0).unwrap_or(u16::MAX));
    let mut bytes = vec![SIZE, 1];
    bytes.extend(error.to_le_bytes());
    bytes.extend([0; 4]);
    let mut name = text_bytes(&read_path_text(path).unwrap_or_default());
    name.resize(128, 0);
    name[127] = 0;
    bytes.extend(name);
    let _ = details.write(&bytes);
    match result {
        Ok(handle) => handle,
        Err(error) => {
            state::set_last_error(error.0);
            HFILE_ERROR
        }
    }
}

fn text_bytes(text: &str) -> Vec<u8> {
    wintux_core::text::encode(text).unwrap_or_default()
}

/// Returns how many bytes were written. None at all cuts the file where it is.
extern "stdcall" fn write(file: u32, from: Address, size: u32) -> u32 {
    if size == 0 {
        return if set_end_of_file(file) == 0 { HFILE_ERROR } else { 0 };
    }
    let (done, result) = write_from(file, from, size);
    value_or(HFILE_ERROR, result.map(|()| done))
}

/// Returns how many bytes were read.
extern "stdcall" fn read(file: u32, to: Address, size: u32) -> u32 {
    match read_into(file, to, size) {
        (done, Ok(())) => done,
        (_, Err(error)) => {
            state::set_last_error(error.0);
            HFILE_ERROR
        }
    }
}

extern "stdcall" fn seek(file: u32, distance: i32, origin: u32) -> u32 {
    set_file_pointer(file, distance, Address(0), origin)
}

extern "stdcall" fn close(file: u32) -> u32 {
    if close_handle(file) == 0 { HFILE_ERROR } else { 0 }
}

/// Makes a file, or empties the one that is there. Its attributes have no use here.
extern "stdcall" fn create_old(path: Address, _attributes: u32) -> u32 {
    const CREATE_ALWAYS: u32 = 2;
    const OF_READWRITE: u32 = 0x2;
    value_or(HFILE_ERROR, open(path, access_of(OF_READWRITE), CREATE_ALWAYS))
}
