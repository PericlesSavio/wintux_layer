//! What the user does with the keyboard and the mouse, in the terms of Windows, and a way to write it down.
//!
//! Codes from Microsoft's metadata, as published in the `windows-sys` crate. The positions of the keys are the ones
//! that Linux uses (`input-event-codes.h`): up to 88 they are also the scan codes of the keyboards of the time.

use std::time::Duration;

/// One thing that the user did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Key {
        key: Key,
        is_down: bool,
    },
    /// Where the mouse is now, in the screen of the game.
    Pointer {
        x: i32,
        y: i32,
    },
    Button {
        button: Button,
        is_down: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    /// The virtual-key code.
    pub code: u8,
    pub scan: u8,
    /// Set for the keys that the first keyboards did not have.
    pub is_extended: bool,
    pub written: Written,
}

/// What a key writes, alone and with Shift, as Latin-1. Nothing for the keys that only add an accent to the next one.
pub type Written = [Option<u8>; 2];

/// The keyboard of the user may give letters only once.
#[must_use]
pub fn written(alone: Option<u8>, with_shift: Option<u8>) -> Written {
    [alone, with_shift.or(alone.filter(u8::is_ascii_alphabetic).map(|letter| letter.to_ascii_uppercase()))]
}

impl Key {
    pub const SHIFT: u8 = 0x10;
    pub const CONTROL: u8 = 0x11;
    pub const ALT: u8 = 0x12;
    pub const F10: u8 = 0x79;
    pub const CAPS_LOCK: u8 = 0x14;

    /// The character that programs receive when the key is pressed.
    #[must_use]
    pub fn character(self, has_shift: bool, has_caps_lock: bool, has_control: bool) -> Option<u8> {
        match self.code {
            // Backspace, Tab, Enter, Esc and the space.
            0x08 | 0x09 | 0x0D | 0x1B | 0x20 => Some(self.code),
            // Control and a letter write the first characters of all.
            b'A'..=b'Z' if has_control => Some(self.code - b'A' + 1),
            _ if has_control => None,
            // The numbers of the pad and its signs, from `*` to `/`.
            0x60..=0x69 => Some(self.code - 0x60 + b'0'),
            0x6A..=0x6F => Some(self.code - 0x6A + b'*'),
            _ => {
                let has_two_cases = self.written[0].is_some_and(|plain| plain.is_ascii_alphabetic() || plain >= 0xE0);
                self.written[usize::from(has_shift != (has_caps_lock && has_two_cases))]
            }
        }
    }
}

/// The last position whose number is also the scan code.
const LAST_ORIGINAL: u8 = 88;

