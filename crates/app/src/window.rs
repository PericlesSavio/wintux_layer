//! The window where people see the game, whatever shows it: `wayland` or `x11`.

#![deny(unsafe_code)]

mod configure;
pub mod install;
mod menu;
mod open;
mod program_menu;
mod question;
mod shelf;
mod wayland;
mod x11;

pub use menu::language;
pub use open::{
    ask_buttons, ask_color, ask_entry, ask_file, ask_text, choose_disc_for_box, is_from_window, remember_played,
    restart_game, return_to_grid, show_failure, stop_asking, tell_copied_from_disc, tell_file_is_outside,
};
pub use question::{ask_question, close_question};
pub use shelf::icon_of;

/// What the user chose in the window, which is saved when `wintux` ends.
static IS_FULL: AtomicBool = AtomicBool::new(false);
static HIDES_POINTER: AtomicBool = AtomicBool::new(false);
static SHOWS_PERFORMANCE: AtomicBool = AtomicBool::new(false);
/// Set after the user deletes the profile of the game that runs, until something is chosen again.
static HAS_NO_PROFILE: AtomicBool = AtomicBool::new(false);

/// Set when the user closes the game and not the window.
static RETURNS: AtomicBool = AtomicBool::new(false);

/// Whether the window opens again when the game ends.
pub fn returns() -> bool {
    RETURNS.load(Ordering::Relaxed)
}

/// Whether how the game is at its end is saved for the next times.
pub fn keeps_profile() -> bool {
    !HAS_NO_PROFILE.load(Ordering::Relaxed)
}

pub fn is_full() -> bool {
    IS_FULL.load(Ordering::Relaxed)
}

/// Whether the pointer of the mouse is hidden over the game, even when the game shows it.
pub fn hides_pointer() -> bool {
    HIDES_POINTER.load(Ordering::Relaxed)
}

pub fn set_hides_pointer(is_hidden: bool) {
    HIDES_POINTER.store(is_hidden, Ordering::Relaxed);
}

/// Whether how fast the game goes, and what it takes from the computer, is shown over it.
pub fn shows_performance() -> bool {
    SHOWS_PERFORMANCE.load(Ordering::Relaxed)
}

pub fn set_shows_performance(is_shown: bool) {
    SHOWS_PERFORMANCE.store(is_shown, Ordering::Relaxed);
}

/// In the environment of a `wintux` that runs an installer without showing a window: the folder that is its `C:`.
const INSTALL_IN: &str = "WINTUX_INSTALL_IN";

/// Where this installs a game, when that is what it was started for.
pub fn installs_in() -> Option<PathBuf> {
    std::env::var_os(INSTALL_IN).map(PathBuf::from)
}

fn is_hidden() -> bool {
    installs_in().is_some()
}

/// Whether the game has a window on the screen, where the user may not see the terminal.
pub fn is_shown() -> bool {
    state::try_get().is_some_and(|state| state.capture.is_none()) && has_screen()
}

/// Whether there is where to show a window.
pub fn has_screen() -> bool {
    let is_set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    !is_hidden() && (is_set("WAYLAND_DISPLAY") || is_set("DISPLAY"))
}

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};

use wintux_core::input::{self, Button, Input, Modifiers, Owner, Shortcuts, Written};
use wintux_core::keys;
use wintux_core::menu::{Menu, Place, Subject, Texts};
use wintux_core::meter::{Meter, Usage};
use wintux_core::pad;
use wintux_core::pixels::Picture;
use wintux_core::pointer::Holder;
use wintux_core::program_menu::ProgramMenu;
use wintux_core::settings_box::SettingsBox;
use wintux_core::sound::Volume;
use wintux_core::view;

use crate::clock;
use crate::graph;
use crate::pads;
use crate::report;
use crate::settings::Section;
use crate::state;
use crate::win16;
use open::Choice;
use shelf::Shelf;
use wayland::Wayland;
use x11::X11;

