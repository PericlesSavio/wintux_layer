//! The window where people see the game, whatever shows it: `wayland` or `x11`.

#![deny(unsafe_code)]

mod menu;
mod open;
mod wayland;
mod x11;

pub use menu::language;
pub use open::{ask_buttons, choose_disc_for_box, show_failure, stop_asking};

/// Whether the game has a window on the screen, where the user may not see the terminal.
pub fn is_shown() -> bool {
    let is_set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    state::try_get().is_some_and(|state| state.capture.is_none()) && (is_set("WAYLAND_DISPLAY") || is_set("DISPLAY"))
}

use std::io;
use std::path::PathBuf;
use std::sync::Once;

use wintux_core::input::{self, Button, Input, Modifiers, Owner, Shortcuts, Written};
use wintux_core::menu::{Menu, Place, Texts};
use wintux_core::pixels::Picture;
use wintux_core::view;

use crate::clock;
use crate::report;
use crate::state;
use open::Choice;
use wayland::Wayland;
use x11::X11;

/// Opens the window, once, when the game has something to show. Nothing to do when there is no screen.
pub fn open() {
    static OPENED: Once = Once::new();
    if state::get().capture.is_some() {
        return;
    }
    OPENED.call_once(|| {
        let body = || {
            let Err(error) = run();
            report::fail(&format!("the window failed: {error}"));
            report::end(1)
        };
        if let Err(error) = std::thread::Builder::new().stack_size(0x4_0000).spawn(body) {
            report::fail(&format!("the window failed: {error}"));
            report::end(1);
        }
    });
}

/// Shows whatever the game has on its screen, until the game or the user ends it.
pub fn run() -> io::Result<std::convert::Infallible> {
    let mut window = Window::open()?;
    let mut shown = None;
    loop {
        clock::wait_for_screen();
        window.read_events()?;
        window.open_chosen()?;
        let has_cursor = state::get().windows().has_cursor();
        window.screen.show_cursor(has_cursor || window.is_in_menu)?;
        let moved = state::get().windows().moved.take();
        if let Some(position) = moved {
            window.move_pointer(position)?;
        }
        let picture = state::get().display().picture();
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
    /// The size of the last picture of the game.
    space: Option<(u32, u32)>,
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
        let mut menu = Menu::new(Texts::of(&menu::language()), program.is_game());
        menu.disc = program.disc.as_deref().map(open::name);
        menu.disc_in_registry = crate::api::advapi32::disc_in_registry();
        let (screen, (width, height)) = open_screen(is_full, menu.height())?;
        let mut window = Self {
            screen,
            width,
            height,
            shortcuts: Shortcuts::default(),
            choice: None,
            disc: None,
            menu,
            top: 0,
            is_full,
            game_buttons: Vec::new(),
            is_in_menu: false,
            must_repeat: true,
            is_outside: false,
            space: None,
        };
        window.show_bar()?;
        Ok(window)
    }

    fn set_title(&mut self, more: &str) -> io::Result<()> {
        self.screen.set_title(&title(more))
    }

    /// Does what a shortcut asks. Returns whether the key was part of one, which the game must not see.
    fn use_shortcut(&mut self, key: &input::Key, is_down: bool, modifiers: Modifiers) -> io::Result<bool> {
        const ESCAPE: u8 = 0x1B;
        let Owner::Ours(action) = self.shortcuts.take(key, is_down, modifiers) else {
            let closes = is_down && key.code == ESCAPE && self.close_menu()?;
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

    /// Where the game sees the mouse when it is at a position of the window. Outside, the nearest edge: many games move
    /// the map when the mouse is there, and in a window it leaves too fast to be seen on it.
    fn pointer(&self, x: i32, y: i32) -> Option<Input> {
        let (x, y) = view::picture_position(self.area(), self.space?, x, y - self.top.cast_signed());
        Some(Input::Pointer { x, y })
    }

    /// What the user did, if it is for the game and not for `wintux`.
    fn input(&mut self, event: Event) -> io::Result<Option<Input>> {
        Ok(match event {
            Event::Key { position, written, is_down, modifiers, has_num_lock } => {
                match input::key_at(position, written, has_num_lock) {
                    Some(key) if !self.use_shortcut(&key, is_down, modifiers)? => Some(Input::Key { key, is_down }),
                    _ => None,
                }
            }
            Event::Button { button, is_down, x, y } => {
                (!self.click_menu(button, is_down, x, y)?).then_some(Input::Button { button, is_down })
            }
            Event::Pointer { x, y } => {
                self.is_outside = false;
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
            if let Some(input) = self.input(event)? {
                state::get().windows().receive(input, clock::milliseconds());
            }
            match event {
                Event::Left => self.leave()?,
                Event::Size { width, height } => {
                    (self.width, self.height) = (width, height);
                    self.screen.resize(width, height)?;
                    self.draw_menu()?;
                    self.must_repeat = true;
                }
                Event::Full(is_full) if self.is_full != is_full => {
                    self.is_full = is_full;
                    self.show_bar()?;
                }
                Event::DrawAgain => {
                    self.draw_menu()?;
                    self.must_repeat = true;
                }
                Event::Close => report::end(0),
                _ => {}
            }
        }
        Ok(())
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

    fn show(&mut self, picture: &Picture) -> io::Result<bool> {
        self.space = Some((picture.width, picture.height));
        let (across, down) = self.area();
        let (x, y, width, height) = view::place(across, down);
        self.screen.show(picture, Place { x, y: y + self.top, width, height })
    }
}
