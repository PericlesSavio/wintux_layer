//! What happened while the program ran: why it ended, what it did not find and its last calls to Windows.

#![deny(unsafe_code)]

use std::collections::{BTreeSet, VecDeque};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use wintux_core::controller::ChosenControls;

use crate::api::kernel32::child;
use crate::calls;
use crate::capture;
use crate::linux;
use crate::modules::Places;
use crate::pads;
use crate::state::{self, State};
use crate::time_played;
use crate::window;

/// How many of the last files, errors and notes of the program are kept.
const LAST_KEPT: usize = 30;

/// Notes taken while the program runs.
pub struct Report {
    /// Whether the user asked for the report. All the calls are recorded then, and not only the ones that tell something.
    pub is_wanted: bool,
    start: Instant,
    notes: Mutex<Notes>,
}

#[derive(Default)]
struct Notes {
    /// Functions that the program expected to have, by the number of their stub.
    missing: Vec<String>,
    /// The functions whose calls are recorded, by their numbers.
    recorded: Vec<String>,
    /// What the program looked for while running.
    not_found: BTreeSet<String>,
    /// What it told the user in boxes.
    /// The last ones, with how many times each came in a row: a game may ask for its disc millions of times.
    messages: VecDeque<(String, u64)>,
    /// What it wrote for its authors.
    debug: VecDeque<String>,
    /// The registers, and who called what, when the program failed.
    trace: Vec<String>,
    /// The files that it opened, or tried to.
    files: VecDeque<(String, u64)>,
    /// The errors that it handled by itself.
    handled: VecDeque<(String, u64)>,
    /// Of those, the first use of invalid memory in each instruction, with where the program was.
    hidden: Vec<String>,
    hidden_instructions: BTreeSet<u32>,
    failure: Option<String>,
}

fn add<T>(list: &mut Vec<T>, item: T) -> u32 {
    list.push(item);
    u32::try_from(list.len() - 1).expect("each one has code in 32-bit memory")
}

fn keep_last<T>(list: &mut VecDeque<T>, item: T) {
    if list.len() == LAST_KEPT {
        list.pop_front();
    }
    list.push_back(item);
}

/// As `keep_last`, with one place for what repeats. Returns whether it is new.
fn keep_last_told(list: &mut VecDeque<(String, u64)>, text: &str) -> bool {
    if let Some((last, count)) = list.back_mut()
        && last == text
    {
        *count += 1;
        return false;
    }
    keep_last(list, (text.to_owned(), 1));
    true
}

fn told((text, count): &(String, u64)) -> String {
    match count {
        1 => text.clone(),
        _ => format!("{text} ({count} times in a row)"),
    }
}

impl Report {
    pub fn new(is_wanted: bool) -> Self {
        Self { is_wanted, start: Instant::now(), notes: Mutex::default() }
    }

    fn notes(&self) -> MutexGuard<'_, Notes> {
        self.notes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn add_missing(&self, name: &str) -> u32 {
        add(&mut self.notes().missing, name.to_owned())
    }

    pub fn missing_name(&self, number: u32) -> String {
        self.notes().missing.get(number as usize).cloned().unwrap_or_default()
    }

    pub fn add_recorded(&self, name: &str) -> u32 {
        add(&mut self.notes().recorded, name.to_owned())
    }

    pub fn add_file(&self, text: &str) {
        keep_last_told(&mut self.notes().files, text);
    }

    /// An error that the program handled. One that happens while another thread fails is not waited for.
    pub fn add_handled(&self, text: &str) {
        if let Ok(mut notes) = self.notes.try_lock() {
            keep_last_told(&mut notes.handled, text);
        }
    }

    /// Whether where the program was is still to be told, for an error in this instruction. A program may live with
    /// such errors, so only some are told.
    pub fn is_first_hidden(&self, instruction: u32) -> bool {
        const MOST_TOLD: usize = 10;
        self.notes.try_lock().is_ok_and(|mut notes| {
            notes.hidden_instructions.len() < MOST_TOLD && notes.hidden_instructions.insert(instruction)
        })
    }

    pub fn add_hidden(&self, error: String, trace: Vec<String>) {
        if let Ok(mut notes) = self.notes.try_lock() {
            notes.hidden.push(error);
            notes.hidden.extend(trace.into_iter().map(|line| format!("  {line}")));
        }
    }

