//! The registry for texts of 16 bits. The texts are kept in the code page, as the other functions give them.

use wintux_core::registry;

use super::{
    MAX_DATA, code, create_key, get_user_name as get_name, keep, open_key, path_of, query_value, read_name, set_value,
};
use crate::api::error::Error;
use crate::api::wide::{address_of, give, narrow, narrow_part, widen};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("GetUserNameW", 8, get_user_name as extern "stdcall" fn(_, _) -> _),
        export("RegCreateKeyExW", 36, create as extern "stdcall" fn(_, _, _, _, _, _, _, _, _) -> _),
        export("RegDeleteValueW", 8, delete_value as extern "stdcall" fn(_, _) -> _),
        export("RegSetValueExW", 24, set as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("RegDeleteKeyW", 8, delete_key as extern "stdcall" fn(_, _) -> _),
        export("RegEnumKeyExW", 32, enumerate_keys as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
        export("RegEnumValueW", 32, enumerate_values as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
        export("RegQueryInfoKeyW", 48, query_key as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _, _, _) -> _),
        export("RegOpenKeyExW", 20, open as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("RegQueryValueExW", 24, query as extern "stdcall" fn(_, _, _, _, _, _) -> _),
    ]
}

/// `REG_SZ`, `REG_EXPAND_SZ` and `REG_MULTI_SZ`.
const fn is_text(kind: u32) -> bool {
    matches!(kind, 1 | 2 | 7)
}

extern "stdcall" fn open(parent: u32, name: Address, options: u32, access: u32, to: Address) -> u32 {
    open_key(parent, narrow(name).at(), options, access, to)
}

extern "stdcall" fn query(key: u32, name: Address, reserved: u32, kind: Address, data: Address, size: Address) -> u32 {
    let name = narrow(name);
    // The kind and the size.
    let found = [0_u8; 8];
    let kind_at = address_of(&found);
    let Ok(size_at) = kind_at.after(4) else { return Error::NOACCESS.0 };
    let ask = |to| query_value(key, name.at(), reserved, kind_at, to, size_at);
    let error = ask(Address(0));
    if error != 0 {
        return error;
    }
    let give = || {
        let kind_found = kind_at.read_u32()?;
        let mut value = vec![0; size_at.read_u32()?.min(MAX_DATA) as usize];
        let place = address_of(&value);
        ask(place);
        let mut read = value.clone();
        place.read(&mut read)?;
        value = read;
        let value = if is_text(kind_found) { widen(&value) } else { value };
        if kind != Address(0) {
            kind.write_u32(kind_found)?;
        }
        if size == Address(0) {
            return if data == Address(0) { Ok(()) } else { Err(Error::INVALID_PARAMETER) };
        }
        let available = size.read_u32()?;
        size.write_u32(u32::try_from(value.len()).unwrap_or(u32::MAX))?;
        if data == Address(0) {
            return Ok(());
        }
        if (available as usize) < value.len() {
            return Err(Error::MORE_DATA);
        }
        Ok(data.write(&value)?)
    };
    give().err().map_or(0, |error| error.0)
}

extern "stdcall" fn get_user_name(to: Address, size: Address) -> i32 {
    let Ok(room) = size.read_u32() else { return 0 };
    give(to, room, |place, _| get_name(place, size).cast_unsigned()).cast_signed()
}

extern "stdcall" fn create(
    parent: u32,
    name: Address,
    reserved: u32,
    class: Address,
    options: u32,
    access: u32,
    security: Address,
    to: Address,
    disposition: Address,
) -> u32 {
    create_key(parent, narrow(name).at(), reserved, class, options, access, security, to, disposition)
}

extern "stdcall" fn delete_value(key: u32, name: Address) -> u32 {
    super::delete_value(key, narrow(name).at())
}

extern "stdcall" fn set(key: u32, name: Address, reserved: u32, kind: u32, data: Address, size: u32) -> u32 {
    let name = narrow(name);
    if !is_text(kind) || data == Address(0) {
        return set_value(key, name.at(), reserved, kind, data, size);
    }
    let Ok(text) = narrow_part(data, (size / 2).cast_signed()) else { return Error::NOACCESS.0 };
    let length = u32::try_from(text.len()).unwrap_or(0);
    set_value(key, name.at(), reserved, kind, address_of(&text), length)
}

/// Only a key without others inside is deleted, as in Windows NT.
extern "stdcall" fn delete_key(parent: u32, name: Address) -> u32 {
    code(path_of(parent).and_then(|parent| {
        let path = registry::join(&parent, &read_name(narrow(name).at())?);
        let mut registry = state::get().registry();
        if registry.child(&path, 0).is_some() {
            return Err(Error::ACCESS_DENIED);
        }
        let was_there = registry.remove_key(&path);
        drop(registry);
        was_there.then(keep).ok_or(Error::FILE_NOT_FOUND)
    }))
}

/// Writes a name and its length without the zero, whose place has the room that there is.
fn give_name(name: &str, to: Address, size: Address) -> Result<(), Error> {
    let units: Vec<u16> = name.encode_utf16().chain([0]).collect();
    if (size.read_u32()? as usize) < units.len() {
        return Err(Error::MORE_DATA);
    }
    to.write(&units.iter().flat_map(|unit| unit.to_le_bytes()).collect::<Vec<_>>())?;
    Ok(size.write_u32(u32::try_from(units.len() - 1).unwrap_or(0))?)
}

extern "stdcall" fn enumerate_keys(
    key: u32,
    index: u32,
    to: Address,
    size: Address,
    _reserved: u32,
    _class: Address,
    _class_size: Address,
    _written: Address,
) -> u32 {
    code(path_of(key).and_then(|path| {
        let name = state::get().registry().child(&path, index as usize).map(str::to_owned);
        give_name(&name.ok_or(Error::NO_MORE_ITEMS)?, to, size)
    }))
}

/// The value itself is not given: the programs ask for it by the name.
extern "stdcall" fn enumerate_values(
    key: u32,
    index: u32,
    to: Address,
    size: Address,
    _reserved: u32,
    _kind: Address,
    _data: Address,
    _data_size: Address,
) -> u32 {
    code(path_of(key).and_then(|path| {
        let name = state::get().registry().value_name(&path, index as usize).map(str::to_owned);
        give_name(&name.ok_or(Error::NO_MORE_ITEMS)?, to, size)
    }))
}

/// How many keys and values are inside, and the most room that the name of one takes.
extern "stdcall" fn query_key(
    key: u32,
    _class: Address,
    _class_size: Address,
    _reserved: u32,
    keys: Address,
    longest_key: Address,
    longest_class: Address,
    values: Address,
    longest_value: Address,
    longest_data: Address,
    security: Address,
    _written: Address,
) -> u32 {
    const LONGEST: u32 = 255;
    code(path_of(key).and_then(|path| {
        let [key_count, value_count] = {
            let registry = state::get().registry();
            let keys = (0..).take_while(|&index| registry.child(&path, index).is_some()).count();
            let values = (0..).take_while(|&index| registry.value_name(&path, index).is_some()).count();
            [keys, values].map(|count| u32::try_from(count).unwrap_or(u32::MAX))
        };
        let answers = [
            (keys, key_count),
            (longest_key, LONGEST),
            (longest_class, 0),
            (values, value_count),
            (longest_value, LONGEST),
            (longest_data, MAX_DATA),
            (security, 0),
        ];
        for (to, number) in answers.into_iter().filter(|(to, _)| *to != Address(0)) {
            to.write_u32(number)?;
        }
        Ok(())
    }))
}
