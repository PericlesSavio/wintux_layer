//! The window in an X server, by its socket.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use wintux_core::bytes::{u16_at, u32_at};
use wintux_core::input::{Button, Modifiers, Written};
use wintux_core::menu::Place;
use wintux_core::pixels::Picture;
use wintux_core::text;
use wintux_core::view;
use wintux_core::x11::{self, KEY_PRESS, KEY_RELEASE, Server, pair, request};

use super::{Event, FIRST_SIZE, POPUPS, Part, Screen, failure};

pub(super) struct X11 {
    server: Server,
    stream: UnixStream,
    /// The start of an event that did not arrive whole.
    received: Vec<u8>,
    render: u8,
    format: u32,
    /// The message that a window manager sends when the user closes the window.
    close: u32,
    /// The numbers of the state of a window and of the full screen, which is one of them.
    full_screen: (u32, u32),
    /// What each key writes, from the first one.
    characters: Vec<Written>,
    /// Whether the mouse can be seen.
    has_cursor: bool,
    /// The size of the picture that the server has space for.
    space: Option<(u32, u32)>,
}

// Our objects, counted from the first number that the server gave us.
const WINDOW: u32 = 1;
const CONTEXT: u32 = 2;
const PIXELS: u32 = 3;
const SOURCE: u32 = 4;
const TARGET: u32 = 5;
const NO_CURSOR: u32 = 6;
const DOT: u32 = 7;
const DOT_CONTEXT: u32 = 8;
const BAR: u32 = 9;
/// The first one.
const POPUP: u32 = 10;

const CREATE_WINDOW: u8 = 1;
const CHANGE_WINDOW: u8 = 2;
const MAP_WINDOW: u8 = 8;
const UNMAP_WINDOW: u8 = 10;
const CONFIGURE_WINDOW: u8 = 12;
const INTERN_ATOM: u8 = 16;
const CHANGE_PROPERTY: u8 = 18;
const SEND_EVENT: u8 = 25;
const WARP_POINTER: u8 = 41;
const CREATE_PIXMAP: u8 = 53;
const FREE_PIXMAP: u8 = 54;
const CREATE_CONTEXT: u8 = 55;
const CLEAR_AREA: u8 = 61;
const FILL_RECTANGLE: u8 = 70;
const CREATE_CURSOR: u8 = 93;
const QUERY_EXTENSION: u8 = 98;
const KEYBOARD: u8 = 101;

const RENDER_FORMATS: u8 = 1;
const RENDER_CREATE_PICTURE: u8 = 4;
const RENDER_FREE_PICTURE: u8 = 7;
const RENDER_COMPOSITE: u8 = 8;
const RENDER_TRANSFORM: u8 = 28;
const RENDER_FILTER: u8 = 30;

/// The number of the first key in the X server.
const FIRST_KEY: u8 = 8;

const ATOM: u32 = 4;
const STRING: u32 = 31;
const WM_NAME: u32 = 39;

fn short(_: wintux_core::bytes::OutOfBounds) -> io::Error {
    failure("the X server sent a message that is too short")
}

impl X11 {
    /// Opens the window, with a menu of this height. Returns its size too, which the window manager changes when it is
    /// in the full screen.
    pub(super) fn open(title: &str, is_full: bool, menu: u32) -> io::Result<(Self, (u32, u32))> {
        let (stream, server) = connect()?;
        let times = view::most_times(server.screen);
        let size = (FIRST_SIZE.0 * times, FIRST_SIZE.1 * times + menu);
        let mut window = Self {
            server,
            stream,
            received: Vec::new(),
            render: 0,
            format: 0,
            close: 0,
            full_screen: (0, 0),
            characters: Vec::new(),
            has_cursor: true,
            space: None,
        };
        window.prepare_render()?;
        window.create(title, is_full, size, menu)?;
        window.stream.set_nonblocking(false)?;
        // Long enough to be accepted and too short to be noticed.
        window.stream.set_read_timeout(Some(Duration::from_micros(100)))?;
        Ok((window, size))
    }

    fn id(&self, object: u32) -> u32 {
        self.server.first_id + object
    }

    fn send(&mut self, message: &[u8]) -> io::Result<()> {
        self.stream.write_all(message)
    }

