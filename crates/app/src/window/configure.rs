//! The box where the settings are changed, over the game or over the grid: what it starts with, what the user does in it,
//! and what its values do when they are saved.

use std::io;
use std::sync::atomic::Ordering;

use wintux_core::controller::ChosenControls;
use wintux_core::input;
use wintux_core::menu::Place;
use wintux_core::settings_box::{SettingsBox, Told, Values};
use wintux_core::sound::Volume;

use super::menu::save_keys;
use super::{Event, HAS_NO_PROFILE, Window, shelf};
use crate::cli::Options;
use crate::settings::Section;
use crate::{clock, pads, run, state, win16};

impl Window {
    /// Opens the box with the settings of the game that runs or, in the grid, of the one that is chosen or of new games.
    pub(super) fn open_settings(&mut self) -> io::Result<()> {
        let game = if self.shelf.is_some() {
            self.chosen_name()
        } else {
            Some(shelf::name_of(shelf::open_settings().as_ref(), &Section::of(&state::get().program.file)))
        };
        let values = if self.shelf.is_some() { self.chosen_values() } else { self.values_now() };
        let chosen = self.chosen_section().map(|section| section.written);
        let is_win16 = win16::is_inside() || chosen.is_some_and(|program| win16::is_program(&program));
        let settings = SettingsBox::new(self.menu.texts, game, self.menu.disc.clone(), values);
        self.settings = Some(settings.of_win16(is_win16));
        // What was pressed in the game is not released there any more.
        self.game_buttons.clear();
        self.is_in_menu = true;
        if win16::is_inside() {
            win16::leave();
        } else {
            state::get().windows().release_all(clock::milliseconds());
        }
        self.draw_menu()
    }

    /// How the game that runs is.
    fn values_now(&self) -> Values {
        Values {
            volume: self.volume().percent(),
            is_full: self.is_full,
            hide_pointer: super::hides_pointer(),
            show_performance: super::shows_performance(),
            disc_in_registry: crate::api::advapi32::disc_in_registry(),
            win16_inside: self.menu.win16_inside,
            controls: pads::controls(),
            keys: self.shortcuts.keys,
        }
    }

    pub(super) fn settings_place(&self) -> Option<Place> {
        self.settings.as_ref().map(|settings| settings.place(self.top, self.area()))
    }

    /// While the box is open, everything that the user does is for it. Returns whether this was.
    pub(super) fn use_settings(&mut self, event: Event) -> io::Result<bool> {
        let Some(place) = self.settings_place() else { return Ok(false) };
        let Some(settings) = &mut self.settings else { return Ok(false) };
        let inside = |x: i32, y: i32| {
            let part = |at: i32, first: u32| u32::try_from(at).ok()?.checked_sub(first);
            Some((part(x, place.x)?, part(y, place.y)?))
        };
        let waited = settings.waits_for_controller();
        let told = match event {
            Event::Key { position, written, is_down, modifiers, has_num_lock, .. } => {
                let Some(key) = input::key_at(position, written, has_num_lock) else { return Ok(true) };
                let told = settings.key(&key, is_down, modifiers);
                if is_down && matches!(told, Told::Save | Told::Cancel) {
                    // Its release is not for the game either.
                    self.shortcuts.hold(&key);
                }
                told
            }
            Event::Button { button, is_down: true, x, y } => settings.press(button, inside(x, y)),
            Event::Button { .. } => settings.release(),
            Event::Pointer { x, y } => {
                // Its position on the bar of the volume counts outside too.
                let from = |at: i32, first: u32| (at - first.cast_signed()).max(0).cast_unsigned();
                self.is_outside = false;
                if settings.hover(from(x, place.x), from(y, place.y)) { Told::Changed } else { Told::Nothing }
            }
            Event::PointerLeft { .. } => {
                self.is_outside = true;
                Told::Nothing
            }
            Event::Wheel(_) => Told::Nothing,
            _ => return Ok(false),
        };
        match (waited, settings.waits_for_controller()) {
            (false, true) => pads::start_choosing(),
            (true, false) => pads::stop_choosing(),
            _ => {}
        }
        match told {
            Told::Nothing => {}
            Told::Changed => {
                self.hear_volume(settings_volume(self.settings.as_ref()));
                self.draw_menu()?;
            }
            Told::Save => self.close_settings(true)?,
            Told::Cancel => self.close_settings(false)?,
        }
        Ok(true)
    }

