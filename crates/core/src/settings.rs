//! The settings that the user gives to each game, in a file with one section for each one:
//!
//! ```text
//! [/home/user/games/Game.exe]
//! # How it is called in the window of the games, instead of the name of its folder.
//! name = The Game
//! # The disc of the game: an image or a folder.
//! cd = /home/user/discs/Game.iso
//! # In a window instead of the full screen.
//! window = yes
//! # How loud it is, from 0 to 100.
//! volume = 27
//! # Over the game: how many pictures it shows in a second, and the processor and the memory that it takes.
//! show-performance = yes
//! # What the controller is for the game: `joystick`, `keyboard` or `no`. Then, which of its buttons is each one of the
//! # joystick, in order, and what each button presses, a key or two, with the ways of the cross and of the sticks at the end.
//! controller = joystick
//! controller-buttons = X A B Y LB RB Back Start L3 R3 LT RT
//! controller-keys = enter esc space ctrl shift tab i f1 m middle right left up down left-arrow right-arrow w s a ctrl+d up down left-arrow right-arrow
//! # How fast the second stick moves the mouse, in percent, or `no` to have its keys.
//! controller-mouse = 100
//! # A fix for some games: the path of the disc, when the game asks the registry for one that was never written.
//! disc-in-registry = yes
//!
//! # What the games without these settings have. Also `window`, `hide-pointer`, `show-performance`
//! # and the ones of the controller.
//! [new games]
//! volume = 50
//! ```

use std::fmt;

use crate::pad::{Buttons, Keys, Mode, MouseSpeed};

/// What is set for one game.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// How the user calls the game.
    pub name: Option<String>,
    pub cd: Option<Value>,
    pub window: Option<bool>,
    /// From 0 to 100.
    pub volume: Option<u8>,
    /// The path of the disc is given to the game when it looks for one in the registry, as its installer wrote it.
    pub disc_in_registry: Option<bool>,
    /// The pointer of the mouse is hidden over the game, even when the game shows it.
    pub hide_pointer: Option<bool>,
    /// How fast the game goes, and what it takes from the computer, is over it.
    pub show_performance: Option<bool>,
    /// What the controllers of the user are for the game.
    pub controller: Option<Mode>,
    pub controller_buttons: Option<Buttons>,
    pub controller_keys: Option<Keys>,
    pub controller_mouse: Option<MouseSpeed>,
}

impl Settings {
    /// What is not set is as in these ones, except for what only makes sense for one game.
    #[must_use]
    pub fn or(self, others: &Self) -> Self {
        Self {
            window: self.window.or(others.window),
            volume: self.volume.or(others.volume),
            hide_pointer: self.hide_pointer.or(others.hide_pointer),
            show_performance: self.show_performance.or(others.show_performance),
            controller: self.controller.or(others.controller),
            controller_buttons: self.controller_buttons.or(others.controller_buttons),
            controller_keys: self.controller_keys.or(others.controller_keys),
            controller_mouse: self.controller_mouse.or(others.controller_mouse),
            ..self
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value {
    pub text: String,
    /// The line of the file, from 1.
    pub line: usize,
}

/// A line that says nothing that we know. It is ignored.
#[derive(Debug, PartialEq, Eq)]
pub struct Warning {
    pub line: usize,
    pub kind: WarningKind,
}

#[derive(Debug, PartialEq, Eq)]
pub enum WarningKind {
    UnknownKey(String),
    NoValue,
    WrongValue { key: &'static str, expected: &'static str },
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: ", self.line)?;
        match &self.kind {
            WarningKind::UnknownKey(key) => write!(f, "'{key}' is not a known setting"),
            WarningKind::WrongValue { key, expected } => write!(f, "'{key}' must be {expected}"),
            WarningKind::NoValue => f.write_str("a setting is written as 'name = value'"),
        }
    }
}

pub const NAME: &str = "name";
pub const CD: &str = "cd";
pub const WINDOW: &str = "window";
pub const VOLUME: &str = "volume";
pub const DISC_IN_REGISTRY: &str = "disc-in-registry";
pub const HIDE_POINTER: &str = "hide-pointer";
pub const SHOW_PERFORMANCE: &str = "show-performance";
pub const CONTROLLER: &str = "controller";
pub const CONTROLLER_BUTTONS: &str = "controller-buttons";
pub const CONTROLLER_KEYS: &str = "controller-keys";
pub const CONTROLLER_MOUSE: &str = "controller-mouse";
/// The section of what new games have, until they have their own settings.
pub const NEW_GAMES: &str = "new games";
const YES: &str = "yes";
const NO: &str = "no";

/// How `yes` and `no` are written.
#[must_use]
pub fn yes_or_no(value: bool) -> &'static str {
    if value { YES } else { NO }
}

/// Reads a volume from 0 to 100, with or without `%` at the end.
#[must_use]
pub fn read_volume(text: &str) -> Option<u8> {
    let number = text.strip_suffix('%').unwrap_or(text);
    number.parse().ok().filter(|&volume| volume <= 100)
}

enum Line<'a> {
    /// Empty, or a comment.
    Nothing,
    Section(&'a str),
    Setting(&'a str, &'a str),
    Unknown,
}

fn read_line(line: &str) -> Line<'_> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        Line::Nothing
    } else if let Some(name) = line.strip_prefix('[').and_then(|line| line.strip_suffix(']')) {
        Line::Section(name)
    } else {
        match line.split_once('=') {
            Some((key, value)) if !value.trim().is_empty() => Line::Setting(key.trim(), value.trim()),
            _ => Line::Unknown,
        }
    }
}

