//! Opens a program: prepares what it will ask about itself, loads it and starts it.

#![deny(unsafe_code)]

use std::convert::Infallible;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use wintux_core::path::{Drive, WindowsPath};
use wintux_core::settings::{
    CD, CONTROLLER, CONTROLLER_BUTTONS, CONTROLLER_KEYS, CONTROLLER_MOUSE, DISC_IN_REGISTRY, HIDE_POINTER, NAME,
    SHOW_PERFORMANCE, Settings, VOLUME, Value, WINDOW, yes_or_no,
};
use wintux_core::sound::Volume;
use wintux_core::{command_line, text};

use crate::api::kernel32::child::{self, Parent};
use crate::cli::Options;
use crate::folder::{Disc, GameFolder};
use crate::guest::Address;
use crate::linux::Access;
use crate::memory::Memory;
use crate::report::Report;
use crate::settings::Section;
use crate::state::{self, Program};
use crate::thread::{self, Start};
use crate::{capture, exception, modules, pads, settings, window};

/// Runs the program, which ends `wintux` when it ends. Returns only if it cannot start.
pub fn run(program: &Path, arguments: &[OsString], options: Options) -> Result<Infallible, String> {
    // The folder is found before the game starts: it must not depend on where `wintux` was called from.
    let file = absolute(program)?;
    let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else {
        return Err("this is not a file".to_owned());
    };
    // An installer that was opened as a game is, with nothing said to it.
    if arguments.is_empty()
        && options.capture.is_none()
        && !child::is_child()
        && window::has_screen()
        && window::install::is_installer(&file)
    {
        let Err(error) = choose_game(Some(&file));
        return Err(error.to_string());
    }
    let parent = Parent::find();
    // The installer is in the drive of the CD, as it was sold, and the game goes to the folder that the user chose.
    let destination = window::installs_in().filter(|_| parent.is_none());
    let folder = parent.as_ref().map(|parent| &parent.folder).or(destination.as_ref()).map_or(folder, PathBuf::as_path);
    let path = match &parent {
        Some(_) => GameFolder::new(folder.to_owned(), None).windows_path(&file).ok_or("it is not in the folder")?,
        None => {
            let drive = if destination.is_some() { Drive::Disc } else { Drive::Game };
            WindowsPath { drive, parts: vec![known_text(name)?] }
        }
    };
    let known = arguments.iter().map(|argument| known_text(argument)).collect::<Result<Vec<_>, _>>()?;
    let line = match &parent {
        Some(parent) => parent.line.clone(),
        None => command_line::join(&path.to_string(), known.iter().map(String::as_str)),
    };

    let Chosen { disc, in_window, volume, saved } = choose(&options, &file, folder)?;
    window::set_hides_pointer(saved.hide_pointer == Some(true));
    window::set_shows_performance(saved.show_performance == Some(true));
    pads::set_mode(saved.controller.unwrap_or_default());
    pads::set_buttons(saved.controller_buttons.unwrap_or_default());
    pads::set_keys(saved.controller_keys.unwrap_or_default());
    pads::set_mouse_speed(saved.controller_mouse.unwrap_or_default());
    let program = Program {
        path,
        file: file.clone(),
        arguments: arguments.to_vec(),
        asked_disc: options.disc.as_deref().map(absolute).transpose()?,
        disc: disc.as_ref().map(|(_, path)| path.clone()),
        in_window,
        stack_size: OnceLock::new(),
        command_line: OnceLock::new(),
    };
    let root = folder.to_owned();
    let folder = GameFolder::new(root.clone(), disc.map(|(disc, _)| disc));
    state::start(program, folder, Report::new(options.with_report), options.capture);
    state::get().sound().volume = volume;
    crate::api::advapi32::decide_disc_in_registry(saved.disc_in_registry);
    if let Some(parent) = &parent
        && let Ok(current) = WindowsPath::parse(&parent.current, &WindowsPath::default())
    {
        *state::get().current_folder() = current;
    }
    crate::api::advapi32::load(&root);
    if !crate::api::advapi32::ask_game_key() {
        std::process::exit(0);
    }
    if let Some(capture) = &state::get().capture {
        capture::start(capture, options.script).map_err(|error| error.to_string())?;
    }
    exception::install().map_err(|error| error.to_string())?;
    thread::install_suspension().map_err(|error| error.to_string())?;
    // Before anything else takes memory: the program may need a fixed address.
    let loaded = modules::load_program(&file)?;
    let program = &state::get().program;
    let command_line = place_text(&line, &mut state::get().memory())?;
    // Each one is only set here.
    let _ = program.command_line.set(command_line);
    let _ = program.stack_size.set(loaded.stack_size);
    thread::run_first(Start { function: loaded.entry, argument: 0, stack_size: loaded.stack_size })
}

