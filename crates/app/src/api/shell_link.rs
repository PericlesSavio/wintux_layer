//! The shortcuts of the desktop of Windows, which installers make. There is no desktop to show them, so they are
//! accepted and never saved.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::text;

use crate::api::com::{Failure, code, count, free, new_object, refuse_interface};
use crate::api::wide::widen;
use crate::api::{Interface, export};
use crate::guest::Address;
use crate::state;

/// `CLSID_ShellLink`, as it is in memory.
pub const CLASS: [u8; 16] = *b"\x01\x14\x02\x00\x00\x00\x00\x00\xc0\x00\x00\x00\x00\x00\x00\x46";
const UNKNOWN: u32 = 0;
const LINK_A: u32 = 0x0002_14EE;
const LINK_W: u32 = 0x0002_14F9;
const FILE: u32 = 0x0000_010B;

struct Object {
    users: u32,
    /// Whether its texts have characters of 16 bits.
    is_wide: bool,
    /// The file that the shortcut opens.
    path: String,
}

/// Each interface is an object of its own, by its address.
fn objects() -> MutexGuard<'static, BTreeMap<u32, Object>> {
    static OBJECTS: Mutex<BTreeMap<u32, Object>> = Mutex::new(BTreeMap::new());
    OBJECTS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn give(id: Address, to: Address) -> Result<(), Failure> {
    let mut bytes = [0; 16];
    id.read(&mut bytes)?;
    to.write_u32(0)?;
    let kind = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let interface = match kind {
        UNKNOWN | LINK_A | LINK_W => &LINK,
        FILE => &SAVED,
        _ => return Err(refuse_interface(&bytes)),
    };
    let object = new_object(interface)?;
    objects().insert(object, Object { users: 1, is_wide: kind != LINK_A, path: String::new() });
    Ok(to.write_u32(object)?)
}

extern "stdcall" fn query_interface(_object: u32, id: Address, to: Address) -> u32 {
    code(give(id, to))
}

extern "stdcall" fn add_ref(object: u32) -> u32 {
    count(objects().get_mut(&object).map(|object| &mut object.users), true)
}

extern "stdcall" fn release(object: u32) -> u32 {
    let mut objects = objects();
    let left = count(objects.get_mut(&object).map(|object| &mut object.users), false);
    if left == 0 && objects.remove(&object).is_some() {
        drop(objects);
        free(object);
    }
    left
}

extern "stdcall" fn accept(_object: u32, _value: u32) -> u32 {
    0
}

extern "stdcall" fn accept_two(_object: u32, _first: u32, _second: u32) -> u32 {
    0
}

const LINK: Interface = Interface {
    name: "IShellLink",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetPath",
        "GetIDList",
        "SetIDList",
        "GetDescription",
        "SetDescription",
        "GetWorkingDirectory",
        "SetWorkingDirectory",
        "GetArguments",
        "SetArguments",
        "GetHotkey",
        "SetHotkey",
        "GetShowCmd",
        "SetShowCmd",
        "GetIconLocation",
        "SetIconLocation",
        "SetRelativePath",
        "Resolve",
        "SetPath",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("GetPath", 20, get_path as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("SetIDList", 8, accept as extern "stdcall" fn(_, _) -> _),
            export("SetDescription", 8, accept as extern "stdcall" fn(_, _) -> _),
            export("SetWorkingDirectory", 8, accept as extern "stdcall" fn(_, _) -> _),
            export("SetArguments", 8, accept as extern "stdcall" fn(_, _) -> _),
            export("SetHotkey", 8, accept as extern "stdcall" fn(_, _) -> _),
            export("SetShowCmd", 8, accept as extern "stdcall" fn(_, _) -> _),
            export("SetIconLocation", 12, accept_two as extern "stdcall" fn(_, _, _) -> _),
            export("SetRelativePath", 12, accept_two as extern "stdcall" fn(_, _, _) -> _),
            export("SetPath", 8, set_path as extern "stdcall" fn(_, _) -> _),
        ]
    },
};

const SAVED: Interface = Interface {
    name: "IPersistFile",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetClassID",
        "IsDirty",
        "Load",
        "Save",
        "SaveCompleted",
        "GetCurFile",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("GetCurFile", 8, current_file as extern "stdcall" fn(_, _) -> _),
            export("Save", 12, save as extern "stdcall" fn(_, _, _) -> _),
            export("SaveCompleted", 8, accept as extern "stdcall" fn(_, _) -> _),
        ]
    },
};

extern "stdcall" fn save(_object: u32, name: Address, _remembers: i32) -> u32 {
    let name = name.read_wide_text().unwrap_or_default();
    state::get().report.add_not_found(format!("ole32.dll: a desktop for the shortcut {name}"));
    0
}

/// `S_FALSE`: the object has no file yet, so the program keeps the name that it gave.
extern "stdcall" fn current_file(_object: u32, to: Address) -> u32 {
    code(to.write_u32(0).map_err(Failure::from)).max(1)
}

extern "stdcall" fn set_path(object: u32, path: Address) -> u32 {
    const LONGEST: u32 = 0x1000;
    let set = || {
        let mut objects = objects();
        let object = objects.get_mut(&object).ok_or(Failure::NO_INTERFACE)?;
        object.path = if object.is_wide {
            path.read_wide_text()?
        } else {
            text::decode(&path.read_text(LONGEST)?.unwrap_or_default())
        };
        Ok(())
    };
    code(set())
}

/// The path that was given, cut to the room that there is. Nothing is told about the file itself.
extern "stdcall" fn get_path(object: u32, to: Address, size: i32, _found: Address, _flags: u32) -> u32 {
    let get = || {
        let (path, is_wide) = {
            let objects = objects();
            let object = objects.get(&object).ok_or(Failure::NO_INTERFACE)?;
            (text::encode_known(&object.path).0, object.is_wide)
        };
        let room = usize::try_from(size).unwrap_or(0).saturating_sub(1);
        let path = [path.get(..room).unwrap_or(&path), &[0]].concat();
        Ok(to.write(&if is_wide { widen(&path) } else { path })?)
    };
    code(get())
}