/// Reads what is set for the game whose section `is_game` accepts. When something is set twice, the last one counts.
pub fn read(file: &str, is_game: impl Fn(&str) -> bool) -> (Settings, Vec<Warning>) {
    let (mut settings, mut warnings) = (Settings::default(), Vec::new());
    let mut is_inside = false;
    for (line, text) in (1..).zip(file.lines()) {
        match read_line(text) {
            Line::Section(name) => is_inside = is_game(name),
            Line::Setting(NAME, value) if is_inside => settings.name = Some(value.to_owned()),
            Line::Setting(CD, value) if is_inside => settings.cd = Some(Value { text: value.to_owned(), line }),
            Line::Setting(key @ (WINDOW | DISC_IN_REGISTRY | HIDE_POINTER | SHOW_PERFORMANCE), value) if is_inside => {
                let (key, place) = match key {
                    WINDOW => (WINDOW, &mut settings.window),
                    DISC_IN_REGISTRY => (DISC_IN_REGISTRY, &mut settings.disc_in_registry),
                    SHOW_PERFORMANCE => (SHOW_PERFORMANCE, &mut settings.show_performance),
                    _ => (HIDE_POINTER, &mut settings.hide_pointer),
                };
                match value {
                    YES => *place = Some(true),
                    NO => *place = Some(false),
                    _ => warnings
                        .push(Warning { line, kind: WarningKind::WrongValue { key, expected: "'yes' or 'no'" } }),
                }
            }
            Line::Setting(VOLUME, value) if is_inside => match read_volume(value) {
                Some(volume) => settings.volume = Some(volume),
                None => {
                    let kind = WarningKind::WrongValue { key: VOLUME, expected: "a number from 0 to 100" };
                    warnings.push(Warning { line, kind });
                }
            },
            Line::Setting(CONTROLLER, value) if is_inside => match Mode::read(value) {
                Some(mode) => settings.controller = Some(mode),
                None => {
                    let expected = "'joystick', 'keyboard' or 'no'";
                    warnings.push(Warning { line, kind: WarningKind::WrongValue { key: CONTROLLER, expected } });
                }
            },
            Line::Setting(CONTROLLER_MOUSE, value) if is_inside => match MouseSpeed::read(value) {
                Some(speed) => settings.controller_mouse = Some(speed),
                None => {
                    let expected = "a percent from 1 to 400, or 'no'";
                    warnings.push(Warning { line, kind: WarningKind::WrongValue { key: CONTROLLER_MOUSE, expected } });
                }
            },
            Line::Setting(CONTROLLER_KEYS, value) if is_inside => match Keys::read(value) {
                Some(keys) => settings.controller_keys = Some(keys),
                None => {
                    let kind = WarningKind::WrongValue { key: CONTROLLER_KEYS, expected: "the 24 keys" };
                    warnings.push(Warning { line, kind });
                }
            },
            Line::Setting(CONTROLLER_BUTTONS, value) if is_inside => match Buttons::read(value) {
                Some(buttons) => settings.controller_buttons = Some(buttons),
                None => {
                    let expected = "the 12 buttons, each one once";
                    let kind = WarningKind::WrongValue { key: CONTROLLER_BUTTONS, expected };
                    warnings.push(Warning { line, kind });
                }
            },
            Line::Setting(key, _) if is_inside => {
                warnings.push(Warning { line, kind: WarningKind::UnknownKey(key.to_owned()) });
            }
            Line::Unknown if is_inside => warnings.push(Warning { line, kind: WarningKind::NoValue }),
            Line::Nothing | Line::Setting(..) | Line::Unknown => {}
        }
    }
    (settings, warnings)
}

