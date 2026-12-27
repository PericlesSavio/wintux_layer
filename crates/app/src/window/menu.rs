//! The menu above the game: when it is shown, and what its choices do.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

use wintux_core::input::{Action, Button, Input, Key, Modifiers};
use wintux_core::keys::{self, Combo, Keys, Name};
use wintux_core::menu::{Click, Place, Texts};
use wintux_core::{folders, png};

use super::open::Wanted;
use super::{HAS_NO_PROFILE, Part, RETURNS, Window};
use crate::cli::Options;
use crate::settings::Section;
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
        if self.shelf.is_none() {
            self.menu.disc_in_registry = crate::api::advapi32::disc_in_registry();
        }
        let volume = self.volume().percent();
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
        let changes_profile = matches!(
            action,
            Action::Volume(_)
                | Action::FullScreen
                | Action::HidePointer
                | Action::DiscInRegistry
                | Action::Disc
                | Action::DiscFolder
                | Action::Save
        );
        if changes_profile {
            HAS_NO_PROFILE.store(false, Ordering::Relaxed);
        }
        match action {
            Action::Volume(change) => {
                self.change_shelf_volume(change)?;
                let percent = if self.shelf.is_some() {
                    self.volume().percent()
                } else {
                    let mut sound = state::get().sound();
                    sound.volume.change(change);
                    sound.volume.percent()
                };
                eprintln!("wintux: volume {percent}%");
                // Seen over the game, also in the full screen.
                const SHOWN_FOR: std::time::Duration = std::time::Duration::from_millis(1500);
                self.volume_until = Some(std::time::Instant::now() + SHOWN_FOR);
                self.draw_menu()
            }
            Action::FullScreen if self.shelf.is_some() => {
                let is_full = !self.menu.starts_full;
                self.change_profile(&Options { window: Some(!is_full), ..Options::default() }).map(drop)
            }
            Action::HidePointer if self.shelf.is_some() => {
                let hide_pointer = Some(!self.menu.hide_pointer);
                self.change_profile(&Options { hide_pointer, ..Options::default() }).map(drop)
            }
            Action::DiscInRegistry if self.shelf.is_some() => {
                let disc_in_registry = Some(!self.menu.disc_in_registry);
                self.change_profile(&Options { disc_in_registry, ..Options::default() }).map(drop)
            }
            // Nothing to save the picture of.
            Action::Capture if self.shelf.is_some() => Ok(()),
            Action::DeleteProfile if self.shelf.is_some() => self.forget_chosen(true),
            Action::DeleteProfile => {
                let result = run::delete_profile(&Section::of(&state::get().program.file), true);
                if let Err(error) = &result {
                    eprintln!("wintux: {error}");
                    return self.set_title(&format!(" - {}", self.menu.texts.not_saved));
                }
                HAS_NO_PROFILE.store(true, Ordering::Relaxed);
                self.set_title(&format!(" - {}", self.menu.texts.deleted))
            }
            Action::OpenChosen => self.open_from_shelf(),
            Action::RenameChosen => self.ask_name(),
            Action::ShowProperties => self.show_properties(),
            Action::RemoveChosen => self.forget_chosen(false),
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
            Action::HidePointer => {
                let is_hidden = !super::hides_pointer();
                super::set_hides_pointer(is_hidden);
                self.menu.hide_pointer = is_hidden;
                let mark = if is_hidden { "[x]" } else { "[ ]" };
                self.set_title(&format!(" - {mark} {}", Texts::of(&language()).hide_pointer))
            }
            Action::Save => {
                let result = run::save_current();
                if let Err(error) = &result {
                    eprintln!("wintux: {error}");
                }
                let texts = Texts::of(&language());
                self.set_title(&format!(" - {}", if result.is_ok() { texts.saved } else { texts.not_saved }))
            }
            Action::Quit => {
                RETURNS.store(false, Ordering::Relaxed);
                report::end(0)
            }
            Action::CloseGame => self.close(true),
            Action::ChangeShortcut(name) => {
                self.changing = Some(name);
                let texts = self.menu.texts;
                let more = format!(" - {} {} ({})", texts.press_keys, self.menu.shortcut_name(name), texts.esc_cancels);
                self.set_title(&more)
            }
            Action::DefaultShortcuts => self.set_keys(Keys::default()),
            Action::Capture => {
                let texts = Texts::of(&language());
                let more = match capture() {
                    Ok(file) => {
                        eprintln!("wintux: picture saved in {}", file.display());
                        format!(" - {} {}", texts.captured, file.display())
                    }
                    Err(error) => {
                        eprintln!("wintux: the picture was not saved: {error}");
                        format!(" - {}", texts.not_captured)
                    }
                };
                self.set_title(&more)
            }
        }
    }

    /// Takes the keys that the user presses for a shortcut, until one that is not Ctrl or Alt. Esc gives up.
    pub(super) fn choose_keys(&mut self, name: Name, key: &Key, is_down: bool, modifiers: Modifiers) -> io::Result<()> {
        if !is_down || keys::is_modifier(key.code) {
            return Ok(());
        }
        // Its release is not for the game either.
        self.shortcuts.hold(key);
        self.changing = None;
        if key.code == keys::ESCAPE {
            return self.set_title("");
        }
        let mut chosen = self.shortcuts.keys;
        chosen.change(name, Combo { control: modifiers.control, alt: modifiers.alt, code: key.code });
        self.set_keys(chosen)
    }

    /// Uses these keys for the shortcuts, and saves them for all the games.
    fn set_keys(&mut self, chosen: Keys) -> io::Result<()> {
        self.shortcuts.keys = chosen;
        self.menu.keys = chosen;
        self.draw_menu()?;
        let texts = self.menu.texts;
        match save_keys(&chosen) {
            Ok(()) => self.set_title(&format!(" - {}", texts.saved)),
            Err(error) => {
                eprintln!("wintux: {error}");
                self.set_title(&format!(" - {}", texts.not_saved))
            }
        }
    }

    /// Goes to the full screen, or to the window again.
    fn change_screen(&mut self) -> io::Result<()> {
        self.is_full = !self.is_full;
        super::IS_FULL.store(self.is_full, std::sync::atomic::Ordering::Relaxed);
        self.screen.set_full(self.is_full)?;
        self.show_bar()
    }
}

