//! The grid of the games of the user, in the window without a game: where they come from, and what the user does there.
//! The options of the menu are then of the game that is chosen or, without one, of the games without settings.

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use wintux_core::calendar;
use wintux_core::grid::{Game, Grid, Named, Naming, Step, shown_name, shown_size};
use wintux_core::icon::{self, Icon};
use wintux_core::input::{self, Button, Input};
use wintux_core::keys::ENTER;
use wintux_core::menu::{Place, Subject};
use wintux_core::pixels::Picture;
use wintux_core::settings_box::Values;
use wintux_core::sound::Volume;

use super::install::Installing;
use super::{Event, Window, open};
use crate::cli::Options;
use crate::linux;
use crate::run;
use crate::settings::{self, Section};

pub(super) struct Shelf {
    pub(super) grid: Grid,
    /// The place of each game of the grid in the settings.
    sections: Vec<Section>,
    /// What is found in the disks, which may take long to answer.
    found: Receiver<Found>,
    /// Of the game that is chosen or, without one, of the games without settings.
    volume: Volume,
    /// The last click, to know when there are two.
    clicked: Option<(usize, Instant)>,
    /// What the properties still wait for, by its name.
    measured: Option<Receiver<(&'static str, String)>>,
    /// The game that is being installed, or about to be.
    pub(super) installing: Option<Installing>,
}

/// A game that was looked for: its path without links and its icon, when it is there.
struct Found {
    written: PathBuf,
    file: Option<(PathBuf, Option<Icon>)>,
}

impl Shelf {
    /// Starts with the names alone. `games` are the ones played last.
    pub(super) fn open(mut games: Vec<PathBuf>) -> Self {
        let file = open_settings();
        let name = |game: &PathBuf| name_of(file.as_ref(), &Section::written(game.clone()));
        let mut others = file.as_ref().map(settings::File::games).unwrap_or_default();
        others.sort_by_key(|game| name(game).to_lowercase());
        others.retain(|game| !games.contains(game));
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
        let names = games.iter().map(|game| Game { name: name(game), ..Game::default() }).collect();
        Self {
            grid: Grid::new(names),
            sections: games.into_iter().map(Section::written).collect(),
            found,
            volume: Volume::default(),
            clicked: None,
            measured: None,
            installing: None,
        }
    }

    pub(super) fn volume(&self) -> Volume {
        self.volume
    }

    fn section(&self) -> Section {
        self.grid.chosen().and_then(|chosen| self.sections.get(chosen)).cloned().unwrap_or_else(Section::new_games)
    }

    /// Uses what was found since the last time. Returns whether there was something.
    fn take_found(&mut self) -> bool {
        let mut is_new = false;
        while let Ok(found) = self.found.try_recv() {
            is_new = true;
            let Some(index) = self.sections.iter().position(|section| section.written == found.written) else {
                continue;
            };
            let Some((real, icon)) = found.file else {
                self.grid.games[index].is_missing = true;
                continue;
            };
            self.grid.games[index].icon = icon;
            // The same game may be there twice, by a link. The first one stays.
            let is_same = |section: &Section| section.written == real || section.real.as_ref() == Some(&real);
            let other = self.sections.iter().enumerate().position(|(at, section)| at != index && is_same(section));
            self.sections[index].real = Some(real);
            // It may have its name by this path.
            self.grid.games[index].name = name_of(open_settings().as_ref(), &self.sections[index]);
            if let Some(other) = other {
                self.remove(other.max(index));
            }
        }
        is_new
    }

    /// Puts in the properties what was found out since the last time. Returns whether there was something.
    fn take_measured(&mut self) -> bool {
        let (Some(measured), Some(details)) = (&self.measured, &mut self.grid.details) else { return false };
        let mut is_new = false;
        while let Ok((name, value)) = measured.try_recv() {
            is_new = true;
            details.iter_mut().filter(|(other, _)| other == name).for_each(|detail| detail.1.clone_from(&value));
        }
        is_new
    }

    /// Returns whether the properties were there.
    fn close_properties(&mut self) -> bool {
        self.measured = None;
        self.grid.details.take().is_some()
    }

    fn remove(&mut self, index: usize) {
        self.sections.remove(index);
        self.grid.remove(index);
        self.clicked = None;
    }
}

/// The settings of the user. What is wrong with the file is said when it is opened to play.
pub(super) fn open_settings() -> Option<settings::File> {
    settings::File::open().and_then(Result::ok)
}

/// A game is called as its folder, which most often has its name.
fn folder_name(game: &Path) -> String {
    let folder = game.parent().and_then(Path::file_name);
    folder.map_or_else(|| open::name(game), |folder| folder.to_string_lossy().into_owned())
}

pub(super) fn name_of(file: Option<&settings::File>, game: &Section) -> String {
    let given = file.and_then(|file| file.name(game));
    given.unwrap_or_else(|| shown_name(&folder_name(&game.written)).to_owned())
}

pub(super) fn icon_of(program: &Path) -> Option<Icon> {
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

/// All the files of a folder and of the ones inside it. Links are not followed.
fn size_of(folder: &Path) -> u64 {
    let mut size = 0;
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            match entry.metadata() {
                Ok(data) if data.is_dir() => folders.push(entry.path()),
                Ok(data) if data.is_file() => size += data.len(),
                _ => {}
            }
        }
    }
    size
}

