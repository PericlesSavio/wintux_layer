//! Windows and messages.

mod application;
pub mod bars;
mod boxes;
mod classes;
mod controls;
mod desktop;
mod dialogs;
mod edit;
mod focus;
mod frames;
mod groups;
mod keyboard;
mod leftovers;
mod lists;
mod menus;
mod message_box;
mod modes;
mod painting;
mod places;
mod pointer;
mod queue;
mod rects;
mod relations;
mod resources;
mod rich;
mod system;
mod text;
mod wide;
mod windows;

pub use dialogs::{is_waiting, try_again};
pub use frames::learn_of;
pub use menus::{menu_asked, menu_closed, menu_opened, shown_menu, takes_menu};
pub use message_box::{tell_about, tell_user};
pub use painting::paint_all;
pub use places::{cover_screen, tell_screen};
pub use system::system_color;

use crate::api::Export;
use crate::api::error::Error;
use crate::state;
use crate::teb;
use crate::thread;

pub fn exports() -> Vec<Export> {
    [
        application::exports(),
        bars::exports(),
        boxes::exports(),
        classes::exports(),
        desktop::exports(),
        dialogs::exports(),
        focus::exports(),
        groups::exports(),
        keyboard::exports(),
        leftovers::exports(),
        menus::exports(),
        message_box::exports(),
        modes::exports(),
        painting::exports(),
        places::exports(),
        pointer::exports(),
        queue::exports(),
        rects::exports(),
        relations::exports(),
        resources::exports(),
        system::exports(),
        text::exports(),
        wide::exports(),
        windows::exports(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn thread() -> u32 {
    teb::get(teb::THREAD_ID)
}

fn exists(window: u32) -> Result<(), Error> {
    state::get().windows().get(window).map(|_| ()).ok_or(Error::INVALID_WINDOW_HANDLE)
}
