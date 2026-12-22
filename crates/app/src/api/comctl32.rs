//! `comctl32.dll`: the common controls of Windows. Games only ask for them to be ready.

#![deny(unsafe_code)]

use crate::api::{Export, export};

pub fn exports() -> Vec<Export> {
    vec![export("InitCommonControls", 0, init_common_controls as extern "stdcall" fn())]
}

/// Nothing to prepare: no control of Windows is drawn.
extern "stdcall" fn init_common_controls() {}
