//! The command line.

#![deny(unsafe_code)]

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::time::Duration;

use wintux_core::input;
use wintux_core::pad::{Buttons, Keys, Mode, MouseSpeed};
use wintux_core::settings::read_volume;

use crate::capture::{Capture, Script};

pub const HELP: &str = "\
Usage: wintux
       wintux GAME.EXE [ARGUMENT]...
       wintux OPTION

Runs 32-bit Windows games on Linux. The list of the ones that were tested is in docs/COMPATIBILITY.md, in the source.
The game sees its own folder as drive C:. Without a game, a window opens with the ones that were already played, where
one can be chosen and its options changed.
The options to run a game may also come after it. The other arguments, and all of them after '--', are for the game.

While it runs, Alt+Enter changes between the full screen and a window, PageUp and PageDown change the volume, Delete
mutes it and F12 saves a picture of the screen. The window has a menu with these and more, where the keys can be
changed.

Options:
      --check GAME.EXE    List what the game needs from Windows, without running it
      --report GAME.EXE [ARGUMENT]...
                          Run the game and, at the end, explain what happened. After an error, this is also
                          saved in ~/.local/state/wintux, with or without this option
      --cd DISC           Run the game with this in its CD-ROM drive, D:. It is an image ('.iso', '.cue' or
                          '.bin') or a folder
      --full-screen       Run the game in the full screen. Without this, it is in a window whose size can be changed
      --window            Run the game in a window, even if the full screen was saved
      --volume PERCENT    Run the game with this much of its volume, from 0 to 100, such as '27' or '27%'
      --mute              Run the game without sound, as '--volume 0'
      --save              Together with the options of the disc, the screen or the volume: from now on, this game is
                          always like this. It is written in ~/.config/wintux/games.conf
      --capture SECONDS FILE.PNG GAME.EXE [ARGUMENT]...
                          Run the game without a screen for this long, or until it ends, and save what it was showing.
                          With FILE.WAV, save everything that it played instead. Can be used together with '--report'
      --input \"SECONDS:ACTION ...\"
                          With '--capture', press a key ('5:enter'), move the mouse ('6:320x240'), press one of its
                          buttons ('6.5:left') or one of the controller ('7:pad-a') at these moments
  -h, --help              Show this help
  -V, --version           Show the version
";

/// How to run a program.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub with_report: bool,
    /// The disc of the game: its image or a folder with its files.
    pub disc: Option<PathBuf>,
    /// Whether it is in a window, when that was asked for.
    pub window: Option<bool>,
    /// From 0 to 100, when that was asked for.
    pub volume: Option<u8>,
    /// The fix of that name, when it is turned on or off in the menu.
    pub disc_in_registry: Option<bool>,
    /// Whether the pointer is hidden over the game, as chosen in the menu.
    pub hide_pointer: Option<bool>,
    /// Whether how fast the game goes is shown over it, as chosen in the menu.
    pub show_performance: Option<bool>,
    /// What the controllers are for the game, the buttons of its joystick and the keys, as chosen in the menu.
    pub controller: Option<Mode>,
    pub controller_buttons: Option<Buttons>,
    pub controller_keys: Option<Keys>,
    pub controller_mouse: Option<MouseSpeed>,
    /// Only together with something that can be saved.
    pub save: bool,
    pub capture: Option<Capture>,
    /// Only together with `capture`.
    pub script: Script,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Run {
        program: PathBuf,
        arguments: Vec<OsString>,
        options: Box<Options>,
    },
    /// The user chooses the program in the window.
    Choose,
    Check(PathBuf),
    Help,
    Version,
    Invalid(String),
}

pub fn parse(arguments: impl IntoIterator<Item = OsString>) -> Command {
    parse_all(arguments.into_iter()).unwrap_or_else(Command::Invalid)
}

const MISSING: &str = "these options need a program to run";

