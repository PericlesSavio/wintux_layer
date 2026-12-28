//! `imm32.dll`: the way of writing the languages of Asia (IME). As in a Windows without it, there is none.

#![deny(unsafe_code)]

use crate::api::error::TRUE;
use crate::api::{Export, export};

pub fn exports() -> Vec<Export> {
    vec![
        export("ImmGetCompositionStringW", 16, with_4 as extern "stdcall" fn(_, _, _, _) -> _),
        export("ImmGetConversionStatus", 12, with_3 as extern "stdcall" fn(_, _, _) -> _),
        export("ImmIsIME", 4, with_1 as extern "stdcall" fn(_) -> _),
        export("ImmSetCompositionFontW", 8, with_2 as extern "stdcall" fn(_, _) -> _),
        export("ImmSetConversionStatus", 12, with_3 as extern "stdcall" fn(_, _, _) -> _),
        export("ImmAssociateContext", 8, associate_context as extern "stdcall" fn(_, _) -> _),
        export("ImmCreateContext", 0, create_context as extern "stdcall" fn() -> _),
        export("ImmDestroyContext", 4, with_1 as extern "stdcall" fn(_) -> _),
        export("ImmGetCandidateListA", 16, with_4 as extern "stdcall" fn(_, _, _, _) -> _),
        export("ImmGetCompositionStringA", 16, with_4 as extern "stdcall" fn(_, _, _, _) -> _),
        export("ImmGetDescriptionA", 12, with_3 as extern "stdcall" fn(_, _, _) -> _),
        export("ImmGetOpenStatus", 4, with_1 as extern "stdcall" fn(_) -> _),
        export("ImmGetProperty", 8, with_2 as extern "stdcall" fn(_, _) -> _),
        export("ImmNotifyIME", 16, with_4 as extern "stdcall" fn(_, _, _, _) -> _),
        export("ImmSetCompositionStringA", 24, with_6 as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("ImmSetCompositionWindow", 8, with_2 as extern "stdcall" fn(_, _) -> _),
        export("ImmSetOpenStatus", 8, with_2 as extern "stdcall" fn(_, _) -> _),
        export("ImmGetContext", 4, get_context as extern "stdcall" fn(_) -> _),
        export("ImmReleaseContext", 8, release_context as extern "stdcall" fn(_, _) -> _),
    ]
}

extern "stdcall" fn create_context() -> u32 {
    0
}

// Nothing can be asked of the others, nor done with them: zero is a failure, or an empty text, in all of them.

extern "stdcall" fn with_1(_: u32) -> u32 {
    0
}

extern "stdcall" fn with_2(_: u32, _: u32) -> u32 {
    0
}

extern "stdcall" fn with_3(_: u32, _: u32, _: u32) -> u32 {
    0
}

extern "stdcall" fn with_4(_: u32, _: u32, _: u32, _: u32) -> u32 {
    0
}

extern "stdcall" fn with_6(_: u32, _: u32, _: u32, _: u32, _: u32, _: u32) -> u32 {
    0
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