    pub fn add_not_found(&self, what: String) {
        self.notes().not_found.insert(what);
    }

    /// Tells a message of the program in the terminal and in the report, once while it repeats.
    pub fn add_message(&self, text: &str) {
        if keep_last_told(&mut self.notes().messages, text) {
            eprintln!("wintux: the program says: {text}");
        }
    }

    pub fn add_debug(&self, text: String) {
        keep_last(&mut self.notes().debug, text);
    }
}

/// Tells the user that the program failed. The caller decides what happens then.
pub fn fail(reason: &str) {
    eprintln!("wintux: {reason}");
    if let Some(state) = state::try_get()
        && let Ok(mut notes) = state.report.notes.try_lock()
    {
        notes.failure.get_or_insert_with(|| reason.to_owned());
    }
}

/// Keeps where the program was when it failed. Only the first time counts.
pub fn add_trace(trace: Vec<String>) {
    if let Some(state) = state::try_get()
        && let Ok(mut notes) = state.report.notes.try_lock()
        && notes.trace.is_empty()
    {
        notes.trace = trace;
    }
}

/// Takes something that another thread may be using. If the game failed while it did, it is never free again.
pub fn attempt<T>(take: impl Fn() -> Option<T>) -> Option<T> {
    const ATTEMPTS: u32 = 200;
    (0..ATTEMPTS).find_map(|_| {
        let taken = take();
        if taken.is_none() {
            std::thread::sleep(Duration::from_millis(1));
        }
        taken
    })
}

/// Ends `wintux`, with the report if the user asked for it. After a failure, the report is also saved and, in a
/// window, the user is told. Linux only keeps the lowest 8 bits of the code.
pub fn end(code: u32) -> ! {
    let mut code = code;
    time_played::end();
    if let Some(capture) = state::try_get().and_then(|state| state.capture.as_ref())
        && let Err(error) = capture::save(capture)
    {
        fail(&format!("no capture: {error}"));
    }
    // Better a shorter report than none.
    if let Some(state) = state::try_get()
        && let Some(notes) = attempt(|| state.report.notes.try_lock().ok())
    {
        if notes.failure.is_some() && code & 0xFF == 0 {
            code = 1;
        }
        // What the user chose in the window is there the next time. After an error, the game may hold what saving
        // needs.
        if notes.failure.is_none()
            && state.program.is_game()
            && !child::is_child()
            && window::is_shown()
            && window::keeps_profile()
            && let Err(error) = crate::run::save_current()
        {
            eprintln!("wintux: the options were not saved: {error}");
        }
        let (modules, places) =
            attempt(|| state.try_modules()).map(|modules| (modules.describe(), modules.places())).unwrap_or_default();
        let report = describe(&notes, &state.program.path.to_string(), &modules, &places, &session(state), code);
        if state.report.is_wanted {
            eprint!("{report}");
        }
        // A game that hides an error may have stopped halfway, and the user closed it: there is nothing to tell in a
        // box, but the report is there.
        let saved = (notes.failure.is_some() || !notes.hidden.is_empty()).then(|| save(&report, &state.program.file));
        if let Some(file) = saved.iter().flatten().next() {
            eprintln!("wintux: the report was saved in {}", file.display());
        }
        if let Some(failure) = &notes.failure {
            let saved = saved.flatten();
            if window::is_shown() {
                // The sounds that repeat would go on while the user reads.
                if let Some(mut sound) = attempt(|| state.try_sound()) {
                    sound.volume = wintux_core::sound::Volume::new(0);
                }
                window::show_failure(failure, saved.as_deref());
            }
        }
    }
    if window::returns() {
        window::return_to_grid();
    }
    std::process::exit(code.cast_signed())
}

/// Where the reports are saved, and the list of the games played last: `~/.local/state/wintux`.
pub fn state_folder() -> Option<PathBuf> {
    let variable = |name| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
    let folder = variable("XDG_STATE_HOME").or_else(|| Some(variable("HOME")?.join(".local/state")))?;
    Some(folder.join("wintux"))
}

/// A file named after the game and the moment, such as `StarCraft-2026-12-21-183005.log`.
pub fn dated_name(game: &Path, extension: &str) -> Option<String> {
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    let date = linux::local_date(seconds)?;
    let name = game.file_stem().unwrap_or_default().to_string_lossy();
    Some(format!(
        "{name}-{}-{:02}-{:02}-{:02}{:02}{:02}.{extension}",
        date.year, date.month, date.day, date.hour, date.minute, date.second
    ))
}

