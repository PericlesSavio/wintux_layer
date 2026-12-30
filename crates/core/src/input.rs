//! What the user does with the keyboard and the mouse, in the terms of Windows, and a way to write it down.
//!
//! Codes from Microsoft's metadata, as published in the `windows-sys` crate. The positions of the keys are the ones
//! that Linux uses (`input-event-codes.h`): up to 88 they are also the scan codes of the keyboards of the time.

use crate::keys::{Combo, Keys, Name};
use crate::pad;
use std::collections::VecDeque;
use std::time::Duration;

/// A key or a button that went down or up, or how far the mouse went, as DirectInput tells it to the games that read
/// the keyboard and the mouse as a list of changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    /// Where it is in the state of the device. For a key, its scan code, with 0x80 added for the ones that came later.
    pub place: u8,
    /// `DOWN` or zero, or how far the mouse went.
    pub data: u32,
    /// Milliseconds, as `GetTickCount` counts them.
    pub time: u32,
    /// Counts the changes from 1.
    pub sequence: u32,
}

/// The last changes of a device, for every reader, each one with what it has already read.
#[derive(Default)]
pub struct Changes {
    kept: VecDeque<Change>,
    last: u32,
    /// The last change that some reader received.
    taken: u32,
}

/// What a reader receives.
#[derive(Debug, PartialEq, Eq)]
pub struct Read {
    pub changes: Vec<Change>,
    /// What the reader has read up to, for the next time.
    pub seen: u32,
    /// More changes came than the reader keeps: the newest were lost.
    pub overflowed: bool,
}

impl Changes {
    /// Enough for a game that stops reading for a while; older changes are forgotten.
    const KEPT: usize = 1024;

    /// In the data of a change, for a key or a button that went down.
    pub const DOWN: u32 = 0x80;

    pub fn add_key(&mut self, key: &Key, is_down: bool, time: u32) {
        let place = key.scan | if key.is_extended { 0x80 } else { 0 };
        self.add(place, if is_down { Self::DOWN } else { 0 }, time);
    }

    /// How far the mouse went on one axis. It is added to the last one that nobody received, since the mice of today
    /// tell it far more often than the games of the time have room for.
    pub fn add_motion(&mut self, place: u8, distance: i32, time: u32, buttons: std::ops::Range<u8>) {
        if distance == 0 {
            return;
        }
        let taken = self.taken;
        let since_button = self.kept.iter_mut().rev().take_while(|change| {
            change.sequence.wrapping_sub(taken).cast_signed() > 0 && !buttons.contains(&change.place)
        });
        match since_button.into_iter().find(|change| change.place == place) {
            Some(change) => change.data = change.data.wrapping_add_signed(distance),
            None => self.add(place, distance.cast_unsigned(), time),
        }
    }

    pub fn add(&mut self, place: u8, data: u32, time: u32) {
        if self.kept.len() == Self::KEPT {
            self.kept.pop_front();
        }
        self.last = self.last.wrapping_add(1);
        self.kept.push_back(Change { place, data, time, sequence: self.last });
    }

    /// For a reader that starts now: the number of the last change, as if it had read it. What the mouse does next is
    /// not added to that one, which nobody will read again.
    pub fn skip(&mut self) -> u32 {
        self.take_until(self.last);
        self.last
    }

    /// Up to `wanted` changes after `seen`, of the first `room` that came: a reader keeps no more than that.
    pub fn read(&self, seen: u32, room: usize, wanted: usize) -> Read {
        let new = self.kept.iter().filter(|change| change.sequence.wrapping_sub(seen).cast_signed() > 0);
        let new: Vec<Change> = new.copied().collect();
        let changes: Vec<Change> = new.iter().take(room.min(wanted)).copied().collect();
        let seen = changes.last().map_or(seen, |change| change.sequence);
        Read { overflowed: new.len() > room, seen, changes }
    }

    /// Whether some reader received every change.
    #[must_use]
    pub fn are_all_taken(&self) -> bool {
        self.taken == self.last
    }

