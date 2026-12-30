//! What the user chooses for the controllers in each game, and how it is written in the settings. A new choice only has to
//! be added here, and to the box where it is changed.

use crate::pad::{Buttons, Keys, Mode, MouseSpeed};

const MODE: &str = "controller";
const BUTTONS: &str = "controller-buttons";
const KEYS: &str = "controller-keys";
const MOUSE: &str = "controller-mouse";

/// How the controllers are in a game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Controls {
    /// What they are for the game.
    pub mode: Mode,
    /// Which of their buttons is each one of the joystick.
    pub buttons: Buttons,
    /// What each button presses, when they are a keyboard.
    pub keys: Keys,
    /// How fast the second stick takes the mouse, when they are a keyboard.
    pub mouse_speed: MouseSpeed,
}

/// Only what is set of them: the rest is as in new games.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChosenControls {
    pub mode: Option<Mode>,
    pub buttons: Option<Buttons>,
    pub keys: Option<Keys>,
    pub mouse_speed: Option<MouseSpeed>,
}

/// A value that a setting cannot have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WrongValue {
    pub key: &'static str,
    pub expected: &'static str,
}

impl From<Controls> for ChosenControls {
    fn from(controls: Controls) -> Self {
        let Controls { mode, buttons, keys, mouse_speed } = controls;
        Self { mode: Some(mode), buttons: Some(buttons), keys: Some(keys), mouse_speed: Some(mouse_speed) }
    }
}

impl ChosenControls {
    /// What is different now.
    #[must_use]
    pub fn changes(before: &Controls, now: &Controls) -> Self {
        fn changed<T: PartialEq>(before: T, now: T) -> Option<T> {
            (before != now).then_some(now)
        }
        Self {
            mode: changed(before.mode, now.mode),
            buttons: changed(before.buttons, now.buttons),
            keys: changed(before.keys, now.keys),
            mouse_speed: changed(before.mouse_speed, now.mouse_speed),
        }
    }

    /// What is not set is as in these ones.
    #[must_use]
    pub fn or(self, others: Self) -> Self {
        Self {
            mode: self.mode.or(others.mode),
            buttons: self.buttons.or(others.buttons),
            keys: self.keys.or(others.keys),
            mouse_speed: self.mouse_speed.or(others.mouse_speed),
        }
    }

    /// What is not set is as it comes.
    #[must_use]
    pub fn complete(self) -> Controls {
        Controls {
            mode: self.mode.unwrap_or_default(),
            buttons: self.buttons.unwrap_or_default(),
            keys: self.keys.unwrap_or_default(),
            mouse_speed: self.mouse_speed.unwrap_or_default(),
        }
    }

    /// Takes a setting of the file. `None` when it is not one of the controllers.
    pub fn read(&mut self, key: &str, value: &str) -> Option<Result<(), WrongValue>> {
        fn put<T>(place: &mut Option<T>, value: Option<T>, wrong: WrongValue) -> Result<(), WrongValue> {
            *place = Some(value.ok_or(wrong)?);
            Ok(())
        }
        let wrong = |key, expected| WrongValue { key, expected };
        Some(match key {
            MODE => put(&mut self.mode, Mode::read(value), wrong(MODE, "'joystick', 'keyboard' or 'no'")),
            BUTTONS => put(&mut self.buttons, Buttons::read(value), wrong(BUTTONS, "the 12 buttons, each one once")),
            KEYS => put(&mut self.keys, Keys::read(value), wrong(KEYS, "the 24 keys")),
            MOUSE => {
                put(&mut self.mouse_speed, MouseSpeed::read(value), wrong(MOUSE, "a percent from 1 to 400, or 'no'"))
            }
            _ => return None,
        })
    }

    /// What is set, as the file has it: each setting and its value.
    pub fn written(&self) -> impl Iterator<Item = (&'static str, String)> {
        let settings = [
            (MODE, self.mode.map(|mode| mode.name().to_owned())),
            (KEYS, self.keys.map(|keys| keys.to_string())),
            (MOUSE, self.mouse_speed.map(|speed| speed.to_string())),
            (BUTTONS, self.buttons.map(|buttons| buttons.to_string())),
        ];
        settings.into_iter().filter_map(|(key, value)| Some((key, value?)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pad::{Button, Press};

    fn other() -> Controls {
        let mut controls = Controls { mode: Mode::Keyboard, mouse_speed: MouseSpeed::KEYS, ..Controls::default() };
        controls.buttons.change(0, Button::Y);
        controls.keys.change(0, Press("tab", None));
        controls
    }

    #[test]
    fn what_is_written_is_read_back() {
        for controls in [Controls::default(), other()] {
            let (written, mut read) = (ChosenControls::from(controls), ChosenControls::default());
            for (key, value) in written.written() {
                assert_eq!(read.read(key, &value), Some(Ok(())), "{key} = {value}");
            }
            assert_eq!((read, read.complete()), (written, controls));
        }
    }

    #[test]
    fn wrong_value_changes_nothing() {
        let mut chosen = ChosenControls::from(other());
        for key in [MODE, BUTTONS, KEYS, MOUSE] {
            assert!(matches!(chosen.read(key, "nothing"), Some(Err(wrong)) if wrong.key == key));
        }
        assert_eq!((chosen.read("volume", "5"), chosen), (None, other().into()));
    }

    #[test]
    fn only_what_changed_is_set() {
        let (before, now) = (Controls::default(), other());
        assert_eq!(ChosenControls::changes(&now, &now), ChosenControls::default());
        assert_eq!(ChosenControls::changes(&before, &now), now.into());
        let one = Controls { mode: Mode::Off, ..before };
        let changes = ChosenControls::changes(&before, &one);
        assert_eq!(changes.written().collect::<Vec<_>>(), [(MODE, "no".to_owned())]);
        assert_eq!(changes.or(now.into()).complete(), Controls { mode: Mode::Off, ..now });
    }
}
