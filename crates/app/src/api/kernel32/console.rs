//! The console, the window of the programs in text mode, and the pipes between programs. A game has neither: the
//! library of C of some games asks for these functions, and gets the answer of a program without a console.

use super::characters::get_oem_cp;
use crate::api::error::{Error, TRUE, success};
use crate::api::{Export, export};
use crate::guest::Address;

pub fn exports() -> Vec<Export> {
    vec![
        export("Beep", 8, beep as extern "stdcall" fn(_, _) -> _),
        export("CreatePipe", 16, no_pipe as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetConsoleCP", 0, get_oem_cp as extern "stdcall" fn() -> _),
        export("GetConsoleMode", 8, no_console_2 as extern "stdcall" fn(_, _) -> _),
        export("GetConsoleOutputCP", 0, get_oem_cp as extern "stdcall" fn() -> _),
        export("GetConsoleScreenBufferInfo", 8, no_console_2 as extern "stdcall" fn(_, _) -> _),
        export("GetLargestConsoleWindowSize", 4, no_size as extern "stdcall" fn(_) -> _),
        export("ReadConsoleOutputCharacterA", 20, no_console_5 as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("SetConsoleScreenBufferSize", 8, no_console_2 as extern "stdcall" fn(_, _) -> _),
        export("SetConsoleWindowInfo", 12, no_console_3 as extern "stdcall" fn(_, _, _) -> _),
        export("WriteConsoleInputA", 16, no_console_4 as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetNumberOfConsoleInputEvents", 8, no_console_2 as extern "stdcall" fn(_, _) -> _),
        export("PeekConsoleInputA", 16, no_console_input as extern "stdcall" fn(_, _, _, _) -> _),
        export("PeekNamedPipe", 24, no_pipe_to_read as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("ReadConsoleA", 20, no_console_5 as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("ReadConsoleInputA", 16, no_console_input as extern "stdcall" fn(_, _, _, _) -> _),
        export("ReadConsoleInputW", 16, no_console_input as extern "stdcall" fn(_, _, _, _) -> _),
        export("ReadConsoleW", 20, no_console_5 as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("SetConsoleMode", 8, no_console_2 as extern "stdcall" fn(_, _) -> _),
        export("WriteConsoleA", 20, no_console_5 as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("WriteConsoleW", 20, no_console_5 as extern "stdcall" fn(_, _, _, _, _) -> _),
    ]
}

/// The speaker inside the computer stays silent.
extern "stdcall" fn beep(_frequency: u32, _milliseconds: u32) -> i32 {
    TRUE
}

extern "stdcall" fn no_console_2(_: u32, _: u32) -> i32 {
    success(Err(Error::INVALID_HANDLE))
}

/// There is no console, so nothing was typed in it. Broken Sword looks only at how many events there are, and not at
/// the failure.
extern "stdcall" fn no_console_input(console: u32, events: u32, room: u32, count: Address) -> i32 {
    // An address that is not good changes nothing: the function fails anyway.
    let _ = count.write_u32(0);
    no_console_4(console, events, room, count.0)
}

extern "stdcall" fn no_console_3(_: u32, _: u32, _: u32) -> i32 {
    success(Err(Error::INVALID_HANDLE))
}

/// A size of zero by zero is a failure.
extern "stdcall" fn no_size(_console: u32) -> u32 {
    success(Err(Error::INVALID_HANDLE)).cast_unsigned()
}

extern "stdcall" fn no_console_4(_: u32, _: u32, _: u32, _: u32) -> i32 {
    success(Err(Error::INVALID_HANDLE))
}

extern "stdcall" fn no_console_5(_: u32, _: u32, _: u32, _: u32, _: u32) -> i32 {
    success(Err(Error::INVALID_HANDLE))
}

extern "stdcall" fn no_pipe(_reading: u32, _writing: u32, _security: u32, _size: u32) -> i32 {
    success(Err(Error::CALL_NOT_IMPLEMENTED))
}

extern "stdcall" fn no_pipe_to_read(_: u32, _: u32, _: u32, _: u32, _: u32, _: u32) -> i32 {
    success(Err(Error::INVALID_HANDLE))
}