    /// A reader will not ask for these changes again.
    pub fn take_until(&mut self, seen: u32) {
        if seen.wrapping_sub(self.taken).cast_signed() > 0 {
            self.taken = seen;
        }
    }
}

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
    /// On the controller. Only the script of a capture tells it: a game reads the controllers when it wants.
    Pad {
        control: pad::Control,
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

/// What a key writes, alone and with Shift, as Latin-1. The keys that only add an accent to the next letter have one of
/// `ACCENTS`, which no key writes.
pub type Written = [Option<u8>; 2];

/// The numbers of the accents, with their X11 symbols, the names of these, what they are alone and with each letter.
const ACCENTS: [(u8, u32, &str, u8, &str, &str); 5] = [
    (0x80, 0xFE50, "dead_grave", b'`', "aeiouAEIOU", "àèìòùÀÈÌÒÙ"),
    (0x81, 0xFE51, "dead_acute", 0xB4, "aeiouyAEIOUY", "áéíóúýÁÉÍÓÚÝ"),
    (0x82, 0xFE52, "dead_circumflex", b'^', "aeiouAEIOU", "âêîôûÂÊÎÔÛ"),
    (0x83, 0xFE53, "dead_tilde", b'~', "aonAON", "ãõñÃÕÑ"),
    (0x84, 0xFE57, "dead_diaeresis", 0xA8, "aeiouyAEIOU", "äëïöüÿÄËÏÖÜ"),
];

/// The accent of a symbol of X11, by its number.
#[must_use]
pub fn accent(symbol: u32) -> Option<u8> {
    ACCENTS.iter().find(|accent| accent.1 == symbol).map(|accent| accent.0)
}

/// The accent of a symbol of X11, by its name.
#[must_use]
pub fn accent_named(name: &str) -> Option<u8> {
    ACCENTS.iter().find(|accent| accent.2 == name).map(|accent| accent.0)
}

/// Whether this is an accent for the next letter.
#[must_use]
pub fn is_accent(character: u8) -> bool {
    ACCENTS.iter().any(|accent| accent.0 == character)
}

/// A letter with an accent. With a space, the accent alone, and a letter that cannot have it stays as it is.
#[must_use]
pub fn with_accent(accent: u8, letter: u8) -> u8 {
    let Some(&(_, _, _, alone, plain, accented)) = ACCENTS.iter().find(|known| known.0 == accent) else {
        return letter;
    };
    if letter == b' ' {
        return alone;
    }
    let found = plain.bytes().zip(accented.chars()).find(|&(plain, _)| plain == letter);
    found.and_then(|(_, accented)| u8::try_from(u32::from(accented)).ok()).unwrap_or(letter)
}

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

    /// The character that programs receive when the key is pressed. An accent is not one.
    #[must_use]
    pub fn character(self, has_shift: bool, has_caps_lock: bool, has_control: bool) -> Option<u8> {
        self.character_or_accent(has_shift, has_caps_lock, has_control).filter(|&character| !is_accent(character))
    }

    /// The same, or one of the accents for the next letter.
    #[must_use]
    pub fn character_or_accent(self, has_shift: bool, has_caps_lock: bool, has_control: bool) -> Option<u8> {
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

/// The name of a key, as `GetKeyNameText` writes it for a keyboard of the United States.
#[must_use]
pub fn key_name(scan: u8, is_extended: bool) -> Option<String> {
    let named = match (is_extended, scan) {
        (false, 1) => "Esc",
        (false, 14) => "Backspace",
        (false, 15) => "Tab",
        (false, 28) => "Enter",
        (false, 29) => "Ctrl",
        (false, 42) => "Shift",
        (_, 54) => "Right Shift",
        (false, 55) => "Num *",
        (false, 56) => "Alt",
        (false, 57) => "Space",
        (false, 58) => "Caps Lock",
        (false, 69) => "Pause",
        (false, 70) => "Scroll Lock",
        (false, 74) => "Num -",
        (false, 78) => "Num +",
        (false, 83) => "Num Del",
        (true, 28) => "Num Enter",
        (true, 29) => "Right Ctrl",
        (true, 53) => "Num /",
        (true, 55) => "Prnt Scrn",
        (true, 56) => "Right Alt",
        (true, 69) => "Num Lock",
        (true, 70) => "Break",
        (true, 71) => "Home",
        (true, 72) => "Up",
        (true, 73) => "Page Up",
        (true, 75) => "Left",
        (true, 77) => "Right",
        (true, 79) => "End",
        (true, 80) => "Down",
        (true, 81) => "Page Down",
        (true, 82) => "Insert",
        (true, 83) => "Delete",
        (true, 91) => "Left Windows",
        (true, 92) => "Right Windows",
        (true, 93) => "Application",
        (true, _) => return None,
        (false, 51) => ",",
        (false, _) => {
            let name = KEYS.iter().find(|key| key.0 == scan)?.2;
            return match name.strip_prefix("pad") {
                Some(digit) => Some(format!("Num {digit}")),
                None => Some(name.to_ascii_uppercase()),
            };
        }
    };
    Some(named.to_owned())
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
    /// Ends the game and returns to the grid.
    CloseGame,
    /// Says what this program is.
    About,
    /// Opens the box where the settings are changed.
    Settings,
    /// Saves how the game is now, for the next times.
    Save,
    /// Shows the 16-bit programs inside this window, or lets each of their windows be one of the desktop.
    Win16Inside,
    /// Forgets what was saved for the game.
    DeleteProfile,
    /// Opens the game that is chosen in the grid.
    OpenChosen,
    /// Asks for another name for the game that is chosen in the grid.
    RenameChosen,
    /// Takes the game that is chosen out of the grid.
    RemoveChosen,
    /// Tells what is known of the game that is chosen in the grid.
    ShowProperties,
    Quit,
    /// Saves the picture of the game, as it is shown, in a file.
    Capture,
}

impl Action {
    /// What a shortcut does.
    #[must_use]
    pub fn of(name: Name) -> Self {
        match name {
            Name::Louder => Self::Volume(VolumeChange::Louder),
            Name::Quieter => Self::Volume(VolumeChange::Quieter),
            Name::Mute => Self::Volume(VolumeChange::Mute),
            Name::FullScreen => Self::FullScreen,
            Name::Capture => Self::Capture,
        }
    }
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
    /// The keys of each shortcut.
    pub keys: Keys,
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
        let combo = Combo { control: modifiers.control, alt: modifiers.alt, code: key.code };
        let action = self.keys.name(combo).map(Action::of);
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
            Input::Pad { control, .. } => inputs.push((at + PRESSED, Input::Pad { control, is_down: false })),
            Input::Pointer { .. } => {}
        }
    }
    inputs.sort_by_key(|(at, _)| *at);
    Ok(inputs)
}

