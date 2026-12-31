//! Choosing another game, in the window that the desktop has for files.

use std::env;
use std::ffi::OsString;
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use wintux_core::menu::Texts;
use wintux_core::{folders, pe, recent};

use super::menu::language;
use super::{Window, install};
use crate::api::kernel32::child;
use crate::cli::Options;
use crate::folder::Disc;
use crate::settings::Section;
use crate::{report, run, settings, state, time_played};

#[derive(Clone, Copy)]
pub(super) enum Wanted {
    Game,
    Disc,
    DiscFolder,
    /// Where to install a game.
    InstallFolder,
}

/// Brings the file, or nothing when the user gave up.
pub(super) type Choice = (Wanted, Receiver<io::Result<Option<PathBuf>>>);

impl Window {
    /// Starts to ask for a file. The current game keeps running meanwhile.
    pub(super) fn choose(&mut self, wanted: Wanted) -> io::Result<()> {
        if self.choice.is_some() {
            return Ok(());
        }
        self.choice_for = self.chosen_section();
        let start = if matches!(wanted, Wanted::InstallFolder) { self.install_folder() } else { None };
        let (sender, choice) = mpsc::channel();
        // Nobody may be waiting any more, if the game ended.
        std::thread::Builder::new().stack_size(0x4_0000).spawn(move || _ = sender.send(ask(wanted, start)))?;
        self.choice = Some((wanted, choice));
        Ok(())
    }

    /// Uses the file that was chosen, if there is one.
    pub(super) fn open_chosen(&mut self) -> io::Result<()> {
        let from_box = DISC_FROM_BOX.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(disc) = from_box {
            self.menu.disc = Some(name(&disc));
            self.set_title(&format!(" - CD: {}", name(&disc)))?;
        }
        let Some((wanted, choice)) = &self.choice else { return Ok(()) };
        let wanted = *wanted;
        let result = match choice.try_recv() {
            Err(TryRecvError::Empty) => return Ok(()),
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => Ok(None),
        };
        self.choice = None;
        let texts = Texts::of(&language());
        match (result, wanted) {
            (Ok(None), _) => Ok(()),
            (Ok(Some(file)), Wanted::Game) => self.open_file(&file),
            (Ok(Some(file)), Wanted::Disc | Wanted::DiscFolder) => self.use_disc(file, texts),
            (Ok(Some(folder)), Wanted::InstallFolder) => {
                self.install_in(folder);
                Ok(())
            }
            (Err(error), _) => {
                eprintln!("wintux: no window to choose a file: {error}");
                self.set_title(&format!(" - {}", texts.no_dialog))
            }
        }
    }

    /// Starts the game again with this disc or, without a game, keeps it for the one that will be chosen.
    fn use_disc(&mut self, disc: PathBuf, texts: &Texts) -> io::Result<()> {
        let opened = match Disc::open(&disc) {
            Ok(opened) => opened,
            Err(error) => {
                eprintln!("wintux: {error}");
                return self.refuse(&disc, texts.only_iso, texts.no_disc);
            }
        };
        let program = &state::get().program;
        if program.is_game() && crate::api::user32::is_waiting() {
            // The game asks for its disc: it gets it now, and the user answers its box.
            save_disc(&disc, &program.file);
            state::get().folder.change_disc(opened);
            crate::api::user32::try_again();
            self.menu.disc = Some(name(&disc));
            return self.set_title(&format!(" - CD: {}", name(&disc)));
        }
        if program.is_game() {
            save_disc(&disc, &program.file);
            let reason = start_again(Some(&disc), true);
            return self.refuse(&disc, &reason, texts.no_disc);
        }
        self.set_title(&format!(" - CD: {}", name(&disc)))?;
        match self.choice_for.take() {
            Some(section) => {
                if let Err(error) = run::save_in(&Options { disc: Some(disc), ..Options::default() }, &section) {
                    eprintln!("wintux: the disc was not saved: {error}");
                    self.set_title(&format!(" - {}", texts.not_saved))?;
                }
            }
            None => self.disc = Some(disc),
        }
        self.show_profile()
    }

    /// Starts the game again, with the disc that it has. Goes on with the current one if that is not possible.
    pub(super) fn restart(&mut self) -> io::Result<()> {
        let program = &state::get().program;
        // Without one that was asked for, the saved one is used again.
        let reason = start_again(program.asked_disc.as_deref(), true);
        self.refuse(&program.file, &reason, Texts::of(&language()).not_opened)
    }

