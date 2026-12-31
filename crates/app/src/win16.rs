//! Programs of 16 bits (Windows 3.x). The crate `wintux-win16` runs them; here is only what the command line and the
//! settings have to do with it, and what the window of `wintux` shows of them when they are inside it. They use none
//! of the state of the 32-bit ones.

#![deny(unsafe_code)]

use std::convert::Infallible;
use std::ffi::OsString;
use std::fmt::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use wintux_core::input::{Button, Input};
use wintux_core::path::WindowsPath;
use wintux_core::pixels::Picture;
use wintux_core::settings::{WIN16, WIN16_INSIDE, yes_or_no};
use wintux_core::sound::Volume;
use wintux_win16::screen::{self, Pointer};

use crate::capture::Script;
use crate::cli::Options;
use crate::folder::GameFolder;
use crate::report::Report;
use crate::settings::Section;
use crate::state::{self, Program};
use crate::{pads, run, settings, time_played, window};

/// Whether a file is a 16-bit program. A file that cannot be read is not: the error is told by who opens it next.
pub fn is_program(program: &Path) -> bool {
    std::fs::read(program).is_ok_and(|data| wintux_win16::is_program(&data))
}

/// What the program needs from Windows, as text.
pub fn check(program: &Path) -> Result<String, String> {
    let needs = wintux_win16::check(program, None).map_err(|error| format!("{}: {error}", program.display()))?;
    let name = program.file_name().unwrap_or(program.as_os_str()).to_string_lossy();
    Ok(format!("{name} (16 bits)\n\n{needs}"))
}

/// Runs the program. When it ends, `wintux` ends too, or goes back to the window where the program was chosen. Returns
/// only if it cannot start.
pub fn run(program: &Path, arguments: &[OsString], options: &Options) -> Result<Infallible, String> {
    if options.save {
        run::save(options, program)?;
    }
    let file = settings::File::open().and_then(|file| file.map_err(|error| eprintln!("wintux: {error}")).ok());
    let saved = file.as_ref().map(|file| file.settings(&Section::of(program))).unwrap_or_default();
    let place = program.parent().unwrap_or(Path::new(""));
    let disc = run::choose_disc(options, file.as_ref(), &saved, place)?.map(|(_, disc)| disc);
    let volume = options.volume.or(saved.volume).unwrap_or(100);
    let mut how =
        wintux_win16::Options { name: "wintux", volume, disc: disc.clone(), ..wintux_win16::Options::default() };
    let texts: Vec<_> = arguments.iter().map(|argument| argument.to_string_lossy().into_owned()).collect();
    if let Some(capture) = &options.capture {
        if !capture.file.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("png")) {
            return Err("'--capture' only saves '.png' files of 16-bit programs".to_owned());
        }
        how.capture = Some(capture.file.clone());
        how.events = events(&options.script, capture.after);
        std::process::exit(wintux_win16::run(program, &texts, &how)?);
    }

    let (Some(folder), Some(name)) = (program.parent(), program.file_name()) else {
        return Err("this is not a file".to_owned());
    };
    let path = WindowsPath { parts: vec![name.to_string_lossy().into_owned()], ..WindowsPath::default() };
    let in_window = options.window.or(saved.window).unwrap_or(true);
    let state = Program {
        path,
        file: program.to_owned(),
        arguments: arguments.to_vec(),
        asked_disc: disc.clone().filter(|_| options.disc.is_some()),
        disc,
        in_window,
        ..Program::default()
    };
    state::start(state, GameFolder::new(folder.to_owned(), None), Report::new(false), None);
    state::get().sound().volume = Volume::new(volume);
    window::set_hides_pointer(saved.hide_pointer == Some(true));
    window::set_shows_performance(saved.show_performance == Some(true));
    pads::set_controls(saved.controls.complete());
    how.at_end = Some(end);
    if wants_inside() {
        IS_INSIDE.store(true, Ordering::Relaxed);
        how.display = wintux_win16::Display::Inside;
        window::open();
    } else {
        window::remember_played();
    }
    match wintux_win16::run(program, &texts, &how) {
        Ok(code) => {
            end(code.cast_unsigned());
            std::process::exit(code)
        }
        Err(error) => {
            if window::is_from_window() {
                window::show_failure(&error, None);
                window::return_to_grid();
            }
            Err(error)
        }
    }
}

