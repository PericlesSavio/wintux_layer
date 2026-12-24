//! `amstream.dll`: films of DirectShow that a game draws by itself, frame by frame, on a surface of DirectDraw. None
//! can be played yet: every film is told to have ended before its first frame, so that the game goes on without it.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::api::com::{Failure, code, count, free, new_object, refuse_interface};
use crate::api::{Interface, ddraw, export};
use crate::guest::Address;
use crate::state;

/// `CLSID_AMMultiMediaStream`, as it is in memory.
pub const FILM_CLASS: [u8; 16] = *b"\xe5\x7c\xc4\x49\xa4\x9b\xd0\x11\x82\x12\x00\xc0\x4f\xc3\x2c\x45";

/// `VFW_E_CANNOT_RENDER`: nothing knows how to play the file.
const CANNOT_RENDER: Failure = Failure(0x8004_0218);
/// `MS_S_ENDOFSTREAM`: there are no more frames.
const ENDED: u32 = 0x0004_0003;

/// The size of the pictures of a film that is not known.
const SIZE: (u32, u32) = (320, 240);

/// The objects, with how many users each one has and the surface of the ones that have it.
fn objects() -> MutexGuard<'static, BTreeMap<u32, (u32, Option<u32>)>> {
    static OBJECTS: Mutex<BTreeMap<u32, (u32, Option<u32>)>> = Mutex::new(BTreeMap::new());
    OBJECTS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn give_new(interface: &Interface, surface: Option<u32>, to: Address) -> Result<(), Failure> {
    let object = new_object(interface)?;
    objects().insert(object, (1, surface));
    Ok(to.write_u32(object)?)
}

extern "stdcall" fn add_ref(object: u32) -> u32 {
    count(objects().get_mut(&object).map(|(users, _)| users), true)
}

/// The last user of an object lets it go, with its surface.
extern "stdcall" fn release(object: u32) -> u32 {
    let gone = {
        let mut objects = objects();
        let left = count(objects.get_mut(&object).map(|(users, _)| users), false);
        if left != 0 {
            return left;
        }
        objects.remove(&object)
    };
    if let Some((_, surface)) = gone {
        free(object);
        if let Some(surface) = surface {
            ddraw::surface_release(surface);
        }
    }
    0
}

/// Gives the same object for the interfaces that it has, by their first number.
fn give_same(object: u32, id: Address, to: Address, interfaces: &[u32]) -> u32 {
    let give = || {
        let mut bytes = [0; 16];
        id.read(&mut bytes)?;
        to.write_u32(0)?;
        if !interfaces.contains(&u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])) {
            return Err(refuse_interface(&bytes));
        }
        add_ref(object);
        Ok(to.write_u32(object)?)
    };
    code(give())
}

/// Accepted, for a film that is not played.
extern "stdcall" fn accept(_object: u32, _value: u32) -> u32 {
    0
}

pub fn new_film(to: Address) -> Result<(), Failure> {
    give_new(&FILM, None, to)
}

const FILM: Interface = Interface {
    name: "IAMMultiMediaStream",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetInformation",
        "GetMediaStream",
        "EnumMediaStreams",
        "GetState",
        "SetState",
        "GetTime",
        "GetDuration",
        "Seek",
        "GetEndOfStreamEventHandle",
        "Initialize",
        "GetFilterGraph",
        "GetFilter",
        "AddMediaStream",
        "OpenFile",
        "OpenMoniker",
        "Render",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, film_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("GetMediaStream", 12, get_media_stream as extern "stdcall" fn(_, _, _) -> _),
            export("SetState", 8, accept as extern "stdcall" fn(_, _) -> _),
            export("Initialize", 16, initialize as extern "stdcall" fn(_, _, _, _) -> _),
            export("AddMediaStream", 20, add_media_stream as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("OpenFile", 12, open_file as extern "stdcall" fn(_, _, _) -> _),
        ]
    },
};

/// `IUnknown`, `IMultiMediaStream` and `IAMMultiMediaStream`.
extern "stdcall" fn film_query_interface(film: u32, id: Address, to: Address) -> u32 {
    give_same(film, id, to, &[0, 0xB502_D1BC, 0xBEBE_595C])
}

