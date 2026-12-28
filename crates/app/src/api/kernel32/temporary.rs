//! Temporary files, in `C:\WINDOWS\TEMP` as in Windows 98: that folder is made in the folder of the game when a
//! program asks for it.

use std::fs::{self, File};
use std::sync::atomic::{AtomicU16, Ordering};

use wintux_core::path::{Drive, WindowsPath};
use wintux_core::text;

use super::files::{locate, read_path_text};
use crate::api::error::{Error, value_or};
use crate::api::{Export, export};
use crate::folder::Place;
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("GetTempFileNameA", 16, get_temp_file_name as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetTempPathA", 8, get_temp_path as extern "stdcall" fn(_, _) -> _),
    ]
}

const TEMPORARY: &[u8] = b"C:\\WINDOWS\\TEMP\\\0";
/// Longest prefix that is read, of which only three letters are used.
const MAX_PREFIX: u32 = 260;

fn make_folder() -> Result<(), Error> {
    for parts in [&["WINDOWS"][..], &["WINDOWS", "TEMP"]] {
        let folder = WindowsPath { drive: Drive::Game, parts: parts.iter().map(|&part| part.to_owned()).collect() };
        if let Place::Absent(Some(new)) = locate(&folder)? {
            fs::create_dir(new)?;
        }
    }
    Ok(())
}

/// Returns the size of the path without its zero, or the size needed with it.
pub extern "stdcall" fn get_temp_path(size: u32, to: Address) -> u32 {
    let needed = u32::try_from(TEMPORARY.len()).unwrap_or(u32::MAX);
    let answer = make_folder().and_then(|()| {
        if size < needed {
            return Ok(needed);
        }
        to.write(TEMPORARY)?;
        Ok(needed - 1)
    });
    value_or(0, answer)
}

/// The name of a file in a folder: three letters of a prefix, a number in hexadecimal and `.TMP`. With the number
/// zero, a number that no file has is chosen and the file is made, empty. Returns the number.
pub extern "stdcall" fn get_temp_file_name(folder: Address, prefix: Address, number: u32, to: Address) -> u32 {
    /// Where the numbers that are chosen start, as Windows does from the time.
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let make = || {
        let folder = read_path_text(folder)?;
        let prefix = prefix.read_text(MAX_PREFIX).ok().flatten().unwrap_or_default();
        let prefix: String = text::decode(&prefix).chars().take(3).collect();
        let name = |number: u32| {
            let separator = if folder.ends_with('\\') { "" } else { "\\" };
            format!("{folder}{separator}{prefix}{number:04X}.TMP")
        };
        let write = |number: u32| {
            let mut bytes = text::encode(&name(number)).ok_or(Error::INVALID_PARAMETER)?;
            bytes.push(0);
            to.write(&bytes)?;
            Ok(number)
        };
        if number != 0 {
            return write(number & 0xFFFF);
        }
        for _ in 0..0xFFFF {
            let chosen = u32::from(NEXT.fetch_add(1, Ordering::Relaxed)) + 1;
            let path = WindowsPath::parse(&name(chosen), &state::get().current_folder())?;
            match locate(&path)? {
                Place::Absent(Some(new)) => {
                    File::create_new(new)?;
                    return write(chosen);
                }
                Place::Exists(_) => {}
                Place::Absent(None) | Place::NoFolder => return Err(Error::DIRECTORY),
            }
        }
        Err(Error::FILE_EXISTS)
    };
    value_or(0, make())
}
