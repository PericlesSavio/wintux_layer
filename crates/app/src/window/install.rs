//! Installs a game from its installer, over the grid: asks first, waits without stopping the window, and puts the game
//! in the grid. The installer shows nothing, as its windows are not drawn.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use wintux_core::grid::Game;
use wintux_core::menu::Texts;
use wintux_core::path::WindowsPath;
use wintux_core::registry::Registry;
use wintux_core::{input, installer, pe};

use super::shelf::{Shelf, icon_of};
use super::{Event, Window, open};
use crate::file::Item;
use crate::folder::{GameFolder, Place};

/// Where the installation of a game is.
pub(super) enum Installing {
    /// The user has not answered yet: the installer, and the folder that will be its `C:`.
    Asked(PathBuf, PathBuf),
    /// Brings the program of the game, or why there is none.
    Running(PathBuf, Receiver<Result<PathBuf, Problem>>),
    /// What happened is shown until the user closes it.
    Over,
}

pub(super) enum Problem {
    Failed(String),
    /// In the folder that was chosen.
    CannotWrite,
    /// It was installed in this folder, but it does not run here, or nothing in it looks like a game.
    NotAGame(PathBuf, Option<pe::Error>),
}

/// Whether a program is an installer that is known here. One that cannot be read is not.
pub fn is_installer(file: &Path) -> bool {
    let read = || {
        let mut head = Vec::new();
        let limit = u64::try_from(installer::HEAD).unwrap_or(u64::MAX);
        io::Read::read_to_end(&mut io::Read::take(std::fs::File::open(file)?, limit), &mut head)?;
        io::Result::Ok(head)
    };
    read().is_ok_and(|head| installer::is_inno(&head))
}

/// Runs the installer in a `wintux` without a window, and finds what it installed in `root`.
fn install(file: &Path, root: &Path) -> Result<PathBuf, Problem> {
    let failed = |error: io::Error| Problem::Failed(error.to_string());
    // The installer would not say that it cannot write there. It makes this folder anyway.
    std::fs::create_dir_all(root.join("WINDOWS")).map_err(|error| {
        eprintln!("wintux: {}: {error}", root.display());
        Problem::CannotWrite
    })?;
    let mut command = Command::new("/proc/self/exe");
    command.arg("--cd").arg(file.parent().unwrap_or(root)).arg(file).arg("--").args(installer::SILENT);
    command.env(super::INSTALL_IN, root);
    let output = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).output().map_err(failed)?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        // The first line has the reason, and the others where its report is.
        return Err(Problem::Failed(said.lines().next().unwrap_or_default().to_owned()));
    }
    let nothing = || Problem::Failed(String::new());
    let folder = newest_folder(root).ok_or_else(nothing)?;
    let program = program_in(&folder).ok_or_else(|| Problem::NotAGame(folder.clone(), None))?;
    // The games of MS-DOS of GOG come with DOSBox.
    if open::name(&program).to_lowercase().contains("dosbox") {
        return Err(Problem::NotAGame(folder, Some(pe::Error::Dos)));
    }
    let data = std::fs::read(&program).map_err(failed)?;
    match pe::Program::read_game(&data) {
        Ok(_) => Ok(program),
        Err(error) => Err(Problem::NotAGame(folder, Some(error))),
    }
}

/// Of the folders in the registry that the installers left beside them, the one that changed last.
fn newest_folder(root: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(root.join("wintux.reg")).ok()?;
    let registry = Registry::from_text(&text).ok()?;
    let drive = GameFolder::new(root.to_owned(), None);
    let folders = installer::installed_folders(&registry).into_iter().filter_map(|folder| find(&drive, &folder));
    folders.max_by_key(|folder| std::fs::metadata(folder.join("unins000.dat")).and_then(|file| file.modified()).ok())
}

/// Where a file or folder of Windows is, when it exists.
fn find(drive: &GameFolder, path: &str) -> Option<PathBuf> {
    match drive.locate(&WindowsPath::parse(path, &WindowsPath::default()).ok()?).ok()? {
        Place::Exists(Item::Linux(found)) => Some(found),
        _ => None,
    }
}

/// The program of the game that is in a folder.
fn program_in(folder: &Path) -> Option<PathBuf> {
    let mut programs = Vec::new();
    for entry in std::fs::read_dir(folder).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_lowercase();
        if lower.starts_with("goggame-") && lower.ends_with(".info") {
            let info = std::fs::read(entry.path()).unwrap_or_default();
            if let Some(program) = installer::gog_program(&String::from_utf8_lossy(&info)) {
                return find(&GameFolder::new(folder.to_owned(), None), &program);
            }
        }
        if lower.ends_with(".exe") {
            programs.push((name, entry.metadata().map_or(0, |file| file.len())));
        }
    }
    installer::likely_game(&programs).map(|name| folder.join(name))
}

/// A line that sets the ones below it apart.
const NOTHING: (&str, String) = ("", String::new());

impl Shelf {
    fn ask(&mut self, file: PathBuf, folder: PathBuf, texts: &Texts) {
        let lines = [
            (texts.installer, open::name(&file)),
            (texts.install_in, folder.display().to_string()),
            NOTHING,
            ("", texts.license.to_owned()),
            NOTHING,
            ("Enter", texts.install.to_owned()),
            ("F2", texts.other_folder.to_owned()),
            ("Esc", texts.cancel.to_owned()),
        ];
        self.tell(&file, &lines);
        self.installing = Some(Installing::Asked(file, folder));
    }