/// Shows the window without a game, for the user to choose one, or to install one. Returns only if there is no window.
pub fn choose_game(installer: Option<&Path>) -> io::Result<Infallible> {
    let program = Program { in_window: true, ..Program::default() };
    state::start(program, GameFolder::new(PathBuf::new(), None), Report::new(false), None);
    window::run(installer)
}

/// How a game is opened.
struct Chosen {
    /// With its path.
    disc: Option<(Disc, PathBuf)>,
    in_window: bool,
    volume: Volume,
    /// The rest, which is only chosen in the menu.
    saved: Settings,
}

/// The disc of the game, whether it is in a window and its volume: what was asked for or, without that, what is saved.
fn choose(options: &Options, program: &Path, folder: &Path) -> Result<Chosen, String> {
    if options.save {
        save(options, program)?;
    }
    let file = settings::File::open().and_then(|file| file.map_err(|error| eprintln!("wintux: {error}")).ok());
    let saved = file.as_ref().map(|file| file.settings(&Section::of(program))).unwrap_or_default();
    let disc = match (&options.disc, file, &saved.cd) {
        (Some(disc), ..) => {
            let disc = absolute(disc)?;
            Some((Disc::open(&disc)?, disc))
        }
        (None, Some(file), Some(cd)) => open_saved_disc(&file, cd, folder),
        _ => None,
    };
    let in_window = options.window.or(saved.window).unwrap_or(true);
    let volume = options.volume.or(saved.volume).map(Volume::new).unwrap_or_default();
    Ok(Chosen { disc, in_window, volume, saved })
}

fn absolute(path: &Path) -> Result<PathBuf, String> {
    std::path::absolute(path).map_err(|error| error.to_string())
}

/// Saves what was asked for, for the next times.
fn save(options: &Options, program: &Path) -> Result<(), String> {
    // The game may be opened from anywhere later, so the links in its path are not part of what is saved.
    let program = program.canonicalize().map_err(|error| error.to_string())?;
    let file = save_in(options, &Section::of(&program))?;
    eprintln!("wintux: saved for this game in {}", file.display());
    Ok(())
}

/// As `save`, where the settings of a game are, or the ones of new games. Returns the file.
pub fn save_in(options: &Options, section: &Section) -> Result<PathBuf, String> {
    let mut file = settings::File::open().ok_or("there is no folder for the settings: HOME is not set")??;
    if let Some(disc) = &options.disc {
        let disc = absolute(disc)?;
        // One that does not work is not saved.
        Disc::open(&disc)?;
        file.set(section, CD, disc.as_os_str())?;
    }
    if let Some(window) = options.window {
        file.set(section, WINDOW, yes_or_no(window).as_ref())?;
    }
    if let Some(volume) = options.volume {
        file.set(section, VOLUME, volume.to_string().as_ref())?;
    }
    if let Some(is_on) = options.disc_in_registry {
        file.set(section, DISC_IN_REGISTRY, yes_or_no(is_on).as_ref())?;
    }
    if let Some(is_hidden) = options.hide_pointer {
        file.set(section, HIDE_POINTER, yes_or_no(is_hidden).as_ref())?;
    }
    if let Some(is_shown) = options.show_performance {
        file.set(section, SHOW_PERFORMANCE, yes_or_no(is_shown).as_ref())?;
    }
    if let Some(mode) = options.controller {
        file.set(section, CONTROLLER, mode.name().as_ref())?;
    }
    if let Some(keys) = options.controller_keys {
        file.set(section, CONTROLLER_KEYS, keys.to_string().as_ref())?;
    }
    if let Some(speed) = options.controller_mouse {
        file.set(section, CONTROLLER_MOUSE, speed.to_string().as_ref())?;
    }
    if let Some(buttons) = options.controller_buttons {
        file.set(section, CONTROLLER_BUTTONS, buttons.to_string().as_ref())?;
    }
    file.save()?;
    Ok(file.path)
}

