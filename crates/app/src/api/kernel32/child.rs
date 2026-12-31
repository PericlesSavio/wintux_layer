//! Another program that the one of the user starts, such as the one that an installer brings inside itself. It runs in
//! a `wintux` of its own, with the same folder as `C:`, and tells this one when it ends.

#![deny(unsafe_code)]

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;

use wintux_core::path::WindowsPath;

use super::files::locate_existing;
use crate::api::error::Error;
use crate::file::Item;
use crate::signal::Signal;
use crate::state;

/// How the new `wintux` knows what this one decided: the folder that is `C:`, the line that the program reads, and the
/// folder where it starts.
const FOLDER: &str = "WINTUX_CHILD_FOLDER";
/// The program that the user opened, whose time grows.
const GAME: &str = "WINTUX_CHILD_GAME";
const LINE: &str = "WINTUX_CHILD_LINE";
const CURRENT: &str = "WINTUX_CHILD_CURRENT";

pub struct Child {
    pub id: u32,
    pub ended: Signal,
    code: AtomicU32,
}

impl Child {
    const STILL_ACTIVE: u32 = 0x103;

    pub fn code(&self) -> u32 {
        self.code.load(Ordering::Relaxed)
    }

    /// Starts a program with its whole command line, which may name it in any way.
    pub fn start(program: &WindowsPath, line: &str, current: &WindowsPath) -> Result<Arc<Self>, Error> {
        let Item::Linux(file) = locate_existing(program)? else { return Err(Error::FILE_NOT_FOUND) };
        let state = state::get();
        let mut command = Command::new(std::env::current_exe()?);
        command
            .args(arguments())
            .arg(file)
            .env(FOLDER, state.folder.root())
            .env(GAME, first_program())
            .env(LINE, line)
            .env(CURRENT, current.to_string());
        let mut process = command.spawn()?;
        let child = Arc::new(Self {
            id: process.id(),
            ended: Signal::new(false, true),
            code: AtomicU32::new(Self::STILL_ACTIVE),
        });
        let ended = Arc::clone(&child);
        let wait = move || {
            let code = process.wait().ok().and_then(|status| status.code()).unwrap_or(1);
            ended.code.store(code.cast_unsigned(), Ordering::Relaxed);
            ended.ended.set();
        };
        thread::Builder::new().spawn(wait)?;
        Ok(child)
    }
}

/// The options of this `wintux` that are also for the other one.
fn arguments() -> Vec<OsString> {
    let state = state::get();
    let mut options = Vec::new();
    if state.report.is_wanted {
        options.push("--report".into());
    }
    if let Some(disc) = &state.program.disc {
        options.extend(["--cd".into(), disc.into()]);
    }
    if let Some(capture) = &state.capture {
        // Each one has its own picture.
        let name = capture.file.file_stem().unwrap_or_default().to_string_lossy();
        let file = capture.file.with_file_name(format!("{name}-child.png"));
        options.extend(["--capture".into(), capture.after.as_secs().to_string().into(), file.into()]);
    }
    options
}

/// What the `wintux` that started this one decided, if there is one.
pub struct Parent {
    pub folder: PathBuf,
    pub line: String,
    pub current: String,
}

/// The program that the user opened: this one, or the one that started it.
pub fn first_program() -> PathBuf {
    std::env::var_os(GAME).map_or_else(|| state::get().program.file.clone(), PathBuf::from)
}

/// Whether another program started this one. It is then a part of a game, and not one more of the games of the user.
pub fn is_child() -> bool {
    std::env::var_os(FOLDER).is_some()
}

/// For a new `wintux` that has nothing to do with the program that started this one.
pub fn forget_parent(command: &mut Command) -> &mut Command {
    command.env_remove(FOLDER).env_remove(GAME).env_remove(LINE).env_remove(CURRENT)
}

impl Parent {
    pub fn find() -> Option<Self> {
        Some(Self {
            folder: std::env::var_os(FOLDER)?.into(),
            line: std::env::var(LINE).ok()?,
            current: std::env::var(CURRENT).unwrap_or_default(),
        })
    }
}