/// The program ended. Returns when `wintux` must end too.
fn end(code: u32) {
    time_played::end();
    // After an error, what saving needs may be in use forever.
    if is_inside()
        && code != wintux_win16::FAILED
        && window::keeps_profile()
        && let Err(error) = run::save_current()
    {
        eprintln!("wintux: the options were not saved: {error}");
    }
    if window::returns() || window::is_from_window() && !IS_LEAVING.load(Ordering::Relaxed) {
        window::return_to_grid();
    }
}

/// The program that runs is a 16-bit one, inside the window of `wintux`.
static IS_INSIDE: AtomicBool = AtomicBool::new(false);
/// The user closed the window of `wintux`, and not only the program.
static IS_LEAVING: AtomicBool = AtomicBool::new(false);

pub fn is_inside() -> bool {
    IS_INSIDE.load(Ordering::Relaxed)
}

/// Where what is for all these programs is saved.
fn section() -> Section {
    Section::written(WIN16.into())
}

/// Whether the user wants the next programs inside the window of `wintux`.
pub fn wants_inside() -> bool {
    let file = settings::File::open().and_then(Result::ok);
    file.and_then(|file| file.settings(&section()).win16_inside).unwrap_or(true)
}

pub fn save_inside(is_inside: bool) -> Result<(), String> {
    let mut file = settings::File::open().ok_or("there is no folder for the settings: HOME is not set")??;
    file.set(&section(), WIN16_INSIDE, yes_or_no(is_inside).as_ref())?;
    file.save()
}

/// It changes when there may be something new in `picture`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Version {
    windows: u64,
    /// The drawn pointer, and where it is.
    pointer: Option<(u32, (i32, i32))>,
}

pub fn version() -> Version {
    let pointer = match screen::pointer() {
        Pointer::Dots { corner, .. } if !window::hides_pointer() => Some((screen::pointer_kind(), corner)),
        _ => None,
    };
    Version { windows: screen::version(), pointer }
}

/// The windows of the program, with its pointer when it is not the usual one.
pub fn picture() -> Option<Picture> {
    let (width, height, colors) = screen::picture()?;
    let mut picture = Picture { width: u32::try_from(width).ok()?, height: u32::try_from(height).ok()?, colors };
    if let Pointer::Dots { corner, dots } = screen::pointer()
        && !window::hides_pointer()
    {
        for (x, y, color) in dots {
            let place = (usize::try_from(corner.0 + x), usize::try_from(corner.1 + y));
            if let (Ok(x), Ok(y)) = place
                && x < width
                && y < height
            {
                picture.colors[y * width + x] = color;
            }
        }
    }
    Some(picture)
}

/// Whether the pointer is the arrow of the desktop, and not one drawn in the picture.
pub fn has_usual_pointer() -> bool {
    matches!(screen::pointer(), Pointer::Arrow)
}

/// Where the program put the pointer, if it did.
pub fn take_moved() -> Option<(i32, i32)> {
    let moved = screen::take_moved()?;
    *POINTER.lock().unwrap_or_else(PoisonError::into_inner) = moved;
    Some(moved)
}

pub fn set_volume(percent: u8) {
    screen::set_volume(percent);
}

/// The program is asked to end. `returns` is whether the window of `wintux` stays, without it. Returns whether it has a
/// window to ask.
pub fn ask_to_close(returns: bool) -> bool {
    IS_LEAVING.store(!returns, Ordering::Relaxed);
    screen::ask_to_close()
}

/// The keys that change what the others write.
#[derive(Default)]
struct Held {
    shift: bool,
    control: bool,
    alt: bool,
    has_caps_lock: bool,
}

static HELD: Mutex<Held> = Mutex::new(Held { shift: false, control: false, alt: false, has_caps_lock: false });

/// The user went to another program.
pub fn leave() {
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    *held = Held { has_caps_lock: held.has_caps_lock, ..Held::default() };
    screen::leave();
}

/// Where the user, or the program, left the mouse.
static POINTER: Mutex<(i32, i32)> = Mutex::new((0, 0));

