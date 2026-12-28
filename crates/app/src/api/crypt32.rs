//! `crypt32.dll`: the signatures of files, by which installers tell who made them. Every file is told to have none.

#![deny(unsafe_code)]

use crate::api::error::{Error, success};
use crate::api::{Export, export};
use crate::guest::Address;

pub fn exports() -> Vec<Export> {
    vec![export("CryptQueryObject", 44, query as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _, _) -> _)]
}

extern "stdcall" fn query(
    _kind: u32,
    _object: Address,
    _contents: u32,
    _formats: u32,
    _flags: u32,
    _encoding: Address,
    _content: Address,
    _format: Address,
    _store: Address,
    _message: Address,
    _context: Address,
) -> i32 {
    success(Err(Error::NO_SIGNATURE))
}