/// The position of each key, its code in an American keyboard and its name.
const KEYS: [(u8, u8, &str); 106] = [
    (1, 0x1B, "esc"),
    (2, b'1', "1"),
    (3, b'2', "2"),
    (4, b'3', "3"),
    (5, b'4', "4"),
    (6, b'5', "5"),
    (7, b'6', "6"),
    (8, b'7', "7"),
    (9, b'8', "8"),
    (10, b'9', "9"),
    (11, b'0', "0"),
    (12, 0xBD, "-"),
    (13, 0xBB, "="),
    (14, 0x08, "backspace"),
    (15, 0x09, "tab"),
    (16, b'Q', "q"),
    (17, b'W', "w"),
    (18, b'E', "e"),
    (19, b'R', "r"),
    (20, b'T', "t"),
    (21, b'Y', "y"),
    (22, b'U', "u"),
    (23, b'I', "i"),
    (24, b'O', "o"),
    (25, b'P', "p"),
    (26, 0xDB, "["),
    (27, 0xDD, "]"),
    (28, 0x0D, "enter"),
    (29, Key::CONTROL, "ctrl"),
    (30, b'A', "a"),
    (31, b'S', "s"),
    (32, b'D', "d"),
    (33, b'F', "f"),
    (34, b'G', "g"),
    (35, b'H', "h"),
    (36, b'J', "j"),
    (37, b'K', "k"),
    (38, b'L', "l"),
    (39, 0xBA, ";"),
    (40, 0xDE, "'"),
    (41, 0xC0, "`"),
    (42, Key::SHIFT, "shift"),
    (43, 0xDC, "\\"),
    (44, b'Z', "z"),
    (45, b'X', "x"),
    (46, b'C', "c"),
    (47, b'V', "v"),
    (48, b'B', "b"),
    (49, b'N', "n"),
    (50, b'M', "m"),
    (51, 0xBC, "comma"),
    (52, 0xBE, "."),
    (53, 0xBF, "/"),
    (54, Key::SHIFT, "right-shift"),
    (55, 0x6A, "pad*"),
    (56, Key::ALT, "alt"),
    (57, 0x20, "space"),
    (58, 0x14, "caps-lock"),
    (59, 0x70, "f1"),
    (60, 0x71, "f2"),
    (61, 0x72, "f3"),
    (62, 0x73, "f4"),
    (63, 0x74, "f5"),
    (64, 0x75, "f6"),
    (65, 0x76, "f7"),
    (66, 0x77, "f8"),
    (67, 0x78, "f9"),
    (68, Key::F10, "f10"),
    (69, 0x90, "num-lock"),
    (70, 0x91, "scroll-lock"),
    (71, 0x67, "pad7"),
    (72, 0x68, "pad8"),
    (73, 0x69, "pad9"),
    (74, 0x6D, "pad-"),
    (75, 0x64, "pad4"),
    (76, 0x65, "pad5"),
    (77, 0x66, "pad6"),
    (78, 0x6B, "pad+"),
    (79, 0x61, "pad1"),
    (80, 0x62, "pad2"),
    (81, 0x63, "pad3"),
    (82, 0x60, "pad0"),
    (83, 0x6E, "pad."),
    (86, 0xE2, "<"),
    (87, 0x7A, "f11"),
    (LAST_ORIGINAL, 0x7B, "f12"),
    (89, 0xC1, "abnt/"),
    (96, 0x0D, "pad-enter"),
    (97, Key::CONTROL, "right-ctrl"),
    (98, 0x6F, "pad/"),
    (99, 0x2C, "print"),
    (100, Key::ALT, "right-alt"),
    (102, 0x24, "home"),
    (103, 0x26, "up"),
    (104, 0x21, "page-up"),
    (105, 0x25, "left-arrow"),
    (106, 0x27, "right-arrow"),
    (107, 0x23, "end"),
    (108, 0x28, "down"),
    (109, 0x22, "page-down"),
    (110, 0x2D, "insert"),
    (111, 0x2E, "delete"),
    (119, 0x13, "pause"),
    (125, 0x5B, "left-windows"),
    (126, 0x5C, "right-windows"),
    (127, 0x5D, "menu"),
];

/// The scan codes of the keys that came later, which do not follow their positions.
const LATER_SCANS: [(u8, u8); 20] = [
    (89, 0x73),
    (96, 0x1C),
    (97, 0x1D),
    (98, 0x35),
    (99, 0x37),
    (100, 0x38),
    (102, 0x47),
    (103, 0x48),
    (104, 0x49),
    (105, 0x4B),
    (106, 0x4D),
    (107, 0x4F),
    (108, 0x50),
    (109, 0x51),
    (110, 0x52),
    (111, 0x53),
    (119, 0x45),
    (125, 0x5B),
    (126, 0x5C),
    (127, 0x5D),
];

/// The keys of the number pad without "Num Lock", from the one of 7 to the one of the point.
const PAD: [u8; 13] = [0x24, 0x26, 0x21, 0x6D, 0x25, 0x0C, 0x27, 0x6B, 0x23, 0x28, 0x22, 0x2D, 0x2E];
const FIRST_OF_PAD: u8 = 71;

/// The key at a position. `written` is what it writes in the keyboard of the user, and moves the letters and the numbers
/// to where the user sees them.
#[must_use]
pub fn key_at(position: u8, written: Written, has_num_lock: bool) -> Option<Key> {
    let &(_, usual, _) = KEYS.iter().find(|key| key.0 == position)?;
    let scan = LATER_SCANS.iter().find(|later| later.0 == position).map_or(position, |later| later.1);
    let from_pad = position.checked_sub(FIRST_OF_PAD).and_then(|index| PAD.get(usize::from(index)));
    // The pad writes numbers too, and has codes of its own.
    let code = match (from_pad, written[0]) {
        (Some(&code), _) if !has_num_lock => code,
        (None, Some(character)) if character.is_ascii_alphanumeric() => character.to_ascii_uppercase(),
        _ => usual,
    };
    // Two of the later keys do not say that they are.
    Some(Key { code, scan, is_extended: position > LAST_ORIGINAL && !matches!(position, 89 | 119), written })
}