/// Opens the window, once, when the game has something to show. Nothing to do when there is no screen.
pub fn open() {
    static OPENED: Once = Once::new();
    if state::get().capture.is_some() || is_hidden() {
        return;
    }
    OPENED.call_once(|| {
        let body = || {
            // The game creates this thread, and where the controller takes the mouse is calculated in it.
            crate::thread::use_whole_precision();
            let Err(error) = run(None);
            report::fail(&format!("the window failed: {error}"));
            report::end(1)
        };
        if let Err(error) = std::thread::Builder::new().stack_size(0x4_0000).spawn(body) {
            report::fail(&format!("the window failed: {error}"));
            report::end(1);
        }
    });
}

/// Shows whatever the game has on its screen, until the game or the user ends it. Without a game, it may start by asking
/// whether to install one.
pub fn run(installer: Option<&Path>) -> io::Result<std::convert::Infallible> {
    let mut window = Window::open()?;
    if let Some(installer) = installer {
        window.ask_to_install(installer);
    }
    let (mut shown, mut version) = (None, None);
    loop {
        clock::wait_for_screen();
        window.read_events()?;
        window.open_chosen()?;
        window.choose_button()?;
        if window.show_question(&mut shown)? {
            continue;
        }
        if window.shelf.is_some() {
            window.finish_installing()?;
            window.show_shelf(&mut shown)?;
            continue;
        }
        window.play_with_pad()?;
        window.update_program_menu()?;
        window.start_program_menu()?;
        if win16::is_inside() {
            window.show_win16(&mut shown, &mut version)?;
            continue;
        }
        let (has_cursor, drawn, view) = {
            let windows = state::get().windows();
            let drawn = windows.drawn_cursor().filter(|_| !hides_pointer());
            (windows.has_cursor() && !hides_pointer(), drawn, state::get().display().view(&windows))
        };
        window.corner = view.map_or((0, 0), |view| (view.x.cast_signed(), view.y.cast_signed()));
        // The pointer of the screen shows the cursors of Windows; the ones of the game are drawn on the picture.
        window.screen.show_cursor(has_cursor && drawn.is_none() || window.is_in_menu)?;
        let moved = {
            let mut windows = state::get().windows();
            windows.edges = window.edges();
            windows.moved.take()
        };
        let moved = moved.map(|(x, y)| (x - window.corner.0, y - window.corner.1));
        if let Some(position) = moved
            && window.holder.game_moved(position, window.is_full, clock::milliseconds())
            && window.settings.is_none()
        {
            window.move_pointer(position)?;
        }
        let mut picture = state::get().display().picture();
        if let Some(picture) = picture.as_mut() {
            let mode = state::get().display().mode;
            graph::show_film(picture, mode, &mut state::get().graphs(), &state::get().windows());
        }
        window.measure(picture.as_ref());
        if let (Some(picture), Some((cursor, position))) = (picture.as_mut(), drawn) {
            cursor.draw(picture, position);
        }
        if let (Some(whole), Some(view)) = (&picture, view) {
            picture = Some(whole.part(view.x, view.y, view.width, view.height));
        }
        if let Some(picture) = picture.as_mut() {
            window.show_notes(picture);
        }
        if let Some(picture) = picture
            && (window.must_repeat || shown.as_ref() != Some(&picture))
        {
            // When it could not be shown now, it is tried again.
            window.must_repeat = !window.show(&picture)?;
            shown = Some(picture);
        }
    }
}

/// Gives the game what the user did.
fn give(input: Input) {
    if win16::is_inside() {
        win16::give(input);
    } else {
        state::get().windows().receive(input, clock::milliseconds());
    }
}

/// What shows the window and tells what the user does in it. Positions are the ones of the window.
trait Screen {
    fn set_title(&mut self, title: &str) -> io::Result<()>;
    fn set_full(&mut self, is_full: bool) -> io::Result<()>;
    fn show_cursor(&mut self, is_visible: bool) -> io::Result<()>;
    fn move_pointer(&mut self, x: u32, y: u32) -> io::Result<()>;
    /// The window has this size now.
    fn resize(&mut self, width: u32, height: u32) -> io::Result<()>;
    /// Shows a picture of the game, stretched to its place. Returns whether that was possible now.
    fn show(&mut self, picture: &Picture, place: Place) -> io::Result<bool>;
    /// Shows a part of the menu, over the game, or hides it.
    fn show_part(&mut self, part: Part, shown: Option<(Place, &Picture)>) -> io::Result<()>;
    /// What happened since the last time, almost without waiting.
    fn events(&mut self) -> io::Result<Vec<Event>>;
}