/// Saves the report in a file named after the game and the moment.
fn save(report: &str, game: &Path) -> Option<PathBuf> {
    let file = state_folder()?.join(dated_name(game, "log")?);
    let result = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&file, report));
    match result {
        Ok(()) => Some(file),
        Err(error) => {
            eprintln!("wintux: the report was not saved in {}: {error}", file.display());
            None
        }
    }
}

/// How long the game ran, what it takes from the computer and how it was opened.
fn session(state: &State) -> Vec<String> {
    let seconds = state.report.start.elapsed().as_secs();
    let mut lines = vec![format!("time: {}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)];
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let sizes = status.lines().filter_map(|line| Some((line.split_once(':')?.0, line.split_whitespace().nth(1)?)));
    for (name, size) in sizes {
        let megabytes = || size.parse::<u64>().unwrap_or_default() / 1024;
        match name {
            "VmRSS" => lines.push(format!("memory in use: {} MB", megabytes())),
            "VmSize" => lines.push(format!("addresses in use, of 4096 MB: {} MB", megabytes())),
            "Threads" => lines.push(format!("threads: {size}")),
            _ => {}
        }
    }
    let shown = if state.capture.is_some() {
        "no screen"
    } else if window::is_full() {
        "full screen"
    } else {
        "window"
    };
    lines.push(format!("shown in: {shown}"));
    if let Some(disc) = &state.program.disc {
        // Only its name: where it is belongs to the user.
        lines.push(format!("disc: {}", disc.file_name().unwrap_or_default().to_string_lossy()));
    }
    if let Some(sound) = attempt(|| state.try_sound()) {
        lines.push(format!("volume: {}", sound.volume.percent()));
    }
    let controls: ChosenControls = pads::controls().into();
    lines.extend(controls.written().map(|(key, value)| format!("{key}: {value}")));
    lines
}

fn describe(
    notes: &Notes,
    program: &str,
    modules: &[String],
    places: &Places,
    session: &[String],
    code: u32,
) -> String {
    let mut text = format!("\n--- wintux {} report ---\nProgram: {program}\n", env!("CARGO_PKG_VERSION"));
    let end = notes.failure.clone().unwrap_or_else(|| format!("the program ended with code {code}"));
    let mut line = |line: std::fmt::Arguments| {
        // Writing to a String never fails.
        let _ = text.write_fmt(line);
        text.push('\n');
    };
    line(format_args!("End: {end}"));
    let mut section = |title: &str, items: &mut dyn Iterator<Item = String>| {
        let mut items = items.peekable();
        if items.peek().is_some() {
            line(format_args!("\n{title}:"));
            items.for_each(|item| line(format_args!("  {item}")));
        }
    };
    section("Programs and libraries in memory", &mut modules.iter().cloned());
    section("Where it was, with what may have been called before", &mut notes.trace.iter().cloned());
    section("Session", &mut session.iter().cloned());
    section("Messages of the program", &mut notes.messages.iter().map(told));
    section("Errors that the program handled by itself", &mut notes.handled.iter().map(told));
    section("Where it was in the ones that made it abandon something", &mut notes.hidden.iter().cloned());
    section("Last files that it opened, or tried to", &mut notes.files.iter().map(told));
    section("Notes of the program for its authors", &mut notes.debug.iter().map(|text| text.trim_end().to_owned()));
    let missing: BTreeSet<&String> = notes.missing.iter().collect();
    section("Functions not implemented, which end the program if called", &mut missing.into_iter().cloned());
    section("Looked for and not found", &mut notes.not_found.iter().cloned());
    let (count, calls) = calls::last();
    let title = format!("Last calls to Windows, of {count}");
    let calls = calls.iter().map(|call| {
        let arguments: Vec<String> = call.arguments.iter().map(|argument| format!("{argument:#x}")).collect();
        let name = notes.recorded.get(call.function as usize).map_or("?", String::as_str);
        let (arguments, place) = (arguments.join(", "), places.tell(call.caller));
        format!("[thread {}] {name}({arguments}) from {:#010x}{place}", call.thread, call.caller)
    });
    section(&title, &mut { calls });
    text
}
