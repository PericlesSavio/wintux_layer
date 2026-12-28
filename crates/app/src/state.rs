//! What Windows would remember about the running game. Each part has its own lock, and none may be held
//! while calling the game. When two are needed, take them in the order of the fields.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use wintux_core::path::WindowsPath;
use wintux_core::registry::Registry;

use crate::api::Gdi;
use crate::capture::Capture;
use crate::display::Display;
use crate::file::OpenFile;
use crate::folder::GameFolder;
use crate::graph::Graphs;
use crate::guest::Address;
use crate::heaps::Heaps;
use crate::memory::Memory;
use crate::messages::Windows;
use crate::modules::Modules;
use crate::music::Player;
use crate::report::{self, Report};
use crate::sequencer::Sequencer;
use crate::signal::{Lock, Signal};
use crate::sound::Sound;
use crate::teb;
use crate::thread::{Thread, Threads};
use crate::timers::Timers;

pub struct State {
    pub program: Program,
    pub folder: GameFolder,
    pub report: Report,
    /// Set when there is no screen.
    pub capture: Option<Capture>,
    modules: Mutex<Modules>,
    current_folder: Mutex<WindowsPath>,
    objects: Mutex<Objects>,
    registry: Mutex<Registry>,
    windows: Mutex<Windows>,
    /// Held while waiting for `display`. A game that draws without a pause would otherwise take it again before anyone.
    display_turn: Mutex<()>,
    display: Mutex<Display>,
    gdi: Mutex<Gdi>,
    sound: Mutex<Sound>,
    music: Mutex<Player>,
    sequencer: Mutex<Sequencer>,
    graphs: Mutex<Graphs>,
    timers: Mutex<Timers>,
    heaps: Mutex<Heaps>,
    memory: Mutex<Memory>,
    threads: Mutex<Threads>,
}

/// What does not change while the game runs.
#[derive(Default)]
pub struct Program {
    pub path: WindowsPath,
    /// Where it is in Linux.
    pub file: PathBuf,
    /// What the user gave to the game in the command line.
    pub arguments: Vec<OsString>,
    /// The disc that was asked for in the command line.
    pub asked_disc: Option<PathBuf>,
    /// The disc in its drive, asked for or saved.
    pub disc: Option<PathBuf>,
    /// Whether the user sees it in a window instead of the full screen, at the start. The game does not know.
    pub in_window: bool,
    /// For the threads that do not ask for a size.
    pub stack_size: OnceLock<u32>,
    /// The command line, in memory that the game can read.
    pub command_line: OnceLock<Address>,
}

impl Program {
    /// Without a game, there is only the window where one is chosen.
    pub fn is_game(&self) -> bool {
        !self.path.parts.is_empty()
    }
}

static STATE: OnceLock<State> = OnceLock::new();

/// Prepares the state, before the game starts.
pub fn start(program: Program, folder: GameFolder, report: Report, capture: Option<Capture>) {
    let state = State {
        program,
        folder,
        report,
        capture,
        current_folder: Mutex::default(),
        modules: Mutex::default(),
        objects: Mutex::new(Objects::new()),
        registry: Mutex::default(),
        windows: Mutex::default(),
        display_turn: Mutex::default(),
        display: Mutex::default(),
        gdi: Mutex::default(),
        sound: Mutex::default(),
        music: Mutex::default(),
        sequencer: Mutex::default(),
        graphs: Mutex::default(),
        timers: Mutex::default(),
        heaps: Mutex::default(),
        memory: Mutex::default(),
        threads: Mutex::default(),
    };
    assert!(STATE.set(state).is_ok(), "the state is prepared once");
}

/// `None` while the program is not being prepared yet.
pub fn try_get() -> Option<&'static State> {
    STATE.get()
}

pub fn get() -> &'static State {
    STATE.get().expect("the state is prepared before the game starts")
}