    /// Takes the button of the controller that the user presses for one of the joystick.
    pub(super) fn choose_button(&mut self) -> io::Result<()> {
        let Some(settings) = self.settings.as_mut().filter(|settings| settings.waits_for_controller()) else {
            return Ok(());
        };
        let Some(button) = pads::chosen() else { return Ok(()) };
        settings.choose_button(button);
        self.draw_menu()
    }

    /// The volume is the only one that is used at once, to hear it.
    fn hear_volume(&self, percent: Option<u8>) {
        if self.shelf.is_some() {
            return;
        }
        let mut sound = state::get().sound();
        if let Some(percent) = percent
            && sound.volume.percent() != percent
        {
            sound.volume = Volume::new(percent);
            win16::set_volume(percent);
        }
    }

    fn close_settings(&mut self, is_saved: bool) -> io::Result<()> {
        let Some(settings) = self.settings.take() else { return Ok(()) };
        pads::stop_choosing();
        self.must_repeat = true;
        let (before, now) = (*settings.before(), settings.values);
        if !is_saved {
            self.hear_volume(Some(before.volume));
            return self.draw_menu();
        }
        let keys = if before.keys == now.keys { Ok(()) } else { save_keys(&now.keys) };
        self.shortcuts.keys = now.keys;
        self.menu.keys = now.keys;
        let inside =
            if before.win16_inside == now.win16_inside { Ok(()) } else { win16::save_inside(now.win16_inside) };
        if inside.is_ok() {
            self.menu.win16_inside = now.win16_inside;
        }
        let is_running = self.shelf.is_none();
        let saved = if is_running {
            self.use_values(&before, &now)?;
            run::save_current().and_then(|()| {
                let is_same = before.disc_in_registry == now.disc_in_registry;
                let file = &state::get().program.file;
                if is_same { Ok(()) } else { run::save_disc_in_registry(now.disc_in_registry, file) }
            })
        } else {
            self.save_chosen(&changes(&before, &now))?
        };
        self.draw_menu()?;
        let texts = self.menu.texts;
        let result = keys.and(inside).and(saved);
        if let Err(error) = &result {
            eprintln!("wintux: {error}");
        }
        if is_running && before.disc_in_registry != now.disc_in_registry && crate::api::user32::is_waiting() {
            // A game that asks for its disc looks for it again.
            crate::api::user32::try_again();
        }
        self.set_title(&format!(" - {}", if result.is_ok() { texts.saved } else { texts.not_saved }))
    }

    /// The game that runs is like this from now on.
    fn use_values(&mut self, before: &Values, now: &Values) -> io::Result<()> {
        HAS_NO_PROFILE.store(false, Ordering::Relaxed);
        super::set_hides_pointer(now.hide_pointer);
        super::set_shows_performance(now.show_performance);
        pads::set_controls(now.controls);
        if before.disc_in_registry != now.disc_in_registry {
            crate::api::advapi32::decide_disc_in_registry(Some(now.disc_in_registry));
        }
        if self.is_full != now.is_full { self.change_screen() } else { Ok(()) }
    }
}

fn settings_volume(settings: Option<&SettingsBox>) -> Option<u8> {
    settings.map(|settings| settings.values.volume)
}

/// Only what changed is saved: the rest goes on being the same as in new games.
fn changes(before: &Values, now: &Values) -> Options {
    fn changed<T: PartialEq>(before: T, now: T) -> Option<T> {
        (before != now).then_some(now)
    }
    Options {
        volume: changed(before.volume, now.volume),
        window: changed(!before.is_full, !now.is_full),
        hide_pointer: changed(before.hide_pointer, now.hide_pointer),
        show_performance: changed(before.show_performance, now.show_performance),
        disc_in_registry: changed(before.disc_in_registry, now.disc_in_registry),
        controls: ChosenControls::changes(&before.controls, &now.controls),
        ..Options::default()
    }
}
