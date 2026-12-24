//! Exceptions raised by the program and what to do when none of its handlers wants one.

use crate::api::{Export, export};
use crate::exception;
use crate::guest::Address;

pub fn exports() -> Vec<Export> {
    vec![
        export("DebugBreak", 0, exception::debug_break as extern "stdcall" fn()),
        export("RaiseException", 16, exception::raise_exception as extern "stdcall" fn(_, _, _, _) -> _),
        export("RtlUnwind", 16, exception::rtl_unwind as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetUnhandledExceptionFilter", 4, set_filter as extern "stdcall" fn(_) -> _),
        export("UnhandledExceptionFilter", 4, unhandled as extern "stdcall" fn(_) -> _),
    ]
}

extern "stdcall" fn set_filter(filter: u32) -> u32 {
    exception::set_filter(filter)
}

extern "stdcall" fn unhandled(pointers: Address) -> i32 {
    exception::unhandled(pointers)
}