/// What `MapVirtualKey` asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mapping {
    /// The scan code of a virtual-key code.
    Scan,
    /// The virtual-key code of a scan code.
    Code,
    /// What the key writes without Shift, with capital letters, as in Windows.
    Character,
}

/// What a key is, in the American keyboard of Windows. Zero when there is no such key.
#[must_use]
pub fn map_key(number: u32, mapping: Mapping) -> u32 {
    let Ok(number) = u8::try_from(number) else { return 0 };
    let scan_of = |position: u8| LATER_SCANS.iter().find(|later| later.0 == position).map_or(position, |later| later.1);
    let found = match mapping {
        Mapping::Scan => KEYS.iter().find(|key| key.1 == number).map(|key| scan_of(key.0)),
        // The pad gives the codes that it has without "Num Lock".
        Mapping::Code => KEYS.iter().find(|key| scan_of(key.0) == number).map(|key| {
            let pad = key.0.checked_sub(FIRST_OF_PAD).and_then(|index| PAD.get(usize::from(index)));
            pad.copied().unwrap_or(key.1)
        }),
        Mapping::Character => KEYS.iter().find(|key| key.1 == number).and_then(|key| match key.2.as_bytes() {
            [character] => Some(character.to_ascii_uppercase()),
            _ => [0x08, 0x09, 0x0D, 0x1B, 0x20].contains(&key.1).then_some(key.1),
        }),
    };
    found.map_or(0, u32::from)
}

/// What the user asks of `wintux` itself, with the keyboard or in its menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Volume(VolumeChange),
    /// Goes to the full screen or returns from it.
    FullScreen,
    /// Chooses another game.
    Open,
    /// Chooses the disc of the game.
    Disc,
    /// Chooses a folder as the disc of the game.
    DiscFolder,
    /// Starts the same game again.
    Restart,
    /// Says what this program is.
    About,
    /// Turns on or off the fix that gives the path of the disc to games that look for it in the registry.
    DiscInRegistry,
    Save,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeChange {
    Louder,
    Quieter,
    Mute,
}

/// The keys that change what the others do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub control: bool,
    pub alt: bool,
}

/// Takes our shortcuts out of what the game receives.
#[derive(Debug, Default)]
pub struct Shortcuts {
    /// The keys that the game does not know that are pressed, by their scan code.
    held: Vec<(u8, bool)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Owner {
    Game,
    /// Without an action when the key is released, or repeats something that is only done once.
    Ours(Option<Action>),
}

impl Shortcuts {
    /// Tells whose key this is.
    pub fn take(&mut self, key: &Key, is_down: bool, modifiers: Modifiers) -> Owner {
        let held = self.held.iter().position(|&held| held == place(key));
        if !is_down {
            // The other keys may be released first, and the game must not see half of this one.
            return held.map_or(Owner::Game, |held| {
                self.held.swap_remove(held);
                Owner::Ours(None)
            });
        }
        let action = match (modifiers, key.code) {
            (Modifiers { control: true, alt: true }, 0x26) => Some(Action::Volume(VolumeChange::Louder)),
            (Modifiers { control: true, alt: true }, 0x28) => Some(Action::Volume(VolumeChange::Quieter)),
            (Modifiers { control: true, alt: true }, b'M') => Some(Action::Volume(VolumeChange::Mute)),
            (Modifiers { control: false, alt: true }, 0x0D) => Some(Action::FullScreen),
            _ => None,
        };
        let can_repeat = matches!(action, Some(Action::Volume(VolumeChange::Louder | VolumeChange::Quieter)));
        match (held, action) {
            (None, None) => Owner::Game,
            (None, Some(_)) => {
                self.hold(key);
                Owner::Ours(action)
            }
            (Some(_), _) => Owner::Ours(action.filter(|_| can_repeat)),
        }
    }

    /// Keeps a key that was pressed from the game, until it is released.
    pub fn hold(&mut self, key: &Key) {
        self.held.push(place(key));
    }