    /// Becomes another `wintux`, with this game. The disc that was chosen before is for a game that has none.
    /// An installer is not a game: over the grid, it is asked whether to install what it brings.
    pub(super) fn open_file(&mut self, file: &Path) -> io::Result<()> {
        if self.shelf.is_some() && install::is_installer(file) && self.ask_to_install(file) {
            return Ok(());
        }
        let texts = Texts::of(&language());
        let saved = settings::File::open().and_then(Result::ok).and_then(|saved| saved.settings(&Section::of(file)).cd);
        let disc = self.disc.as_deref().filter(|_| saved.is_none());
        let reason = change_to(file, disc, texts);
        self.refuse(file, &reason, texts.not_opened)
    }

    /// Says what this program is.
    pub(super) fn show_about(&mut self) -> io::Result<()> {
        const NAME: &str = concat!("WinTux Layer ", env!("CARGO_PKG_VERSION"));
        let text = format!("{NAME}\n\n{}", Texts::of(&language()).about_text);
        std::thread::Builder::new().stack_size(0x4_0000).spawn(move || _ = show(Message::About, &text))?;
        // Also for who does not have a program for this.
        self.set_title(concat!(" ", env!("CARGO_PKG_VERSION")))
    }

    /// Tells the user why a file was not used.
    fn refuse(&mut self, file: &Path, reason: &str, title: &str) -> io::Result<()> {
        eprintln!("wintux: {}: {reason}", file.display());
        // The game goes on while the user reads. Without a program for this, the title still says it.
        let text = format!("{}\n\n{reason}", file.display());
        std::thread::Builder::new().stack_size(0x4_0000).spawn(move || _ = show(Message::Warning, &text))?;
        self.set_title(&format!(" - {title}"))
    }
}

