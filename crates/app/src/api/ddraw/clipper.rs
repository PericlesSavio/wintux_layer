//! The clippers, which only say what window is drawn on.

use crate::api::com::{Failure, code, count, free, new_object, query_interface};
use crate::api::{Interface, export};
use crate::display::{Clipper, Display};
use crate::guest::Address;
use crate::state;

const CLIPPER: Interface = Interface {
    name: "IDirectDrawClipper",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetClipList",
        "GetHWnd",
        "Initialize",
        "IsClipListChanged",
        "SetClipList",
        "SetHWnd",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, clipper_add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, clipper_release as extern "stdcall" fn(_) -> _),
            export("GetHWnd", 8, get_clipper_window as extern "stdcall" fn(_, _) -> _),
            export("SetHWnd", 12, set_clipper_window as extern "stdcall" fn(_, _, _) -> _),
        ]
    },
};

pub(super) extern "stdcall" fn create_clipper(_draw: u32, _flags: u32, to: Address, _outer: u32) -> u32 {
    code(new_object(&CLIPPER).and_then(|object| {
        state::get().display().clippers.insert(object, Clipper { users: 1, window: 0 });
        Ok(to.write_u32(object)?)
    }))
}

extern "stdcall" fn clipper_add_ref(clipper: u32) -> u32 {
    count(state::get().display().clippers.get_mut(&clipper).map(|clipper| &mut clipper.users), true)
}

extern "stdcall" fn clipper_release(clipper: u32) -> u32 {
    release_clipper(&mut state::get().display(), clipper)
}

pub(super) fn release_clipper(display: &mut Display, clipper: u32) -> u32 {
    let left = count(display.clippers.get_mut(&clipper).map(|clipper| &mut clipper.users), false);
    if left == 0 && display.clippers.remove(&clipper).is_some() {
        free(clipper);
    }
    left
}

extern "stdcall" fn set_clipper_window(clipper: u32, _flags: u32, window: u32) -> u32 {
    let mut display = state::get().display();
    let found = display.clippers.get_mut(&clipper).map(|clipper| clipper.window = window);
    code(found.ok_or(Failure::INVALID_OBJECT))
}

extern "stdcall" fn get_clipper_window(clipper: u32, to: Address) -> u32 {
    let window = state::get().display().clippers.get(&clipper).map(|clipper| clipper.window);
    code(window.ok_or(Failure::INVALID_OBJECT).and_then(|window| Ok(to.write_u32(window)?)))
}

/// The clipper of a surface, which then has one more user.
pub(super) extern "stdcall" fn get_clipper(surface: u32, to: Address) -> u32 {
    let mut display = state::get().display();
    let found = match display.surfaces.get(&surface) {
        Some(surface) => surface.clipper.ok_or(Failure::NO_CLIPPER),
        None => Err(Failure::INVALID_OBJECT),
    };
    code(found.and_then(|clipper| {
        to.write_u32(clipper).map_err(|_| Failure::INVALID_PARAMETERS)?;
        count(display.clippers.get_mut(&clipper).map(|clipper| &mut clipper.users), true);
        Ok(())
    }))
}

pub(super) extern "stdcall" fn set_clipper(surface: u32, clipper: u32) -> u32 {
    let mut display = state::get().display();
    let new = (clipper != 0).then_some(clipper);
    if new.is_some_and(|new| count(display.clippers.get_mut(&new).map(|clipper| &mut clipper.users), true) == 0) {
        return code(Err(Failure::INVALID_OBJECT));
    }
    let old = display.surfaces.get_mut(&surface).map(|surface| std::mem::replace(&mut surface.clipper, new));
    let result = match (old, new) {
        (None, _) => Err(Failure::INVALID_OBJECT),
        (Some(None), None) => Err(Failure::NO_CLIPPER),
        (Some(_), _) => Ok(()),
    };
    // As in `set_palette`.
    if let Some(unused) = old.unwrap_or(new) {
        release_clipper(&mut display, unused);
    }
    code(result)
}