#[derive(Clone, Copy)]
enum Part {
    Bar,
    /// The menu that is open, or one of those that opened from it.
    Popup(usize),
}

/// How many menus are seen at the same time.
const POPUPS: usize = 4;

#[derive(Clone, Copy, Debug)]
enum Event {
    Key {
        /// The number that Linux gives to the key.
        position: u8,
        written: Written,
        is_down: bool,
        modifiers: Modifiers,
        has_num_lock: bool,
        has_shift: bool,
        has_caps_lock: bool,
    },
    Button {
        button: Button,
        is_down: bool,
        x: i32,
        y: i32,
    },
    Pointer {
        x: i32,
        y: i32,
    },
    /// The mouse went out of the window, to there.
    PointerLeft {
        x: i32,
        y: i32,
    },
    /// The wheel of the mouse moved this many dots, up when it is negative.
    Wheel(i32),
    /// The user went to another window.
    Left,
    /// The user came to this one.
    Arrived,
    Size {
        width: u32,
        height: u32,
    },
    /// The window is in the full screen, or not any more, whoever asked for it.
    Full(bool),
    DrawAgain,
    Close,
}

/// The size of the picture that most games have, which a new window shows a whole number of times.
const FIRST_SIZE: (u32, u32) = (640, 480);

/// What this program takes from the computer. Zero when Linux does not tell.
fn usage() -> Usage {
    let read = |file| std::fs::read_to_string(file).unwrap_or_default();
    Usage::read(&read("/proc/self/stat"), &read("/proc/self/statm")).unwrap_or_default()
}

fn failure(text: impl Into<String>) -> io::Error {
    io::Error::other(text.into())
}

struct Window {
    screen: Box<dyn Screen>,
    width: u32,
    height: u32,
    shortcuts: Shortcuts,
    /// Where the game that the user is choosing will come from.
    choice: Option<Choice>,
    /// The game of the grid that the disc being chosen is for.
    choice_for: Option<Section>,
    /// The games of the user, when none runs.
    shelf: Option<Shelf>,
    /// The disc for the game that will be chosen.
    disc: Option<PathBuf>,
    menu: Menu,
    /// The menu of the game, when it has one, below the other. The number is of its window.
    program_menu: Option<(u32, ProgramMenu)>,
    /// The last key that the game received, until the mouse is used or the user goes to another program.
    last_key: Option<u8>,
    /// Where the game starts, below the menu.
    top: u32,
    is_full: bool,
    /// The buttons of the mouse that were pressed in the game.
    game_buttons: Vec<Button>,
    is_in_menu: bool,
    /// A box of the game is in the place of its picture.
    has_question: bool,
    /// The picture must be drawn again, even if it is the same.
    must_repeat: bool,
    /// Whether the mouse left the window.
    is_outside: bool,
    /// The game was asked to close, and may still be saving.
    asked_to_close: bool,
    /// The size of the last picture of the game.
    space: Option<(u32, u32)>,
    /// Where that picture starts in the screen of the game.
    corner: (i32, i32),
    /// What the game does with the pointer, when it puts it back again and again.
    holder: Holder,
    /// Until when the volume is shown over the game, after it changed.
    volume_until: Option<std::time::Instant>,
    /// How fast the game goes, while that is shown, and its last picture.
    meter: Option<(Meter, Option<Picture>)>,
    /// What is told of it now.
    performance: String,
    /// The box where the settings are changed, while it is open.
    settings: Option<SettingsBox>,
    pad_keys: pad::Held,
    /// The user is in another window, where the controller must not play this game.
    is_away: bool,
    /// Where the controller takes the mouse, with what is less than a dot, and where that left it.
    pad_mouse: ([f32; 2], (i32, i32)),
}

/// The title is the name of the program and something more about it.
fn title(more: &str) -> String {
    let name = state::get().program.path.parts.last().map_or("WinTux Layer", String::as_str);
    format!("{name}{more}")
}