    /// A box over the grid, with the icon of the installer or of the game.
    fn tell(&mut self, program: &Path, lines: &[(&str, String)]) {
        let game = Game { icon: icon_of(program), ..Game::default() };
        let lines = lines.iter().map(|(name, value)| ((*name).to_owned(), value.clone())).collect();
        self.grid.message = Some((game, lines));
    }
}

impl Window {
    /// Asks whether a game is to be installed. Returns whether there is a grid to ask it over.
    pub(super) fn ask_to_install(&mut self, file: &Path) -> bool {
        let texts = self.menu.texts;
        let Some(shelf) = &mut self.shelf else { return false };
        if matches!(shelf.installing, Some(Installing::Running(..))) {
            return true;
        }
        // Beside the installer, unless another folder is chosen.
        shelf.ask(file.to_owned(), file.parent().unwrap_or(file).to_owned(), texts);
        self.must_repeat = true;
        true
    }

    /// The folder where the game that is asked about would be installed.
    pub(super) fn install_folder(&self) -> Option<PathBuf> {
        match self.shelf.as_ref()?.installing.as_ref()? {
            Installing::Asked(_, folder) => Some(folder.clone()),
            _ => None,
        }
    }

    /// Asks again, with the folder that was chosen. The user may have given up or gone on meanwhile.
    pub(super) fn install_in(&mut self, folder: PathBuf) {
        let texts = self.menu.texts;
        if let Some(shelf) = &mut self.shelf
            && let Some(Installing::Asked(file, _)) = &shelf.installing
        {
            shelf.ask(file.clone(), folder, texts);
            self.must_repeat = true;
        }
    }

    /// While something is asked or told of an installation, the keys and the clicks are only for that. Returns whether
    /// this was one.
    pub(super) fn answer_installer(&mut self, event: Event) -> io::Result<bool> {
        const ENTER: u8 = 0x0D;
        const ESCAPE: u8 = 0x1B;
        const F2: u8 = 0x71;
        let texts = self.menu.texts;
        let Some(shelf) = &mut self.shelf else { return Ok(false) };
        let Some(installing) = &shelf.installing else { return Ok(false) };
        let (is_down, code) = match event {
            Event::Key { position, written, is_down, has_num_lock, .. } => {
                let key = input::key_at(position, written, has_num_lock);
                (is_down, key.map(|key| key.code))
            }
            Event::Button { is_down, .. } => (is_down, None),
            _ => return Ok(false),
        };
        if !is_down {
            return Ok(true);
        }
        match installing {
            Installing::Asked(..) if code == Some(F2) => self.choose(open::Wanted::InstallFolder)?,
            Installing::Asked(file, folder) if code == Some(ENTER) => {
                let (file, folder) = (file.clone(), folder.clone());
                let (sender, result) = mpsc::channel();
                let wanted = file.clone();
                // Nobody may be waiting any more, if the window was closed.
                std::thread::Builder::new()
                    .stack_size(0x4_0000)
                    .spawn(move || _ = sender.send(install(&wanted, &folder)))?;
                shelf.tell(&file, &[(texts.installing, open::name(&file)), NOTHING, ("", texts.wait.to_owned())]);
                shelf.installing = Some(Installing::Running(file, result));
            }
            Installing::Asked(..) if code != Some(ESCAPE) => {}
            Installing::Asked(..) | Installing::Over => {
                shelf.grid.message = None;
                shelf.installing = None;
            }
            Installing::Running(..) => {}
        }
        self.must_repeat = true;
        Ok(true)
    }

    /// Shows how the installation ended, when it does.
    pub(super) fn finish_installing(&mut self) -> io::Result<()> {
        let texts = self.menu.texts;
        let Some(Shelf { installing: Some(Installing::Running(file, result)), .. }) = &self.shelf else {
            return Ok(());
        };
        let file = file.clone();
        let result = match result.try_recv() {
            Err(TryRecvError::Empty) => return Ok(()),
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => Err(Problem::Failed(String::new())),
        };
        let (program, lines) = match result {
            Ok(program) => {
                open::add_played(&program);
                let mut shelf = Shelf::open(open::played_games());
                shelf.grid.choose(Some(0));
                self.shelf = Some(shelf);
                self.show_profile()?;
                let folder = program.parent().unwrap_or(&program).display().to_string();
                let lines = vec![(texts.installed, open::name(&program)), (texts.folder_is, folder)];
                (program, lines)
            }
            Err(Problem::NotAGame(folder, error)) => {
                let reason = error.map_or_else(|| texts.no_program.to_owned(), |error| texts.refusal_of_game(&error));
                let lines = vec![
                    (texts.installed, open::name(&file)),
                    (texts.folder_is, folder.display().to_string()),
                    NOTHING,
                    ("", reason),
                ];
                (file, lines)
            }
            Err(Problem::CannotWrite) => (
                file.clone(),
                vec![(texts.not_installed, open::name(&file)), NOTHING, ("", texts.cannot_write.to_owned())],
            ),
            Err(Problem::Failed(reason)) => {
                let reason = if reason.is_empty() { texts.nothing_installed.to_owned() } else { reason };
                eprintln!("wintux: {}: {reason}", file.display());
                (file.clone(), vec![(texts.not_installed, open::name(&file)), NOTHING, ("", reason)])
            }
        };
        if let Some(shelf) = &mut self.shelf {
            shelf.tell(&program, &lines);
            shelf.installing = Some(Installing::Over);
        }
        self.must_repeat = true;
        Ok(())
    }
}