/// Changes a setting of a game and nothing else in the file. `None` if one of them cannot be written in a line.
pub fn set(file: &str, game: &str, is_game: impl Fn(&str) -> bool, key: &str, value: &str) -> Option<String> {
    let new = format!("{key} = {value}");
    let section = format!("[{game}]");
    let is_written = matches!(read_line(&new), Line::Setting(_, read) if read == value)
        && matches!(read_line(&section), Line::Section(name) if name == game)
        && ![game, value].iter().any(|text| text.contains(['\n', '\r']));
    if !is_written {
        return None;
    }
    let mut lines: Vec<&str> = file.lines().collect();
    // The last ones are the ones that count.
    let (mut last_section, mut old, mut is_inside) = (None, None, false);
    for (at, line) in lines.iter().enumerate() {
        match read_line(line) {
            Line::Section(name) => {
                is_inside = is_game(name);
                last_section = if is_inside { Some(at) } else { last_section };
            }
            Line::Setting(other, _) if is_inside && other == key => old = Some(at),
            _ => {}
        }
    }
    if let Some(at) = old {
        lines[at] = &new;
    } else if let Some(at) = last_section {
        lines.insert(at + 1, &new);
    } else {
        if !lines.is_empty() {
            lines.push("");
        }
        lines.extend([section.as_str(), &new]);
    }
    Some(lines.join("\n") + "\n")
}

/// The games that have a section, in order and without repetition.
#[must_use]
pub fn games(file: &str) -> Vec<&str> {
    let mut games = Vec::new();
    for line in file.lines() {
        if let Line::Section(name) = read_line(line)
            && name.starts_with('/')
            && !games.contains(&name)
        {
            games.push(name);
        }
    }
    games
}

/// Takes one setting of a game away.
pub fn unset(file: &str, is_game: impl Fn(&str) -> bool, key: &str) -> String {
    let mut is_inside = false;
    let stays = |line: &&str| {
        let line = read_line(line);
        if let Line::Section(name) = line {
            is_inside = is_game(name);
        }
        !(is_inside && matches!(line, Line::Setting(other, _) if other == key))
    };
    file.lines().filter(stays).map(|line| format!("{line}\n")).collect()
}