    /// Sends a question and waits for its answer. Only used before the window exists, when there are no events.
    fn ask(&mut self, message: &[u8]) -> io::Result<Vec<u8>> {
        const ANSWER: u8 = 1;
        self.send(message)?;
        let mut answer = vec![0; 32];
        self.stream.read_exact(&mut answer)?;
        if answer[0] != ANSWER {
            return Err(failure(format!("the X server refused the request {}", message[0])));
        }
        let more = u32_at(&answer, 4).map_err(short)?;
        answer.extend(read_more(&mut self.stream, more)?);
        Ok(answer)
    }

    /// The server enlarges the pictures, with the video card when there is one.
    fn prepare_render(&mut self) -> io::Result<()> {
        const NAME: &[u8] = b"RENDER";
        if self.server.depth != 24 {
            return Err(failure(format!("the screen has {} bits of color, and only 24 work", self.server.depth)));
        }
        let mut message = request(QUERY_EXTENSION, 0, &[pair(6, 0)]);
        message.extend(NAME);
        let answer = self.ask(&x11::finish(message))?;
        if answer[8] == 0 {
            return Err(failure("the X server does not have the RENDER extension"));
        }
        self.render = answer[9];
        let answer = self.ask(&request(self.render, RENDER_FORMATS, &[]))?;
        self.format =
            x11::find_format(&answer).ok_or_else(|| failure("the X server has no format for our pictures"))?;
        Ok(())
    }

    fn atom(&mut self, name: &str) -> io::Result<u32> {
        let mut message = request(INTERN_ATOM, 0, &[u32::try_from(name.len()).unwrap_or(0)]);
        message.extend(name.as_bytes());
        let answer = self.ask(&x11::finish(message))?;
        u32_at(&answer, 8).map_err(short)
    }

    fn create(&mut self, title: &str, is_full: bool, size: (u32, u32), menu: u32) -> io::Result<()> {
        const BACKGROUND_AND_EVENTS: u32 = 0x0802;
        const BLACK: u32 = 0;
        /// The keyboard, the mouse and when it leaves, when to draw again, a new size and going to another window.
        const EVENTS: u32 = 0x22_806F;
        const DRAW_AGAIN: u32 = 0x8000;
        const INPUT_OUTPUT: u32 = 1;
        let (window, root) = (self.id(WINDOW), self.server.root);
        let bar = self.id(BAR);
        let popups: Vec<u32> = (POPUP..).take(POPUPS).map(|popup| self.id(popup)).collect();
        let mut make = |window, parent, size, events| {
            let kind = pair(0, INPUT_OUTPUT);
            let same_as_parent = 0;
            let words = [window, parent, pair(0, 0), size, kind, same_as_parent, BACKGROUND_AND_EVENTS, BLACK, events];
            self.send(&request(CREATE_WINDOW, 0, &words))
        };
        make(window, root, pair(size.0, size.1), EVENTS)?;
        // The menus have windows inside of the one of the game, which never draws over them.
        make(bar, window, pair(size.0, menu), DRAW_AGAIN)?;
        popups.into_iter().try_for_each(|popup| make(popup, window, pair(1, 1), DRAW_AGAIN))?;
        self.send(&request(CREATE_CONTEXT, 0, &[self.id(CONTEXT), window, 0]))?;
        let picture = [self.id(TARGET), window, self.format, 0];
        self.send(&request(self.render, RENDER_CREATE_PICTURE, &picture))?;

        self.set_title(title)?;
        self.close = self.atom("WM_DELETE_WINDOW")?;
        self.full_screen = (self.atom("_NET_WM_STATE")?, self.atom("_NET_WM_STATE_FULLSCREEN")?);
        let protocols = self.atom("WM_PROTOCOLS")?;
        let state = is_full.then_some(self.full_screen);
        for (name, value) in std::iter::once((protocols, self.close)).chain(state) {
            self.send(&request(CHANGE_PROPERTY, 0, &[window, name, ATOM, 32, 1, value]))?;
        }
        // With them, the desktop finds the sound of the window and lets the user mute it there.
        const CARDINAL: u32 = 6;
        const WM_CLIENT_MACHINE: u32 = 36;
        let process = self.atom("_NET_WM_PID")?;
        self.send(&request(CHANGE_PROPERTY, 0, &[window, process, CARDINAL, 32, 1, std::process::id()]))?;
        let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        let host = host.trim_end().as_bytes();
        let size = u32::try_from(host.len()).unwrap_or(0);
        let mut message = request(CHANGE_PROPERTY, 0, &[window, WM_CLIENT_MACHINE, STRING, 8, size]);
        message.extend(host);
        self.send(&x11::finish(message))?;
        self.prepare_input()?;
        self.send(&request(MAP_WINDOW, 0, &[window]))
    }