/// The name of a disc, as the user sees it: of its image or of its folder.
pub(super) fn name(disc: &Path) -> String {
    disc.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// A disc chosen in a box of the game, which the window still has to show in its menu and title.
static DISC_FROM_BOX: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Asks for a disc while the game waits in one of its boxes, and puts it in the drive. Returns whether there is one.
pub fn choose_disc_for_box() -> bool {
    let disc = match ask(Wanted::Disc, None) {
        Ok(Some(disc)) => disc,
        Ok(None) => return false,
        Err(error) => {
            eprintln!("wintux: no window to choose a file: {error}");
            return false;
        }
    };
    let opened = match Disc::open(&disc) {
        Ok(opened) => opened,
        Err(error) => {
            eprintln!("wintux: {error}");
            let texts = Texts::of(&language());
            _ = show(Message::Warning, &format!("{}\n\n{}", disc.display(), texts.only_iso));
            return false;
        }
    };
    save_disc(&disc, &state::get().program.file);
    state::get().folder.change_disc(opened);
    *DISC_FROM_BOX.lock().unwrap_or_else(PoisonError::into_inner) = Some(disc);
    true
}

/// Shows the window of the desktop and waits for the user. It starts in this folder or, without it, in a likely one.
fn ask(wanted: Wanted, start: Option<PathBuf>) -> io::Result<Option<PathBuf>> {
    let texts = Texts::of(&language());
    let program = &state::get().program;
    let is_game = program.is_game();
    let (title, patterns) = match wanted {
        Wanted::Game => (texts.choose, "*.exe *.EXE *.Exe"),
        Wanted::Disc => (
            if is_game { texts.choose_disc_again } else { texts.choose_disc },
            "*.iso *.ISO *.Iso *.cue *.CUE *.Cue *.bin *.BIN *.Bin",
        ),
        Wanted::DiscFolder => (if is_game { texts.choose_folder_again } else { texts.choose_folder }, ""),
        Wanted::InstallFolder => (texts.choose_install_folder, ""),
    };
    let folder = start.or_else(|| start_folder(wanted)).or_else(env::home_dir).unwrap_or_default();
    let mut kdialog = Command::new("kdialog");
    let mut zenity = Command::new("zenity");
    // With a slash at the end, it is a folder and not a file.
    let mut start = OsString::from("--filename=");
    start.push(folder.join(""));
    zenity.args(["--file-selection", "--title", title]).arg(start);
    if matches!(wanted, Wanted::DiscFolder | Wanted::InstallFolder) {
        kdialog.args(["--title", title, "--getexistingdirectory"]).arg(&folder);
        zenity.arg("--directory");
    } else {
        kdialog.args(["--title", title, "--getopenfilename"]).arg(&folder).arg(patterns);
        zenity.args(["--file-filter", patterns]);
    }
    let output = run_first(kdialog, zenity)?;
    let mut path = output.stdout;
    if path.last() == Some(&b'\n') {
        path.pop();
    }
    Ok((output.status.success() && !path.is_empty()).then(|| OsString::from_vec(path).into()))
}

/// What the user wrote or chose in a box of the desktop. `None` without a choice, or without a desktop.
fn answer(kdialog: Command, zenity: Command) -> Option<Vec<u8>> {
    let output = run_first(kdialog, zenity).ok().filter(|output| output.status.success())?;
    let mut written = output.stdout;
    if written.last() == Some(&b'\n') {
        written.pop();
    }
    Some(written)
}

/// Asks for a line of text, which starts with the one given.
pub fn ask_text(title: &str, text: &str, start: &str) -> Option<String> {
    let mut kdialog = Command::new("kdialog");
    kdialog.args(["--title", title, "--inputbox", text, start]);
    let mut zenity = Command::new("zenity");
    zenity.args(["--entry", "--title", title, "--text", text, "--entry-text", start]);
    answer(kdialog, zenity).map(|written| String::from_utf8_lossy(&written).into_owned())
}

/// Asks for one of the entries of a list, and returns its place.
pub fn ask_entry(title: &str, entries: &[String]) -> Option<usize> {
    let mut kdialog = Command::new("kdialog");
    kdialog.args(["--title", title, "--menu", title]);
    let mut zenity = Command::new("zenity");
    zenity.args(["--list", "--title", title, "--hide-header", "--column", "", "--column", ""]);
    zenity.args(["--hide-column", "1", "--print-column", "1"]);
    for (place, entry) in entries.iter().enumerate() {
        kdialog.arg(place.to_string()).arg(entry);
        zenity.arg(place.to_string()).arg(entry);
    }
    let written = answer(kdialog, zenity)?;
    String::from_utf8(written).ok()?.trim().parse().ok().filter(|&place: &usize| place < entries.len())
}

/// Asks for a file to open, or for one to save, from the place where the window starts.
pub fn ask_file(title: &str, start: &Path, patterns: &str, is_new: bool) -> Option<PathBuf> {
    let mut kdialog = Command::new("kdialog");
    kdialog.args(["--title", title, if is_new { "--getsavefilename" } else { "--getopenfilename" }]);
    kdialog.arg(start).arg(patterns);
    let mut zenity = Command::new("zenity");
    let mut place = OsString::from("--filename=");
    place.push(start);
    zenity.args(["--file-selection", "--title", title, "--file-filter", patterns]).arg(place);
    if is_new {
        zenity.args(["--save", "--confirm-overwrite"]);
    }
    answer(kdialog, zenity).filter(|path| !path.is_empty()).map(|path| OsString::from_vec(path).into())
}

/// Asks for a color: red, green and blue.
pub fn ask_color(start: [u8; 3]) -> Option<[u8; 3]> {
    let [red, green, blue] = start;
    let start = format!("#{red:02x}{green:02x}{blue:02x}");
    let mut kdialog = Command::new("kdialog");
    kdialog.args(["--getcolor", "--default", &start]);
    let mut zenity = Command::new("zenity");
    zenity.args(["--color-selection", "--color", &start]);
    read_color(&String::from_utf8(answer(kdialog, zenity)?).ok()?)
}

/// `kdialog` writes `#rrggbb`, and `zenity` writes `rgb(r,g,b)`.
fn read_color(written: &str) -> Option<[u8; 3]> {
    let written = written.trim();
    let parts: Vec<u8> = if let Some(digits) = written.strip_prefix('#') {
        let part = |at: usize| digits.get(at..at + 2).and_then(|part| u8::from_str_radix(part, 16).ok());
        [0, 2, 4].into_iter().filter_map(part).collect()
    } else {
        let inside = written.split_once('(')?.1.trim_end_matches(')');
        inside.split(',').take(3).filter_map(|part| part.trim().parse().ok()).collect()
    };
    parts.try_into().ok()
}

/// Tells the user that a file has to be in the folder of the game, the only place that the game sees.
pub fn tell_file_is_outside(file: &Path) {
    _ = show(Message::Warning, &format!("{}\n\n{}", file.display(), Texts::of(&language()).only_in_folder));
}

#[derive(Clone, Copy)]
enum Message {
    Warning,
    About,
    Error,
}

/// Tells the user, who may not see the terminal, why the game stopped. Waits until it is read. With a report, the
/// user may open its folder or copy its path, to send it to someone.
pub fn show_failure(reason: &str, report: Option<&Path>) {
    let texts = Texts::of(&language());
    let mut text = format!(
        "{}

{}

{reason}",
        texts.failed,
        state::get().program.file.display()
    );
    let Some(report) = report else {
        _ = show(Message::Error, &text);
        return;
    };
    text.push_str(&format!("\n\n{} {}", texts.report_in, report.display()));
    let buttons = [texts.open_report_folder, texts.copy_report_path, texts.close].map(str::to_owned);
    loop {
        match ask_buttons("WinTux Layer", &text, &buttons) {
            Some(0) => {
                let folder = report.parent().unwrap_or(report);
                if let Err(error) =
                    Command::new("xdg-open").arg(folder).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
                {
                    eprintln!("wintux: the folder was not opened: {error}");
                }
            }
            Some(1) => copy(&report.to_string_lossy()),
            _ => return,
        }
    }
}

/// Puts a text where the desktop keeps what is copied, with the program that it has for this.
fn copy(text: &str) {
    let is_wayland = env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty());
    let programs: &[(&str, &[&str])] =
        &[("wl-copy", &[]), ("xclip", &["-selection", "clipboard"]), ("xsel", &["--clipboard", "--input"])];
    let programs = programs.iter().filter(|(name, _)| is_wayland || *name != "wl-copy");
    for (name, arguments) in programs {
        let child = Command::new(name)
            .args(*arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else { continue };
        // The program stays after `wintux` ends, to give the text to whoever asks.
        if let Some(mut input) = child.stdin.take() {
            _ = std::io::Write::write_all(&mut input, text.as_bytes());
        }
        _ = child.wait();
        return;
    }
    eprintln!("wintux: install wl-clipboard, xclip or xsel to copy the path");
}

/// Where the user is most likely to find what is asked, so as not to look for it each time: the folder with the
/// games, above the one of the last game, or the folder of the disc of the game.
fn start_folder(wanted: Wanted) -> Option<PathBuf> {
    let program = &state::get().program;
    let last = || {
        let text = std::fs::read_to_string(recent_file()?).ok()?;
        recent::read(&text).into_iter().map(PathBuf::from).next()
    };
    let game = if program.is_game() { Some(program.file.clone()) } else { last() };
    let disc = program.asked_disc.as_deref().or(program.disc.as_deref());
    let found = folders::start(game.as_deref(), disc, !matches!(wanted, Wanted::Game));
    found.filter(|folder| folder.is_dir()).map(Path::to_owned)
}

/// The file with the games played last.
fn recent_file() -> Option<PathBuf> {
    Some(report::state_folder()?.join("recent"))
}

/// All the games played last, without looking for them.
pub(super) fn played_games() -> Vec<PathBuf> {
    let text = recent_file().and_then(|file| std::fs::read_to_string(file).ok()).unwrap_or_default();
    recent::read(&text).into_iter().map(PathBuf::from).collect()
}

/// Takes a game out of the ones played last.
pub(super) fn forget_played(game: &Section) {
    let Some(file) = recent_file() else { return };
    let Ok(text) = std::fs::read_to_string(&file) else { return };
    if let Err(error) = std::fs::write(&file, recent::without(&text, |path| game.is(Path::new(path)))) {
        eprintln!("wintux: {}: {error}", file.display());
    }
}

/// Puts the game that runs at the top of the ones played last, and starts to count its time.
pub fn remember_played() {
    time_played::start(&child::first_program(), child::is_child());
    if child::is_child() {
        return;
    }
    add_played(&state::get().program.file);
}

/// Puts a game at the top of the ones played last.
pub(super) fn add_played(game: &Path) {
    let (Some(file), Some(game)) = (recent_file(), game.to_str()) else { return };
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let result = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&file, recent::played(&text, game)));
    if let Err(error) = result {
        eprintln!("wintux: {}: {error}", file.display());
    }
}

