//! `rpcrt4.dll`: of the calls between computers, only what makes, reads and writes the numbers that name things (UUID).

#![deny(unsafe_code)]

use std::fs::File;
use std::io::Read;

use wintux_core::{text, uuid};

use crate::api::wide::narrow;
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("RpcStringFreeA", 4, rpc_string_free as extern "stdcall" fn(_) -> _),
        export("UuidCreate", 4, uuid_create as extern "stdcall" fn(_) -> _),
        export("UuidFromStringA", 8, uuid_from_string as extern "stdcall" fn(_, _) -> _),
        export("UuidFromStringW", 8, uuid_from_wide_string as extern "stdcall" fn(_, _) -> _),
        export("UuidToStringA", 8, uuid_to_string as extern "stdcall" fn(_, _) -> _),
    ]
}

const RPC_S_OK: u32 = 0;
const RPC_S_OUT_OF_MEMORY: u32 = 14;
const RPC_S_INVALID_ARG: u32 = 87;
const RPC_S_INVALID_STRING_UUID: u32 = 1705;

/// A number unlike any other.
pub extern "stdcall" fn uuid_create(to: Address) -> u32 {
    let mut random = [0; 16];
    let read = File::open("/dev/urandom").and_then(|mut source| source.read_exact(&mut random));
    match read.ok().map(|()| to.write(&uuid::from_random(random))) {
        Some(Ok(())) => RPC_S_OK,
        _ => RPC_S_INVALID_ARG,
    }
}

/// Gives the text of a number, which the program gives back with `RpcStringFreeA`.
extern "stdcall" fn uuid_to_string(from: Address, to: Address) -> u32 {
    let mut number = [0; 16];
    if from != Address(0) && from.read(&mut number).is_err() {
        return RPC_S_INVALID_ARG;
    }
    let mut text = uuid::write(&number).into_bytes();
    text.push(0);
    let Ok(place) = state::get().heaps().take(u32::try_from(text.len()).unwrap_or(u32::MAX)) else {
        return RPC_S_OUT_OF_MEMORY;
    };
    if Address(place).write(&text).and_then(|()| to.write_u32(place)).is_err() {
        state::get().heaps().give_back(place);
        return RPC_S_INVALID_ARG;
    }
    RPC_S_OK
}

extern "stdcall" fn rpc_string_free(place: Address) -> u32 {
    match place.read_u32() {
        Ok(0) => RPC_S_OK,
        Ok(text) if place.write_u32(0).is_ok() => {
            state::get().heaps().give_back(text);
            RPC_S_OK
        }
        _ => RPC_S_INVALID_ARG,
    }
}

extern "stdcall" fn uuid_from_wide_string(from: Address, to: Address) -> u32 {
    uuid_from_string(narrow(from).at(), to)
}

/// Without a text, the number made of zeros.
extern "stdcall" fn uuid_from_string(from: Address, to: Address) -> u32 {
    const LIMIT: u32 = 64;
    let number = if from == Address(0) {
        Some([0; 16])
    } else {
        from.read_text(LIMIT).ok().flatten().and_then(|bytes| uuid::parse(&text::decode(&bytes)))
    };
    match number.map(|number| to.write(&number)) {
        Some(Ok(())) => RPC_S_OK,
        _ => RPC_S_INVALID_STRING_UUID,
    }
}