/// The buttons of the mouse, with their names.
const BUTTONS: [(Button, &str); 3] = [(Button::Left, "left"), (Button::Right, "right"), (Button::Middle, "middle")];

/// The name of a key or of a button of the mouse, if this is one.
#[must_use]
pub fn known_name(text: &str) -> Option<&'static str> {
    let buttons = BUTTONS.iter().map(|button| button.1);
    buttons.chain(KEYS.iter().map(|key| key.2)).find(|name| *name == text)
}

/// The name of a button of the mouse.
#[must_use]
pub fn name_of_button(button: Button) -> &'static str {
    BUTTONS.iter().find(|known| known.0 == button).map_or("left", |known| known.1)
}

/// The name of a key that the user pressed. Letters and numbers are where the user sees them.
#[must_use]
pub fn name_of_key(key: &Key) -> Option<&'static str> {
    let is_written = key.code.is_ascii_uppercase() || key.code.is_ascii_digit();
    let is_there = |position| {
        let usual = key_at(position, Written::default(), true);
        usual.is_some_and(|usual| (usual.scan, usual.is_extended) == (key.scan, key.is_extended))
    };
    // Two keys have the same scan code, and those of the number pad change their codes with "Num Lock".
    let exact = KEYS.iter().find(|&&(position, code, _)| code == key.code && (is_written || is_there(position)));
    exact.or_else(|| KEYS.iter().find(|known| is_there(known.0))).map(|known| known.2)
}

