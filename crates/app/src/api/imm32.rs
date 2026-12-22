//! `imm32.dll`: the way of writing the languages of Asia (IME). As in a Windows without it, there is none.

#![deny(unsafe_code)]

use crate::api::error::TRUE;
use crate::api::{Export, export};

pub fn exports() -> Vec<Export> {
    vec![
        export("ImmAssociateContext", 8, associate_context as extern "stdcall" fn(_, _) -> _),
        export("ImmGetContext", 4, get_context as extern "stdcall" fn(_) -> _),
        export("ImmReleaseContext", 8, release_context as extern "stdcall" fn(_, _) -> _),
    ]
}

/// Returns the one that the window had: none.
extern "stdcall" fn associate_context(_window: u32, _context: u32) -> u32 {
    0
}

extern "stdcall" fn get_context(_window: u32) -> u32 {
    0
}

extern "stdcall" fn release_context(_window: u32, _context: u32) -> i32 {
    TRUE
}