    /// The user went to another program, where the keys may be released.
    pub fn release_all(&mut self) {
        self.held.clear();
    }
}

fn place(key: &Key) -> (u8, bool) {
    (key.scan, key.is_extended)
}

/// Reads what the user is to do, as `SECONDS:ACTION` separated by spaces. An action is the name of a key, `left`, `right`
/// or `middle` for the mouse, or `XxY` to move it. Keys and buttons are pressed and then released.
pub fn parse(script: &str) -> Result<Vec<(Duration, Input)>, String> {
    /// Long enough for the games that only look at the keyboard once in each frame.
    const PRESSED: Duration = Duration::from_millis(80);
    let mut inputs = Vec::new();
    for word in script.split_whitespace() {
        let step = word.split_once(':').and_then(|(seconds, action)| {
            let at = Duration::try_from_secs_f64(seconds.parse().ok()?).ok()?;
            Some((at, read_action(action)?))
        });
        let (at, input) = step.ok_or_else(|| format!("'{word}' is not something that the user can do"))?;
        inputs.push((at, input));
        match input {
            Input::Key { key, .. } => inputs.push((at + PRESSED, Input::Key { key, is_down: false })),
            Input::Button { button, .. } => inputs.push((at + PRESSED, Input::Button { button, is_down: false })),
            Input::Pointer { .. } => {}
        }
    }
    inputs.sort_by_key(|(at, _)| *at);
    Ok(inputs)
}

fn read_action(action: &str) -> Option<Input> {
    let button = |button| Some(Input::Button { button, is_down: true });
    match action {
        "left" => return button(Button::Left),
        "right" => return button(Button::Right),
        "middle" => return button(Button::Middle),
        _ => {}
    }
    if let Some((position, ..)) = KEYS.iter().find(|(_, _, name)| *name == action) {
        // Letters, numbers and signs have the name of what they write.
        let written = match action.as_bytes() {
            &[character] => [Some(character), Some(character.to_ascii_uppercase())],
            _ => Written::default(),
        };
        return Some(Input::Key { key: key_at(*position, written, true)?, is_down: true });
    }
    let (x, y) = action.split_once('x')?;
    Some(Input::Pointer { x: x.parse().ok()?, y: y.parse().ok()? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_mapped_as_in_windows() {
        let map = |number, mapping| map_key(number, mapping);
        assert_eq!([map(0x41, Mapping::Scan), map(0x1B, Mapping::Scan), map(0x26, Mapping::Scan)], [30, 1, 0x48]);
        assert_eq!([map(30, Mapping::Code), map(0x48, Mapping::Code), map(0x1C, Mapping::Code)], [0x41, 0x26, 0x0D]);
        assert_eq!([map(0x41, Mapping::Character), map(0xBD, Mapping::Character)], [u32::from(b'A'), u32::from(b'-')]);
        assert_eq!([map(0x0D, Mapping::Character), map(0x26, Mapping::Character)], [0x0D, 0]);
        assert_eq!([map(0xFF, Mapping::Scan), map(0x1_0041, Mapping::Scan), map(0, Mapping::Code)], [0, 0, 0]);
    }

    fn code(position: u8, character: Option<u8>, has_num_lock: bool) -> (u8, u8, bool) {
        let key = key_at(position, [character, None], has_num_lock).unwrap();
        (key.code, key.scan, key.is_extended)
    }

    #[test]
    fn shortcuts_are_not_for_the_game() {
        const NONE: Modifiers = Modifiers { control: false, alt: false };
        const ALT: Modifiers = Modifiers { control: false, alt: true };
        const BOTH: Modifiers = Modifiers { control: true, alt: true };
        let key = |position| key_at(position, [None; 2], false).unwrap();
        let (up, down, enter) = (key(103), key(108), key(28));
        let m = key_at(50, [Some(b'm'), Some(b'M')], false).unwrap();
        let mut shortcuts = Shortcuts::default();
        assert_eq!(shortcuts.take(&up, true, NONE), Owner::Game);
        assert_eq!(shortcuts.take(&up, false, BOTH), Owner::Game);
        // Held: it repeats, and all of it is ours even when Ctrl is released first.
        for (key, change) in [(up, VolumeChange::Louder), (down, VolumeChange::Quieter)] {
            assert_eq!(shortcuts.take(&key, true, BOTH), Owner::Ours(Some(Action::Volume(change))));
            assert_eq!(shortcuts.take(&key, true, BOTH), Owner::Ours(Some(Action::Volume(change))));
            assert_eq!(shortcuts.take(&key, true, NONE), Owner::Ours(None));
            assert_eq!(shortcuts.take(&key, false, NONE), Owner::Ours(None));
            assert_eq!(shortcuts.take(&key, true, NONE), Owner::Game);
        }
        for (key, modifiers, action) in
            [(m, BOTH, Action::Volume(VolumeChange::Mute)), (enter, ALT, Action::FullScreen)]
        {
            assert_eq!(shortcuts.take(&key, true, NONE), Owner::Game);
            assert_eq!(shortcuts.take(&key, true, modifiers), Owner::Ours(Some(action)));
            assert_eq!(shortcuts.take(&key, true, modifiers), Owner::Ours(None));
            shortcuts.release_all();
            assert_eq!(shortcuts.take(&key, false, NONE), Owner::Game);
        }
        assert_eq!(shortcuts.take(&key(1), true, BOTH), Owner::Game);
        assert_eq!(shortcuts.take(&enter, true, BOTH), Owner::Game);
    }

    #[test]
    fn keys_have_the_codes_of_windows() {
        assert_eq!(code(1, None, false), (0x1B, 1, false));
        assert_eq!(code(28, None, false), (0x0D, 0x1C, false));
        assert_eq!(code(96, None, false), (0x0D, 0x1C, true));
        assert_eq!(code(103, None, false), (0x26, 0x48, true));
        assert_eq!(code(72, Some(b'8'), true), (0x68, 0x48, false));
        assert_eq!(code(72, None, false), (0x26, 0x48, false));
        assert_eq!(code(83, None, false), (0x2E, 0x53, false));
        assert_eq!(key_at(200, Written::default(), false), None);
    }

    #[test]
    fn keys_write_characters() {
        let write = |code: u8, written, shift, caps, control| {
            Key { code, scan: 0, is_extended: false, written }.character(shift, caps, control)
        };
        let a = [Some(b'a'), Some(b'A')];
        assert_eq!(
            [(false, false), (true, false), (false, true), (true, true)]
                .map(|(shift, caps)| { write(b'A', a, shift, caps, false) }),
            b"aAAa".map(Some)
        );
        assert_eq!(write(b'1', [Some(b'1'), Some(b'!')], false, true, false), Some(b'1'));
        assert_eq!(write(b'A', a, false, false, true), Some(1));
        assert_eq!(write(0x1B, Written::default(), false, false, false), Some(0x1B));
        assert_eq!(
            [0x60, 0x69, 0x6A, 0x6F].map(|code| write(code, Written::default(), false, false, false)),
            b"09*/".map(Some)
        );
        assert_eq!(write(0x70, Written::default(), false, false, false), None);
    }

    #[test]
    fn letters_are_where_the_user_sees_them() {
        // A French keyboard.
        assert_eq!(code(16, Some(b'a'), false), (b'A', 16, false));
        assert_eq!(code(2, Some(b'&'), false), (b'1', 2, false));
        assert_eq!(code(57, Some(b' '), false), (0x20, 57, false));
    }

    #[test]
    fn positions_and_names_do_not_repeat() {
        for (index, key) in KEYS.iter().enumerate() {
            assert!(KEYS[..index].iter().all(|other| other.0 < key.0 && other.2 != key.2), "{key:?}");
        }
    }

    #[test]
    fn script_presses_and_releases_in_order() {
        let inputs = parse("2:left 1.5:a 1.52:10x-20").unwrap();
        let a = Key { code: b'A', scan: 30, is_extended: false, written: [Some(b'a'), Some(b'A')] };
        let at = Duration::from_millis;
        let expected = [
            (at(1500), Input::Key { key: a, is_down: true }),
            (at(1520), Input::Pointer { x: 10, y: -20 }),
            (at(1580), Input::Key { key: a, is_down: false }),
            (at(2000), Input::Button { button: Button::Left, is_down: true }),
            (at(2080), Input::Button { button: Button::Left, is_down: false }),
        ];
        assert_eq!(inputs, expected);
        for wrong in ["a", "1:", "x:a", "-1:a", "1:nothing", "1:5x", "inf:a"] {
            assert!(parse(wrong).is_err(), "{wrong}");
        }
    }
}
