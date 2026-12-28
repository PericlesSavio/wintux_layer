//! The error codes of Windows.

use std::io;

use wintux_core::path;

use crate::guest::BadAddress;
use crate::memory;
use crate::state;

/// A code for `GetLastError`. Values from Microsoft's `winerror.h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error(pub u32);

impl Error {
    pub const FILE_NOT_FOUND: Self = Self(2);
    /// `CRYPT_E_NO_MATCH`.
    pub const NO_SIGNATURE: Self = Self(0x8009_2009);
    pub const NO_TOKEN: Self = Self(1008);
    pub const PATH_NOT_FOUND: Self = Self(3);
    pub const ACCESS_DENIED: Self = Self(5);
    pub const INVALID_HANDLE: Self = Self(6);
    pub const NOT_ENOUGH_MEMORY: Self = Self(8);
    pub const WRITE_PROTECT: Self = Self(19);
    pub const SHARING_VIOLATION: Self = Self(32);
    pub const NO_MORE_FILES: Self = Self(18);
    pub const GEN_FAILURE: Self = Self(31);
    pub const BAD_LENGTH: Self = Self(24);
    pub const NOT_SUPPORTED: Self = Self(50);
    pub const FILE_EXISTS: Self = Self(80);
    pub const NO_WORK_DONE: Self = Self(235);
    pub const MESSAGE_NOT_FOUND: Self = Self(317);
    pub const RESOURCE_DATA_NOT_FOUND: Self = Self(1812);
    pub const NO_ASSOCIATION: Self = Self(1155);
    pub const INVALID_PARAMETER: Self = Self(87);
    pub const DISK_FULL: Self = Self(112);
    pub const BUFFER_OVERFLOW: Self = Self(111);
    pub const CALL_NOT_IMPLEMENTED: Self = Self(120);
    pub const INSUFFICIENT_BUFFER: Self = Self(122);
    pub const INVALID_NAME: Self = Self(123);
    pub const MOD_NOT_FOUND: Self = Self(126);
    pub const PROC_NOT_FOUND: Self = Self(127);
    pub const NEGATIVE_SEEK: Self = Self(131);
    pub const ALREADY_EXISTS: Self = Self(183);
    pub const NOT_OWNER: Self = Self(288);
    pub const MORE_DATA: Self = Self(234);
    pub const BAD_EXE_FORMAT: Self = Self(193);
    pub const CLASS_DOES_NOT_EXIST: Self = Self(1411);
    pub const RESOURCE_NAME_NOT_FOUND: Self = Self(1814);
    pub const FILENAME_EXCED_RANGE: Self = Self(206);
    pub const INVALID_FLAGS: Self = Self(1004);
    pub const DIRECTORY: Self = Self(267);
    pub const ENVVAR_NOT_FOUND: Self = Self(203);
    pub const INVALID_ADDRESS: Self = Self(487);
    pub const NOACCESS: Self = Self(998);
    pub const DLL_INIT_FAILED: Self = Self(1114);
    pub const INVALID_WINDOW_HANDLE: Self = Self(1400);
    pub const CANNOT_FIND_WND_CLASS: Self = Self(1407);
    pub const CONTROL_ID_NOT_FOUND: Self = Self(1421);
    pub const CLASS_ALREADY_EXISTS: Self = Self(1410);
    pub const NO_MORE_ITEMS: Self = Self(259);
    pub const TOO_MANY_POSTS: Self = Self(298);
    pub const INVALID_INDEX: Self = Self(1413);
}

impl From<BadAddress> for Error {
    fn from(_: BadAddress) -> Self {
        Self::NOACCESS
    }
}

impl From<path::Error> for Error {
    fn from(error: path::Error) -> Self {
        match error {
            path::Error::Empty | path::Error::NoSuchDrive => Self::PATH_NOT_FOUND,
            path::Error::InvalidCharacter => Self::INVALID_NAME,
        }
    }
}

impl From<memory::Error> for Error {
    fn from(error: memory::Error) -> Self {
        match error {
            memory::Error::InvalidAddress => Self::INVALID_ADDRESS,
            memory::Error::NoMemory => Self::NOT_ENOUGH_MEMORY,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => Self::FILE_NOT_FOUND,
            io::ErrorKind::AlreadyExists => Self::FILE_EXISTS,
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::DISK_FULL,
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem | io::ErrorKind::IsADirectory => {
                Self::ACCESS_DENIED
            }
            // Linux's answer to writing on a file that was opened only to read, and the opposite.
            _ if error.raw_os_error() == Some(EBADF) => Self::ACCESS_DENIED,
            _ => Self::GEN_FAILURE,
        }
    }
}

const EBADF: i32 = 9;

/// Turns a result into what the function returns, leaving the reason of a failure for `GetLastError`.
pub fn value_or<T>(failure: T, result: Result<T, Error>) -> T {
    result.unwrap_or_else(|Error(code)| {
        state::set_last_error(code);
        failure
    })
}

pub fn success(result: Result<(), Error>) -> i32 {
    value_or(FALSE, result.map(|()| TRUE))
}

pub const FALSE: i32 = 0;
pub const TRUE: i32 = 1;