    /// Asks what the keys write, and makes the cursor of the games that hide it: a dot where nothing is drawn.
    fn prepare_input(&mut self) -> io::Result<()> {
        const ALL_KEYS: u32 = 248;
        let answer = self.ask(&request(KEYBOARD, 0, &[u32::from(FIRST_KEY) | ALL_KEYS << 8]))?;
        self.characters = x11::characters(&answer);
        let (dot, context) = (self.id(DOT), self.id(DOT_CONTEXT));
        self.send(&request(CREATE_PIXMAP, 1, &[dot, self.id(WINDOW), pair(1, 1)]))?;
        self.send(&request(CREATE_CONTEXT, 0, &[context, dot, 0]))?;
        self.send(&request(FILL_RECTANGLE, 0, &[dot, context, pair(0, 0), pair(1, 1)]))?;
        self.send(&request(CREATE_CURSOR, 0, &[self.id(NO_CURSOR), dot, dot, 0, 0, 0, 0]))
    }

    /// What an event says, if it is of interest.
    fn read(&self, event: &[u8; 32]) -> io::Result<Option<Event>> {
        const ERROR: u8 = 0;
        const BUTTON_PRESS: u8 = 4;
        const BUTTON_RELEASE: u8 = 5;
        /// How far each step of the wheel goes.
        const WHEEL: i32 = 60;
        const MOTION: u8 = 6;
        const MOUSE_LEFT: u8 = 8;
        const ARRIVED: u8 = 9;
        const LEFT: u8 = 10;
        const EXPOSE: u8 = 12;
        const NEW_SIZE: u8 = 22;
        const FROM_ANOTHER_PROGRAM: u8 = 33;
        /// The mouse only went to a window inside of this one.
        const TO_INSIDE: u8 = 2;
        const SHIFT: u16 = 0x01;
        const CAPS_LOCK: u16 = 0x02;
        const CONTROL: u16 = 0x04;
        const ALT: u16 = 0x08;
        const NUM_LOCK: u16 = 0x10;
        let at = |offset| u16_at(event, offset).map(|value| i32::from(value.cast_signed())).map_err(short);
        let is_down = matches!(event[0], KEY_PRESS | BUTTON_PRESS);
        Ok(match event[0] {
            ERROR => return Err(failure(format!("the X server refused a request: {:?}", &event[..12]))),
            KEY_PRESS | KEY_RELEASE => {
                let state = u16_at(event, 28).map_err(short)?;
                let modifiers = Modifiers { control: state & CONTROL != 0, alt: state & ALT != 0 };
                event[1].checked_sub(FIRST_KEY).map(|position| Event::Key {
                    position,
                    written: self.characters.get(usize::from(position)).copied().unwrap_or_default(),
                    is_down,
                    modifiers,
                    has_num_lock: state & NUM_LOCK != 0,
                    has_shift: state & SHIFT != 0,
                    has_caps_lock: state & CAPS_LOCK != 0,
                })
            }
            BUTTON_PRESS | BUTTON_RELEASE => {
                let button = match event[1] {
                    1 => Button::Left,
                    2 => Button::Middle,
                    3 => Button::Right,
                    // The wheel, up and down.
                    4 | 5 if is_down => {
                        return Ok(Some(Event::Wheel(if event[1] == 4 { -WHEEL } else { WHEEL })));
                    }
                    _ => return Ok(None),
                };
                Some(Event::Button { button, is_down, x: at(24)?, y: at(26)? })
            }
            MOTION => Some(Event::Pointer { x: at(24)?, y: at(26)? }),
            MOUSE_LEFT if event[1] != TO_INSIDE => Some(Event::PointerLeft { x: at(24)?, y: at(26)? }),
            ARRIVED => Some(Event::Arrived),
            LEFT => Some(Event::Left),
            EXPOSE => Some(Event::DrawAgain),
            // Only of the window itself: the others do not tell theirs.
            NEW_SIZE => {
                let size = |at| u16_at(event, at).map(u32::from).map_err(short);
                Some(Event::Size { width: size(20)?, height: size(22)? })
            }
            FROM_ANOTHER_PROGRAM if u32_at(event, 12) == Ok(self.close) => Some(Event::Close),
            _ => None,
        })
    }