/// Saves how the user calls a game. Without a name, it is the one of its folder again.
pub fn rename(section: &Section, name: &str) -> Result<(), String> {
    let mut file = settings::File::open().ok_or("there is no folder for the settings: HOME is not set")??;
    match name {
        "" => file.unset(section, NAME),
        name => file.set(section, NAME, name.as_ref())?,
    }
    file.save()
}

/// Forgets what is saved for a game, which then has what new games have. Without its section it is not in the grid.
pub fn delete_profile(section: &Section, keeps_section: bool) -> Result<(), String> {
    let mut file = settings::File::open().ok_or("there is no folder for the settings: HOME is not set")??;
    file.clear(section, keeps_section);
    file.save()
}

/// Saves how the game is now: its volume, its window, its pointer, its controller and, if it was asked for, its disc.
pub fn save_current() -> Result<(), String> {
    let state = state::get();
    let options = Options {
        disc: state.program.asked_disc.clone(),
        window: Some(!window::is_full()),
        volume: Some(state.sound().volume.percent()),
        hide_pointer: Some(window::hides_pointer()),
        show_performance: Some(window::shows_performance()),
        controller: Some(pads::mode()),
        controller_keys: Some(pads::keys()),
        controller_mouse: Some(pads::mouse_speed()),
        controller_buttons: Some(pads::buttons()),
        ..Options::default()
    };
    save(&options, &state.program.file)
}

/// Saves the disc of a game, for the next times.
pub fn save_disc(disc: &Path, program: &Path) -> Result<(), String> {
    save(&Options { disc: Some(disc.to_owned()), ..Options::default() }, program)
}

/// Saves whether the fix is on for this game.
pub fn save_disc_in_registry(is_on: bool, program: &Path) -> Result<(), String> {
    save(&Options { disc_in_registry: Some(is_on), ..Options::default() }, program)
}

/// When something is wrong with the saved disc, the game runs without it.
fn open_saved_disc(file: &settings::File, cd: &Value, folder: &Path) -> Option<(Disc, PathBuf)> {
    let place = format!("{}, line {}", file.path.display(), cd.line);
    let path = folder.join(&cd.text);
    match Disc::open(&path) {
        Ok(disc) => {
            eprintln!("wintux: with the disc '{}', from {place}", cd.text);
            Some((disc, path))
        }
        Err(error) => {
            eprintln!("wintux: {place}: {error}. The game runs without it");
            None
        }
    }
}

/// The game only knows the characters of its code page.
fn known_text(text: &std::ffi::OsStr) -> Result<String, String> {
    match text.to_str() {
        Some(known) if text::encode(known).is_some() => Ok(known.to_owned()),
        _ => Err(format!("'{}' has characters that the game cannot read", text.display())),
    }
}

/// Puts a text where the game can read it.
fn place_text(text: &str, memory: &mut Memory) -> Result<Address, String> {
    let mut bytes = text::encode(text).ok_or("the command line has characters that the game cannot read")?;
    bytes.push(0);
    let size = u32::try_from(bytes.len()).map_err(|_| "the command line is too long")?;
    let no_memory = "there is no memory for the command line";
    let region = memory.reserve(0, size).map_err(|_| no_memory)?;
    memory.commit(region.base, size, Access::Write).map_err(|_| no_memory)?;
    Address(region.base).write(&bytes).map_err(|_| no_memory)?;
    Ok(Address(region.base))
}