pub fn pointer() -> (i32, i32) {
    *POINTER.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Gives the program what the user did.
pub fn give(input: Input) {
    if let Input::Pointer { x, y } = input {
        *POINTER.lock().unwrap_or_else(PoisonError::into_inner) = (x, y);
        return screen::point(x, y);
    }
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    screen::send(&event(input, &mut held));
}

/// What the user did, in the words of `wintux_win16::Options::events`.
fn event(input: Input, held: &mut Held) -> String {
    let (key, is_down) = match input {
        Input::Pointer { x, y } => return format!("m {x} {y}"),
        Input::Button { button, is_down } => return format!("{} {}", if is_down { "d" } else { "u" }, number(button)),
        Input::Key { key, is_down } => (key, is_down),
        Input::Pad { .. } => return String::new(),
    };
    match key.code {
        0x10 => held.shift = is_down,
        0x11 => held.control = is_down,
        0x12 => held.alt = is_down,
        0x14 if is_down => held.has_caps_lock = !held.has_caps_lock,
        _ => {}
    }
    let word = if is_down { "kd" } else { "ku" };
    let mut text = format!("{word} {} {} {}", key.code, key.scan, u8::from(key.is_extended));
    let letter = key.character(held.shift, held.has_caps_lock, false);
    if let Some(letter) = letter.filter(|_| is_down && !held.control && !held.alt) {
        // Writing to a text never fails.
        let _ = write!(text, "; ch {letter}");
    }
    text
}

fn number(button: Button) -> u8 {
    match button {
        Button::Left => 0,
        Button::Middle => 1,
        Button::Right => 2,
    }
}

/// What the user does, in the words of `wintux_win16::Options::events`, until it is time to save the picture.
fn events(script: &Script, end: Duration) -> String {
    /// The unit of `wait`.
    const STEP: u128 = 50;
    let mut text = String::new();
    let mut now = 0;
    let mut wait = |text: &mut String, at: Duration| {
        let at = at.as_millis() / STEP;
        // Writing to a text never fails.
        let _ = write!(text, "wait {}; ", at.saturating_sub(now));
        now = now.max(at);
    };
    for &(at, input) in script.iter().take_while(|(at, _)| *at < end) {
        wait(&mut text, at);
        let _ = match input {
            Input::Pointer { x, y } => write!(text, "m {x} {y}; "),
            Input::Button { button, is_down } => {
                write!(text, "{} {}; ", if is_down { "d" } else { "u" }, number(button))
            }
            Input::Key { key, is_down: false } => write!(text, "ku {}; ", key.code),
            Input::Key { key, is_down: true } => match key.written[0] {
                Some(letter) => write!(text, "kd {}; ch {letter}; ", key.code),
                None => write!(text, "kd {}; ", key.code),
            },
            Input::Pad { .. } => Ok(()),
        };
    }
    wait(&mut text, end);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_write_letters_only_without_control_and_alt() {
        let mut held = Held::default();
        let mut press = |code, scan, letter: u8, is_down| {
            let written = [Some(letter), Some(letter.to_ascii_uppercase())];
            let key = wintux_core::input::Key { code, scan, is_extended: false, written };
            event(Input::Key { key, is_down }, &mut held)
        };
        assert_eq!(press(65, 30, b'a', true), "kd 65 30 0; ch 97");
        assert_eq!(press(65, 30, b'a', false), "ku 65 30 0");
        press(0x10, 42, 0, true);
        assert_eq!(press(65, 30, b'a', true), "kd 65 30 0; ch 65");
        press(0x11, 29, 0, true);
        assert_eq!(press(65, 30, b'a', true), "kd 65 30 0");
        let right = Input::Button { button: Button::Right, is_down: true };
        assert_eq!(event(right, &mut held), "d 2");
    }

    #[test]
    fn script_becomes_events_with_the_time_between_them() {
        let script = wintux_core::input::parse("1:320x240 1.5:left 9:a").unwrap();
        let expected = "wait 20; m 320 240; wait 10; d 0; wait 1; u 0; wait 9; ";
        assert_eq!(events(&script, Duration::from_secs(2)), expected);
        let letter = events(&wintux_core::input::parse("0:a").unwrap(), Duration::from_secs(1));
        assert!(letter.starts_with("wait 0; kd 65; ch 97; wait 1; ku 65; "), "{letter}");
    }
}