extern "stdcall" fn initialize(_film: u32, _kind: u32, _flags: u32, _graph: u32) -> u32 {
    0
}

/// The game wants the pictures or the sound of the film. The stream is given only when it is asked for.
extern "stdcall" fn add_media_stream(_film: u32, _object: u32, _purpose: Address, _flags: u32, to: Address) -> u32 {
    code(if to == Address(0) { Ok(()) } else { give_new(&STREAM, None, to) })
}

extern "stdcall" fn open_file(_film: u32, name: Address, _flags: u32) -> u32 {
    code(name.read_wide_text().map_err(Failure::from).and_then(|name| {
        state::get().report.add_not_found(format!("amstream.dll: a player for the film {name}"));
        Err(CANNOT_RENDER)
    }))
}

/// The pictures of the film. There is a stream even without a film: Arcturus uses it without seeing whether it exists.
extern "stdcall" fn get_media_stream(_film: u32, _purpose: Address, to: Address) -> u32 {
    code(give_new(&STREAM, None, to))
}

const STREAM: Interface = Interface {
    name: "IDirectDrawMediaStream",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetMultiMediaStream",
        "GetInformation",
        "SetSameFormat",
        "AllocateSample",
        "CreateSharedSample",
        "SendEndOfStream",
        "GetFormat",
        "SetFormat",
        "GetDirectDraw",
        "SetDirectDraw",
        "CreateSample",
        "GetTimePerFrame",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, stream_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("CreateSample", 20, create_sample as extern "stdcall" fn(_, _, _, _, _) -> _),
        ]
    },
};

/// `IUnknown`, `IMediaStream` and `IDirectDrawMediaStream`.
extern "stdcall" fn stream_query_interface(stream: u32, id: Address, to: Address) -> u32 {
    give_same(stream, id, to, &[0, 0xB502_D1BD, 0xF410_4FCE])
}

/// Where the frames would be drawn: the surface of the game, or a new one.
extern "stdcall" fn create_sample(_stream: u32, surface: u32, _area: Address, _flags: u32, to: Address) -> u32 {
    let create = || {
        let surface = if surface == 0 {
            ddraw::new_plain_surface(SIZE)?
        } else {
            ddraw::surface_add_ref(surface);
            surface
        };
        give_new(&SAMPLE, Some(surface), to)
    };
    code(create())
}

const SAMPLE: Interface = Interface {
    name: "IDirectDrawStreamSample",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetMediaStream",
        "GetSampleTimes",
        "SetSampleTimes",
        "Update",
        "CompletionStatus",
        "GetSurface",
        "SetRect",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, sample_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("Update", 20, update as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("CompletionStatus", 12, completion_status as extern "stdcall" fn(_, _, _) -> _),
            export("GetSurface", 12, get_surface as extern "stdcall" fn(_, _, _) -> _),
        ]
    },
};

/// `IUnknown`, `IStreamSample` and `IDirectDrawStreamSample`.
extern "stdcall" fn sample_query_interface(sample: u32, id: Address, to: Address) -> u32 {
    give_same(sample, id, to, &[0, 0xB502_D1BE, 0xF410_4FCF])
}

extern "stdcall" fn update(_sample: u32, _flags: u32, _event: u32, _callback: u32, _value: u32) -> u32 {
    ENDED
}

extern "stdcall" fn completion_status(_sample: u32, _flags: u32, _milliseconds: u32) -> u32 {
    ENDED
}

/// The surface, with one more user, and the part of it where the film would be.
extern "stdcall" fn get_surface(sample: u32, to: Address, area: Address) -> u32 {
    let surface = objects().get(&sample).and_then(|&(_, surface)| surface);
    let give = || {
        let surface = surface.ok_or(Failure::INVALID_PARAMETERS)?;
        if area != Address(0) {
            area.write_numbers(&[0, 0, SIZE.0, SIZE.1])?;
        }
        to.write_u32(surface)?;
        ddraw::surface_add_ref(surface);
        Ok(())
    };
    code(give())
}