fn written_date(time: SystemTime, model: &str) -> Option<String> {
    let date = linux::local_date(time.duration_since(UNIX_EPOCH).ok()?.as_secs())?;
    let parts = [date.year, date.month, date.week_day, date.day, date.hour, date.minute, date.second];
    Some(calendar::write(model, parts.map(|part| u16::try_from(part).unwrap_or(0))))
}

impl Window {
    /// Shows the grid, when something changed.
    pub(super) fn show_shelf(&mut self, shown: &mut Option<Picture>) -> io::Result<()> {
        if self.shelf.as_mut().is_some_and(Shelf::take_found) {
            // The one that was chosen may have been there twice.
            if self.menu.subject == Subject::Chosen && self.chosen_section().is_none() {
                self.show_profile()?;
            }
            self.must_repeat = true;
        }
        self.must_repeat |= self.shelf.as_mut().is_some_and(Shelf::take_measured);
        // What is over the grid goes away by itself.
        let has_notes = self.volume_until.is_some();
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
        // They would tell what it was before.
        shelf.close_properties();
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
        let saved = profile.cd.as_ref().map(|cd| open::name(Path::new(&cd.text)));
        self.menu.disc = if is_new { self.disc.as_deref().map(open::name) } else { saved };
        self.must_repeat = true;
        self.draw_menu()
    }

    /// The name of the game that is chosen.
    pub(super) fn chosen_name(&self) -> Option<String> {
        let grid = &self.shelf.as_ref()?.grid;
        Some(grid.games.get(grid.chosen()?)?.name.clone())
    }

    /// The settings of the game that is chosen, or of the games without them.
    pub(super) fn chosen_values(&self) -> Values {
        let section = self.shelf.as_ref().map_or_else(Section::new_games, Shelf::section);
        let profile = open_settings().map(|file| file.settings(&section)).unwrap_or_default();
        Values {
            volume: self.volume().percent(),
            is_full: profile.window == Some(false),
            hide_pointer: profile.hide_pointer == Some(true),
            show_performance: profile.show_performance == Some(true),
            disc_in_registry: profile.disc_in_registry == Some(true),
            controller: profile.controller.unwrap_or_default(),
            buttons: profile.controller_buttons.unwrap_or_default(),
            pad_keys: profile.controller_keys.unwrap_or_default(),
            mouse_speed: profile.controller_mouse.unwrap_or_default(),
            keys: self.shortcuts.keys,
        }
    }

    /// Changes the settings of the game that is chosen, or of the games without them, and shows them. Returns whether
    /// they were saved.
    pub(super) fn save_chosen(&mut self, options: &Options) -> io::Result<Result<(), String>> {
        let Some(shelf) = &self.shelf else { return Ok(Ok(())) };
        // Without a change, the game does not get a profile.
        let result =
            if *options == Options::default() { Ok(()) } else { run::save_in(options, &shelf.section()).map(drop) };
        self.show_profile()?;
        Ok(result)
    }

