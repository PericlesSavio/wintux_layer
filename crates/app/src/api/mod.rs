//! The functions of Windows, one module per DLL. Each function is a thin shell: it copies the arguments out
//! of the game, calls safe code and writes the result back.
//!
//! Signatures from Microsoft's metadata, as published in the `windows-sys` crate.

pub mod advapi32;
mod avifil32;
mod com;
mod comctl32;
mod crtdll;
mod d3d;
mod ddraw;
mod dinput;
mod dplayx;
mod dsound;
mod error;
pub mod gdi32;
mod imm32;
mod kernel32;
mod msvcr120;
mod msvfw32;
mod ole32;
mod rpcrt4;
mod shell32;
pub mod user32;
pub mod version;
mod winmm;

pub use error::Error;
pub use gdi32::Gdi;
pub use kernel32::exit;

use std::sync::OnceLock;

use wintux_core::pe::Function;

/// A function that the game can call.
pub struct Export {
    pub name: &'static str,
    pub address: u32,
    argument_bytes: usize,
}

impl Export {
    /// How many numbers of 32 bits it receives.
    pub fn argument_count(&self) -> usize {
        self.argument_bytes / 4
    }
}

/// A kind of object that programs use by a table of functions (COM).
pub struct Interface {
    pub name: &'static str,
    /// The names of the functions, in the order of the table.
    pub order: &'static [&'static str],
    /// The functions that exist. The others end the program if called, as the ones of a DLL.
    pub methods: fn() -> Vec<Export>,
}

/// Functions that Windows declares as `WINAPI`: the callee removes the arguments from the stack, so a wrong
/// number of arguments would corrupt the stack of the game.
trait WindowsFunction {
    const ARGUMENT_BYTES: usize;
    fn address(self) -> usize;
}

macro_rules! windows_functions {
    ($($argument:ident)*) => {
        impl<Result, $($argument),*> WindowsFunction for extern "stdcall" fn($($argument),*) -> Result {
            // Every argument takes at least one 4-byte slot.
            const ARGUMENT_BYTES: usize = 0 $(+ size_of::<$argument>().next_multiple_of(4))*;
            fn address(self) -> usize {
                (self as *const ()).expose_provenance()
            }
        }
    };
}
windows_functions!();
windows_functions!(A);
windows_functions!(A B);
windows_functions!(A B C);
windows_functions!(A B C D);
windows_functions!(A B C D E);
windows_functions!(A B C D E F);
windows_functions!(A B C D E F G);
windows_functions!(A B C D E F G H);
windows_functions!(A B C D E F G H I);
windows_functions!(A B C D E F G H I J);
windows_functions!(A B C D E F G H I J K L);
windows_functions!(A B C D E F G H I J K L M N);

/// Describes a function. `argument_bytes` is the size in Microsoft's declaration, checked against the Rust one.
fn export<F: WindowsFunction>(name: &'static str, argument_bytes: usize, function: F) -> Export {
    assert_eq!(F::ARGUMENT_BYTES, argument_bytes, "wrong arguments in {name}");
    let address = u32::try_from(function.address()).expect("a 32-bit program has 32-bit addresses");
    Export { name, address, argument_bytes }
}

/// Functions that the C language calls: the caller removes the arguments, so their count is only for the report.
trait CFunction {
    const ARGUMENT_BYTES: usize;
    fn address(self) -> usize;
}

macro_rules! c_functions {
    ($($argument:ident)*) => {
        impl<Result, $($argument),*> CFunction for extern "C" fn($($argument),*) -> Result {
            const ARGUMENT_BYTES: usize = 0 $(+ size_of::<$argument>().next_multiple_of(4))*;
            fn address(self) -> usize {
                (self as *const ()).expose_provenance()
            }
        }
    };
}
c_functions!();
c_functions!(A);
c_functions!(A B);
c_functions!(A B C);
c_functions!(A B C D);
c_functions!(A B C D E F);

fn export_c<F: CFunction>(name: &'static str, function: F) -> Export {
    let address = u32::try_from(function.address()).expect("a 32-bit program has 32-bit addresses");
    Export { name, address, argument_bytes: F::ARGUMENT_BYTES }
}

