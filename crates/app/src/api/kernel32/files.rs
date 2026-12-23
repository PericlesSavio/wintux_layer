//! Files and folders.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use wintux_core::path::{Drive, WindowsPath, may_be_short_name_of, short_name_starts_as};
use wintux_core::text;

use crate::api::error::{Error, success, value_or};
use crate::api::kernel32::{drives, search};
use crate::api::{Export, export};
use crate::file::{Details, Item, OpenFile};
use crate::folder::Place;
use crate::guest::Address;
use crate::state::{self, Object, Objects};

pub fn exports() -> Vec<Export> {
    vec![
        export("CloseHandle", 4, close_handle as extern "stdcall" fn(_) -> _),
        export("CreateDirectoryA", 8, create_directory as extern "stdcall" fn(_, _) -> _),
        export("CreateFileA", 28, create_file as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
        export("DeleteFileA", 4, delete_file as extern "stdcall" fn(_) -> _),
        export("GetFileAttributesA", 4, get_file_attributes as extern "stdcall" fn(_) -> _),
        export("SetFileAttributesA", 8, set_file_attributes as extern "stdcall" fn(_, _) -> _),
        export("GetFileSize", 8, get_file_size as extern "stdcall" fn(_, _) -> _),
        export("GetFileInformationByHandle", 8, get_file_information as extern "stdcall" fn(_, _) -> _),
        export("GetFileType", 4, get_file_type as extern "stdcall" fn(_) -> _),
        export("GetStdHandle", 4, get_std_handle as extern "stdcall" fn(_) -> _),
        export("SetStdHandle", 8, set_std_handle as extern "stdcall" fn(_, _) -> _),
        export("ReadFile", 20, read_file as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("SetFilePointer", 16, set_file_pointer as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetEndOfFile", 4, set_end_of_file as extern "stdcall" fn(_) -> _),
        export("FlushFileBuffers", 4, flush_file_buffers as extern "stdcall" fn(_) -> _),
        export("WriteFile", 20, write_file as extern "stdcall" fn(_, _, _, _, _) -> _),
    ]
}

pub const INVALID_HANDLE_VALUE: u32 = u32::MAX;
const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;
/// `INVALID_FILE_SIZE` and `INVALID_SET_FILE_POINTER`. Also a valid lower half of a large number, which is
/// why the functions that return it clear the last error when they succeed.
const INVALID_LOW: u32 = u32::MAX;

const GENERIC_ALL: u32 = 0x1000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;

const CREATE_NEW: u32 = 1;
const CREATE_ALWAYS: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const OPEN_ALWAYS: u32 = 4;
const TRUNCATE_EXISTING: u32 = 5;

const FILE_BEGIN: u32 = 0;
const FILE_CURRENT: u32 = 1;
const FILE_END: u32 = 2;

const ATTRIBUTE_READONLY: u32 = 0x01;
const ATTRIBUTE_DIRECTORY: u32 = 0x10;
const ATTRIBUTE_ARCHIVE: u32 = 0x20;

/// `MAX_PATH`, which counts the final zero.
pub const MAX_PATH: u32 = 260;
/// How much is copied at a time between the game and a file. A size chosen by the game never decides how much
/// memory we take, and this fits in the stack of the game.
const PIECE: u32 = 0x4000;

/// Reads the text of a path.
pub fn read_path_text(path: Address) -> Result<String, Error> {
    if path == Address(0) {
        return Err(Error::PATH_NOT_FOUND);
    }
    let bytes = path.read_text(MAX_PATH - 1)?.ok_or(Error::FILENAME_EXCED_RANGE)?;
    Ok(text::decode(&bytes))
}

pub fn read_path(path: Address) -> Result<WindowsPath, Error> {
    let text = read_path_text(path)?;
    Ok(WindowsPath::parse(&text, &state::get().current_folder())?)
}

pub fn locate(path: &WindowsPath) -> Result<Place, Error> {
    Ok(state::get().folder.locate(path)?)
}

/// The folder of Windows, as `GetWindowsDirectoryA` says.
pub const WINDOWS: &str = "WINDOWS";

/// Nothing can change on a CD-ROM.
fn check_writable(path: &WindowsPath) -> Result<(), Error> {
    if path.drive == Drive::Disc { Err(Error::WRITE_PROTECT) } else { Ok(()) }
}

pub fn locate_existing(path: &WindowsPath) -> Result<Item, Error> {
    match locate(path)? {
        Place::Exists(place) => Ok(place),
        Place::Absent(_) => Err(Error::FILE_NOT_FOUND),
        Place::NoFolder => Err(Error::PATH_NOT_FOUND),
    }
}

/// `C:\\WINDOWS`, where games keep their settings, is made in the folder of the game when one writes there first.
pub fn make_windows_folder(path: &WindowsPath) -> Result<(), Error> {
    let is_inside = path.drive == Drive::Game
        && path.parts.len() == 2
        && path.parts.first().is_some_and(|first| first.eq_ignore_ascii_case(WINDOWS));
    let folder = WindowsPath { drive: Drive::Game, parts: vec![WINDOWS.to_owned()] };
    if is_inside && let Place::Absent(Some(new)) = locate(&folder)? {
        fs::create_dir(new)?;
    }
    Ok(())
}

/// Sharing, security and flags are accepted and ignored: a single program uses these files.
extern "stdcall" fn create_file(
    path: Address,
    access: u32,
    _share: u32,
    _security: Address,
    disposition: u32,
    _flags: u32,
    _template: u32,
) -> u32 {
    value_or(INVALID_HANDLE_VALUE, open(path, access, disposition))
}

pub fn open(path: Address, access: u32, disposition: u32) -> Result<u32, Error> {
    let windows_path = read_path(path)?;
    let write = access & (GENERIC_WRITE | GENERIC_ALL) != 0;
    if write || !matches!(disposition, OPEN_EXISTING | OPEN_ALWAYS) {
        make_windows_folder(&windows_path)?;
    }
    let place = locate(&windows_path)?;
    if write || !matches!(disposition, OPEN_EXISTING | OPEN_ALWAYS) {
        check_writable(&windows_path)?;
    }
    let (item, exists) = match place {
        Place::Exists(item) if item.is_folder() => return Err(Error::ACCESS_DENIED),
        Place::Exists(item) => (item, true),
        // On a disc, this can only end in an error.
        Place::Absent(path) => (Item::Linux(path.unwrap_or_default()), false),
        Place::NoFolder => return Err(Error::PATH_NOT_FOUND),
    };
    match (disposition, exists) {
        (CREATE_NEW, true) => return Err(Error::FILE_EXISTS),
        (OPEN_EXISTING | TRUNCATE_EXISTING, false) => {
            if let Item::Linux(place) = &item {
                tell_if_copied_from_disc(&windows_path, place);
            }
            return Err(Error::FILE_NOT_FOUND);
        }
        (TRUNCATE_EXISTING, _) if !write => return Err(Error::INVALID_PARAMETER),
        (CREATE_NEW..=TRUNCATE_EXISTING, _) => {}
        _ => return Err(Error::INVALID_PARAMETER),
    }
    // The access is not part of creating: a game may create a file that it opens only to read.
    if !exists {
        check_writable(&windows_path)?;
    }
    if let Item::Linux(path) = &item {
        if !exists {
            File::create_new(path)?;
        } else if matches!(disposition, CREATE_ALWAYS | TRUNCATE_EXISTING) {
            File::create(path)?;
        }
    }
    // More than Windows gives to a file opened only to write, which no program should notice.
    let file = item.open(write)?;
    let handle = state::get().objects().add(Object::File(Arc::new(file))).ok_or(Error::NOT_ENOUGH_MEMORY)?;
    let replaced = exists && matches!(disposition, CREATE_ALWAYS | OPEN_ALWAYS);
    state::set_last_error(if replaced { Error::ALREADY_EXISTS.0 } else { 0 });
    Ok(handle)
}

/// Whether the user was told that the folder seems copied from the disc without the installer.
static TOLD_SHORT_NAMES: AtomicBool = AtomicBool::new(false);

/// A game that does not find a file may stop for good, as Age of Empires does while it starts a game. When the folder
/// has a file with a short name of the disc in place of the long name asked for, the folder was copied from the disc
/// without the installer, which gives the files their long names: the user is told, once.
fn tell_if_copied_from_disc(asked: &WindowsPath, place: &Path) {
    if TOLD_SHORT_NAMES.load(Ordering::Relaxed) {
        return;
    }
    let (Some(folder), Some(long)) = (place.parent(), place.file_name().and_then(|name| name.to_str())) else { return };
    let Ok(entries) = fs::read_dir(folder) else { return };
    let names = entries.filter_map(|entry| entry.ok()?.file_name().into_string().ok());
    // The one that starts as the long name, if there is one, is the likeliest.
    let likeliest = |name: &String| (!short_name_starts_as(name, long), name.clone());
    let Some(short) = names.filter(|name| may_be_short_name_of(name, long)).min_by_key(likeliest) else { return };
    TOLD_SHORT_NAMES.store(true, Ordering::Relaxed);
    eprintln!(
        "wintux: the game asks for '{asked}', and its folder has '{short}' instead: the folder seems copied from the \
         disc without the installer of the game, which gives the files their long names. Install the game from its disc."
    );
    state::get().report.add_not_found(format!("file: {asked}, with {short} beside it, copied from the disc"));
    crate::window::tell_copied_from_disc(&asked.to_string(), &short);
}

pub extern "stdcall" fn close_handle(handle: u32) -> i32 {
    success(close(handle))
}

pub fn close(handle: u32) -> Result<(), Error> {
    let object = state::get().objects().remove(handle);
    object.map(drop).ok_or(Error::INVALID_HANDLE)
}

extern "stdcall" fn get_std_handle(which: i32) -> u32 {
    match which {
        -10 => Objects::INPUT,
        -11 => Objects::OUTPUT,
        -12 => Objects::ERROR_OUTPUT,
        _ => value_or(INVALID_HANDLE_VALUE, Err(Error::INVALID_HANDLE)),
    }
}

/// Accepted and forgotten: the C library of the game calls it when it opens its console files, and keeps its own copy.
/// What the game writes there goes where `GetStdHandle` says.
extern "stdcall" fn set_std_handle(which: i32, _handle: u32) -> i32 {
    success(if (-12..=-10).contains(&which) { Ok(()) } else { Err(Error::INVALID_HANDLE) })
}

/// `BY_HANDLE_FILE_INFORMATION`: the attributes, three times, the drive, the size, the count of links and a number of
/// the file.
extern "stdcall" fn get_file_information(file: u32, to: Address) -> i32 {
    success(open_file(file).and_then(|open| {
        let (details, number) = open.details()?;
        let drive = if matches!(*open, OpenFile::Disc { .. }) { Drive::Disc } else { Drive::Game };
        let mut fields = vec![attributes(&details, drive)];
        for time in [details.created, details.accessed, details.modified] {
            let (low, high) = halves(time.map_or(0, search::file_time));
            fields.extend([low, high]);
        }
        let (size_low, size_high) = halves(details.size);
        let (number_low, number_high) = halves(number);
        fields.extend([drives::SERIAL, size_high, size_low, 1, number_high, number_low]);
        Ok(to.write_numbers(&fields)?)
    }))
}

extern "stdcall" fn get_file_type(file: u32) -> u32 {
    const UNKNOWN: u32 = 0;
    const DISK: u32 = 1;
    const CHARACTERS: u32 = 2;
    let object = state::get().objects().get(file);
    match object {
        Some(Object::File(_)) => DISK,
        Some(Object::Input | Object::Output | Object::ErrorOutput) => CHARACTERS,
        _ => value_or(UNKNOWN, Err(Error::INVALID_HANDLE)),
    }
}

/// Overlapped files do not exist yet, so the count of bytes is always needed.
extern "stdcall" fn read_file(file: u32, data: Address, size: u32, count: Address, _overlapped: Address) -> i32 {
    success(count.write_u32(0).map_err(Error::from).and_then(|()| {
        let (done, result) = read_into(file, data, size);
        count.write_u32(done)?;
        result
    }))
}

/// Reads up to `size` bytes. Returns how many were read, and whether something failed.
pub fn read_into(file: u32, data: Address, size: u32) -> (u32, Result<(), Error>) {
    let Some(object) = state::get().objects().get(file) else { return (0, Err(Error::INVALID_HANDLE)) };
    match object {
        Object::Input => copy_in(&mut io::stdin().lock(), data, size),
        Object::File(file) => copy_in(&mut &*file, data, size),
        _ => (0, Err(Error::INVALID_HANDLE)),
    }
}

extern "stdcall" fn write_file(file: u32, data: Address, size: u32, count: Address, _overlapped: Address) -> i32 {
    success(count.write_u32(0).map_err(Error::from).and_then(|()| {
        let object = state::get().objects().get(file).ok_or(Error::INVALID_HANDLE)?;
        let (done, result) = match object {
            Object::Output => copy_out(&mut io::stdout().lock(), data, size),
            Object::ErrorOutput => copy_out(&mut io::stderr().lock(), data, size),
            Object::File(file) => copy_out(&mut &*file, data, size),
            _ => (0, Err(Error::INVALID_HANDLE)),
        };
        count.write_u32(done)?;
        result
    }))
}

/// Copies from a file to the game until `size` bytes or the end of the file. Returns how many were copied, also
/// when something fails in the middle.
fn copy_in(file: &mut impl Read, data: Address, size: u32) -> (u32, Result<(), Error>) {
    let mut buffer = [0; PIECE as usize];
    let mut done = 0;
    while done < size {
        let piece = &mut buffer[..(size - done).min(PIECE) as usize];
        let count = match file.read(piece) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return (done, Err(error.into())),
        };
        if let Err(error) = data.after(done).and_then(|to| to.write(&piece[..count])) {
            return (done, Err(error.into()));
        }
        done += u32::try_from(count).expect("never more than a piece");
    }
    (done, Ok(()))
}

fn copy_out(file: &mut impl Write, data: Address, size: u32) -> (u32, Result<(), Error>) {
    let mut buffer = [0; PIECE as usize];
    let mut done = 0;
    while done < size {
        let count = (size - done).min(PIECE);
        let piece = &mut buffer[..count as usize];
        if let Err(error) = data.after(done).and_then(|from| from.read(piece)) {
            return (done, Err(error.into()));
        }
        if let Err(error) = file.write_all(piece) {
            return (done, Err(error.into()));
        }
        done += count;
    }
    // Windows does not buffer: the data is out when the function returns.
    (done, file.flush().map_err(Error::from))
}

/// The file ends where its position is, growing or shrinking. Files of the disc cannot change.
extern "stdcall" fn set_end_of_file(handle: u32) -> i32 {
    success(open_file(handle).and_then(|file| match &*file {
        OpenFile::Linux(linux) => Ok(linux.set_len((&*file).stream_position()?)?),
        OpenFile::Disc { .. } => Err(Error::ACCESS_DENIED),
    }))
}

/// What is written is out at once, so there is nothing left to write.
extern "stdcall" fn flush_file_buffers(handle: u32) -> i32 {
    success(open_file(handle).map(drop))
}

fn open_file(handle: u32) -> Result<Arc<OpenFile>, Error> {
    let object = state::get().objects().get(handle);
    match object {
        Some(Object::File(file)) => Ok(file),
        _ => Err(Error::INVALID_HANDLE),
    }
}

/// The lower and upper halves of a 64-bit size or position.
pub fn halves(value: u64) -> (u32, u32) {
    let [a, b, c, d, e, f, g, h] = value.to_le_bytes();
    (u32::from_le_bytes([a, b, c, d]), u32::from_le_bytes([e, f, g, h]))
}

extern "stdcall" fn get_file_size(file: u32, high: Address) -> u32 {
    value_or(INVALID_LOW, file_size(file, high))
}

fn file_size(file: u32, high: Address) -> Result<u32, Error> {
    let (low, upper) = halves(open_file(file)?.size()?);
    if high != Address(0) {
        high.write_u32(upper)?;
    }
    state::set_last_error(0);
    Ok(low)
}

pub extern "stdcall" fn set_file_pointer(file: u32, distance: i32, high: Address, method: u32) -> u32 {
    value_or(INVALID_LOW, move_position(file, distance, high, method))
}

pub fn move_position(file: u32, distance: i32, high: Address, method: u32) -> Result<u32, Error> {
    let file = open_file(file)?;
    let distance = if high == Address(0) {
        i64::from(distance)
    } else {
        let mut upper = [0; 4];
        high.read(&mut upper)?;
        (i64::from(i32::from_le_bytes(upper)) << 32) | i64::from(distance.cast_unsigned())
    };
    let start = match method {
        FILE_BEGIN => 0,
        FILE_CURRENT => (&*file).stream_position()?,
        FILE_END => file.size()?,
        _ => return Err(Error::INVALID_PARAMETER),
    };
    let position = start.checked_add_signed(distance).ok_or(Error::NEGATIVE_SEEK)?;
    let (low, upper) = halves(position);
    // Without a place for the upper half, the new position must fit in the lower one.
    if high == Address(0) && upper != 0 {
        return Err(Error::INVALID_PARAMETER);
    }
    (&*file).seek(SeekFrom::Start(position))?;
    if high != Address(0) {
        high.write_u32(upper)?;
    }
    state::set_last_error(0);
    Ok(low)
}

pub extern "stdcall" fn delete_file(path: Address) -> i32 {
    success(read_path(path).and_then(|path| {
        check_writable(&path)?;
        let Item::Linux(path) = locate_existing(&path)? else { return Err(Error::WRITE_PROTECT) };
        let metadata = fs::symlink_metadata(&path)?;
        // Linux deletes a read-only file; Windows does not.
        if metadata.is_dir() || metadata.permissions().readonly() {
            return Err(Error::ACCESS_DENIED);
        }
        Ok(fs::remove_file(path)?)
    }))
}

extern "stdcall" fn create_directory(path: Address, _security: Address) -> i32 {
    success(read_path(path).and_then(|path| match locate(&path)? {
        Place::Absent(place) => Ok(fs::create_dir(place.ok_or(Error::WRITE_PROTECT)?)?),
        Place::Exists(_) => Err(Error::ALREADY_EXISTS),
        Place::NoFolder => Err(Error::PATH_NOT_FOUND),
    }))
}

extern "stdcall" fn get_file_attributes(path: Address) -> u32 {
    value_or(
        INVALID_FILE_ATTRIBUTES,
        read_path(path).and_then(|path| Ok(attributes(&locate_existing(&path)?.details()?, path.drive))),
    )
}

/// Only read-only is kept, as the permission to write of the owner. Hidden, system and archive have nothing to do in
/// Linux, and folders are not read-only in Windows either.
extern "stdcall" fn set_file_attributes(path: Address, attributes: u32) -> i32 {
    let change = || {
        let path = read_path(path)?;
        check_writable(&path)?;
        let Item::Linux(place) = locate_existing(&path)? else { return Err(Error::WRITE_PROTECT) };
        let metadata = fs::metadata(&place)?;
        if metadata.is_dir() {
            return Ok(());
        }
        let mut permissions = metadata.permissions();
        let mode = std::os::unix::fs::PermissionsExt::mode(&permissions);
        let owner_writes = 0o200;
        let mode = if attributes & ATTRIBUTE_READONLY == 0 { mode | owner_writes } else { mode & !owner_writes };
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, mode);
        Ok(fs::set_permissions(place, permissions)?)
    };
    success(change())
}

/// Everything on a CD-ROM is read-only.
pub fn attributes(details: &Details, drive: Drive) -> u32 {
    let kind = if details.is_folder { ATTRIBUTE_DIRECTORY } else { ATTRIBUTE_ARCHIVE };
    if details.is_read_only || drive == Drive::Disc { kind | ATTRIBUTE_READONLY } else { kind }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address_of(data: &[u8]) -> Address {
        Address(u32::try_from(data.as_ptr().expose_provenance()).unwrap())
    }

    #[test]
    fn data_larger_than_a_piece_is_copied_whole() {
        let data: Vec<u8> = (0..50_000u32).map(|value| value.to_le_bytes()[0]).collect();
        let mut output = Vec::new();
        assert_eq!(copy_out(&mut output, address_of(&data), 50_000), (50_000, Ok(())));
        assert_eq!(output, data);
        let mut copy = vec![0u8; 50_000];
        let to = Address(u32::try_from(copy.as_mut_ptr().expose_provenance()).unwrap());
        assert_eq!(copy_in(&mut &*data, to, 60_000), (50_000, Ok(())));
        assert_eq!(copy, data);
    }

    #[test]
    fn halves_of_a_large_number_are_in_order() {
        assert_eq!(halves(0x1_2345_6789), (0x2345_6789, 1));
    }
}
