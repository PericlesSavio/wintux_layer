//! The grid of the games of the user, in the window without a game: where they come from, and what the user does there.
//! The options of the menu are then of the game that is chosen or, without one, of the games without settings.

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use wintux_core::grid::{Game, Grid, Step, shown_name};
use wintux_core::icon::{self, Icon};
use wintux_core::input::{Button, Input};
use wintux_core::menu::{Place, Subject};
use wintux_core::pixels::Picture;
use wintux_core::sound::Volume;

use super::{Window, open};
use crate::cli::Options;
use crate::run;
use crate::settings::{self, Section};

pub(super) struct Shelf {
    grid: Grid,
    /// The place of each game of the grid in the settings.
    sections: Vec<Section>,
    /// What is found in the disks, which may take long to answer.
    found: Receiver<Found>,
    /// Of the game that is chosen or, without one, of the games without settings.
    volume: Volume,
    /// The last click, to know when there are two.
    clicked: Option<(usize, Instant)>,
}

/// A game that was looked for: its path without links and its icon, when it is there.
struct Found {
    written: PathBuf,
    file: Option<(PathBuf, Option<Icon>)>,
}

impl Shelf {
    /// Starts with the names alone. `recent` are the games played last.
    pub(super) fn open(recent: &[PathBuf]) -> Self {
        let mut games = recent.to_vec();
        let mut others = open_settings().map(|file| file.games()).unwrap_or_default();
        others.sort_by_key(|game| name_of(game).to_lowercase());
        others.retain(|game| !recent.contains(game));
        games.append(&mut others);
        let (sender, found) = mpsc::channel();
        let wanted = games.clone();
        // Without this thread, only the icons are missing.
        let _ = std::thread::Builder::new().stack_size(0x4_0000).spawn(move || {
            for written in wanted {
                let file = written.canonicalize().ok().filter(|file| file.is_file());
                let file = file.map(|file| (file.clone(), icon_of(&file)));
                if sender.send(Found { written, file }).is_err() {
                    return;
                }
            }
        });
        let names = games.iter().map(|game| Game { name: name_of(game), ..Game::default() }).collect();
        Self {
            grid: Grid::new(names),
            sections: games.into_iter().map(Section::written).collect(),
            found,
            volume: Volume::default(),
            clicked: None,
        }
    }

    pub(super) fn volume(&self) -> Volume {
        self.volume
    }

    fn section(&self) -> Section {
        self.grid.chosen().and_then(|chosen| self.sections.get(chosen)).cloned().unwrap_or_else(Section::new_games)
    }

    /// Uses what was found since the last time. Returns the games that are not there, or `None` without news.
    fn take_found(&mut self) -> Option<Vec<PathBuf>> {
        let mut missing = None;
        while let Ok(found) = self.found.try_recv() {
            let missing = missing.get_or_insert_with(Vec::new);
            let Some(index) = self.sections.iter().position(|section| section.written == found.written) else {
                continue;
            };
            let Some((real, icon)) = found.file else {
                self.grid.games[index].is_missing = true;
                missing.push(found.written);
                continue;
            };
            self.grid.games[index].icon = icon;
            // The same game may be there twice, by a link. The first one stays.
            let is_same = |section: &Section| section.written == real || section.real.as_ref() == Some(&real);
            let other = self.sections.iter().enumerate().position(|(at, section)| at != index && is_same(section));
            self.sections[index].real = Some(real);
            if let Some(other) = other {
                self.remove(other.max(index));
            }
        }
        missing
    }

    fn remove(&mut self, index: usize) {
        self.sections.remove(index);
        self.grid.remove(index);
        self.clicked = None;
    }
}

/// The settings of the user. What is wrong with the file is said when it is opened to play.
fn open_settings() -> Option<settings::File> {
    settings::File::open().and_then(Result::ok)
}

/// A game is called as its folder, which most often has its name.
pub(super) fn folder_name(game: &Path) -> String {
    let folder = game.parent().and_then(Path::file_name);
    folder.map_or_else(|| open::name(game), |folder| folder.to_string_lossy().into_owned())
}

