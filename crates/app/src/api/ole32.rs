//! `ole32.dll`: COM, by which programs ask Windows for its objects by number. Only DirectPlay and its lobby
//! are registered.

#![deny(unsafe_code)]

use crate::api::com::{Failure, code, unsupported};
use crate::api::{Export, dplayx, export};
use crate::guest::Address;

pub fn exports() -> Vec<Export> {
    vec![
        export("CoCreateInstance", 20, co_create_instance as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("CoInitialize", 4, co_initialize as extern "stdcall" fn(_) -> _),
        export("CoUninitialize", 0, co_uninitialize as extern "stdcall" fn()),
    ]
}

/// The thread can use COM. Nothing needs to be prepared.
extern "stdcall" fn co_initialize(_reserved: u32) -> u32 {
    0
}

extern "stdcall" fn co_uninitialize() {}

/// `REGDB_E_CLASSNOTREG`: as in a Windows where it was never installed.
const CLASS_NOT_REGISTERED: Failure = Failure(0x8004_0154);

extern "stdcall" fn co_create_instance(
    class: Address,
    _outer: u32,
    _context: u32,
    _interface: Address,
    to: Address,
) -> u32 {
    let mut id = [0; 16];
    code(class.read(&mut id).and_then(|()| to.write_u32(0)).map_err(Failure::from).and_then(|()| {
        match id {
            dplayx::LOBBY_CLASS => return dplayx::new_lobby(to),
            dplayx::PLAY_CLASS => return dplayx::new_play(to),
            _ => {}
        }
        let name: String = id.iter().map(|byte| format!("{byte:02x}")).collect();
        unsupported(&format!("COM class {name}"));
        Err(CLASS_NOT_REGISTERED)
    }))
}