impl State {
    pub fn modules(&self) -> MutexGuard<'_, Modules> {
        lock(&self.modules)
    }

    /// `None` when it is in use.
    pub fn try_modules(&self) -> Option<MutexGuard<'_, Modules>> {
        self.modules.try_lock().ok()
    }

    pub fn registry(&self) -> MutexGuard<'_, Registry> {
        lock(&self.registry)
    }

    pub fn windows(&self) -> MutexGuard<'_, Windows> {
        lock(&self.windows)
    }

    /// The windows, unless they are in use, as when the program ends in the middle of using them.
    pub fn try_windows(&self) -> Option<MutexGuard<'_, Windows>> {
        report::attempt(|| self.windows.try_lock().ok())
    }

    /// The surfaces, with everything already painted on them.
    pub fn display(&self) -> MutexGuard<'_, Display> {
        let mut display = self.display_to_draw();
        let Display { scene, surfaces, .. } = &mut *display;
        scene.paint(surfaces);
        display
    }

    /// The surfaces, only to add more to the scene: what was drawn before may not be there yet.
    pub fn display_to_draw(&self) -> MutexGuard<'_, Display> {
        let _turn = lock(&self.display_turn);
        lock(&self.display)
    }

    /// Waits only for a moment: a game that failed while it was drawing never leaves it free again.
    pub fn try_display(&self) -> Option<MutexGuard<'_, Display>> {
        let _turn = report::attempt(|| self.display_turn.try_lock().ok());
        report::attempt(|| self.display.try_lock().ok())
    }

    pub fn gdi(&self) -> MutexGuard<'_, Gdi> {
        lock(&self.gdi)
    }

    pub fn sound(&self) -> MutexGuard<'_, Sound> {
        lock(&self.sound)
    }

    /// `None` when it is in use.
    pub fn try_sound(&self) -> Option<MutexGuard<'_, Sound>> {
        self.sound.try_lock().ok()
    }

    pub fn sequencer(&self) -> MutexGuard<'_, Sequencer> {
        self.sequencer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn graphs(&self) -> MutexGuard<'_, Graphs> {
        lock(&self.graphs)
    }

    pub fn try_graphs(&self) -> Option<MutexGuard<'_, Graphs>> {
        report::attempt(|| self.graphs.try_lock().ok())
    }

    pub fn music(&self) -> MutexGuard<'_, Player> {
        lock(&self.music)
    }

    pub fn timers(&self) -> MutexGuard<'_, Timers> {
        lock(&self.timers)
    }

    pub fn heaps(&self) -> MutexGuard<'_, Heaps> {
        lock(&self.heaps)
    }

    pub fn current_folder(&self) -> MutexGuard<'_, WindowsPath> {
        lock(&self.current_folder)
    }

    pub fn objects(&self) -> MutexGuard<'_, Objects> {
        lock(&self.objects)
    }

    pub fn memory(&self) -> MutexGuard<'_, Memory> {
        lock(&self.memory)
    }

    pub fn threads(&self) -> MutexGuard<'_, Threads> {
        lock(&self.threads)
    }
}

/// A panic ends the program, so a lock is never left in the middle of a change.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn last_error() -> u32 {
    teb::get(teb::LAST_ERROR)
}

pub fn set_last_error(code: u32) {
    teb::set(teb::LAST_ERROR, code);
}

/// Something that the game knows by a handle.
#[derive(Clone)]
pub enum Object {
    Input,
    Output,
    ErrorOutput,
    File(Arc<OpenFile>),
    Search(Arc<Mutex<Search>>),
    Event(Arc<Signal>),
    /// With the most waits that it may end.
    Semaphore(Arc<Signal>, u32),
    Lock(Arc<Lock>),
    /// The path of a key of the registry.
    Key(Arc<str>),
    Thread(Arc<Thread>),
    Process(Arc<crate::api::kernel32::child::Child>),
    Mapping(Arc<crate::file::Mapping>),
    SharedMemory(Arc<crate::api::kernel32::mapping::SharedMemory>),
}

/// The files that a search found and the game has not received yet.
pub type Search = std::vec::IntoIter<[u8; FIND_DATA_SIZE]>;
pub const FIND_DATA_SIZE: usize = 320;

/// The open objects, by handle.
pub struct Objects {
    open: BTreeMap<u32, Object>,
    next: u32,
}

impl Objects {
    pub const INPUT: u32 = 4;
    pub const OUTPUT: u32 = 8;
    pub const ERROR_OUTPUT: u32 = 12;

    fn new() -> Self {
        let standard =
            [(Self::INPUT, Object::Input), (Self::OUTPUT, Object::Output), (Self::ERROR_OUTPUT, Object::ErrorOutput)];
        Self { open: BTreeMap::from(standard), next: 16 }
    }

    /// Stores an object and returns its handle. A closed handle is not used again, so a game that keeps one
    /// by mistake gets an error instead of another file.
    pub fn add(&mut self, object: Object) -> Option<u32> {
        let handle = self.next;
        self.next = handle.checked_add(4)?;
        self.open.insert(handle, object);
        Some(handle)
    }

    pub fn get(&self, handle: u32) -> Option<Object> {
        self.open.get(&handle).cloned()
    }

    pub fn remove(&mut self, handle: u32) -> Option<Object> {
        self.open.remove(&handle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_handle_is_never_used_again() {
        let mut objects = Objects::new();
        let first = objects.add(Object::Input).unwrap();
        assert!(objects.remove(first).is_some());
        assert!(objects.remove(first).is_none() && objects.get(first).is_none());
        assert_ne!(objects.add(Object::Input), Some(first));
    }
}
