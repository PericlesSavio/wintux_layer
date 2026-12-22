//! The menu above the game: when it is shown, and what its choices do.

use std::ffi::OsString;
use std::io;

use wintux_core::input::{Action, Button, Input};
use wintux_core::menu::{Click, Place, Texts};

use super::open::Wanted;
use super::{Part, Window};
use crate::{clock, report, run, state};

/// The language of the user, by the variables that say it, in the order of Linux.
pub fn language() -> String {
    let variables = ["LC_ALL", "LC_MESSAGES", "LANG"];
    let value = variables.into_iter().filter_map(std::env::var_os).find(|value| !value.is_empty());
    value.map(OsString::into_string).and_then(Result::ok).unwrap_or_default()
}

impl Window {
    /// Shows the bar, or hides it in the full screen, and gives the rest of the window to the game.
    pub(super) fn show_bar(&mut self) -> io::Result<()> {
        self.menu.close();
        self.top = if self.is_full { 0 } else { self.menu.height() };
        self.is_in_menu = false;
        self.must_repeat = true;
        self.draw_menu()
    }

    /// Shows the menu as it is now.
    pub(super) fn draw_menu(&mut self) -> io::Result<()> {
        // It may have been turned on by itself.
        self.menu.disc_in_registry = crate::api::advapi32::disc_in_registry();
        let volume = state::get().sound().volume.percent();
        let bar = (!self.is_full).then(|| self.menu.draw_bar(self.width));
        let place = Place { x: 0, y: 0, width: self.width, height: self.menu.height() };
        self.screen.show_part(Part::Bar, bar.as_ref().map(|picture| (place, picture)))?;
        let popup = self.menu.draw_popup(volume);
        self.screen.show_part(Part::Popup, popup.as_ref().map(|(place, picture)| (*place, picture)))
    }

    /// Closes the menu. Returns whether it was open.
    pub(super) fn close_menu(&mut self) -> io::Result<bool> {
        let was_open = self.menu.close();
        if was_open {
            self.draw_menu()?;
        }
        Ok(was_open)
    }

    /// The mouse moved. Returns whether it is in the menu, where the game does not see it.
    pub(super) fn move_in_menu(&mut self, x: i32, y: i32) -> io::Result<bool> {
        // What started in the game ends there, such as choosing many soldiers.
        if self.is_full || !self.game_buttons.is_empty() {
            return Ok(false);
        }
        let has_changed = match (u32::try_from(x), u32::try_from(y)) {
            (Ok(x), Ok(y)) => self.menu.hover(x, y),
            _ => false,
        };
        let is_inside = self.menu.is_open() || y < self.top.cast_signed();
        if has_changed {
            self.draw_menu()?;
        }
        if is_inside && !self.is_in_menu {
            // On its way here the mouse may have been seen at the edge, where the map moves. It must not stay there.
            const NEAR_THE_EDGE: i32 = 16;
            if let Some(Input::Pointer { x, .. }) = self.pointer(x, y) {
                let pointer = Input::Pointer { x, y: NEAR_THE_EDGE };
                state::get().windows().receive(pointer, clock::milliseconds());
            }
        }
        self.is_in_menu = is_inside;
        Ok(is_inside)
    }

    /// A button was pressed or released. Returns whether it was in the menu.
    pub(super) fn click_menu(&mut self, button: Button, is_down: bool, x: i32, y: i32) -> io::Result<bool> {
        if !is_down {
            let pressed = self.game_buttons.len();
            self.game_buttons.retain(|&other| other != button);
            return Ok(self.game_buttons.len() == pressed);
        }
        let is_free = !self.is_full && self.game_buttons.is_empty();
        let click = match (u32::try_from(x), u32::try_from(y)) {
            (Ok(x), Ok(y)) if is_free => self.menu.press(x, y),
            _ => Click::Outside,
        };
        match click {
            Click::Outside => {
                self.game_buttons.push(button);
                return Ok(false);
            }
            Click::Inside => self.draw_menu()?,
            Click::Do(action) => {
                self.draw_menu()?;
                self.act(action)?;
            }
        }
        Ok(true)
    }

    /// Does what the user asked, with the menu or with a shortcut.
    pub(super) fn act(&mut self, action: Action) -> io::Result<()> {
        match action {
            Action::Volume(change) => {
                let percent = {
                    let mut sound = state::get().sound();
                    sound.volume.change(change);
                    sound.volume.percent()
                };
                eprintln!("wintux: volume {percent}%");
                self.set_title(&format!(" - volume {percent}%"))?;
                self.draw_menu()
            }
            Action::FullScreen => self.change_screen(),
            Action::Open => self.choose(Wanted::Game),
            Action::Disc => self.choose(Wanted::Disc),
            Action::DiscFolder => self.choose(Wanted::DiscFolder),
            Action::Restart => self.restart(),
            Action::About => self.show_about(),
            Action::DiscInRegistry => {
                let is_on = !crate::api::advapi32::disc_in_registry();
                crate::api::advapi32::decide_disc_in_registry(Some(is_on));
                self.menu.disc_in_registry = is_on;
                if let Err(error) = run::save_disc_in_registry(is_on, &state::get().program.file) {
                    eprintln!("wintux: the fix was not saved: {error}");
                }
                // A game that asks for its disc looks for it again.
                if crate::api::user32::is_waiting() {
                    crate::api::user32::try_again();
                }
                let mark = if is_on { "[x]" } else { "[ ]" };
                self.set_title(&format!(" - {mark} {}", Texts::of(&language()).disc_in_registry))
            }
            Action::Save => {
                let result = run::save_current(!self.is_full);
                if let Err(error) = &result {
                    eprintln!("wintux: {error}");
                }
                let texts = Texts::of(&language());
                self.set_title(&format!(" - {}", if result.is_ok() { texts.saved } else { texts.not_saved }))
            }
            Action::Quit => report::end(0),
        }
    }

    /// Goes to the full screen, or to the window again.
    fn change_screen(&mut self) -> io::Result<()> {
        self.is_full = !self.is_full;
        self.screen.set_full(self.is_full)?;
        self.show_bar()
    }
}