/// Wayland when it has everything that a game needs, and otherwise X11, which Wayland usually has too.
fn open_screen(is_full: bool, menu: u32) -> io::Result<(Box<dyn Screen>, (u32, u32))> {
    let title = title("");
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty()) {
        match Wayland::open(&title, is_full, menu) {
            Ok((screen, size)) => return Ok((Box::new(screen), size)),
            Err(error) => eprintln!("wintux: {error}. With X11 instead"),
        }
    }
    let (screen, size) = X11::open(&title, is_full, menu)?;
    Ok((Box::new(screen), size))
}

impl Window {
    fn open() -> io::Result<Self> {
        let program = &state::get().program;
        let is_full = !program.in_window;
        let subject = if program.is_game() { Subject::Running } else { Subject::New };
        let mut menu = Menu::new(Texts::of(&menu::language()), subject);
        menu.disc = program.disc.as_deref().map(open::name);
        menu.is_win16 = win16::is_inside();
        menu.win16_inside = win16::wants_inside();
        let shelf = if program.is_game() {
            open::remember_played();
            None
        } else {
            Some(Shelf::open(open::played_games()))
        };
        menu.keys = menu::read_keys();
        IS_FULL.store(is_full, Ordering::Relaxed);
        let (screen, (width, height)) = open_screen(is_full, menu.height())?;
        let mut window = Self {
            screen,
            width,
            height,
            shortcuts: Shortcuts::default(),
            choice: None,
            choice_for: None,
            shelf,
            disc: None,
            menu,
            program_menu: None,
            last_key: None,
            top: 0,
            is_full,
            game_buttons: Vec::new(),
            is_in_menu: false,
            has_question: false,
            must_repeat: true,
            is_outside: false,
            asked_to_close: false,
            space: None,
            corner: (0, 0),
            holder: Holder::default(),
            volume_until: None,
            meter: None,
            performance: String::new(),
            settings: None,
            pad_keys: pad::Held::default(),
            is_away: false,
            pad_mouse: ([0.0; 2], (0, 0)),
        };
        window.shortcuts.keys = window.menu.keys;
        window.show_bar()?;
        window.show_profile()?;
        Ok(window)
    }

    fn set_title(&mut self, more: &str) -> io::Result<()> {
        self.screen.set_title(&title(more))
    }

    /// Does what a shortcut asks. Returns whether the key was part of one, which the game must not see.
    fn use_shortcut(&mut self, key: &input::Key, is_down: bool, modifiers: Modifiers) -> io::Result<bool> {
        if is_down {
            self.last_key = None;
        }
        let Owner::Ours(action) = self.shortcuts.take(key, is_down, modifiers) else {
            let closes = is_down && (self.use_menu_key(key)? || key.code == keys::ESCAPE && self.close_menu()?);
            if is_down && !closes {
                self.last_key = Some(key.code);
            }
            if closes {
                self.shortcuts.hold(key);
            }
            return Ok(closes);
        };
        if let Some(action) = action {
            self.act(action)?;
        }
        Ok(true)
    }

    /// Puts the mouse where the game wants it.
    fn move_pointer(&mut self, (x, y): (i32, i32)) -> io::Result<()> {
        let Some(space) = self.space else { return Ok(()) };
        let (x, y) = view::window_position(self.area(), space, x, y);
        self.screen.move_pointer(x, y + self.top)
    }

    /// Presses the keys and moves the mouse as the controller asks, when it is a keyboard in this game.
    fn play_with_pad(&mut self) -> io::Result<()> {
        let is_ours = self.is_away || self.is_menu_open() || self.settings.is_some();
        let (keys, speed) = if is_ours { (Vec::new(), [0.0; 2]) } else { pads::pressed_keys() };
        let now = clock::milliseconds();
        let changes = self.pad_keys.change(keys, now);
        if !changes.is_empty() {
            changes.into_iter().for_each(give);
        }
        let (Some((width, height)), Some(edges), true) = (self.space, self.edges(), speed != [0.0; 2]) else {
            return Ok(());
        };
        /// Of the way across the picture, in each frame, with the stick at its end.
        const STEP: f32 = 0.9 / 60.0;
        #[expect(clippy::cast_precision_loss, reason = "screens are small")]
        let step = width.max(height) as f32 * STEP;
        let position = {
            let pointer = if win16::is_inside() { win16::pointer() } else { state::get().windows().pointer };
            let place = pad::moved(&mut self.pad_mouse, pointer, speed.map(|speed| speed * step), edges);
            give(Input::Pointer { x: place.0, y: place.1 });
            place
        };
        // The pointer of the screen goes with it, unless the game keeps the mouse in a place.
        if !self.is_outside && !self.holder.is_holding(now) {
            self.move_pointer((position.0 - self.corner.0, position.1 - self.corner.1))?;
        }
        Ok(())
    }

