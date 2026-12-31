//! The menu of the game, below the one of WinTux: when it is shown, and what the game is told of it.

use std::io;

use wintux_core::input::Key;
use wintux_core::menu::Place;
use wintux_core::pixels::Picture;
use wintux_core::program_menu::{Click, ProgramMenu};

use super::Window;
use crate::api::user32;
use crate::win16;

impl Window {
    /// Whether a menu is open, of WinTux or of the game. The game does not hear of the mouse and of the controller then.
    pub(super) fn is_menu_open(&self) -> bool {
        self.menu.is_open() || self.program_menu.as_ref().is_some_and(|(_, menu)| menu.is_open())
    }

    /// Shows the menu as the game has it now, which may be none.
    pub(super) fn update_program_menu(&mut self) -> io::Result<()> {
        let shown = if win16::is_inside() { None } else { user32::shown_menu() };
        let size = (self.width, self.height);
        match (shown, &mut self.program_menu) {
            (None, None) => Ok(()),
            (Some((window, entries)), Some((before, menu))) if window == *before => {
                let was_open = menu.is_open();
                if !menu.update(entries, size) {
                    return Ok(());
                }
                if was_open && !menu.is_open() {
                    user32::menu_closed(window, None);
                }
                self.draw_menu()
            }
            (shown, _) => {
                self.close_program_menu();
                self.program_menu =
                    shown.map(|(window, entries)| (window, ProgramMenu::new(entries, self.menu.height(), size)));
                self.show_bar()
            }
        }
    }

    /// Opens the menu that the user asked for with the keys, if the game did not want them.
    pub(super) fn start_program_menu(&mut self) -> io::Result<()> {
        let Some((asked, letter)) = user32::menu_asked() else { return Ok(()) };
        // Alt may also be part of one of our shortcuts, or of one of the desktop.
        let is_alone = matches!(self.last_key, Some(Key::ALT | Key::F10));
        if self.is_full || self.is_menu_open() || self.has_question || letter.is_none() && !is_alone {
            return Ok(());
        }
        if let Some((window, menu)) =
            self.program_menu.as_mut().filter(|(window, _)| *window == asked && user32::takes_menu(asked))
            && menu.start(letter)
        {
            user32::menu_opened(*window, menu.opened());
            self.draw_menu()?;
        }
        Ok(())
    }

    /// A key was pressed. Returns whether it was for the menu of the game, which was open.
    pub(super) fn use_menu_key(&mut self, key: &Key) -> io::Result<bool> {
        if self.menu.is_open() {
            return Ok(false);
        }
        let Some((window, menu)) = self.program_menu.as_mut().filter(|(_, menu)| menu.is_open()) else {
            return Ok(false);
        };
        match menu.key(key.code, key.written[0].map(char::from)) {
            Click::Command(command) => user32::menu_closed(*window, Some(command)),
            _ if menu.is_open() => user32::menu_opened(*window, menu.opened()),
            _ => user32::menu_closed(*window, None),
        }
        self.draw_menu()?;
        Ok(true)
    }

    /// Returns whether it was open.
    pub(super) fn close_program_menu(&mut self) -> bool {
        let Some((window, menu)) = &mut self.program_menu else { return false };
        let was_open = menu.close();
        if was_open {
            user32::menu_closed(*window, None);
        }
        was_open
    }

    pub(super) fn draw_program_menus(&self) -> Vec<(Place, Picture)> {
        self.program_menu.as_ref().map(|(_, menu)| menu.draw_popups()).unwrap_or_default()
    }

    /// The mouse is at a position of the window. Returns whether something changed.
    pub(super) fn hover_program_menu(&mut self, x: u32, y: u32) -> bool {
        // The one of WinTux may be over it.
        if self.menu.is_open() {
            return false;
        }
        let Some((window, menu)) = &mut self.program_menu else { return false };
        let before = menu.opened();
        let has_changed = menu.hover(x, y);
        let opened = menu.opened();
        if !opened.is_empty() && opened != before {
            user32::menu_opened(*window, opened);
        }
        has_changed
    }

    /// A button of the mouse was pressed. Returns whether it was for the menu of the game.
    pub(super) fn press_program_menu(&mut self, x: u32, y: u32) -> bool {
        if self.menu.is_open() {
            return false;
        }
        // A box of the game is in the place of its picture, and has to be answered before.
        let has_question = self.has_question;
        let Some((window, menu)) = &mut self.program_menu else { return false };
        let is_waiting = has_question || !user32::takes_menu(*window);
        if is_waiting && menu.has(x, y) {
            return true;
        }
        let was_open = menu.is_open();
        match menu.press(x, y) {
            Click::Outside => return false,
            Click::Command(command) => user32::menu_closed(*window, Some(command)),
            Click::Inside if menu.is_open() => user32::menu_opened(*window, menu.opened()),
            Click::Inside if was_open => user32::menu_closed(*window, None),
            Click::Inside => {}
        }
        // The click that closes this menu may open one of WinTux.
        !was_open || y >= self.menu.height() || self.program_menu.as_ref().is_some_and(|(_, menu)| menu.has(x, y))
    }
}