    /// Makes a place in the server for pictures of this size.
    fn make_space(&mut self, picture: &Picture) -> io::Result<()> {
        const REPEAT: u32 = 1;
        /// What is outside the picture has the color of its edge, or the edges would be darker.
        const REPEAT_EDGE: u32 = 2;
        const FILTER: &[u8] = b"bilinear";
        let size = (picture.width, picture.height);
        let (pixels, source) = (self.id(PIXELS), self.id(SOURCE));
        if self.space == Some(size) {
            return Ok(());
        }
        if self.space.is_some() {
            self.send(&request(self.render, RENDER_FREE_PICTURE, &[source]))?;
            self.send(&request(FREE_PIXMAP, 0, &[pixels]))?;
        }
        self.send(&request(CREATE_PIXMAP, 24, &[pixels, self.id(WINDOW), pair(size.0, size.1)]))?;
        let words = [source, pixels, self.format, REPEAT, REPEAT_EDGE];
        self.send(&request(self.render, RENDER_CREATE_PICTURE, &words))?;
        let mut message = request(self.render, RENDER_FILTER, &[source, 8]);
        message.extend(FILTER);
        self.send(&x11::finish(message))?;
        self.space = Some(size);
        Ok(())
    }
}

impl Screen for X11 {
    fn set_title(&mut self, title: &str) -> io::Result<()> {
        let (title, _) = text::encode_known(title);
        let size = u32::try_from(title.len()).unwrap_or(0);
        let mut message = request(CHANGE_PROPERTY, 0, &[self.id(WINDOW), WM_NAME, STRING, 8, size]);
        message.extend(title);
        self.send(&x11::finish(message))
    }

    /// Asks the window manager.
    fn set_full(&mut self, is_full: bool) -> io::Result<()> {
        const MESSAGE: u32 = 33;
        const WORDS_OF_32_BITS: u32 = 32;
        /// Who listens to what is said to the whole screen.
        const TO_MANAGERS: u32 = 0x18_0000;
        const FROM_A_PROGRAM: u32 = 1;
        let (state, full_screen) = self.full_screen;
        let kind = MESSAGE | WORDS_OF_32_BITS << 8;
        let (window, is_full) = (self.id(WINDOW), u32::from(is_full));
        let words = [self.server.root, TO_MANAGERS, kind, window, state, is_full, full_screen, 0, FROM_A_PROGRAM, 0];
        self.send(&request(SEND_EVENT, 0, &words))
    }

    fn show_cursor(&mut self, is_visible: bool) -> io::Result<()> {
        const CURSOR: u32 = 0x4000;
        const USUAL: u32 = 0;
        if self.has_cursor == is_visible {
            return Ok(());
        }
        self.has_cursor = is_visible;
        let cursor = if is_visible { USUAL } else { self.id(NO_CURSOR) };
        self.send(&request(CHANGE_WINDOW, 0, &[self.id(WINDOW), CURSOR, cursor]))
    }

    fn move_pointer(&mut self, x: u32, y: u32) -> io::Result<()> {
        let from_anywhere = 0;
        let words = [from_anywhere, self.id(WINDOW), 0, 0, pair(x, y)];
        self.send(&request(WARP_POINTER, 0, &words))
    }

    fn resize(&mut self, _: u32, _: u32) -> io::Result<()> {
        self.send(&request(CLEAR_AREA, 0, &[self.id(WINDOW), 0, 0]))
    }

