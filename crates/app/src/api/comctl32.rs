//! `comctl32.dll`: the common controls of Windows. Games only ask for them to be ready.

#![deny(unsafe_code)]

use crate::api::{Export, export};
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("CreateStatusWindowA", 16, status_window as extern "stdcall" fn(_, _, _, _) -> _),
        export("DrawStatusTextA", 16, status_text as extern "stdcall" fn(_, _, _, _)),
        export("InitCommonControls", 0, init_common_controls as extern "stdcall" fn()),
    ]
}

/// Nothing to prepare: no control of Windows is drawn.
extern "stdcall" fn init_common_controls() {}

/// The bar with a text below a window is not made.
extern "stdcall" fn status_window(_style: u32, _text: u32, _parent: u32, _number: u32) -> u32 {
    state::get().report.add_not_found("comctl32.dll: CreateStatusWindowA, a bar of a window".to_owned());
    0
}

extern "stdcall" fn status_text(_context: u32, _place: u32, _text: u32, _flags: u32) {}