fn name_of(game: &Path) -> String {
    shown_name(&folder_name(game)).to_owned()
}

fn icon_of(program: &Path) -> Option<Icon> {
    let file = File::open(program).ok()?;
    icon::of_program(|start, size| {
        let mut data = vec![0; size];
        let mut read = 0;
        // At the end of the file there is less.
        while read < size {
            match file.read_at(&mut data[read..], start + read as u64) {
                Ok(0) => break,
                Ok(count) => read += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
        data.truncate(read);
        Some(data)
    })
}

impl Window {
    /// Shows the grid, when something changed.
    pub(super) fn show_shelf(&mut self, shown: &mut Option<Picture>) -> io::Result<()> {
        if let Some(missing) = self.shelf.as_mut().and_then(Shelf::take_found) {
            let is_there: Vec<bool> = self.recent.iter().map(|game| !missing.contains(game)).collect();
            let (mut of_paths, mut of_names) = (is_there.iter(), is_there.iter());
            self.recent.retain(|_| of_paths.next() != Some(&false));
            self.menu.recent.retain(|_| of_names.next() != Some(&false));
            self.show_profile()?;
        }
        // What is over the grid goes away by itself.
        let has_notes = self.volume_until.is_some() || self.changing.is_some();
        if !self.must_repeat && !has_notes {
            return Ok(());
        }
        self.screen.show_cursor(true)?;
        let (width, height) = self.area();
        let foot = self.foot();
        let Some(shelf) = &mut self.shelf else { return Ok(()) };
        let mut picture = shelf.grid.draw((width, height), &foot, self.menu.texts.no_games);
        self.show_notes(&mut picture);
        if self.must_repeat || shown.as_ref() != Some(&picture) {
            let was_shown = self.screen.show(&picture, Place { x: 0, y: self.top, width, height })?;
            self.must_repeat = !was_shown;
            *shown = Some(picture);
        }
        Ok(())
    }

    /// What is said of the game that is chosen, or of the games without settings.
    fn foot(&self) -> String {
        let (Some(shelf), texts) = (&self.shelf, self.menu.texts) else { return String::new() };
        let game = shelf.grid.chosen().and_then(|chosen| shelf.grid.games.get(chosen));
        let mut parts = vec![game.map_or(texts.new_games, |game| game.name.as_str()).to_owned()];
        if game.is_some_and(|game| game.is_missing) {
            parts.push(texts.missing.to_owned());
        }
        parts.extend(self.menu.disc.as_ref().map(|disc| format!("CD: {disc}")));
        parts.push(format!("Volume: {}%", shelf.volume.percent()));
        parts.push(if self.menu.starts_full { texts.full_screen } else { texts.in_window }.to_owned());
        parts.join("  |  ")
    }

    /// Reads the settings of the game that is chosen, or of the games without them, and puts them in the menu.
    pub(super) fn show_profile(&mut self) -> io::Result<()> {
        let Some(shelf) = &mut self.shelf else { return Ok(()) };
        let is_new = shelf.grid.chosen().is_none();
        let section = shelf.section();
        let profile = open_settings().map(|file| file.settings(&section)).unwrap_or_default();
        let volume = profile.volume.map(Volume::new).unwrap_or_default();
        // The same one also knows where to return to after being muted.
        if shelf.volume.percent() != volume.percent() {
            shelf.volume = volume;
        }
        self.menu.subject = if is_new { Subject::New } else { Subject::Chosen };
        self.menu.starts_full = profile.window == Some(false);
        self.menu.hide_pointer = profile.hide_pointer == Some(true);
        self.menu.disc_in_registry = !is_new && profile.disc_in_registry == Some(true);
        let saved = profile.cd.as_ref().map(|cd| open::name(Path::new(&cd.text)));
        self.menu.disc = if is_new { self.disc.as_deref().map(open::name) } else { saved };
        self.must_repeat = true;
        self.draw_menu()
    }

    /// Changes the settings of the game that is chosen, or of the games without them.
    pub(super) fn change_profile(&mut self, options: &Options) -> io::Result<bool> {
        let Some(shelf) = &self.shelf else { return Ok(false) };
        let result = run::save_in(options, &shelf.section());
        if let Err(error) = &result {
            eprintln!("wintux: {error}");
            self.set_title(&format!(" - {}", self.menu.texts.not_saved))?;
        }
        self.show_profile()?;
        Ok(result.is_ok())
    }

    /// The volume of the game that runs or, without one, of what the menu is about.
    pub(super) fn change_shelf_volume(&mut self, change: wintux_core::input::VolumeChange) -> io::Result<()> {
        let Some(shelf) = &mut self.shelf else { return Ok(()) };
        shelf.volume.change(change);
        let volume = Some(shelf.volume.percent());
        self.change_profile(&Options { volume, ..Options::default() }).map(drop)
    }

    /// Where the game that is chosen is in the settings.
    pub(super) fn chosen_section(&self) -> Option<Section> {
        self.shelf.as_ref().filter(|shelf| shelf.grid.chosen().is_some()).map(Shelf::section)
    }

    pub(super) fn open_from_shelf(&mut self) -> io::Result<()> {
        match self.chosen_section() {
            Some(section) => self.open_file(&section.written),
            None => Ok(()),
        }
    }

    /// Forgets the settings of the game that is chosen and, if asked, the game too. Its files stay as they are.
    pub(super) fn forget_chosen(&mut self, stays: bool) -> io::Result<()> {
        let Some(section) = self.chosen_section() else { return Ok(()) };
        if let Err(error) = run::delete_profile(&section, stays) {
            eprintln!("wintux: {error}");
            return self.set_title(&format!(" - {}", self.menu.texts.not_saved));
        }
        if !stays {
            open::forget_played(&section);
            let is_other = |game: &PathBuf| !section.is(game);
            let stays: Vec<bool> = self.recent.iter().map(is_other).collect();
            let mut of_names = stays.iter();
            self.recent.retain(is_other);
            self.menu.recent.retain(|_| of_names.next() != Some(&false));
            if let Some(shelf) = &mut self.shelf
                && let Some(chosen) = shelf.grid.chosen()
            {
                shelf.remove(chosen);
            }
        }
        self.show_profile()
    }

    /// What the user did over the grid.
    pub(super) fn use_shelf(&mut self, input: Input, (x, y): (i32, i32)) -> io::Result<()> {
        /// Between the two clicks that open a game.
        const TWICE: Duration = Duration::from_millis(500);
        const ENTER: u8 = 0x0D;
        let area = self.area();
        let top = self.top.cast_signed();
        let Some(shelf) = &mut self.shelf else { return Ok(()) };
        match input {
            Input::Button { button, is_down: true } => {
                let game = shelf.grid.at(area, x, y - top);
                let now = Instant::now();
                let last = shelf.clicked.take();
                shelf.grid.choose(game);
                if let (Button::Left, Some(game)) = (button, game) {
                    if last.is_some_and(|(other, when)| other == game && now - when < TWICE) {
                        return self.open_from_shelf();
                    }
                    shelf.clicked = Some((game, now));
                }
                self.show_profile()?;
                if let (Button::Right, Some(_), false) = (button, game, self.is_full) {
                    let place = (x.max(0).cast_unsigned(), y.max(0).cast_unsigned());
                    self.menu.open_context(place, (self.width, self.height));
                    self.draw_menu()?;
                }
                Ok(())
            }
            Input::Key { key, is_down: true } => {
                let step = match key.code {
                    0x25 => Step::Left,
                    0x26 => Step::Up,
                    0x27 => Step::Right,
                    0x28 => Step::Down,
                    ENTER => return self.open_from_shelf(),
                    _ => return Ok(()),
                };
                shelf.grid.step(step, area);
                self.show_profile()
            }
            _ => Ok(()),
        }
    }

    pub(super) fn scroll_shelf(&mut self, dots: i32) {
        let area = self.area();
        if let Some(shelf) = &mut self.shelf
            && shelf.grid.scroll(dots, area)
        {
            self.must_repeat = true;
        }
    }
}
