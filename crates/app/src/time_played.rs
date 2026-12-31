//! Counts for how long the games are played, in `~/.local/state/wintux/time-played`.

#![deny(unsafe_code)]

use std::fs::{self, File};
use std::io;
use std::os::unix::process::parent_id;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use wintux_core::time_played;

use crate::report;
use crate::settings::Section;

struct Counting {
    game: PathBuf,
    /// What is after this moment was not saved yet.
    since: Instant,
    /// Another program of the same game, which started this one, and counts while it runs.
    parent: Option<u32>,
}

static COUNTING: Mutex<Option<Counting>> = Mutex::new(None);

/// Starts to count for a game. What was played is saved now and then: the computer may be turned off.
pub fn start(game: &Path, is_child: bool) {
    const PAUSE: Duration = Duration::from_secs(30);
    let counting = Counting { game: game.to_owned(), since: Instant::now(), parent: is_child.then(parent_id) };
    *COUNTING.lock().unwrap_or_else(PoisonError::into_inner) = Some(counting);
    let count = || {
        loop {
            thread::sleep(PAUSE);
            if !save(false) {
                return;
            }
        }
    };
    // Without this thread, it is only saved at the end.
    _ = thread::Builder::new().stack_size(0x4_0000).spawn(count);
}

/// The game ended.
pub fn end() {
    save(true);
}

/// Returns whether it still counts.
fn save(is_end: bool) -> bool {
    let mut place = COUNTING.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(counting) = place.as_mut() else { return false };
    let now = Instant::now();
    if counting.parent.is_some_and(|parent| parent == parent_id()) {
        counting.since = now;
    } else {
        let seconds = now.duration_since(counting.since).as_secs();
        match add(&counting.game, seconds) {
            // What is less than a second is for the next time.
            Ok(()) => counting.since += Duration::from_secs(seconds),
            Err(error) => {
                eprintln!("wintux: the time played was not saved: {error}");
                *place = None;
            }
        }
    }
    if is_end {
        *place = None;
    }
    place.is_some()
}

fn file() -> Option<PathBuf> {
    Some(report::state_folder()?.join("time-played"))
}

fn add(game: &Path, seconds: u64) -> io::Result<()> {
    let (Some(file), Some(game)) = (file(), game.to_str()) else { return Ok(()) };
    let Some(folder) = file.parent().filter(|_| seconds > 0) else { return Ok(()) };
    fs::create_dir_all(folder)?;
    // Another game may be adding its time too.
    let turn = File::open(folder)?;
    turn.lock()?;
    let text = match fs::read_to_string(&file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        text => text.unwrap_or_default(),
    };
    let Some(text) = time_played::add(&text, game, seconds) else { return Ok(()) };
    // Never left half written.
    let new = file.with_extension("new");
    fs::write(&new, text)?;
    fs::rename(new, file)
}

/// For how long a game was played, for people.
pub fn shown(game: &Section) -> String {
    let text = file().and_then(|file| fs::read_to_string(file).ok()).unwrap_or_default();
    time_played::shown(time_played::of(&text, |path| game.is(Path::new(path))))
}