    /// The part of the window that the game has.
    fn area(&self) -> (u32, u32) {
        (self.width, self.height.saturating_sub(self.top).max(1))
    }

    /// The first and the last position where the game sees the mouse, on each axis.
    fn edges(&self) -> Option<[(i32, i32); 2]> {
        let (width, height) = self.space?;
        let edges = |first: i32, size: u32| (first, first + size.cast_signed() - 1);
        Some([edges(self.corner.0, width), edges(self.corner.1, height)])
    }

    /// Where the game sees the mouse when it is at a position of the window. Outside, the nearest edge: many games move
    /// the map when the mouse is there, and in a window it leaves too fast to be seen on it.
    fn pointer(&mut self, x: i32, y: i32) -> Option<Input> {
        let space = self.space?;
        let real = view::picture_position(self.area(), space, x, y - self.top.cast_signed());
        let (x, y) = self.holder.seen(real, space, clock::milliseconds());
        Some(Input::Pointer { x: x + self.corner.0, y: y + self.corner.1 })
    }

    /// What the user did, if it is for the game and not for `wintux`.
    fn input(&mut self, event: Event) -> io::Result<Option<Input>> {
        Ok(match event {
            Event::Key { position, written, is_down, modifiers, has_num_lock, .. } => {
                match input::key_at(position, written, has_num_lock) {
                    Some(key) if !self.use_shortcut(&key, is_down, modifiers)? => Some(Input::Key { key, is_down }),
                    _ => None,
                }
            }
            Event::Button { button, is_down, x, y } => {
                self.last_key = None;
                (!self.click_menu(button, is_down, x, y)?).then_some(Input::Button { button, is_down })
            }
            Event::Pointer { x, y } => {
                if std::mem::take(&mut self.is_outside) {
                    state::get().windows().align_mouse();
                }
                if self.move_in_menu(x, y)? { None } else { self.pointer(x, y) }
            }
            Event::PointerLeft { x, y } => {
                self.is_outside = true;
                if self.is_menu_open() { None } else { self.pointer(x, y) }
            }
            _ => None,
        })
    }

    fn read_events(&mut self) -> io::Result<()> {
        for event in self.screen.events()? {
            if self.use_settings(event)?
                || self.answer_question(event)
                || self.answer_installer(event)?
                || self.write_name(event)?
                || self.drag_shelf(event)
            {
                continue;
            }
            let input = self.input(event)?;
            if self.shelf.is_some() {
                let place = if let Event::Button { x, y, .. } = event { (x, y) } else { (0, 0) };
                input.map_or(Ok(()), |input| self.use_shelf(input, place))?;
            } else if let Some(input) = input {
                give(input);
            }
            match event {
                Event::Left => {
                    self.is_away = true;
                    self.leave()?;
                }
                Event::Arrived => self.is_away = false,
                Event::Wheel(dots) => self.scroll_shelf(dots),
                Event::Size { width, height } => {
                    (self.width, self.height) = (width, height);
                    self.screen.resize(width, height)?;
                    self.draw_menu()?;
                    self.must_repeat = true;
                }
                Event::Full(is_full) if self.is_full != is_full => {
                    self.is_full = is_full;
                    IS_FULL.store(is_full, Ordering::Relaxed);
                    self.show_bar()?;
                }
                Event::DrawAgain => {
                    self.draw_menu()?;
                    self.must_repeat = true;
                }
                Event::Close => self.close(false)?,
                _ => {}
            }
        }
        Ok(())
    }

