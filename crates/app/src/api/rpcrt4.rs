//! `rpcrt4.dll`: of the calls between computers, only what reads the numbers that name things (UUID).

#![deny(unsafe_code)]

use wintux_core::{text, uuid};

use crate::api::{Export, export};
use crate::guest::Address;

pub fn exports() -> Vec<Export> {
    vec![export("UuidFromStringA", 8, uuid_from_string as extern "stdcall" fn(_, _) -> _)]
}

const RPC_S_OK: u32 = 0;
const RPC_S_INVALID_STRING_UUID: u32 = 1705;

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