fn parse_all(mut arguments: impl Iterator<Item = OsString>) -> Result<Command, String> {
    let mut options = Options::default();
    let command = loop {
        let Some(first) = arguments.next() else {
            return if options == Options::default() { Ok(Command::Choose) } else { Err(MISSING.to_owned()) };
        };
        if options.take(&first, &mut arguments)? {
            continue;
        }
        match first.to_str() {
            Some("--check") => {
                break Command::Check(arguments.next().ok_or("'--check' needs the path of a program")?.into());
            }
            Some("-h" | "--help") => break Command::Help,
            Some("-V" | "--version") => break Command::Version,
            Some(option) if option.starts_with('-') => return Err(format!("unknown option '{option}'")),
            _ => return parse_run(first.into(), arguments, options),
        }
    };
    if options != Options::default() {
        return Err(MISSING.to_owned());
    }
    match arguments.next() {
        Some(extra) => Err(format!("unexpected argument '{}'", extra.display())),
        None => Ok(command),
    }
}

/// What comes after the program is for it, except our own options. After `--`, everything is.
fn parse_run(
    program: PathBuf,
    mut rest: impl Iterator<Item = OsString>,
    mut options: Options,
) -> Result<Command, String> {
    let mut arguments = Vec::new();
    while let Some(argument) = rest.next() {
        if argument == "--" {
            arguments.extend(rest);
            break;
        }
        if !options.take(&argument, &mut rest)? {
            arguments.push(argument);
        }
    }
    if !options.script.is_empty() && options.capture.is_none() {
        return Err("'--input' only works with '--capture'".to_owned());
    }
    if options.save && options.disc.is_none() && options.window.is_none() && options.volume.is_none() {
        return Err(
            "'--save' needs what to save: '--cd', '--window', '--full-screen', '--volume' or '--mute'".to_owned()
        );
    }
    Ok(Command::Run { program, arguments, options: Box::new(options) })
}

