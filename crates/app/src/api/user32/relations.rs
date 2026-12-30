//! Which window is inside, over or beside another one.

use super::frames;
use crate::api::error::{Error, FALSE, TRUE, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::messages::WS_CHILD;
use crate::{state, teb};

pub fn exports() -> Vec<Export> {
    vec![
        export("GetLastActivePopup", 4, last_active_popup as extern "stdcall" fn(_) -> _),
        export("GetTopWindow", 4, get_top_window as extern "stdcall" fn(_) -> _),
        export("GetWindow", 8, get_window as extern "stdcall" fn(_, _) -> _),
        export("GetWindowThreadProcessId", 8, get_window_thread_process_id as extern "stdcall" fn(_, _) -> _),
        export("GetParent", 4, get_parent as extern "stdcall" fn(_) -> _),
        export("IsChild", 8, is_child as extern "stdcall" fn(_, _) -> _),
    ]
}

/// The window that it is inside of, or the one that owns it.
extern "stdcall" fn get_parent(window: u32) -> u32 {
    let owner = state::get().windows().get(window).map_or(0, |found| found.whole.owner);
    if owner != 0 {
        return owner;
    }
    let parent = state::get().windows().get(window).map(|found| found.parent);
    value_or(0, parent.ok_or(Error::INVALID_WINDOW_HANDLE))
}

/// Whether the window is inside the other one, directly or not.
extern "stdcall" fn is_child(parent: u32, window: u32) -> i32 {
    let mut windows = state::get().windows();
    let mut current = window;
    while let Some(found) = windows.get(current) {
        if found.style & WS_CHILD == 0 || found.parent == 0 {
            return FALSE;
        }
        if found.parent == parent {
            return TRUE;
        }
        current = found.parent;
    }
    FALSE
}

/// The first window of the screen, or of inside another one.
extern "stdcall" fn get_top_window(parent: u32) -> u32 {
    let windows = state::get().windows();
    let found = if parent == 0 { windows.below(None) } else { windows.children(parent).last().copied() };
    found.unwrap_or(0)
}

/// `GetWindow` when the windows have an order.
fn related(window: u32, relation: u32) -> u32 {
    let mut windows = state::get().windows();
    let Some((style, parent, owner)) = windows.get(window).map(|found| (found.style, found.parent, found.whole.owner))
    else {
        return 0;
    };
    let mut beside = if style & WS_CHILD == 0 { windows.of_screen() } else { windows.children(parent) };
    // From the one in front.
    beside.reverse();
    let at = beside.iter().position(|&other| other == window);
    let found = match relation {
        0 => beside.first().copied(),
        1 => beside.last().copied(),
        2 => at.and_then(|at| beside.get(at + 1)).copied(),
        3 => at.and_then(|at| beside.get(at.checked_sub(1)?)).copied(),
        4 => Some(owner),
        5 => windows.children(window).last().copied(),
        _ => None,
    };
    found.unwrap_or(0)
}

extern "stdcall" fn get_window(window: u32, relation: u32) -> u32 {
    if frames::is_whole() {
        return related(window, relation);
    }
    const NEXT: u32 = 2;
    const INSIDE: u32 = 5;
    if relation == INSIDE {
        // The one in front, which is the newest.
        return state::get().windows().children(window).last().copied().unwrap_or(0);
    }
    if relation == NEXT
        && let Some(next) = state::get().windows().next_inside(window)
    {
        return next.unwrap_or(0);
    }
    if relation != NEXT {
        state::get().report.add_not_found(format!("user32.dll: GetWindow with the relation {relation}"));
        return 0;
    }
    state::get().windows().below(Some(window)).unwrap_or(0)
}

/// Returns the thread, and writes the program, of who created a window.
extern "stdcall" fn get_window_thread_process_id(window: u32, process: Address) -> u32 {
    let owner = state::get().windows().get(window).map(|window| window.thread);
    value_or(
        0,
        owner.ok_or(Error::INVALID_WINDOW_HANDLE).and_then(|owner| {
            if process != Address(0) {
                process.write_u32(teb::get(teb::PROCESS_ID))?;
            }
            Ok(owner)
        }),
    )
}

/// The windows of the game do not open others that stay over them.
extern "stdcall" fn last_active_popup(window: u32) -> u32 {
    window
}
