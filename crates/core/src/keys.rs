//! The keys of the shortcuts of `wintux`, which the user may change, in a file for all the games:
//!
//! ```text
//! louder = PageUp
//! quieter = PageDown
//! mute = Delete
//! full-screen = Alt+Enter
//! capture = F12
//! ```

use std::fmt;

/// A key with Ctrl and Alt, or without them, by its virtual-key code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo {
    pub control: bool,
    pub alt: bool,
    pub code: u8,
}

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Name {
    Louder,
    Quieter,
    Mute,
    FullScreen,
    Capture,
}

impl Name {
    /// In the order of the menu.
    pub const ALL: [Self; 5] = [Self::Louder, Self::Quieter, Self::Mute, Self::FullScreen, Self::Capture];

    /// As it is written in the file.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Louder => "louder",
            Self::Quieter => "quieter",
            Self::Mute => "mute",
            Self::FullScreen => "full-screen",
            Self::Capture => "capture",
        }
    }
}

/// The keys of all the shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keys([Combo; 5]);

const PAGE_UP: u8 = 0x21;
const PAGE_DOWN: u8 = 0x22;
pub const TAB: u8 = 0x09;
pub const ENTER: u8 = 0x0D;
const DELETE: u8 = 0x2E;
const F12: u8 = 0x7B;
/// Closes the menu and gives up choosing a key, so it cannot be one.
pub const ESCAPE: u8 = 0x1B;

impl Default for Keys {
    /// The game sees Ctrl and Alt before the key that makes them a shortcut, and many games use Ctrl. The volume is
    /// changed with keys alone that few games use. Who has a game that needs them may choose others in the menu.
    fn default() -> Self {
        let alone = |code| Combo { control: false, alt: false, code };
        Self([
            alone(PAGE_UP),
            alone(PAGE_DOWN),
            alone(DELETE),
            Combo { control: false, alt: true, code: ENTER },
            alone(F12),
        ])
    }
}

impl Keys {
    #[must_use]
    pub fn of(&self, name: Name) -> Combo {
        self.0[name as usize]
    }

    /// What a key with these modifiers does, if anything.
    #[must_use]
    pub fn name(&self, combo: Combo) -> Option<Name> {
        Name::ALL.into_iter().find(|&name| self.of(name) == combo)
    }

    /// Gives a key to a shortcut. A shortcut that had it gets the old key of this one, so no key does two things.
    pub fn change(&mut self, name: Name, combo: Combo) {
        let old = self.of(name);
        if let Some(other) = self.name(combo) {
            self.0[other as usize] = old;
        }
        self.0[name as usize] = combo;
    }

    /// The keys of a file, and what is wrong in it. What it does not have keeps its key.
    #[must_use]
    pub fn read(text: &str) -> (Self, Vec<String>) {
        let mut keys = Self::default();
        let mut wrong = Vec::new();
        let lines = text.lines().enumerate().map(|(index, line)| (index + 1, line.trim()));
        for (number, line) in lines.filter(|(_, line)| !line.is_empty() && !line.starts_with('#')) {
            let read = line.split_once('=').and_then(|(key, value)| {
                let name = Name::ALL.into_iter().find(|name| name.key() == key.trim())?;
                Some((name, parse(value.trim())?))
            });
            match read {
                Some((name, combo)) => keys.change(name, combo),
                None => wrong.push(format!("line {number}: '{line}' is not a shortcut, such as 'mute = Ctrl+Alt+M'")),
            }
        }
        (keys, wrong)
    }

    /// The text of the file.
    #[must_use]
    pub fn write(&self) -> String {
        let mut text = String::from("# The shortcuts of wintux, for all the games. Changed in the menu Help.\n");
        for name in Name::ALL {
            text.push_str(&format!("{} = {}\n", name.key(), self.of(name)));
        }
        text
    }
}

/// The names of the keys that are not a letter or a digit.
const NAMES: [(u8, &str); 30] = [
    (0x08, "Backspace"),
    (0x09, "Tab"),
    (ENTER, "Enter"),
    (0x13, "Pause"),
    (0x20, "Space"),
    (PAGE_UP, "PageUp"),
    (PAGE_DOWN, "PageDown"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "Left"),
    (0x26, "Up"),
    (0x27, "Right"),
    (0x28, "Down"),
    (0x2D, "Insert"),
    (DELETE, "Delete"),
    (0x6A, "Num*"),
    (0x6B, "Num+"),
    (0x6D, "Num-"),
    (0x6E, "Num."),
    (0x6F, "Num/"),
    (0x91, "ScrollLock"),
    (0xBA, ";"),
    (0xBB, "="),
    (0xBC, ","),
    (0xBD, "-"),
    (0xBE, "."),
    (0xBF, "/"),
    (0xC0, "`"),
    (0xDB, "["),
    (0xDD, "]"),
];