/// Saves the picture of the game, with its cursor, in the folder of pictures of the user.
fn capture() -> Result<PathBuf, String> {
    let state = state::get();
    let mut picture = state.display().picture().ok_or("nothing is on the screen")?;
    let drawn = state.windows().drawn_cursor().filter(|_| !super::hides_pointer());
    if let Some((cursor, position)) = drawn {
        cursor.draw(&mut picture, position);
    }
    let view = {
        let windows = state.windows();
        state.display().view(&windows)
    };
    if let Some(view) = view {
        picture = picture.part(view.x, view.y, view.width, view.height);
    }
    let folder = pictures_folder().ok_or("no folder for pictures")?.join("wintux");
    let file = folder.join(report::dated_name(&state.program.file, "png").ok_or("no date")?);
    std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::write(&file, png::encode(&picture)))
        .map_err(|error| format!("{}: {error}", file.display()))?;
    Ok(file)
}

/// The folder of pictures that the desktop gives, such as `~/Pictures`, in the language of the user.
fn pictures_folder() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let config = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
    let text = std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    Some(folders::pictures(&text, &home))
}

/// The file of the keys of the shortcuts, for all the games: `~/.config/wintux/shortcuts.conf`.
fn keys_file() -> Option<PathBuf> {
    let variable = |name| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
    let folder = variable("XDG_CONFIG_HOME").or_else(|| Some(variable("HOME")?.join(".config")))?;
    Some(folder.join("wintux/shortcuts.conf"))
}

/// The keys that the user chose, and the first ones for what the file does not have.
pub fn read_keys() -> Keys {
    let Some(file) = keys_file() else { return Keys::default() };
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let (keys, wrong) = Keys::read(&text);
    for wrong in wrong {
        eprintln!("wintux: {}: {wrong}", file.display());
    }
    keys
}

fn save_keys(chosen: &Keys) -> Result<(), String> {
    let file = keys_file().ok_or("no folder for settings")?;
    let result =
        file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&file, chosen.write()));
    result.map_err(|error| format!("{}: {error}", file.display()))
}
