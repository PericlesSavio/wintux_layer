//! The drives: the folder of the game, as a hard disk, and its disc, as a CD-ROM.

use wintux_core::known;
use wintux_core::path::Drive;
use wintux_core::text;

use super::files;
use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export, version};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("GetDiskFreeSpaceA", 20, get_disk_free_space as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("DeviceIoControl", 32, device_io_control as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
        export("GetDriveTypeA", 4, get_drive_type as extern "stdcall" fn(_) -> _),
        export("GetLogicalDriveStringsA", 8, get_logical_drive_strings as extern "stdcall" fn(_, _) -> _),
        export("GetLogicalDrives", 0, get_logical_drives as extern "stdcall" fn() -> _),
        export("SetVolumeLabelA", 8, set_volume_label as extern "stdcall" fn(_, _) -> _),
        export("GetDiskFreeSpaceExA", 16, get_free_space as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetVolumeInformationA", 32, get_volume_information as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
    ]
}

/// The drives are folders and images, whose names are not for the game to change.
extern "stdcall" fn set_volume_label(_root: Address, _label: Address) -> i32 {
    success(Err(Error::ACCESS_DENIED))
}

/// The drives that exist, in alphabetical order.
fn drives() -> impl Iterator<Item = Drive> {
    std::iter::once(Drive::Game).chain(state::get().folder.disc().is_some().then_some(Drive::Disc))
}

/// The drive that a path such as `C:\` starts with. Null means the current one.
fn drive_of(root: Address) -> Option<Drive> {
    let current = || state::get().current_folder().drive;
    if root == Address(0) {
        return Some(current());
    }
    let mut start = [0; 2];
    root.read(&mut start).ok()?;
    let drive = match start {
        [letter, b':'] => Drive::from_letter(letter.into())?,
        [b'\\', _] => current(),
        _ => return None,
    };
    drives().find(|&other| other == drive)
}

/// One bit for each letter.
extern "stdcall" fn get_logical_drives() -> u32 {
    drives().map(|drive| 1 << (u32::from(drive.letter()) - u32::from('A'))).sum()
}

/// Returns the size of the list or, when it does not fit, the size needed with the final zero.
pub extern "stdcall" fn get_logical_drive_strings(size: u32, to: Address) -> u32 {
    let mut list: Vec<u8> = drives().flat_map(|drive| format!("{}:\\\0", drive.letter()).into_bytes()).collect();
    list.push(0);
    let needed = u32::try_from(list.len()).unwrap_or(u32::MAX);
    if size < needed {
        return needed;
    }
    value_or(0, to.write(&list).map(|()| needed - 1).map_err(Error::from))
}

pub extern "stdcall" fn get_drive_type(root: Address) -> u32 {
    const NO_ROOT: u32 = 1;
    const FIXED: u32 = 3;
    const CD_ROM: u32 = 5;
    match drive_of(root) {
        Some(Drive::Game) => FIXED,
        Some(Drive::Disc) => CD_ROM,
        None => NO_ROOT,
    }
}

/// The hard disk has one gigabyte free of almost two, which every program of the time can count. A disc is full.
pub extern "stdcall" fn get_disk_free_space(
    root: Address,
    sectors_by_cluster: Address,
    bytes_by_sector: Address,
    free_clusters: Address,
    clusters: Address,
) -> i32 {
    let numbers = match drive_of(root) {
        Some(Drive::Game) => [64, 512, 32_768, 65_000],
        Some(Drive::Disc) => [1, 2048, 0, 330_000],
        None => return success(Err(Error::PATH_NOT_FOUND)),
    };
    let places = [sectors_by_cluster, bytes_by_sector, free_clusters, clusters];
    success(write_wanted(places.into_iter().zip(numbers)))
}

/// Writes each number whose place is not null.
fn write_wanted(numbers: impl Iterator<Item = (Address, u32)>) -> Result<(), Error> {
    for (to, number) in numbers.filter(|(to, _)| *to != Address(0)) {
        to.write_u32(number)?;
    }
    Ok(())
}

/// The serial number of every drive.
pub const SERIAL: u32 = 0x1998_0331;

/// The hard disk has no name. The one of a disc is in its image; a folder has the one that its game expects, if known.
pub extern "stdcall" fn get_volume_information(
    root: Address,
    name: Address,
    name_size: u32,
    serial: Address,
    longest_name: Address,
    flags: Address,
    system: Address,
    system_size: u32,
) -> i32 {
    /// Names keep their case.
    const CASE_IS_PRESERVED: u32 = 2;
    success(drive_of(root).ok_or(Error::PATH_NOT_FOUND).and_then(|drive| {
        let disc = state::get().folder.disc().filter(|_| drive == Drive::Disc);
        let volume = disc.as_deref().and_then(|disc| {
            disc.name().or_else(|| {
                let known = version::product_name().as_deref().and_then(known::disc_name);
                if let Some(name) = known {
                    state::get()
                        .report
                        .add_debug(format!("fix: the disc, a folder, is named {name}, as the game expects"));
                }
                known
            })
        });
        if name != Address(0) && disc.is_some() && volume.is_none() {
            state::get().report.add_not_found("the name of the disc".to_owned());
        }
        write_wanted([(serial, SERIAL), (longest_name, 255), (flags, CASE_IS_PRESERVED)].into_iter())?;
        let (mut volume, _) = text::encode_known(volume.unwrap_or_default());
        volume.push(0);
        let system_name: &[u8] = if drive == Drive::Disc { b"CDFS\0" } else { b"FAT32\0" };
        for (to, size, text) in [(name, name_size, &volume[..]), (system, system_size, system_name)] {
            if to != Address(0) {
                if (size as usize) < text.len() {
                    return Err(Error::MORE_DATA);
                }
                to.write(text)?;
            }
        }
        Ok(())
    }))
}

/// The language of each device, which is not spoken: programs ask the drive of discs by other ways too.
extern "stdcall" fn device_io_control(
    _device: u32,
    code: u32,
    _from: Address,
    _from_size: u32,
    _to: Address,
    _to_size: u32,
    _count: Address,
    _overlapped: u32,
) -> i32 {
    state::get().report.add_not_found(format!("kernel32.dll: DeviceIoControl {code:#x}"));
    success(Err(Error::NOT_SUPPORTED))
}

/// Sizes of 64 bits, which programs that ask this way can count: 64 gigabytes free of 128.
pub extern "stdcall" fn get_free_space(folder: Address, available: Address, total: Address, free: Address) -> i32 {
    const GIGABYTES_BY_4: u32 = 16;
    if folder != Address(0) && files::get_file_attributes(folder) == files::INVALID_FILE_ATTRIBUTES {
        return success(Err(Error::PATH_NOT_FOUND));
    }
    let sizes = [(available, GIGABYTES_BY_4), (total, GIGABYTES_BY_4 * 2), (free, GIGABYTES_BY_4)];
    let write = || {
        for (to, high) in sizes.into_iter().filter(|(to, _)| *to != Address(0)) {
            to.write_numbers(&[0, high])?;
        }
        Ok(())
    };
    success(write())
}