/// What the game receives when the key or the button with this name goes down or up.
#[must_use]
pub fn press(name: &str, is_down: bool) -> Option<Input> {
    Some(match read_action(known_name(name)?)? {
        Input::Key { key, .. } => Input::Key { key, is_down },
        Input::Button { button, .. } => Input::Button { button, is_down },
        other => other,
    })
}

fn read_action(action: &str) -> Option<Input> {
    if let Some(&(button, _)) = BUTTONS.iter().find(|button| button.1 == action) {
        return Some(Input::Button { button, is_down: true });
    }
    if let Some((position, ..)) = KEYS.iter().find(|(_, _, name)| *name == action) {
        // Letters, numbers and signs have the name of what they write.
        let written = match action.as_bytes() {
            &[character] => [Some(character), Some(character.to_ascii_uppercase())],
            _ => Written::default(),
        };
        return Some(Input::Key { key: key_at(*position, written, true)?, is_down: true });
    }
    if let Some(control) = pad::Control::read(action) {
        return Some(Input::Pad { control, is_down: true });
    }
    let (x, y) = action.split_once('x')?;
    Some(Input::Pointer { x: x.parse().ok()?, y: y.parse().ok()? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_read_once_by_each_reader() {
        let key = |scan, is_extended| Key { code: 0, scan, is_extended, written: written(None, None) };
        let mut changes = Changes::default();
        changes.add_key(&key(0x1E, false), true, 10);
        let late = changes.skip();
        changes.add_key(&key(0x48, true), true, 20);
        changes.add_key(&key(0x1E, false), false, 30);
        let all = changes.read(0, 100, 100);
        assert_eq!(
            all.changes.iter().map(|change| (change.place, change.data)).collect::<Vec<_>>(),
            [(0x1E, 0x80), (0xC8, 0x80), (0x1E, 0)]
        );
        assert_eq!((all.seen, all.overflowed, all.changes[1].time), (3, false, 20));
        assert!(changes.read(all.seen, 100, 100).changes.is_empty());
        assert_eq!(changes.read(late, 100, 100).changes.len(), 2, "a reader that started later");
        let few = changes.read(0, 100, 2);
        assert_eq!((few.changes.len(), few.seen, few.overflowed), (2, 2, false));
        let small = changes.read(0, 1, 100);
        assert_eq!((small.changes.len(), small.overflowed), (1, true), "the reader keeps one");
        for time in 0..2000 {
            changes.add_key(&key(2, false), time % 2 == 0, time);
        }
        let old = changes.read(0, 5000, 5000);
        assert_eq!((old.changes.len(), old.seen), (1024, 2003), "older changes are forgotten");
    }

    #[test]
    fn keys_have_the_names_of_the_scripts() {
        for name in KEYS.iter().map(|key| key.2).chain(["left", "right", "middle"]) {
            assert_eq!(known_name(name), Some(name));
            match press(name, false) {
                Some(Input::Key { key, is_down: false }) => assert_eq!(name_of_key(&key), Some(name)),
                Some(Input::Button { button, is_down: false }) => assert_eq!(name_of_button(button), name),
                other => panic!("{name}: {other:?}"),
            }
        }
        // `A` of a French keyboard is where the American one has `Q`.
        let key = key_at(16, written(Some(b'a'), None), true).unwrap();
        assert_eq!((name_of_key(&key), press("10x10", true)), (Some("a"), None));
    }

    #[test]
    fn motion_is_added_up_until_it_is_read() {
        let buttons = 12..16;
        let mut changes = Changes::default();
        for _ in 0..500 {
            changes.add_motion(0, 2, 10, buttons.clone());
            changes.add_motion(4, -1, 10, buttons.clone());
        }
        let list = |changes: &Changes, seen| {
            let read = changes.read(seen, 100, 100);
            (read.changes.iter().map(|change| (change.place, change.data.cast_signed())).collect::<Vec<_>>(), read.seen)
        };
        let (first, seen) = list(&changes, 0);
        assert_eq!((first, seen), (vec![(0, 1000), (4, -500)], 2));
        changes.take_until(1);
        changes.add_motion(0, 7, 20, buttons.clone());
        changes.add_motion(4, -1, 20, buttons.clone());
        // What was read stays as it was, and what goes after a button is not put before it.
        assert_eq!(list(&changes, 0).0, [(0, 1000), (4, -501), (0, 7)]);
        changes.add(12, Changes::DOWN, 30);
        changes.add_motion(0, 5, 40, buttons.clone());
        changes.add_motion(0, 0, 40, buttons);
        assert_eq!(list(&changes, 1).0, [(4, -501), (0, 7), (12, 0x80), (0, 5)]);
        // A reader that starts now receives only what comes next.
        let seen = changes.skip();
        changes.add_motion(0, 3, 50, 12..16);
        assert_eq!(list(&changes, seen).0, [(0, 3)]);
    }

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
        let (up, page_up, page_down, enter, delete, f12) = (key(103), key(104), key(109), key(28), key(111), key(88));
        let mut shortcuts = Shortcuts::default();
        assert_eq!(shortcuts.take(&up, true, BOTH), Owner::Game);
        assert_eq!(shortcuts.take(&up, false, BOTH), Owner::Game);
        // Held: it repeats, and all of it is ours even when Ctrl is pressed meanwhile.
        for (key, change) in [(page_up, VolumeChange::Louder), (page_down, VolumeChange::Quieter)] {
            assert_eq!(shortcuts.take(&key, true, NONE), Owner::Ours(Some(Action::Volume(change))));
            assert_eq!(shortcuts.take(&key, true, NONE), Owner::Ours(Some(Action::Volume(change))));
            assert_eq!(shortcuts.take(&key, true, BOTH), Owner::Ours(None));
            assert_eq!(shortcuts.take(&key, false, BOTH), Owner::Ours(None));
            assert_eq!(shortcuts.take(&key, true, BOTH), Owner::Game);
            assert_eq!(shortcuts.take(&key, false, BOTH), Owner::Game);
        }
        // Keys that the user chose.
        shortcuts.keys.change(Name::Louder, Combo { control: false, alt: true, code: 0x26 });
        assert_eq!(shortcuts.take(&up, true, ALT), Owner::Ours(Some(Action::Volume(VolumeChange::Louder))));
        assert_eq!(shortcuts.take(&page_up, true, NONE), Owner::Game);
        shortcuts = Shortcuts::default();
        // With other modifiers, the key is for the game.
        for (key, modifiers, other, action) in [
            (delete, NONE, BOTH, Action::Volume(VolumeChange::Mute)),
            (enter, ALT, NONE, Action::FullScreen),
            (f12, NONE, ALT, Action::Capture),
        ] {
            assert_eq!(shortcuts.take(&key, true, other), Owner::Game);
            assert_eq!(shortcuts.take(&key, false, other), Owner::Game);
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
    fn accents_are_only_for_who_asks() {
        let key =
            Key { code: 0xDE, scan: 0, is_extended: false, written: [accent_named("dead_tilde"), accent(0xFE52)] };
        assert_eq!((key.character(false, false, false), key.character(true, false, false)), (None, None));
        let [tilde, circumflex] = [false, true].map(|shift| key.character_or_accent(shift, false, false).unwrap());
        assert_eq!([with_accent(tilde, b'a'), with_accent(circumflex, b'E')], [0xE3, 0xCA]);
        assert_eq!([with_accent(tilde, b' '), with_accent(tilde, b'x'), with_accent(0, b'a')], *b"~xa");
        for (_, _, name, _, plain, accented) in ACCENTS {
            assert_eq!(plain.len(), accented.chars().count(), "{name}");
        }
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