/// Tells the user, who may not see the terminal, that the folder of the game was copied from its disc without the
/// installer. The game goes on, if it can, while the user reads.
pub fn tell_copied_from_disc(asked: &str, short: &str) {
    if env::var_os("DISPLAY").is_none() && env::var_os("WAYLAND_DISPLAY").is_none() {
        return;
    }
    let text = format!("{}\n\n{asked}\n{short}", Texts::of(&language()).copied_from_disc);
    _ = std::thread::Builder::new().stack_size(0x4_0000).spawn(move || _ = show(Message::Warning, &text));
}

/// Shows a box of the game with its buttons, and waits for the user to choose one. `Esc` is the last one. `None` without a
/// program for this.
pub fn ask_buttons(title: &str, text: &str, buttons: &[String]) -> Option<usize> {
    let mut kdialog = Command::new("kdialog");
    let mut zenity = Command::new("zenity");
    kdialog.args(["--title", title]);
    zenity.args(["--title", title, "--no-markup", "--text", text]);
    match buttons {
        [] | [_] => {
            kdialog.args(["--msgbox", text]);
            zenity.args(["--info", "--ok-label", buttons.first().map_or("OK", String::as_str)]);
        }
        [first, second] => {
            kdialog.args(["--yes-label", first, "--no-label", second, "--yesno", text]);
            zenity.args(["--question", "--ok-label", first, "--cancel-label", second]);
        }
        [first, second, third, ..] => {
            kdialog.args(["--yes-label", first, "--no-label", second, "--cancel-label", third, "--yesnocancel", text]);
            zenity.args(["--question", "--ok-label", first, "--cancel-label", third, "--extra-button", second]);
        }
    }
    let is_kde = env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| desktop.contains("KDE"));
    let [first, second] = if is_kde { [kdialog, zenity] } else { [zenity, kdialog] };
    let (output, is_first) = match output_until_stopped(first) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => (output_until_stopped(second), false),
        output => (output, true),
    };
    let output = output.ok()?;
    let mut chosen = usize::try_from(output.status.code()?).ok()?;
    // `zenity` writes the extra button, and ends as with the one that cancels.
    let is_zenity = is_first != is_kde;
    if is_zenity && buttons.len() > 2 && chosen == 1 {
        chosen = if output.stdout.starts_with(buttons[1].as_bytes()) { 1 } else { 2 };
    }
    Some(chosen.min(buttons.len().saturating_sub(1)))
}