    /// The first time, the game is asked to close, as Windows does: it may save what it keeps, such as the players
    /// of Age of Empires. The second time, or without a window to ask, it ends at once.
    /// `returns` is whether the window opens again after that, without a game.
    fn close(&mut self, returns: bool) -> io::Result<()> {
        RETURNS.store(returns, Ordering::Relaxed);
        let ask = || match win16::is_inside() {
            true => win16::ask_to_close(returns),
            false => state::get().windows().ask_to_close(clock::milliseconds()),
        };
        if self.asked_to_close || !ask() {
            report::end(0);
        }
        self.asked_to_close = true;
        self.set_title(&format!(" - {}", self.menu.texts.closing))
    }

    /// The user is in another program.
    fn leave(&mut self) -> io::Result<()> {
        self.shortcuts.release_all();
        self.last_key = None;
        self.game_buttons.clear();
        self.close_menu()?;
        if win16::is_inside() {
            win16::leave();
            return Ok(());
        }
        let mut windows = state::get().windows();
        windows.release_all(clock::milliseconds());
        // The map must not keep moving meanwhile.
        if let (true, Some((width, height))) = (self.is_outside, self.space) {
            let middle = |size: u32| (size / 2).cast_signed();
            windows.receive(Input::Pointer { x: middle(width), y: middle(height) }, clock::milliseconds());
        }
        Ok(())
    }

    /// The volume of the game that runs or, without one, of what the menu is about.
    fn volume(&self) -> Volume {
        self.shelf.as_ref().map_or_else(|| state::get().sound().volume, Shelf::volume)
    }

    /// Counts a picture of the game, before anything of ours is over it.
    fn measure(&mut self, picture: Option<&Picture>) {
        if !shows_performance() {
            self.meter = None;
            self.performance.clear();
            return;
        }
        let (meter, last) = self.meter.get_or_insert_default();
        let has_changed = last.as_ref() != picture;
        if has_changed {
            *last = picture.cloned();
        }
        let flips = state::get().display().flips;
        let shown = meter.count(clock::milliseconds(), flips, has_changed, usage);
        if *shown != self.performance {
            self.performance = shown.to_owned();
        }
    }

    /// Shows the windows of a 16-bit program, when they changed.
    fn show_win16(&mut self, shown: &mut Option<Picture>, version: &mut Option<win16::Version>) -> io::Result<()> {
        self.screen.show_cursor(!hides_pointer() && win16::has_usual_pointer() || self.is_in_menu)?;
        if let Some(position) = win16::take_moved()
            && self.holder.game_moved(position, self.is_full, clock::milliseconds())
            && self.settings.is_none()
        {
            self.move_pointer(position)?;
        }
        let now = win16::version();
        // What is over the game goes away by itself, or changes without it.
        let has_notes = self.volume_until.is_some() || shows_performance() || !self.performance.is_empty();
        if !(self.must_repeat || has_notes || *version != Some(now)) {
            return Ok(());
        }
        let Some(mut picture) = win16::picture() else { return Ok(()) };
        self.measure(Some(&picture));
        self.show_notes(&mut picture);
        *version = (!has_notes).then_some(now);
        if self.must_repeat || shown.as_ref() != Some(&picture) {
            // When it could not be shown now, it is tried again.
            self.must_repeat = !self.show(&picture)?;
            *shown = Some(picture);
        }
        Ok(())
    }

    /// For a moment after it changed, the volume is over the game, at the middle of its top.
    fn show_notes(&mut self, picture: &mut Picture) {
        const TOP: u32 = 16;
        if self.shelf.is_none() && !self.performance.is_empty() {
            picture.put(&self.menu.draw_note(&self.performance), 0, 0);
        }
        let Some(until) = self.volume_until else { return };
        if std::time::Instant::now() >= until {
            self.volume_until = None;
            return;
        }
        let shown = self.menu.draw_volume(self.volume().percent());
        picture.put(&shown, picture.width.saturating_sub(shown.width) / 2, TOP);
    }

    fn show(&mut self, picture: &Picture) -> io::Result<bool> {
        self.space = Some((picture.width, picture.height));
        let (across, down) = self.area();
        let (x, y, width, height) = view::place(across, down);
        self.screen.show(picture, Place { x, y: y + self.top, width, height })
    }
}