/// Takes away what is set for a game, and also its section when it is not kept. With it, the name of the game stays.
/// Comments always stay.
pub fn clear(file: &str, is_game: impl Fn(&str) -> bool, keeps_section: bool) -> String {
    let mut is_inside = false;
    let stays = |line: &&str| match read_line(line) {
        Line::Section(name) => {
            is_inside = is_game(name);
            !is_inside || keeps_section
        }
        Line::Setting(NAME, _) => !is_inside || keeps_section,
        Line::Setting(..) | Line::Unknown => !is_inside,
        Line::Nothing => !is_inside || keeps_section || !line.trim().is_empty(),
    };
    file.lines().filter(stays).map(|line| format!("{line}\n")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    const FILE: &str = "# my games\n\n[/a/One.exe]\ncd = /discs/one = 1.iso\n[/b/[Two] #2.exe]\n  speed=9\nnothing\n\
                        cd=\n[/c/Three.exe]\n# no disc\n";

    #[test]
    fn games_are_the_sections_with_a_path() {
        let file = "[new games]\nvolume = 5\n[/a.exe]\n[/b.exe]\n[/a.exe]\nvolume = 1\n";
        assert_eq!(games(file), ["/a.exe", "/b.exe"]);
        let new = read(file, |name| name == NEW_GAMES).0;
        let of = |name: &str| read(file, |other| other == name).0.or(&new).volume;
        assert_eq!((of("/a.exe"), of("/b.exe"), of("/c.exe")), (Some(1), Some(5), Some(5)));
        assert!(games("").is_empty());
    }

    #[test]
    fn what_is_set_for_a_game_is_taken_away_alone() {
        let file = "[/a]\nvolume = 1\n\n[/b]\n# mine\nvolume = 2\nwrong\n\n[/c]\nvolume = 3\n";
        let is_b = |name: &str| name == "/b";
        assert_eq!(clear(file, is_b, true), "[/a]\nvolume = 1\n\n[/b]\n# mine\n\n[/c]\nvolume = 3\n");
        assert_eq!(clear(file, is_b, false), "[/a]\nvolume = 1\n\n# mine\n[/c]\nvolume = 3\n");
        assert_eq!(clear(file, |_| false, false), file);
    }

    fn cd(file: &str, game: &str) -> Option<String> {
        read(file, |name| name == game).0.cd.map(|cd| cd.text)
    }

    #[test]
    fn each_game_has_its_own_settings() {
        assert_eq!(cd(FILE, "/a/One.exe").as_deref(), Some("/discs/one = 1.iso"));
        assert_eq!(read(FILE, |name| name == "/c/Three.exe"), (Settings::default(), vec![]));
        assert_eq!(read(FILE, |_| false), (Settings::default(), vec![]));
    }

    #[test]
    fn unknown_lines_are_told_only_to_their_game() {
        let (settings, warnings) = read(FILE, |name| name == "/b/[Two] #2.exe");
        assert_eq!(settings, Settings::default());
        let told: Vec<String> = warnings.iter().map(Warning::to_string).collect();
        assert_eq!(
            told,
            [
                "line 6: 'speed' is not a known setting",
                "line 7: a setting is written as 'name = value'",
                "line 8: a setting is written as 'name = value'"
            ]
        );
    }

    #[test]
    fn saving_changes_only_one_line() {
        let save = |file, game: &str, cd| set(file, game, |name| name == game, CD, cd).unwrap();
        assert_eq!(save(FILE, "/a/One.exe", "/new"), FILE.replace("/discs/one = 1.iso", "/new"));
        let three = "[/c/Three.exe]\n";
        assert_eq!(save(FILE, "/c/Three.exe", "/new"), FILE.replace(three, &format!("{three}cd = /new\n")));
        assert_eq!(save(FILE, "/d.exe", "/new"), format!("{FILE}\n[/d.exe]\ncd = /new\n"));
        assert_eq!(save("", "/d.exe", "/new"), "[/d.exe]\ncd = /new\n");
        assert_eq!(save("[/d.exe]\ncd = 1\ncd = 2", "/d.exe", "/new"), "[/d.exe]\ncd = 1\ncd = /new\n");
    }

    #[test]
    fn window_is_yes_or_no() {
        let window = |value: &str| {
            let (settings, warnings) = read(&format!("[/a.exe]\nwindow = {value}\n"), |_| true);
            (settings.window, warnings.first().map(Warning::to_string))
        };
        for value in [true, false] {
            assert_eq!(window(yes_or_no(value)), (Some(value), None));
        }
        assert_eq!(window("maybe"), (None, Some("line 2: 'window' must be 'yes' or 'no'".to_owned())));
        // Each setting has its own line.
        let saved = set(FILE, "/a/One.exe", |name| name == "/a/One.exe", WINDOW, "yes").unwrap();
        assert_eq!(saved, FILE.replace("One.exe]\n", "One.exe]\nwindow = yes\n"));
    }

    #[test]
    fn disc_in_registry_is_yes_or_no() {
        let file =
            "[/a.exe]\ndisc-in-registry = yes\n[/b.exe]\ndisc-in-registry = no\n[/c.exe]\ndisc-in-registry = 1\n";
        let read = |game: &str| read(file, |name| name == game);
        assert_eq!(read("/a.exe").0.disc_in_registry, Some(true));
        assert_eq!(read("/b.exe").0.disc_in_registry, Some(false));
        let (settings, warnings) = read("/c.exe");
        assert_eq!(settings.disc_in_registry, None);
        let kind = WarningKind::WrongValue { key: DISC_IN_REGISTRY, expected: "'yes' or 'no'" };
        assert_eq!(warnings, [Warning { line: 6, kind }]);
    }

    #[test]
    fn hidden_pointer_is_yes_or_no() {
        let file = "[/a.exe]\nhide-pointer = yes\n[/b.exe]\nhide-pointer = no\n[/c.exe]\nhide-pointer = sim\n";
        let read = |game: &str| read(file, |name| name == game);
        assert_eq!((read("/a.exe").0.hide_pointer, read("/b.exe").0.hide_pointer), (Some(true), Some(false)));
        let (settings, warnings) = read("/c.exe");
        let kind = WarningKind::WrongValue { key: HIDE_POINTER, expected: "'yes' or 'no'" };
        assert_eq!((settings.hide_pointer, warnings), (None, vec![Warning { line: 6, kind }]));
    }

    #[test]
    fn performance_is_yes_or_no_and_new_games_may_have_it() {
        let file = "[new games]\nshow-performance = yes\n[/a.exe]\nshow-performance = no\n[/b.exe]\nvolume = 5\n";
        let new = read(file, |name| name == NEW_GAMES).0;
        let of = |game: &str| read(file, |name| name == game).0.or(&new).show_performance;
        assert_eq!((of("/a.exe"), of("/b.exe")), (Some(false), Some(true)));
    }

    #[test]
    fn controller_has_its_buttons_in_each_game() {
        let file = "[new games]\ncontroller = no\n[/a.exe]\ncontroller = keyboard\ncontroller-mouse = no\ncontroller-keys = a\n\
                    controller-buttons = B A X Y LB RB Back Start L3 R3 LT RT\n[/b.exe]\ncontroller-buttons = A B\n";
        let new = read(file, |name| name == NEW_GAMES).0;
        let (a, warnings) = read(file, |name| name == "/a.exe");
        assert_eq!((a.controller, a.controller_keys, warnings.len()), (Some(Mode::Keyboard), None, 1));
        assert_eq!(a.controller_mouse, Some(MouseSpeed::KEYS));
        assert_eq!(a.controller_buttons.map(|buttons| buttons.all()[0]), Some(crate::pad::Button::B));
        let (b, warnings) = read(file, |name| name == "/b.exe");
        assert_eq!((b.controller_buttons, warnings.len(), b.or(&new).controller), (None, 1, Some(Mode::Off)));
    }

    #[test]
    fn volume_is_a_percentage() {
        for (text, volume) in [("0", Some(0)), ("27%", Some(27)), ("100", Some(100))] {
            assert_eq!(read_volume(text), volume, "{text}");
        }
        for text in ["101", "-1", "256", "", "%", "2.5", "10%%", "loud"] {
            assert_eq!(read_volume(text), None, "{text}");
        }
        assert_eq!(read("[/a.exe]\nvolume = 82%\n", |_| true).0.volume, Some(82));
        let (settings, warnings) = read("[/a.exe]\nvolume = 5\nvolume = loud\n", |_| true);
        assert_eq!(settings.volume, Some(5));
        assert_eq!(warnings[0].to_string(), "line 3: 'volume' must be a number from 0 to 100");
    }

    #[test]
    fn paths_that_do_not_fit_in_a_line_are_not_saved() {
        for (game, disc) in [("/a\n.exe", "/a"), ("/a.exe", "/a\n[/b.exe]"), ("/a.exe", "/a "), ("/a.exe", "")] {
            assert_eq!(set("", game, |_| false, CD, disc), None, "{game:?} {disc:?}");
        }
    }

    /// What is saved is what is read later, whatever else is in the file.
    #[test]
    fn what_is_saved_is_read_back() {
        const PIECES: [&str; 12] = ["[", "]", "=", "#", "\n", " ", "cd", "/a", "[/g.exe]\n", "cd = /x\n", "\r\n", "é"];
        for_each_seed(20_000, |random| {
            let mut any = |most| -> String {
                (0..random.below(most)).map(|_| PIECES[random.below(12) as usize]).collect::<String>()
            };
            let (file, disc) = (any(20), any(6));
            if let Some(saved) = set(&file, "/g.exe", |name| name == "/g.exe", CD, &disc) {
                assert_eq!(cd(&saved, "/g.exe"), Some(disc), "{file:?}");
            }
        });
    }

    #[test]
    fn name_stays_without_the_profile() {
        let file = "[/a]\nname = A game\nvolume = 5\n\n[/b]\nname = B\n";
        let is_a = |name: &str| name == "/a";
        assert_eq!(read(file, is_a).0.name.as_deref(), Some("A game"));
        assert_eq!(clear(file, is_a, true), "[/a]\nname = A game\n\n[/b]\nname = B\n");
        assert!(!clear(file, is_a, false).contains("A game"));
        assert_eq!(unset(file, is_a, NAME), "[/a]\nvolume = 5\n\n[/b]\nname = B\n");
    }
}