/// The functions of a DLL of Windows, by its name in lowercase and with extension.
fn exports(dll: &str) -> Option<&'static [Export]> {
    static ADVAPI32: OnceLock<Vec<Export>> = OnceLock::new();
    static AVIFIL32: OnceLock<Vec<Export>> = OnceLock::new();
    static COMCTL32: OnceLock<Vec<Export>> = OnceLock::new();
    static CRTDLL: OnceLock<Vec<Export>> = OnceLock::new();
    static DDRAW: OnceLock<Vec<Export>> = OnceLock::new();
    static DINPUT: OnceLock<Vec<Export>> = OnceLock::new();
    static DPLAYX: OnceLock<Vec<Export>> = OnceLock::new();
    static DSOUND: OnceLock<Vec<Export>> = OnceLock::new();
    static GDI32: OnceLock<Vec<Export>> = OnceLock::new();
    static IMM32: OnceLock<Vec<Export>> = OnceLock::new();
    static KERNEL32: OnceLock<Vec<Export>> = OnceLock::new();
    static MSVFW32: OnceLock<Vec<Export>> = OnceLock::new();
    static OLE32: OnceLock<Vec<Export>> = OnceLock::new();
    static RPCRT4: OnceLock<Vec<Export>> = OnceLock::new();
    static SHELL32: OnceLock<Vec<Export>> = OnceLock::new();
    static USER32: OnceLock<Vec<Export>> = OnceLock::new();
    static VERSION: OnceLock<Vec<Export>> = OnceLock::new();
    static WINMM: OnceLock<Vec<Export>> = OnceLock::new();
    static MSVCR120: OnceLock<Vec<Export>> = OnceLock::new();
    match dll {
        "advapi32.dll" => Some(ADVAPI32.get_or_init(advapi32::exports)),
        "avifil32.dll" => Some(AVIFIL32.get_or_init(avifil32::exports)),
        "comctl32.dll" => Some(COMCTL32.get_or_init(comctl32::exports)),
        "crtdll.dll" => Some(CRTDLL.get_or_init(crtdll::exports)),
        "ddraw.dll" => Some(DDRAW.get_or_init(ddraw::exports)),
        "dinput.dll" => Some(DINPUT.get_or_init(dinput::exports)),
        "dplayx.dll" => Some(DPLAYX.get_or_init(dplayx::exports)),
        "dsound.dll" => Some(DSOUND.get_or_init(dsound::exports)),
        "gdi32.dll" => Some(GDI32.get_or_init(gdi32::exports)),
        "imm32.dll" => Some(IMM32.get_or_init(imm32::exports)),
        "kernel32.dll" => Some(KERNEL32.get_or_init(kernel32::exports)),
        "msvcr120.dll" => Some(MSVCR120.get_or_init(msvcr120::exports)),
        "msvfw32.dll" => Some(MSVFW32.get_or_init(msvfw32::exports)),
        "ole32.dll" => Some(OLE32.get_or_init(ole32::exports)),
        "rpcrt4.dll" => Some(RPCRT4.get_or_init(rpcrt4::exports)),
        "shell32.dll" => Some(SHELL32.get_or_init(shell32::exports)),
        "user32.dll" => Some(USER32.get_or_init(user32::exports)),
        "version.dll" => Some(VERSION.get_or_init(version::exports)),
        // GOG puts its own `_inmm.dll` in front of this one, to play the music of the disc from files: it is loaded from
        // the folder of the game, and plays with `waveOut`.
        "winmm.dll" => Some(WINMM.get_or_init(winmm::exports)),
        _ => None,
    }
}

/// Whether we have this DLL. A file with the same name in the folder of the game is then ignored, as in Windows.
pub fn has(dll: &str) -> bool {
    exports(dll).is_some()
}

pub fn find(dll: &str, function: &Function) -> Option<&'static Export> {
    match function {
        Function::Name(name) => exports(dll)?.iter().find(|export| export.name == name),
        Function::Ordinal(number) => {
            let name = name_of_ordinal(dll, *number)?;
            exports(dll)?.iter().find(|export| export.name == name)
        }
    }
}

/// The functions that games ask for by their number instead of their name.
fn name_of_ordinal(dll: &str, number: u16) -> Option<&'static str> {
    match (dll, number) {
        ("comctl32.dll", 17) => Some("InitCommonControls"),
        ("dplayx.dll", 2) => Some("DirectPlayEnumerateA"),
        ("dplayx.dll", 4) => Some("DirectPlayLobbyCreateA"),
        ("dsound.dll", 1) => Some("DirectSoundCreate"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_functions_are_found() {
        let name = |name: &str| Function::Name(name.to_owned());
        assert!(find("kernel32.dll", &name("ExitProcess")).is_some());
        assert!(find("kernel32.dll", &name("exitprocess")).is_none());
        assert!(find("user32.dll", &name("ExitProcess")).is_none());
        assert!(find("kernel32.dll", &Function::Ordinal(1)).is_none());
        let by_number = find("comctl32.dll", &Function::Ordinal(17)).map(|export| export.name);
        assert_eq!(by_number, Some("InitCommonControls"));
        let by_number = find("dplayx.dll", &Function::Ordinal(2)).map(|export| export.name);
        assert_eq!(by_number, Some("DirectPlayEnumerateA"));
        let by_number = find("dsound.dll", &Function::Ordinal(1)).map(|export| export.name);
        assert_eq!(by_number, Some("DirectSoundCreate"));
    }
}
