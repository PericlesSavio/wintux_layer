//! Searching for files.

use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use wintux_core::path::{Drive, WindowsPath};
use wintux_core::{pattern, text};

use super::files::{INVALID_HANDLE_VALUE, MAX_PATH, attributes, halves, locate, read_path_text};
use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::file::Details;
use crate::folder::Place;
use crate::guest::Address;
use crate::state::{self, FIND_DATA_SIZE, Object, Search};

pub fn exports() -> Vec<Export> {
    vec![
        export("FindClose", 4, find_close as extern "stdcall" fn(_) -> _),
        export("FindFirstFileA", 8, find_first_file as extern "stdcall" fn(_, _) -> _),
        export("FindNextFileA", 8, find_next_file as extern "stdcall" fn(_, _) -> _),
    ]
}

pub extern "stdcall" fn find_first_file(path: Address, data: Address) -> u32 {
    value_or(INVALID_HANDLE_VALUE, start(path, data))
}

fn start(path: Address, data: Address) -> Result<u32, Error> {
    let text = read_path_text(path)?;
    let (folder, pattern) = WindowsPath::parse_search(&text, &state::get().current_folder())?;
    let mut found = find(&folder, pattern)?;
    data.write(&found.next().ok_or(Error::FILE_NOT_FOUND)?)?;
    let object = Object::Search(Arc::new(Mutex::new(found)));
    state::get().objects().add(object).ok_or(Error::NOT_ENOUGH_MEMORY)
}

/// Lists the files in alphabetical order, as Windows does on its own disks.
fn find(folder: &WindowsPath, pattern: &str) -> Result<Search, Error> {
    let Place::Exists(place) = locate(folder)? else { return Err(Error::PATH_NOT_FOUND) };
    if !place.is_folder() {
        return Err(Error::PATH_NOT_FOUND);
    }
    let mut found = Vec::new();
    // The root of a drive does not have these two.
    if !folder.parts.is_empty() {
        for name in [".", ".."] {
            if pattern::matches(pattern, name) {
                found.extend(describe(name, &place.details()?, folder.drive));
            }
        }
    }
    let mut files = Vec::new();
    for (name, item) in place.list()? {
        if pattern::matches(pattern, &name) {
            files.push((name.to_uppercase(), name, item));
        }
    }
    files.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    for (_, name, item) in files {
        match item.details() {
            Ok(details) => found.extend(describe(&name, &details, folder.drive)),
            // Deleted meanwhile, or a link to nowhere.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(found.into_iter())
}

/// Builds a `WIN32_FIND_DATAA`. `None` when the name does not fit or has characters unknown to the game.
fn describe(name: &str, details: &Details, drive: Drive) -> Option<[u8; FIND_DATA_SIZE]> {
    const NAME: usize = 44;
    let name = text::encode(name).filter(|name| name.len() < MAX_PATH as usize)?;
    let size = if details.is_folder { 0 } else { details.size };
    let (size_low, size_high) = halves(size);
    let mut fields = vec![attributes(details, drive)];
    for time in [details.created, details.accessed, details.modified] {
        let (low, high) = halves(time.map_or(0, file_time));
        fields.extend([low, high]);
    }
    fields.extend([size_high, size_low]);
    let mut data = [0; FIND_DATA_SIZE];
    for (place, field) in data.as_chunks_mut::<4>().0.iter_mut().zip(fields) {
        place.copy_from_slice(&field.to_le_bytes());
    }
    data[NAME..NAME + name.len()].copy_from_slice(&name);
    Some(data)
}

const SECONDS_FROM_1601_TO_1970: u64 = 11_644_473_600;

/// The opposite of `file_time`. `None` before 1970.
pub fn system_time(time: u64) -> Option<SystemTime> {
    let since_1970 = time.checked_sub(SECONDS_FROM_1601_TO_1970 * 10_000_000)?;
    let nanoseconds = u32::try_from(since_1970 % 10_000_000 * 100).ok()?;
    UNIX_EPOCH.checked_add(Duration::new(since_1970 / 10_000_000, nanoseconds))
}

/// Time as Windows counts it: units of 100 nanoseconds since 1601.
pub fn file_time(time: SystemTime) -> u64 {
    let since_1970 = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    (since_1970.as_secs().saturating_add(SECONDS_FROM_1601_TO_1970))
        .saturating_mul(10_000_000)
        .saturating_add(u64::from(since_1970.subsec_nanos() / 100))
}

pub extern "stdcall" fn find_next_file(handle: u32, data: Address) -> i32 {
    let object = state::get().objects().get(handle);
    success(match object {
        Some(Object::Search(search)) => {
            let next = search.lock().unwrap_or_else(PoisonError::into_inner).next();
            next.ok_or(Error::NO_MORE_FILES).and_then(|found| Ok(data.write(&found)?))
        }
        _ => Err(Error::INVALID_HANDLE),
    })
}

extern "stdcall" fn find_close(handle: u32) -> i32 {
    let mut objects = state::get().objects();
    success(match objects.get(handle) {
        Some(Object::Search(_)) => {
            objects.remove(handle);
            Ok(())
        }
        _ => Err(Error::INVALID_HANDLE),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_counts_from_1601() {
        // Microsoft's own constant for 1970, in "Converting a time_t value to a FILETIME".
        assert_eq!(file_time(UNIX_EPOCH), 116_444_736_000_000_000);
        let later = UNIX_EPOCH + Duration::from_nanos(1_000_000_300);
        assert_eq!(file_time(later), 116_444_736_010_000_003);
        assert_eq!(system_time(116_444_736_010_000_003), Some(later));
        assert_eq!(system_time(0), None);
    }
}