/// Shows a text and waits for the user to close it.
fn show(message: Message, text: &str) -> io::Result<Output> {
    const TITLE: &str = "WinTux Layer";
    let (for_kdialog, for_zenity) = match message {
        Message::Warning => ("--sorry", "--warning"),
        Message::About => ("--msgbox", "--info"),
        Message::Error => ("--error", "--error"),
    };
    let mut kdialog = Command::new("kdialog");
    kdialog.args(["--title", TITLE, for_kdialog, text]);
    let mut zenity = Command::new("zenity");
    zenity.args([for_zenity, "--no-markup", "--title", TITLE, "--text", text]);
    run_first(kdialog, zenity)
}

/// Runs the one that matches the desktop, or the other when it is not installed.
fn run_first(kdialog: Command, zenity: Command) -> io::Result<Output> {
    let is_kde = env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| desktop.contains("KDE"));
    let [first, second] = if is_kde { [kdialog, zenity] } else { [zenity, kdialog] };
    match output(first) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => output(second),
        output => output,
    }
}

/// The box of the game that the user sees, which `stop_asking` closes.
static ASKING: Mutex<Option<Child>> = Mutex::new(None);

fn asking() -> MutexGuard<'static, Option<Child>> {
    ASKING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Closes the box of the game, if there is one. Its answer is then `None`.
pub fn stop_asking() {
    super::close_question();
    if let Some(child) = asking().as_mut() {
        let _ = child.kill();
    }
}

/// As `output`, but the command may be stopped meanwhile.
fn output_until_stopped(mut command: Command) -> io::Result<Output> {
    const STEP: Duration = Duration::from_millis(50);
    let (mut ours, theirs) = UnixStream::pair()?;
    command.stdin(Stdio::null()).stdout(OwnedFd::from(theirs)).stderr(Stdio::null());
    *asking() = Some(command.spawn()?);
    drop(command);
    let status = loop {
        let mut asking = asking();
        let ended = asking.as_mut().map(Child::try_wait).transpose()?.flatten();
        if let Some(status) = ended {
            *asking = None;
            break status;
        }
        drop(asking);
        std::thread::sleep(STEP);
    };
    Ok(Output { status, stdout: read_written(&mut ours)?, stderr: Vec::new() })
}

