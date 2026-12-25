//! The sounds in space of DirectSound: who listens, and where each sound is. What the game says is accepted and
//! told back, but every sound is heard as it is, without its place.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::api::com::{Failure, code, count, free, new_object, query_interface};
use crate::api::{Interface, export};
use crate::guest::Address;
use crate::state;

/// `IID_IDirectSound3DListener` and `IID_IDirectSound3DBuffer`.
pub const LISTENER_ID: [u8; 16] = *b"\x84\xfa\x9a\x27\x81\x49\xce\x11\xa5\x21\x00\x20\xaf\x0b\xe5\x60";
pub const PLACE_ID: [u8; 16] = *b"\x86\xfa\x9a\x27\x81\x49\xce\x11\xa5\x21\x00\x20\xaf\x0b\xe5\x60";

const LISTENER: Interface = Interface {
    name: "IDirectSound3DListener",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetAllParameters",
        "GetDistanceFactor",
        "GetDopplerFactor",
        "GetOrientation",
        "GetPosition",
        "GetRolloffFactor",
        "GetVelocity",
        "SetAllParameters",
        "SetDistanceFactor",
        "SetDopplerFactor",
        "SetOrientation",
        "SetPosition",
        "SetRolloffFactor",
        "SetVelocity",
        "CommitDeferredSettings",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("SetAllParameters", 12, set_2 as extern "stdcall" fn(_, _, _) -> _),
            export("SetDistanceFactor", 12, set_2 as extern "stdcall" fn(_, _, _) -> _),
            export("SetDopplerFactor", 12, set_2 as extern "stdcall" fn(_, _, _) -> _),
            export("SetOrientation", 32, set_7 as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
            export("GetPosition", 8, get_position as extern "stdcall" fn(_, _) -> _),
            export("GetVelocity", 8, get_velocity as extern "stdcall" fn(_, _) -> _),
            export("SetPosition", 20, set_position as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("SetRolloffFactor", 12, set_2 as extern "stdcall" fn(_, _, _) -> _),
            export("SetVelocity", 20, set_velocity as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("CommitDeferredSettings", 4, commit as extern "stdcall" fn(_) -> _),
        ]
    },
};

const PLACE: Interface = Interface {
    name: "IDirectSound3DBuffer",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetAllParameters",
        "GetConeAngles",
        "GetConeOrientation",
        "GetConeOutsideVolume",
        "GetMaxDistance",
        "GetMinDistance",
        "GetMode",
        "GetPosition",
        "GetVelocity",
        "SetAllParameters",
        "SetConeAngles",
        "SetConeOrientation",
        "SetConeOutsideVolume",
        "SetMaxDistance",
        "SetMinDistance",
        "SetMode",
        "SetPosition",
        "SetVelocity",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("SetAllParameters", 12, set_2 as extern "stdcall" fn(_, _, _) -> _),
            export("SetConeAngles", 16, set_3 as extern "stdcall" fn(_, _, _, _) -> _),
            export("SetConeOrientation", 20, set_4 as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("SetConeOutsideVolume", 12, set_2 as extern "stdcall" fn(_, _, _) -> _),
            export("SetMaxDistance", 12, set_2 as extern "stdcall" fn(_, _, _) -> _),
            export("SetMinDistance", 12, set_2 as extern "stdcall" fn(_, _, _) -> _),
            export("SetMode", 12, set_2 as extern "stdcall" fn(_, _, _) -> _),
            export("GetPosition", 8, get_position as extern "stdcall" fn(_, _) -> _),
            export("GetVelocity", 8, get_velocity as extern "stdcall" fn(_, _) -> _),
            export("SetPosition", 20, set_position as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("SetVelocity", 20, set_velocity as extern "stdcall" fn(_, _, _, _, _) -> _),
        ]
    },
};

/// What is kept of each object: how many users it has, its position and its velocity, which are never calculated with.
#[derive(Default)]
struct Kept {
    users: u32,
    position: [u32; 3],
    velocity: [u32; 3],
}

fn objects() -> MutexGuard<'static, BTreeMap<u32, Kept>> {
    static OBJECTS: Mutex<BTreeMap<u32, Kept>> = Mutex::new(BTreeMap::new());
    OBJECTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Gives the one who listens, or the place of a sound.
pub fn new(id: [u8; 16], to: Address) -> Result<(), Failure> {
    let object = new_object(if id == LISTENER_ID { &LISTENER } else { &PLACE })?;
    objects().insert(object, Kept { users: 1, ..Kept::default() });
    state::get().report.add_not_found("DirectSound: the places of the sounds: all are heard as they are".to_owned());
    Ok(to.write_u32(object)?)
}

extern "stdcall" fn add_ref(object: u32) -> u32 {
    count(objects().get_mut(&object).map(|kept| &mut kept.users), true)
}

extern "stdcall" fn release(object: u32) -> u32 {
    let mut objects = objects();
    let left = count(objects.get_mut(&object).map(|kept| &mut kept.users), false);
    if left == 0 && objects.remove(&object).is_some() {
        free(object);
    }
    left
}

extern "stdcall" fn set_position(object: u32, x: u32, y: u32, z: u32, _when: u32) -> u32 {
    if let Some(kept) = objects().get_mut(&object) {
        kept.position = [x, y, z];
    }
    0
}

extern "stdcall" fn set_velocity(object: u32, x: u32, y: u32, z: u32, _when: u32) -> u32 {
    if let Some(kept) = objects().get_mut(&object) {
        kept.velocity = [x, y, z];
    }
    0
}

extern "stdcall" fn get_position(object: u32, to: Address) -> u32 {
    let position = objects().get(&object).map(|kept| kept.position).unwrap_or_default();
    code(to.write_numbers(&position).map_err(Failure::from))
}

extern "stdcall" fn get_velocity(object: u32, to: Address) -> u32 {
    let velocity = objects().get(&object).map(|kept| kept.velocity).unwrap_or_default();
    code(to.write_numbers(&velocity).map_err(Failure::from))
}

// Everything that is chosen is accepted.

extern "stdcall" fn set_2(_object: u32, _: u32, _: u32) -> u32 {
    0
}

extern "stdcall" fn set_3(_object: u32, _: u32, _: u32, _: u32) -> u32 {
    0
}

extern "stdcall" fn set_4(_object: u32, _: u32, _: u32, _: u32, _: u32) -> u32 {
    0
}

extern "stdcall" fn set_7(_object: u32, _: u32, _: u32, _: u32, _: u32, _: u32, _: u32, _: u32) -> u32 {
    0
}

extern "stdcall" fn commit(_listener: u32) -> u32 {
    0
}