    /// The same, for a single choice of the menu.
    pub(super) fn change_profile(&mut self, options: &Options) -> io::Result<bool> {
        let result = self.save_chosen(options)?;
        if let Err(error) = &result {
            eprintln!("wintux: {error}");
            self.set_title(&format!(" - {}", self.menu.texts.not_saved))?;
        }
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
        const F2: u8 = 0x71;
        let area = self.area();
        let top = self.top.cast_signed();
        let Some(shelf) = &mut self.shelf else { return Ok(()) };
        // Any key or click closes them, and does nothing else.
        let is_down = matches!(input, Input::Button { is_down: true, .. } | Input::Key { is_down: true, .. });
        if is_down && shelf.close_properties() {
            self.must_repeat = true;
            return Ok(());
        }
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
                    F2 => return self.ask_name(),
                    _ => return Ok(()),
                };
                shelf.grid.step(step, area);
                self.show_profile()
            }
            _ => Ok(()),
        }
    }

    /// Asks for another name for the game that is chosen, over the grid.
    pub(super) fn ask_name(&mut self) -> io::Result<()> {
        let texts = self.menu.texts;
        let Some(section) = self.chosen_section() else { return Ok(()) };
        let Some(shelf) = &mut self.shelf else { return Ok(()) };
        shelf.close_properties();
        let hint = format!("Enter: OK  |  {}", texts.esc_cancels);
        shelf.grid.naming = Some(Naming::new(texts.new_name, &hint, &name_of(open_settings().as_ref(), &section)));
        self.must_repeat = true;
        Ok(())
    }

    /// While a name is written, everything that the user does is for it. Returns whether it was. Only Esc gives up.
    pub(super) fn write_name(&mut self, event: Event) -> io::Result<bool> {
        let (area, top) = (self.area(), self.top.cast_signed());
        let Some(shelf) = &mut self.shelf else { return Ok(false) };
        let Some(naming) = &mut shelf.grid.naming else { return Ok(false) };
        let named = match event {
            Event::Key { position, written, is_down: true, modifiers, has_num_lock, has_shift, has_caps_lock } => {
                let key = input::key_at(position, written, has_num_lock);
                let is_edited = key.is_some_and(|key| naming.edit(key.code, has_shift, modifiers.control));
                let character = key
                    .filter(|_| !is_edited)
                    .and_then(|key| key.character_or_accent(has_shift, has_caps_lock, modifiers.control));
                character.map_or(Named::NotYet, |character| naming.write(character))
            }
            Event::Button { button: Button::Left, is_down: true, x, y } => {
                shelf.grid.click_name(area, x, y - top, false);
                Named::NotYet
            }
            Event::Key { .. } | Event::Button { .. } => return Ok(true),
            _ => return Ok(false),
        };
        self.must_repeat = true;
        if named == Named::NotYet {
            return Ok(true);
        }
        shelf.grid.naming = None;
        if let (Named::Done(name), Some(chosen)) = (named, shelf.grid.chosen()) {
            let section = shelf.section();
            if let Err(error) = run::rename(&section, &name) {
                eprintln!("wintux: the name was not saved: {error}");
                self.set_title(&format!(" - {}", self.menu.texts.not_saved))?;
                return Ok(true);
            }
            shelf.grid.games[chosen].name = name_of(open_settings().as_ref(), &section);
        }
        Ok(true)
    }

    /// Tells what is known of the game that is chosen, over the grid.
    pub(super) fn show_properties(&mut self) -> io::Result<()> {
        const NOT_YET: &str = "...";
        let texts = self.menu.texts;
        let Some(section) = self.chosen_section() else { return Ok(()) };
        let Some(shelf) = &mut self.shelf else { return Ok(()) };
        let file = open_settings();
        let name = name_of(file.as_ref(), &section);
        let profile = file.map(|file| file.settings(&section)).unwrap_or_default();
        let program = section.written;
        let folder = program.parent().unwrap_or(&program).to_owned();
        let yes_or_no = |is_so| if is_so { texts.yes } else { texts.no }.to_owned();
        let lines = [
            (texts.name_is, name),
            (texts.program_is, open::name(&program)),
            (texts.folder_is, folder.display().to_string()),
            (texts.changed_on, NOT_YET.to_owned()),
            (texts.folder_size, NOT_YET.to_owned()),
            ("CD", profile.cd.map_or_else(|| texts.no_cd.to_owned(), |cd| cd.text)),
            (texts.volume, format!("{}%", profile.volume.map(Volume::new).unwrap_or_default().percent())),
            (texts.screen_is, if profile.window == Some(false) { texts.full_screen } else { texts.in_window }.into()),
            (texts.pointer_is, yes_or_no(profile.hide_pointer == Some(true))),
            (texts.performance_is, yes_or_no(profile.show_performance == Some(true))),
            (texts.controller_is, texts.mode_name(profile.controller.unwrap_or_default()).to_owned()),
            (texts.disc_in_registry, yes_or_no(profile.disc_in_registry == Some(true))),
        ];
        shelf.grid.details = Some(lines.map(|(label, value)| (label.to_owned(), value)).into());
        // The disk may take long to answer.
        let (sender, measured) = mpsc::channel();
        let measure = move || {
            let changed = std::fs::metadata(program).and_then(|file| file.modified()).ok();
            let date = changed.map(|time| written_date(time, texts.date_model).unwrap_or_default());
            let is_there = date.is_some();
            // Nobody may be waiting any more.
            _ = sender.send((texts.changed_on, date.unwrap_or_else(|| texts.missing.to_owned())));
            let size = if is_there { shown_size(size_of(&folder)) } else { texts.missing.to_owned() };
            _ = sender.send((texts.folder_size, size));
        };
        std::thread::Builder::new().stack_size(0x4_0000).spawn(measure)?;
        shelf.measured = Some(measured);
        self.must_repeat = true;
        Ok(())
    }

    /// Moves the scroll bar, when it is held. Returns whether that was what the user did.
    pub(super) fn drag_shelf(&mut self, event: Event) -> bool {
        let (area, top) = (self.area(), self.top.cast_signed());
        let Some(shelf) = &mut self.shelf else { return false };
        let is_used = match event {
            Event::Button { button: Button::Left, is_down: true, x, y }
                if !self.menu.is_open() && shelf.grid.details.is_none() =>
            {
                shelf.grid.hold(area, x, y - top)
            }
            Event::Button { button: Button::Left, is_down: false, .. } => shelf.grid.let_go(),
            Event::Pointer { y, .. } | Event::PointerLeft { y, .. } => shelf.grid.drag(area, y - top),
            _ => false,
        };
        self.must_repeat |= is_used;
        is_used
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
