//! `version.dll`: the version that programs carry inside.

use wintux_core::pe::Program;
use wintux_core::resources;
use wintux_core::text;

use super::kernel32::{locate_existing, read_path};
use crate::api::error::{Error, FALSE, success, value_or};
use crate::api::wide::narrow;
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("GetFileVersionInfoW", 16, get_wide_info as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetFileVersionInfoSizeW", 8, get_wide_info_size as extern "stdcall" fn(_, _) -> _),
        export("VerQueryValueW", 16, ver_query_wide_value as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetFileVersionInfoA", 16, get_file_version_info as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetFileVersionInfoSizeA", 8, get_file_version_info_size as extern "stdcall" fn(_, _) -> _),
        export("VerQueryValueA", 16, ver_query_value as extern "stdcall" fn(_, _, _, _) -> _),
    ]
}

/// Reads the whole resource with the version of a file.
fn read_version(path: Address) -> Result<Vec<u8>, Error> {
    version_of(&locate_existing(&read_path(path)?)?.read()?)
}

/// The name of the product of the program of the game, from its version, if it has one.
pub fn product_name() -> Option<String> {
    let file = std::fs::read(&state::get().program.file).ok()?;
    resources::version_text(&version_of(&file).ok()?, "ProductName")
}

/// The resource with the version, from the contents of a program.
fn version_of(file: &[u8]) -> Result<Vec<u8>, Error> {
    const ONLY_ONE: u32 = 1;
    let program = Program::read(file).map_err(|_| Error::BAD_EXE_FORMAT)?;
    let image = program.image().map_err(|_| Error::BAD_EXE_FORMAT)?;
    let read = |rva| wintux_core::bytes::u32_at(&image, rva).ok();
    let found = (program.resources != 0)
        .then(|| resources::find(program.resources, resources::VERSION, ONLY_ONE, read))
        .flatten()
        .ok_or(Error::RESOURCE_NAME_NOT_FOUND)?;
    let version = image.get(found.start as usize..found.end as usize).ok_or(Error::BAD_EXE_FORMAT)?;
    Ok(version.to_vec())
}

pub extern "stdcall" fn get_file_version_info_size(path: Address, unused: Address) -> u32 {
    value_or(
        0,
        read_version(path).and_then(|version| {
            if unused != Address(0) {
                unused.write_u32(0)?;
            }
            u32::try_from(version.len()).map_err(|_| Error::BAD_EXE_FORMAT)
        }),
    )
}

/// Copies as much as fits.
pub extern "stdcall" fn get_file_version_info(path: Address, _unused: u32, size: u32, to: Address) -> i32 {
    success(read_version(path).and_then(|version| Ok(to.write(&version[..version.len().min(size as usize)])?)))
}

/// Gives the address of a part of the version. Only the numbers, known by `\`, are supported.
pub extern "stdcall" fn ver_query_value(version: Address, part: Address, to: Address, size: Address) -> i32 {
    const LIMIT: u32 = 256;
    /// After the header and the name of the block, `VS_VERSION_INFO`.
    const NUMBERS: u32 = 40;
    const SIGNATURE: u32 = 0xFEEF_04BD;
    const SIZE: u32 = 52;
    let name = part.read_text(LIMIT).ok().flatten().map(|name| text::decode(&name)).unwrap_or_default();
    if name != "\\" {
        state::get().report.add_not_found(format!("version: {name}"));
        return FALSE;
    }
    success(version.after(NUMBERS).map_err(Error::from).and_then(|numbers| {
        if numbers.read_u32()? != SIGNATURE {
            return Err(Error::INVALID_PARAMETER);
        }
        to.write_u32(numbers.0)?;
        Ok(size.write_u32(SIZE)?)
    }))
}

extern "stdcall" fn get_wide_info_size(path: Address, unused: Address) -> u32 {
    get_file_version_info_size(narrow(path).at(), unused)
}

extern "stdcall" fn get_wide_info(path: Address, unused: u32, size: u32, to: Address) -> i32 {
    get_file_version_info(narrow(path).at(), unused, size, to)
}

extern "stdcall" fn ver_query_wide_value(version: Address, part: Address, to: Address, size: Address) -> i32 {
    ver_query_value(version, narrow(part).at(), to, size)
}