/// Ctrl, Alt and Shift, which are part of a shortcut and not one.
#[must_use]
pub fn is_modifier(code: u8) -> bool {
    matches!(code, 0x10..=0x12 | 0xA0..=0xA5)
}

impl fmt::Display for Combo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.control {
            f.write_str("Ctrl+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        match self.code {
            b'0'..=b'9' | b'A'..=b'Z' => write!(f, "{}", char::from(self.code)),
            0x60..=0x69 => write!(f, "Num{}", self.code - 0x60),
            0x70..=0x87 => write!(f, "F{}", self.code - 0x6F),
            code => match NAMES.iter().find(|(known, _)| *known == code) {
                Some((_, name)) => f.write_str(name),
                None => write!(f, "#{code}"),
            },
        }
    }
}

/// Reads a key as `Display` writes it.
fn parse(text: &str) -> Option<Combo> {
    let mut combo = Combo { control: false, alt: false, code: 0 };
    let mut rest = text;
    loop {
        if let Some(after) = strip_prefix_ignoring_case(rest, "Ctrl+") {
            (combo.control, rest) = (true, after);
        } else if let Some(after) = strip_prefix_ignoring_case(rest, "Alt+") {
            (combo.alt, rest) = (true, after);
        } else {
            break;
        }
    }
    let number = |prefix| strip_prefix_ignoring_case(rest, prefix).and_then(|digits| digits.parse::<u8>().ok());
    combo.code = match rest.as_bytes() {
        [letter] if letter.is_ascii_alphanumeric() => letter.to_ascii_uppercase(),
        _ => {
            let known = NAMES.iter().find(|(_, name)| name.eq_ignore_ascii_case(rest)).map(|(code, _)| *code);
            let function = number("F").filter(|number| (1..=24).contains(number)).map(|number| 0x6F + number);
            let pad = number("Num").filter(|&number| number <= 9).map(|number| 0x60 + number);
            let any = rest.strip_prefix('#').and_then(|digits| digits.parse().ok());
            known.or(function).or(pad).or(any)?
        }
    };
    (combo.code != ESCAPE && !is_modifier(combo.code)).then_some(combo)
}

fn strip_prefix_ignoring_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let start = text.get(..prefix.len())?;
    start.eq_ignore_ascii_case(prefix).then(|| &text[prefix.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_written_and_read_back() {
        let keys = Keys::default();
        assert_eq!(Keys::read(&keys.write()), (keys, Vec::new()));
        let text =
            "mute = ctrl+f9\ncapture=Alt+Num5\nfull-screen = Pause\nlouder = #200\n# a note\nquieter = Ctrl+Esc\n";
        let (read, wrong) = Keys::read(text);
        assert_eq!(read.of(Name::Mute), Combo { control: true, alt: false, code: 0x78 });
        assert_eq!(read.of(Name::Capture), Combo { control: false, alt: true, code: 0x65 });
        assert_eq!(read.of(Name::FullScreen).to_string(), "Pause");
        assert_eq!(read.of(Name::Louder).to_string(), "#200");
        assert_eq!(read.of(Name::Quieter).to_string(), "PageDown");
        assert_eq!(wrong.len(), 1);
        for text in ["Ctrl+", "Alt+Ctrl", "F25", "Num10", "Ctrl+Alt+Up", "/", "Space", "Ctrl+Alt+Delete"] {
            assert_eq!(
                parse(text).map(|combo| combo.to_string()).as_deref(),
                match text {
                    "Ctrl+" | "Alt+Ctrl" | "F25" | "Num10" => None,
                    _ => Some(text),
                }
            );
        }
    }

    #[test]
    fn a_key_does_only_one_thing() {
        let mut keys = Keys::default();
        let up = Combo { control: false, alt: false, code: 0x13 };
        keys.change(Name::Louder, up);
        assert_eq!((keys.name(up), keys.of(Name::Quieter).code), (Some(Name::Louder), PAGE_DOWN));
        // The one that had it gets the old one.
        keys.change(Name::Mute, up);
        assert_eq!((keys.of(Name::Mute), keys.of(Name::Louder).code), (up, DELETE));
    }
}