impl Options {
    /// Reads an option about how to run a program, with what it needs from `rest`. Returns whether it was one.
    fn take(&mut self, option: &OsStr, rest: &mut impl Iterator<Item = OsString>) -> Result<bool, String> {
        match option.to_str() {
            Some("--report") => self.with_report = true,
            Some("--cd") => self.disc = Some(rest.next().ok_or("'--cd' needs an image or a folder")?.into()),
            Some("--window") => self.window = Some(true),
            Some("--full-screen") => self.window = Some(false),
            Some("--mute") => self.volume = Some(0),
            Some("--volume") => {
                let volume = rest.next().and_then(|volume| read_volume(volume.to_str()?));
                self.volume = Some(volume.ok_or("'--volume' needs a number from 0 to 100")?);
            }
            Some("--save") => self.save = true,
            Some("--capture") => {
                let seconds = rest.next().and_then(|seconds| seconds.to_str()?.parse().ok());
                let (Some(seconds), Some(file)) = (seconds, rest.next()) else {
                    return Err("'--capture' needs how many seconds to wait and a file".to_owned());
                };
                self.capture = Some(Capture { after: Duration::from_secs(seconds), file: file.into() });
            }
            Some("--input") => {
                let script = rest.next().ok_or("'--input' needs what the user does")?;
                let script = script.to_str().ok_or("'--input' needs what the user does")?;
                self.script = input::parse(script).map_err(|error| format!("'--input': {error}"))?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_words(words: &[&str]) -> Command {
        parse(words.iter().map(OsString::from))
    }

    #[test]
    fn help_tells_the_first_keys_of_the_shortcuts() {
        let keys = wintux_core::keys::Keys::default();
        let help = HELP.replace('\n', " ");
        for name in wintux_core::keys::Name::ALL {
            let combo = keys.of(name).to_string();
            assert!(help.contains(&format!("{combo} ")), "{combo} is not in the help");
        }
    }

    #[test]
    fn long_and_short_options_are_the_same() {
        assert_eq!(parse_words(&["--help"]), parse_words(&["-h"]));
        assert_eq!(parse_words(&["--version"]), parse_words(&["-V"]));
    }

    #[test]
    fn everything_after_the_program_is_for_it() {
        let run = |with_report, capture, script| {
            let arguments = vec!["--help".into(), "x".into()];
            Command::Run {
                program: "game.exe".into(),
                arguments,
                options: Box::new(Options { with_report, capture, script, ..Options::default() }),
            }
        };
        assert_eq!(parse_words(&["game.exe", "--help", "x"]), run(false, None, vec![]));
        assert_eq!(parse_words(&["--report", "game.exe", "--help", "x"]), run(true, None, vec![]));
        let capture = Capture { after: Duration::from_secs(5), file: "a.png".into() };
        let words = ["--capture", "5", "a.png", "--input", "1:2x3", "--report", "game.exe", "--help", "x"];
        let script = vec![(Duration::from_secs(1), input::Input::Pointer { x: 2, y: 3 })];
        assert_eq!(parse_words(&words), run(true, Some(capture), script));
    }

    #[test]
    fn options_may_come_after_the_program() {
        let words = ["--capture", "5", "a.png", "--cd", "a disc", "--save", "--report", "--input", "1:enter"];
        let Command::Run { options, .. } = parse_words(&[&words[..], &["a.exe"]].concat()) else {
            panic!("it must run")
        };
        let run = |arguments: &[&str]| Command::Run {
            program: "a.exe".into(),
            arguments: arguments.iter().map(OsString::from).collect(),
            options: options.clone(),
        };
        assert_eq!(parse_words(&[&["a.exe"], &words[..]].concat()), run(&[]));
        assert_eq!(parse_words(&[&["a.exe", "-window"], &words[..], &["/x"]].concat()), run(&["-window", "/x"]));
        let after = [&words[..], &["a.exe", "x", "--", "--cd", "--", "y"]].concat();
        assert_eq!(parse_words(&after), run(&["x", "--cd", "--", "y"]));
    }

    #[test]
    fn disc_may_be_saved() {
        for (words, save) in [(&["--cd", "a disc", "a.exe"][..], false), (&["--save", "--cd", "a disc", "a.exe"], true)]
        {
            let Command::Run { options, .. } = parse_words(words) else { panic!("it must run") };
            assert_eq!((options.disc, options.save), (Some("a disc".into()), save));
        }
    }

    #[test]
    fn last_word_about_the_window_wins() {
        for (words, window) in [
            (&["a.exe"][..], None),
            (&["--window", "--save", "a.exe"], Some(true)),
            (&["--window", "a.exe", "--full-screen"], Some(false)),
        ] {
            let Command::Run { options, .. } = parse_words(words) else { panic!("it must run") };
            assert_eq!(options.window, window);
        }
    }

    #[test]
    fn volume_is_a_number_or_nothing_at_all() {
        for (words, volume) in [
            (&["a.exe"][..], None),
            (&["--volume", "27%", "--save", "a.exe"], Some(27)),
            (&["a.exe", "--volume", "82"], Some(82)),
            (&["a.exe", "--mute"], Some(0)),
        ] {
            let Command::Run { options, .. } = parse_words(words) else { panic!("it must run") };
            assert_eq!(options.volume, volume);
        }
    }

    #[test]
    fn check_takes_one_program() {
        assert_eq!(parse_words(&[]), Command::Choose);
        assert_eq!(parse_words(&["--check", "a game.exe"]), Command::Check("a game.exe".into()));
    }

    #[test]
    fn anything_else_is_invalid() {
        let wrong: [&[&str]; 20] = [
            &["--versio"],
            &["--version", "x"],
            &["--check"],
            &["--report"],
            &["--cd"],
            &["--save", "a.exe"],
            &["a.exe", "--save"],
            &["a.exe", "--volume"],
            &["--volume", "101", "a.exe"],
            &["--volume", "a.exe"],
            &["a.exe", "--cd"],
            &["a.exe", "--capture", "5"],
            &["a.exe", "--input", "1:a"],
            &["--", "a.exe"],
            &["--report", "--help"],
            &["--capture", "5"],
            &["--capture", "x", "a.png", "a.exe"],
            &["--check", "a.exe", "b.exe"],
            &["--input", "1:a", "a.exe"],
            &["--capture", "5", "a.png", "--input", "1", "a.exe"],
        ];
        for words in wrong {
            assert!(matches!(parse_words(words), Command::Invalid(_)), "{words:?}");
        }
    }
}
