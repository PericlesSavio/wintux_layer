//! What happened while the program ran: why it ended, what it did not find and its last calls to Windows.

#![deny(unsafe_code)]

use std::collections::{BTreeSet, VecDeque};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::api::kernel32::child;
use crate::capture;
use crate::guest::{Address, BadAddress};
use crate::linux;
use crate::state;
use crate::teb;
use crate::window;

/// How many of the last calls, and of the last notes of the program, are kept.
const CALLS_KEPT: usize = 30;

/// Notes taken while the program runs.
pub struct Report {
    /// Whether the user asked for the report. The calls are only recorded then.
    pub is_wanted: bool,
    notes: Mutex<Notes>,
}

#[derive(Default)]
struct Notes {
    /// Functions that the program expected to have, by the number of their stub.
    missing: Vec<String>,
    recorded: Vec<Recorded>,
    /// What the program looked for while running.
    not_found: BTreeSet<String>,
    /// What it told the user in boxes.
    /// The last ones, with how many times each came in a row: a game may ask for its disc millions of times.
    messages: VecDeque<(String, u64)>,
    /// What it wrote for its authors.
    debug: VecDeque<String>,
    /// The registers, and who called what, when the program failed.
    trace: Vec<String>,
    calls: VecDeque<Call>,
    call_count: u64,
    failure: Option<String>,
}

struct Recorded {
    name: String,
    address: u32,
    argument_count: usize,
}

struct Call {
    thread: u32,
    /// Position in `recorded`.
    function: usize,
    caller: u32,
    arguments: Vec<u32>,
}

fn add<T>(list: &mut Vec<T>, item: T) -> u32 {
    list.push(item);
    u32::try_from(list.len() - 1).expect("each one has code in 32-bit memory")
}

fn keep_last<T>(list: &mut VecDeque<T>, item: T) {
    if list.len() == CALLS_KEPT {
        list.pop_front();
    }
    list.push_back(item);
}

impl Report {
    pub fn new(is_wanted: bool) -> Self {
        Self { is_wanted, notes: Mutex::default() }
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

    pub fn add_recorded(&self, name: &str, address: u32, argument_count: usize) -> u32 {
        add(&mut self.notes().recorded, Recorded { name: name.to_owned(), address, argument_count })
    }

    pub fn add_not_found(&self, what: String) {
        self.notes().not_found.insert(what);
    }

    /// Tells a message of the program in the terminal and in the report, once while it repeats.
    pub fn add_message(&self, text: &str) {
        let mut notes = self.notes();
        if let Some((last, count)) = notes.messages.back_mut()
            && last == text
        {
            *count += 1;
            return;
        }
        drop(notes);
        eprintln!("wintux: the program says: {text}");
        keep_last(&mut self.notes().messages, (text.to_owned(), 1));
    }

    pub fn add_debug(&self, text: String) {
        keep_last(&mut self.notes().debug, text);
    }

    /// Records a call and changes the number of the function, on the stack, into its address.
    pub fn record_call(&self, stack: Address) -> Result<(), BadAddress> {
        let function = stack.read_u32()? as usize;
        let caller = stack.after(4)?.read_u32()?;
        let mut notes = self.notes();
        let recorded = notes.recorded.get(function).ok_or(BadAddress)?;
        let read = |index: usize| stack.after(8 + u32::try_from(index * 4).map_err(|_| BadAddress)?)?.read_u32();
        let arguments = (0..recorded.argument_count).map(read).collect::<Result<_, _>>()?;
        stack.write_u32(recorded.address)?;
        keep_last(&mut notes.calls, Call { thread: teb::get(teb::THREAD_ID), function, caller, arguments });
        notes.call_count += 1;
        Ok(())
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
        let modules = attempt(|| state.try_modules()).map(|modules| modules.describe()).unwrap_or_default();
        let report = describe(&notes, &state.program.path.to_string(), &modules, code);
        if state.report.is_wanted {
            eprint!("{report}");
        }
        if let Some(failure) = &notes.failure {
            let saved = save(&report, &state.program.file);
            if let Some(file) = &saved {
                eprintln!("wintux: the report was saved in {}", file.display());
            }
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

fn describe(notes: &Notes, program: &str, modules: &[String], code: u32) -> String {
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
    let messages = notes.messages.iter().map(|(text, count)| match count {
        1 => text.clone(),
        _ => format!("{text} ({count} times in a row)"),
    });
    section("Messages of the program", &mut messages.into_iter());
    section("Notes of the program for its authors", &mut notes.debug.iter().map(|text| text.trim_end().to_owned()));
    let missing: BTreeSet<&String> = notes.missing.iter().collect();
    section("Functions not implemented, which end the program if called", &mut missing.into_iter().cloned());
    section("Looked for and not found", &mut notes.not_found.iter().cloned());
    let title = format!("Last calls to Windows, of {}", notes.call_count);
    let calls = notes.calls.iter().map(|call| {
        let arguments: Vec<String> = call.arguments.iter().map(|argument| format!("{argument:#x}")).collect();
        let name = &notes.recorded[call.function].name;
        format!("[thread {}] {name}({}) from {:#010x}", call.thread, arguments.join(", "), call.caller)
    });
    section(&title, &mut calls.into_iter());
    text
}