    fn show(&mut self, picture: &Picture, place: Place) -> io::Result<bool> {
        const REPLACE: u32 = 1;
        self.make_space(picture)?;
        for message in x11::put_picture(picture, self.id(PIXELS), self.id(CONTEXT), self.server.max_request) {
            self.stream.write_all(&message)?;
        }
        // How much of the picture each pixel of the window covers, with 16 bits after the point.
        let scale = |from: u32, to: u32| (from << 16) / to;
        let (across, down) = (scale(picture.width, place.width), scale(picture.height, place.height));
        let transform = [self.id(SOURCE), across, 0, 0, 0, down, 0, 0, 0, 1 << 16];
        self.send(&request(self.render, RENDER_TRANSFORM, &transform))?;
        let no_mask = 0;
        let (source, target) = (self.id(SOURCE), self.id(TARGET));
        let (corner, size) = (pair(place.x, place.y), pair(place.width, place.height));
        let words = [REPLACE, source, no_mask, target, 0, 0, corner, size];
        self.send(&request(self.render, RENDER_COMPOSITE, &words))?;
        Ok(true)
    }

    fn show_part(&mut self, part: Part, shown: Option<(Place, &Picture)>) -> io::Result<()> {
        const PLACE_AND_SIZE: u32 = 0x0F;
        let window = self.id(match part {
            Part::Bar => BAR,
            Part::Popup(number) => (POPUP..).nth(number).unwrap_or(POPUP),
        });
        let Some((place, picture)) = shown else {
            return self.send(&request(UNMAP_WINDOW, 0, &[window]));
        };
        let words = [window, PLACE_AND_SIZE, place.x, place.y, place.width, place.height];
        self.send(&request(CONFIGURE_WINDOW, 0, &words))?;
        self.send(&request(MAP_WINDOW, 0, &[window]))?;
        for message in x11::put_picture(picture, window, self.id(CONTEXT), self.server.max_request) {
            self.stream.write_all(&message)?;
        }
        Ok(())
    }

    fn events(&mut self) -> io::Result<Vec<Event>> {
        const SIZE: usize = 32;
        let mut buffer = [0; 4096];
        match self.stream.read(&mut buffer) {
            Ok(0) => return Err(failure("the X server closed the connection")),
            Ok(size) => self.received.extend(&buffer[..size]),
            Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
            Err(error) => return Err(error),
        }
        let whole = self.received.len() / SIZE * SIZE;
        let mut events: Vec<[u8; SIZE]> = self.received.drain(..whole).as_slice().as_chunks().0.to_vec();
        // The highest bit only says that another program sent it.
        events.iter_mut().for_each(|event| event[0] &= 0x7F);
        let events = x11::without_repeated_releases(&events);
        events.iter().filter_map(|event| self.read(event).transpose()).collect()
    }
}

fn connect() -> io::Result<(UnixStream, Server)> {
    const ACCEPTED: u8 = 1;
    let display = std::env::var("DISPLAY").map_err(|_| failure("there is no screen (DISPLAY is not set)"))?;
    let number =
        display.strip_prefix(':').ok_or_else(|| failure(format!("'{display}' is not a screen of this computer")))?;
    let number = number.split('.').next().unwrap_or(number);
    let mut stream = UnixStream::connect(format!("/tmp/.X11-unix/X{number}"))?;
    let password = read_password(number);
    stream.write_all(&x11::hello(password.as_deref()))?;
    let mut start = [0; 8];
    stream.read_exact(&mut start)?;
    let answer = read_more(&mut stream, u16_at(&start, 6).map_err(short)?.into())?;
    if start[0] != ACCEPTED {
        let reason = String::from_utf8_lossy(&answer);
        return Err(failure(format!("the X server refused us: {}", reason.trim_end_matches('\0'))));
    }
    let server = Server::read(&answer).map_err(short)?;
    Ok((stream, server))
}

fn read_password(display: &str) -> Option<Vec<u8>> {
    let home = || std::env::home_dir().map(|home| home.join(".Xauthority"));
    let file = std::env::var_os("XAUTHORITY").map(Into::into).or_else(home)?;
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    x11::find_password(&std::fs::read(file).ok()?, display, host.trim_end())
}

fn read_more(stream: &mut UnixStream, words: u32) -> io::Result<Vec<u8>> {
    let mut data = vec![0; words as usize * 4];
    stream.read_exact(&mut data)?;
    Ok(data)
}
