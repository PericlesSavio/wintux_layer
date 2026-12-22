//! What the objects of DirectDraw and DirectSound have in common.

use crate::api::Interface;
use crate::guest::{Address, BadAddress};
use crate::memory;
use crate::modules::LoadError;
use crate::state;

/// What the functions return: zero, or the reason of a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure(pub u32);

impl Failure {
    pub const UNSUPPORTED: Self = Self(0x8000_4001);
    pub const NO_INTERFACE: Self = Self(0x8000_4002);
    pub const OUT_OF_MEMORY: Self = Self(0x8007_000E);
    pub const INVALID_PARAMETERS: Self = Self(0x8007_0057);
}

impl From<BadAddress> for Failure {
    fn from(_: BadAddress) -> Self {
        Self::INVALID_PARAMETERS
    }
}

impl From<memory::Error> for Failure {
    fn from(_: memory::Error) -> Self {
        Self::OUT_OF_MEMORY
    }
}

impl From<LoadError> for Failure {
    fn from(_: LoadError) -> Self {
        Self::OUT_OF_MEMORY
    }
}

pub fn code(result: Result<(), Failure>) -> u32 {
    result.map_or_else(|Failure(code)| code, |()| 0)
}

/// Remembers for the report something that the game asked and we do not have.
pub fn unsupported(what: &str) -> Failure {
    state::get().report.add_not_found(what.to_owned());
    Failure::UNSUPPORTED
}

/// What the game has of an object: the address of a word that points to the table of functions.
pub fn new_object(interface: &Interface) -> Result<u32, Failure> {
    let table = state::get().modules().table(interface)?;
    let object = state::get().heaps().take(4)?;
    Address(object).write_u32(table)?;
    Ok(object)
}

pub fn free(memory: u32) {
    state::get().heaps().give_back(memory);
}

/// Counts one more user, or one less, and returns how many are left. Zero when there is no such object.
pub fn count(users: Option<&mut u32>, one_more: bool) -> u32 {
    users.map_or(0, |users| {
        *users = if one_more { *users + 1 } else { *users - 1 };
        *users
    })
}

/// For objects without other versions.
pub extern "stdcall" fn query_interface(_object: u32, id: Address, to: Address) -> u32 {
    let mut bytes = [0; 16];
    if id.read(&mut bytes).is_ok() {
        refuse_interface(&bytes);
    }
    code(to.write_u32(0).map_err(Failure::from).and(Err(Failure::NO_INTERFACE)))
}

/// Remembers for the report an interface that we do not have.
pub fn refuse_interface(id: &[u8; 16]) -> Failure {
    let name: String = id.iter().map(|byte| format!("{byte:02x}")).collect();
    unsupported(&format!("interface {name}"));
    Failure::NO_INTERFACE
}
