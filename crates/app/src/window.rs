//! The window where people see the game, whatever shows it: `wayland` or `x11`.

#![deny(unsafe_code)]

pub mod install;
mod menu;
mod open;
mod shelf;
mod wayland;
mod x11;

pub use menu::language;
pub use open::{
    ask_buttons, ask_color, ask_entry, ask_file, ask_text, choose_disc_for_box, restart_game, return_to_grid,
    show_failure, stop_asking, tell_copied_from_disc, tell_file_is_outside,
};

/// Whether the game has a window on the screen, where the user may not see the terminal.
/// What the user chose in the window, which is saved when `wintux` ends.
static IS_FULL: AtomicBool = AtomicBool::new(false);
static HIDES_POINTER: AtomicBool = AtomicBool::new(false);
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

/// In the environment of a `wintux` that runs an installer without showing a window: the folder that is its `C:`.
const INSTALL_IN: &str = "WINTUX_INSTALL_IN";

/// Where this installs a game, when that is what it was started for.
pub fn installs_in() -> Option<PathBuf> {
    std::env::var_os(INSTALL_IN).map(PathBuf::from)
}

fn is_hidden() -> bool {
    installs_in().is_some()
}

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
use wintux_core::keys::{self, Name};
use wintux_core::menu::{Menu, Place, Subject, Texts};
use wintux_core::pixels::Picture;
use wintux_core::pointer::Holder;
use wintux_core::sound::Volume;
use wintux_core::view;

use crate::clock;
use crate::graph;
use crate::report;
use crate::settings::Section;
use crate::state;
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
    let mut shown = None;
    loop {
        clock::wait_for_screen();
        window.read_events()?;
        window.open_chosen()?;
        if window.shelf.is_some() {
            window.finish_installing()?;
            window.show_shelf(&mut shown)?;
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
        {
            window.move_pointer(position)?;
        }
        let mut picture = state::get().display().picture();
        if let Some(picture) = picture.as_mut() {
            let mode = state::get().display().mode;
            graph::show_film(picture, mode, &mut state::get().graphs(), &state::get().windows());
        }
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
    Popup,
}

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
    /// Where the game starts, below the menu.
    top: u32,
    is_full: bool,
    /// The buttons of the mouse that were pressed in the game.
    game_buttons: Vec<Button>,
    is_in_menu: bool,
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
    /// The shortcut whose keys the user is pressing.
    changing: Option<Name>,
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
        menu.disc_in_registry = crate::api::advapi32::disc_in_registry();
        menu.hide_pointer = hides_pointer();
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
            top: 0,
            is_full,
            game_buttons: Vec::new(),
            is_in_menu: false,
            must_repeat: true,
            is_outside: false,
            asked_to_close: false,
            space: None,
            corner: (0, 0),
            holder: Holder::default(),
            volume_until: None,
            changing: None,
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
        if let Some(name) = self.changing {
            self.choose_keys(name, key, is_down, modifiers)?;
            return Ok(true);
        }
        let Owner::Ours(action) = self.shortcuts.take(key, is_down, modifiers) else {
            let closes = is_down && key.code == keys::ESCAPE && self.close_menu()?;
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
                if self.menu.is_open() { None } else { self.pointer(x, y) }
            }
            _ => None,
        })
    }

    fn read_events(&mut self) -> io::Result<()> {
        for event in self.screen.events()? {
            if self.answer_installer(event)? || self.write_name(event)? || self.drag_shelf(event) {
                continue;
            }
            let input = self.input(event)?;
            if self.shelf.is_some() {
                let place = if let Event::Button { x, y, .. } = event { (x, y) } else { (0, 0) };
                input.map_or(Ok(()), |input| self.use_shelf(input, place))?;
            } else if let Some(input) = input {
                state::get().windows().receive(input, clock::milliseconds());
            }
            match event {
                Event::Left => self.leave()?,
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
        if self.asked_to_close || !state::get().windows().ask_to_close(clock::milliseconds()) {
            report::end(0);
        }
        self.asked_to_close = true;
        self.set_title(&format!(" - {}", self.menu.texts.closing))
    }

    /// The user is in another program.
    fn leave(&mut self) -> io::Result<()> {
        self.shortcuts.release_all();
        self.game_buttons.clear();
        self.close_menu()?;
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

    /// For a moment after it changed, the volume is over the game, at the middle of its top. While the keys of a
    /// shortcut are chosen, what to press.
    fn show_notes(&mut self, picture: &mut Picture) {
        const TOP: u32 = 16;
        if let Some(name) = self.changing {
            let texts = self.menu.texts;
            let text = format!("{} {} ({})", texts.press_keys, self.menu.shortcut_name(name), texts.esc_cancels);
            let shown = self.menu.draw_note(&text);
            picture.put(&shown, picture.width.saturating_sub(shown.width) / 2, TOP);
            return;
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