/// What is already written, without waiting for the rest.
fn read_written(ours: &mut UnixStream) -> io::Result<Vec<u8>> {
    ours.set_nonblocking(true)?;
    let mut written = Vec::new();
    match ours.read_to_end(&mut written) {
        Err(error) if error.kind() != io::ErrorKind::WouldBlock => Err(error),
        _ => Ok(written),
    }
}

/// What the command wrote, once it ended. `kdialog` leaves helpers behind that keep its output open, so the end of
/// the output never comes: only what is already written is read.
fn output(mut command: Command) -> io::Result<Output> {
    let (mut ours, theirs) = UnixStream::pair()?;
    command.stdin(Stdio::null()).stdout(OwnedFd::from(theirs)).stderr(Stdio::null());
    let mut child = command.spawn()?;
    // The command keeps its own copy of the other end.
    drop(command);
    let status = child.wait()?;
    Ok(Output { status, stdout: read_written(&mut ours)?, stderr: Vec::new() })
}

/// Becomes another `wintux`, with this game. Returns only if that is not possible, and then the current one goes on.
fn change_to(file: &Path, disc: Option<&Path>, texts: &Texts) -> String {
    // Another part of `wintux` runs the ones of 16 bits, which have no disc.
    let mut disc = disc;
    match std::fs::read(file) {
        Err(error) => return error.to_string(),
        Ok(data) => match pe::Program::read_game(&data) {
            Ok(_) => {}
            Err(pe::Error::Win16) => disc = None,
            Err(error) => return texts.refusal(&error),
        },
    }
    let mut command = another();
    child::forget_parent(&mut command);
    command.env(FROM_WINDOW, "1");
    if let Some(disc) = disc {
        save_disc(disc, file);
        command.arg("--cd").arg(disc);
    }
    command.arg(file).exec().to_string()
}

/// Starts the game again by itself, as it was opened. Returns only if that is not possible.
pub fn restart_game() {
    let program = &state::get().program;
    let reason = start_again(program.asked_disc.as_deref(), program.in_window);
    eprintln!("wintux: the game did not start again: {reason}");
}

/// Becomes another `wintux`, with the same game as it is now. Returns only if that is not possible.
fn start_again(disc: Option<&Path>, in_window: bool) -> String {
    let state = state::get();
    let mut command = another();
    if let Some(disc) = disc {
        command.arg("--cd").arg(disc);
    }
    let volume = state.sound().volume.percent();
    // What comes after `--` is for the game, even when it looks like an option.
    command
        .args([if in_window { "--window" } else { "--full-screen" }, "--volume", &volume.to_string()])
        .arg(&state.program.file)
        .arg("--")
        .args(&state.program.arguments);
    command.exec().to_string()
}

/// Set when the game was chosen in the window, which comes back when a 16-bit game ends.
const FROM_WINDOW: &str = "WINTUX_FROM_WINDOW";

pub fn is_from_window() -> bool {
    env::var_os(FROM_WINDOW).is_some()
}

/// Becomes a `wintux` without a game, after the user closed the one that ran. The window of a program that another one
/// started only closes: the one of the game is still there.
pub fn return_to_grid() {
    if child::is_child() {
        return;
    }
    let error = another().env_remove(FROM_WINDOW).exec();
    eprintln!("wintux: the window did not open again: {error}");
}

/// Also right when the file of `wintux` was replaced by a new version.
fn another() -> Command {
    Command::new("/proc/self/exe")
}

/// If it cannot be saved, the game still has it this time.
fn save_disc(disc: &Path, file: &Path) {
    if let Err(error) = run::save_disc(disc, file) {
        eprintln!("wintux: the disc was not saved: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_of_both_programs_are_read() {
        assert_eq!(read_color("#ff8001\n"), Some([255, 128, 1]));
        assert_eq!(read_color("rgb(255,128,1)"), Some([255, 128, 1]));
        assert_eq!(read_color("rgba(255,128,1,0.5)"), Some([255, 128, 1]));
        assert_eq!((read_color("#ff80"), read_color("red")), (None, None));
    }
}
