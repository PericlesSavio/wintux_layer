//! `msi.dll`: the installer of Windows. Installers of games ask it whether something is installed already.

#![deny(unsafe_code)]

use crate::api::{Export, export};
use crate::guest::Address;

pub fn exports() -> Vec<Export> {
    vec![
        export("MsiQueryProductStateA", 4, query_product as extern "stdcall" fn(_) -> _),
        export("MsiQueryProductStateW", 4, query_product as extern "stdcall" fn(_) -> _),
    ]
}

/// `INSTALLSTATE_UNKNOWN`: nothing was ever installed by it.
extern "stdcall" fn query_product(_product: Address) -> i32 {
    -1
}
