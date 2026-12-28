//! What a user is allowed to do. There is one user, who can do everything inside the folder of the game.

use crate::api::error::{Error, TRUE, success};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("AdjustTokenPrivileges", 24, adjust as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("AllocateAndInitializeSid", 44, new_group as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _, _) -> _),
        export("CheckTokenMembership", 12, is_member as extern "stdcall" fn(_, _, _) -> _),
        export("EqualSid", 8, are_equal as extern "stdcall" fn(_, _) -> _),
        export("FreeSid", 4, free_group as extern "stdcall" fn(_) -> _),
        export("GetTokenInformation", 20, get_information as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("OpenThreadToken", 16, open_thread_token as extern "stdcall" fn(_, _, _, _) -> _),
        export("LookupPrivilegeValueA", 12, look_up as extern "stdcall" fn(_, _, _) -> _),
        export("LookupPrivilegeValueW", 12, look_up as extern "stdcall" fn(_, _, _) -> _),
        export("OpenProcessToken", 12, open_token as extern "stdcall" fn(_, _, _) -> _),
    ]
}

/// A handle that is of nothing else, and that may be closed.
const TOKEN: u32 = 0xFFFF_FFFA;

extern "stdcall" fn open_token(_process: u32, _access: u32, to: Address) -> i32 {
    success(to.write_u32(TOKEN).map_err(Error::from))
}

extern "stdcall" fn look_up(_computer: Address, _name: Address, to: Address) -> i32 {
    success(to.write_numbers(&[1, 0]).map_err(Error::from))
}

extern "stdcall" fn adjust(_token: u32, _all: i32, _new: Address, _size: u32, _old: Address, _needed: Address) -> i32 {
    TRUE
}

/// `SID`: its version, how many numbers it ends with, who gave it, and up to eight numbers.
extern "stdcall" fn new_group(
    authority: Address,
    count: u8,
    first: u32,
    second: u32,
    third: u32,
    fourth: u32,
    fifth: u32,
    sixth: u32,
    seventh: u32,
    eighth: u32,
    to: Address,
) -> i32 {
    let make = || {
        let numbers = [first, second, third, fourth, fifth, sixth, seventh, eighth];
        let numbers = numbers.get(..usize::from(count)).ok_or(Error::INVALID_PARAMETER)?;
        let mut group = vec![1, count, 0, 0, 0, 0, 0, 0];
        authority.read(group.get_mut(2..).unwrap_or_default())?;
        group.extend(numbers.iter().flat_map(|number| number.to_le_bytes()));
        let block = state::get().heaps().take(u32::from(count) * 4 + 8)?;
        Address(block).write(&group)?;
        Ok(to.write_u32(block)?)
    };
    success(make())
}

extern "stdcall" fn free_group(group: u32) -> u32 {
    state::get().heaps().give_back(group);
    0
}

fn read_group(group: Address) -> Option<Vec<u8>> {
    let [_, count, ..] = group.read_u32().ok()?.to_le_bytes();
    let mut bytes = vec![0; usize::from(count) * 4 + 8];
    group.read(&mut bytes).ok().map(|()| bytes)
}

extern "stdcall" fn are_equal(first: Address, second: Address) -> i32 {
    (read_group(first).is_some() && read_group(first) == read_group(second)).into()
}

/// The user is of every group.
extern "stdcall" fn is_member(_token: u32, _group: Address, to: Address) -> i32 {
    success(to.write_u32(1).map_err(Error::from))
}

/// No thread has another user than the one of the process.
extern "stdcall" fn open_thread_token(_thread: u32, _access: u32, _as_self: i32, _to: Address) -> i32 {
    success(Err(Error::NO_TOKEN))
}

/// The group of the administrators, the only one of the user: `S-1-5-32-544`.
const ADMINISTRATORS: [u8; 16] = [1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 32, 2, 0, 0];

/// The groups of the user: how many there are, and for each one its place, which is after them, and its flags.
extern "stdcall" fn get_information(_token: u32, what: u32, to: Address, size: u32, needed: Address) -> i32 {
    const GROUPS: u32 = 2;
    /// Always on.
    const ENABLED: u32 = 7;
    const FIELDS: u32 = 12;
    const NEEDED: u32 = FIELDS + 16;
    let give = || {
        if what != GROUPS {
            state::get().report.add_not_found(format!("advapi32.dll: GetTokenInformation, the kind {what}"));
            return Err(Error::INVALID_PARAMETER);
        }
        needed.write_u32(NEEDED)?;
        if size < NEEDED {
            return Err(Error::INSUFFICIENT_BUFFER);
        }
        let group = to.after(FIELDS)?;
        group.write(&ADMINISTRATORS)?;
        Ok(to.write_numbers(&[1, group.0, ENABLED])?)
    };
    success(give())
}
