//! The window in a Wayland compositor, by its socket.
//!
//! The window is black and has surfaces over it: the picture of the game, the bar of the menu and the open menus.
//! The compositor enlarges the picture, with the video card when there is one.

use std::collections::VecDeque;
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use wintux_core::bytes::OutOfBounds;
use wintux_core::input::{Button, Modifiers, Written};
use wintux_core::menu::Place;
use wintux_core::pixels::Picture;
use wintux_core::view;
use wintux_core::wayland::{self, Request};

use super::{Event, FIRST_SIZE, POPUPS, Part, Screen, failure};
use crate::linux;

const NOTHING: u32 = 0;
const DISPLAY: u32 = 1;

// The numbers of the requests, by the kind of object, from the XML files of Wayland.
const DISPLAY_SYNC: u16 = 0;
const DISPLAY_REGISTRY: u16 = 1;
const REGISTRY_BIND: u16 = 0;
const COMPOSITOR_SURFACE: u16 = 0;
const COMPOSITOR_REGION: u16 = 1;
const SHM_POOL: u16 = 0;
const POOL_BUFFER: u16 = 0;
const POOL_DESTROY: u16 = 1;
const BUFFER_DESTROY: u16 = 0;
const SURFACE_ATTACH: u16 = 1;
const SURFACE_INPUT: u16 = 5;
const SURFACE_COMMIT: u16 = 6;
const SURFACE_DAMAGE: u16 = 9;
const SUBCOMPOSITOR_SUBSURFACE: u16 = 1;
const SUBSURFACE_POSITION: u16 = 1;
const SUBSURFACE_ALONE: u16 = 5;
const SEAT_POINTER: u16 = 0;
const SEAT_KEYBOARD: u16 = 1;
const POINTER_CURSOR: u16 = 0;
const SHELL_SURFACE: u16 = 2;
const SHELL_PONG: u16 = 3;
const SHELL_TOPLEVEL: u16 = 1;
const SHELL_GEOMETRY: u16 = 3;
const SHELL_ACCEPT: u16 = 4;
const TOPLEVEL_TITLE: u16 = 2;
const TOPLEVEL_NAME: u16 = 3;
const TOPLEVEL_LEAST: u16 = 8;
const TOPLEVEL_FULL: u16 = 11;
const TOPLEVEL_NOT_FULL: u16 = 12;
const VIEWPORTER_VIEWPORT: u16 = 1;
const VIEWPORT_SIZE: u16 = 2;
const DECORATION_OF: u16 = 1;
const DECORATION_MODE: u16 = 1;
const SHAPES_OF: u16 = 1;
const SHAPE_SET: u16 = 1;
const WARP: u16 = 1;

/// What the compositor offers and we use.
#[derive(Default)]
struct Globals {
    compositor: u32,
    subcompositor: u32,
    memory: u32,
    seat: u32,
    shell: u32,
    viewporter: u32,
    decorations: u32,
    shapes: u32,
    warp: u32,
}

impl Globals {
    /// The name of each one and the version that has what we need.
    fn list(&mut self) -> [(&'static str, u32, &mut u32); 9] {
        [
            ("wl_compositor", 4, &mut self.compositor),
            ("wl_subcompositor", 1, &mut self.subcompositor),
            ("wl_shm", 1, &mut self.memory),
            // The next one groups the events of the mouse, which changes nothing for us.
            ("wl_seat", 4, &mut self.seat),
            ("xdg_wm_base", 1, &mut self.shell),
            ("wp_viewporter", 1, &mut self.viewporter),
            ("zxdg_decoration_manager_v1", 1, &mut self.decorations),
            ("wp_cursor_shape_manager_v1", 1, &mut self.shapes),
            ("wp_pointer_warp_v1", 1, &mut self.warp),
        ]
    }
}

/// A picture over the window.
#[derive(Default)]
struct Layer {
    surface: u32,
    subsurface: u32,
    viewport: u32,
    place: Option<Place>,
}

/// Memory that we share with the compositor, for some pictures of one size.
struct Memory {
    file: File,
    size: (u32, u32),
    /// The object of each picture, and whether the compositor is still using it.
    buffers: Vec<(u32, bool)>,
}

#[derive(Default)]
struct Keyboard {
    object: u32,
    characters: Vec<Written>,
    modifiers: u32,
    /// How long until a key repeats, and then between each time. Nothing when keys do not repeat.
    repetition: Option<(Duration, Duration)>,
    /// The key that is down, and when it repeats.
    repeating: Option<(u8, Instant)>,
}

#[derive(Default)]
struct Pointer {
    object: u32,
    shape: u32,
    /// The number of the event that brought the mouse to the window.
    entered: u32,
    x: i32,
    y: i32,
}

struct Monitor {
    object: u32,
    pixels: (u32, u32),
    /// How many pixels each unit of the compositor has. When it is not whole, the next one.
    scale: u32,
}

impl Monitor {
    /// The first version that tells the scale.
    const VERSION: u32 = 2;

    fn read(&mut self, code: u16, mut event: wayland::Event) -> Result<(), OutOfBounds> {
        const MODE: u16 = 1;
        const SCALE: u16 = 3;
        const IN_USE: u32 = 1;
        match code {
            MODE => {
                let (flags, width, height) = (event.number()?, event.number()?, event.number()?);
                if flags & IN_USE != 0 {
                    self.pixels = (width, height);
                }
            }
            SCALE => self.scale = event.number()?.max(1),
            _ => {}
        }
        Ok(())
    }

    fn size(&self) -> (u32, u32) {
        (self.pixels.0 / self.scale, self.pixels.1 / self.scale)
    }
}

/// What the compositor wants, until it says that this is all.
#[derive(Default)]
struct Wanted {
    size: (u32, u32),
    is_full: bool,
    is_ready: bool,
}

pub(super) struct Wayland {
    stream: UnixStream,
    received: Vec<u8>,
    files: VecDeque<OwnedFd>,
    last_id: u32,
    globals: Globals,
    registry: u32,
    surface: u32,
    viewport: u32,
    shell_surface: u32,
    toplevel: u32,
    game: Layer,
    bar: Layer,
    popups: [Layer; POPUPS],
    memory: Option<Memory>,
    keyboard: Keyboard,
    pointer: Pointer,
    has_cursor: bool,
    wanted: Wanted,
    monitors: Vec<Monitor>,
    /// The size outside of the full screen.
    windowed: (u32, u32),
    /// An answer for which we wait.
    waiting: u32,
    events: Vec<Event>,
}

fn short(_: OutOfBounds) -> io::Error {
    failure("the Wayland compositor sent a message that is too short")
}

impl Wayland {
    /// Opens the window, with a menu of this height. Returns its size too.
    pub(super) fn open(title: &str, is_full: bool, menu: u32) -> io::Result<(Self, (u32, u32))> {
        let mut window = Self {
            stream: connect()?,
            received: Vec::new(),
            files: VecDeque::new(),
            last_id: DISPLAY,
            globals: Globals::default(),
            registry: 0,
            surface: 0,
            viewport: 0,
            shell_surface: 0,
            toplevel: 0,
            game: Layer::default(),
            bar: Layer::default(),
            popups: Default::default(),
            memory: None,
            keyboard: Keyboard::default(),
            pointer: Pointer::default(),
            has_cursor: true,
            wanted: Wanted::default(),
            monitors: Vec::new(),
            windowed: (0, 0),
            waiting: 0,
            events: Vec::new(),
        };
        window.registry = window.new_id();
        window.send(Request::new(DISPLAY, DISPLAY_REGISTRY).number(window.registry))?;
        window.wait_for_answers()?;
        if let Some((name, ..)) = window.globals.list().into_iter().find(|(.., object)| **object == 0) {
            return Err(failure(format!("this Wayland compositor does not have '{name}', which games need")));
        }
        window.create(title, is_full)?;
        // The size of the window is only known now, but not when the compositor left it to us.
        while !window.wanted.is_ready {
            window.receive()?;
        }
        // The compositor chooses the monitor, so the window must fit in all of them.
        let times = window.monitors.iter().map(|monitor| view::most_times(monitor.size())).min().unwrap_or(1);
        window.windowed = (FIRST_SIZE.0 * times, FIRST_SIZE.1 * times + menu);
        window.accept();
        // The first event has the size, which is also returned.
        let size = window.events.iter().find_map(|event| match event {
            Event::Size { width, height } => Some((*width, *height)),
            _ => None,
        });
        let size = size.unwrap_or(window.windowed);
        window.show_background()?;
        window.resize(size.0, size.1)?;
        // Long enough to be accepted and too short to be noticed.
        window.stream.set_read_timeout(Some(Duration::from_micros(100)))?;
        Ok((window, size))
    }

    /// Objects are numbered in order, without holes.
    fn new_id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id
    }

    fn send(&mut self, request: Request) -> io::Result<()> {
        io::Write::write_all(&mut self.stream, &request.finish())
    }

    /// Asks an object for another one, which is the first thing in the request.
    fn make(&mut self, from: u32, code: u16, more: &[u32]) -> io::Result<u32> {
        let id = self.new_id();
        self.send(more.iter().fold(Request::new(from, code).number(id), |request, &word| request.number(word)))?;
        Ok(id)
    }

    /// Waits until the compositor has answered everything that was asked before.
    fn wait_for_answers(&mut self) -> io::Result<()> {
        self.waiting = self.make(DISPLAY, DISPLAY_SYNC, &[])?;
        while self.waiting != 0 {
            self.receive()?;
        }
        Ok(())
    }

    fn create(&mut self, title: &str, is_full: bool) -> io::Result<()> {
        const BY_THE_COMPOSITOR: u32 = 2;
        self.surface = self.make(self.globals.compositor, COMPOSITOR_SURFACE, &[])?;
        self.viewport = self.make(self.globals.viewporter, VIEWPORTER_VIEWPORT, &[self.surface])?;
        self.shell_surface = self.make(self.globals.shell, SHELL_SURFACE, &[self.surface])?;
        self.toplevel = self.make(self.shell_surface, SHELL_TOPLEVEL, &[])?;
        let decoration = self.make(self.globals.decorations, DECORATION_OF, &[self.toplevel])?;
        self.send(Request::new(decoration, DECORATION_MODE).number(BY_THE_COMPOSITOR))?;
        self.set_title(title)?;
        self.send(Request::new(self.toplevel, TOPLEVEL_NAME).text("wintux"))?;
        let (width, height) = FIRST_SIZE;
        self.send(Request::new(self.toplevel, TOPLEVEL_LEAST).number(width / 2).number(height / 2))?;
        if is_full {
            self.set_full(true)?;
        }
        // The mouse is always in the window itself, and never in what is over it.
        let no_region = self.make(self.globals.compositor, COMPOSITOR_REGION, &[])?;
        self.game = self.new_layer(no_region)?;
        self.bar = self.new_layer(no_region)?;
        for number in 0..POPUPS {
            self.popups[number] = self.new_layer(no_region)?;
        }
        self.commit(self.surface)
    }

    fn new_layer(&mut self, no_region: u32) -> io::Result<Layer> {
        let surface = self.make(self.globals.compositor, COMPOSITOR_SURFACE, &[])?;
        self.send(Request::new(surface, SURFACE_INPUT).number(no_region))?;
        let viewport = self.make(self.globals.viewporter, VIEWPORTER_VIEWPORT, &[surface])?;
        let subsurface = self.make(self.globals.subcompositor, SUBCOMPOSITOR_SUBSURFACE, &[surface, self.surface])?;
        self.send(Request::new(subsurface, SUBSURFACE_ALONE))?;
        Ok(Layer { surface, subsurface, viewport, place: None })
    }

    fn commit(&mut self, surface: u32) -> io::Result<()> {
        self.send(Request::new(surface, SURFACE_COMMIT))
    }

    /// Everything that is not the game is black: one pixel, stretched.
    fn show_background(&mut self) -> io::Result<()> {
        let black = Picture { width: 1, height: 1, colors: vec![0] };
        let memory = self.share(&black, 1)?;
        self.attach(self.surface, memory.buffers[0].0, (1, 1))
    }

    fn attach(&mut self, surface: u32, buffer: u32, (width, height): (u32, u32)) -> io::Result<()> {
        self.send(Request::new(surface, SURFACE_ATTACH).number(buffer).number(0).number(0))?;
        self.send(Request::new(surface, SURFACE_DAMAGE).number(0).number(0).number(width).number(height))
    }

    /// Makes memory for some pictures with the size of this one, which is the first of them.
    fn share(&mut self, picture: &Picture, count: u32) -> io::Result<Memory> {
        /// Colors as `0x00RRGGBB`.
        const FORMAT: u32 = 1;
        let row = picture.width * 4;
        let size = row * picture.height;
        let file = nameless_file()?;
        file.set_len(u64::from(size) * u64::from(count))?;
        let pool = self.new_id();
        let message = Request::new(self.globals.memory, SHM_POOL).number(pool).number(size * count).finish();
        let sent = linux::send_with_file(&self.stream, &message, &file)?;
        io::Write::write_all(&mut self.stream, &message[sent..])?;
        let mut memory = Memory { file, size: (picture.width, picture.height), buffers: Vec::new() };
        for index in 0..count {
            let words = [index * size, picture.width, picture.height, row, FORMAT];
            memory.buffers.push((self.make(pool, POOL_BUFFER, &words)?, false));
        }
        self.send(Request::new(pool, POOL_DESTROY))?;
        memory.write(0, picture)?;
        Ok(memory)
    }

    fn forget(&mut self, memory: &Memory) -> io::Result<()> {
        memory.buffers.iter().try_for_each(|buffer| self.send(Request::new(buffer.0, BUFFER_DESTROY)))
    }

    /// Puts a picture that is already shared at its place.
    fn show_layer(&mut self, layer: &mut Layer, buffer: u32, size: (u32, u32), place: Place) -> io::Result<()> {
        self.attach(layer.surface, buffer, size)?;
        self.send(Request::new(layer.viewport, VIEWPORT_SIZE).number(place.width).number(place.height))?;
        self.commit(layer.surface)?;
        if layer.place.replace(place) != Some(place) {
            self.send(Request::new(layer.subsurface, SUBSURFACE_POSITION).number(place.x).number(place.y))?;
            // Positions belong to the window.
            self.commit(self.surface)?;
        }
        Ok(())
    }

    /// Reads what arrived, if anything did before the time of the socket ended.
    fn receive(&mut self) -> io::Result<()> {
        let mut buffer = [0; 4096];
        match linux::receive_with_files(&self.stream, &mut buffer, &mut self.files) {
            Ok(0) => return Err(failure("the Wayland compositor closed the connection")),
            Ok(size) => self.received.extend(&buffer[..size]),
            Err(error) => match error.kind() {
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted => {}
                _ => return Err(error),
            },
        }
        while let Some(event) = wayland::Event::take(&mut self.received).map_err(short)? {
            self.read(event)?;
        }
        Ok(())
    }

    fn read(&mut self, mut event: wayland::Event) -> io::Result<()> {
        const FULL_SCREEN: u32 = 2;
        match (event.object, event.code) {
            (DISPLAY, 0) => {
                let (object, code) = (event.number().map_err(short)?, event.number().map_err(short)?);
                let text = event.text().map_err(short)?;
                return Err(failure(format!("the Wayland compositor refused a request ({object}, {code}): {text}")));
            }
            (object, 0) if object == self.waiting => self.waiting = 0,
            (object, 0) if object == self.registry => self.bind(event).map_err(short)??,
            (object, 0) if object == self.globals.shell => {
                let number = event.number().map_err(short)?;
                self.send(Request::new(object, SHELL_PONG).number(number))?;
            }
            (object, 0) if object == self.globals.seat => {
                let devices = event.number().map_err(short)?;
                self.find_devices(devices)?;
            }
            (object, 0) if object == self.toplevel => {
                self.wanted.size = (event.number().map_err(short)?, event.number().map_err(short)?);
                self.wanted.is_full = event.has_state(FULL_SCREEN).map_err(short)?;
            }
            (object, 1) if object == self.toplevel => self.events.push(Event::Close),
            (object, 0) if object == self.shell_surface => {
                let number = event.number().map_err(short)?;
                self.send(Request::new(object, SHELL_ACCEPT).number(number))?;
                self.wanted.is_ready = true;
            }
            (object, code) if object == self.keyboard.object => self.read_keyboard(code, event).map_err(short)?,
            (object, code) if object == self.pointer.object => {
                if self.read_pointer(code, event).map_err(short)? {
                    self.set_cursor()?;
                }
            }
            (object, code) if self.monitors.iter().any(|monitor| monitor.object == object) => {
                let monitor = self.monitors.iter_mut().find(|monitor| monitor.object == object);
                monitor.map_or(Ok(()), |monitor| monitor.read(code, event)).map_err(short)?;
            }
            (object, 0) => {
                // The compositor does not need this picture any more.
                let buffers = self.memory.iter_mut().flat_map(|memory| &mut memory.buffers);
                buffers.filter(|buffer| buffer.0 == object).for_each(|buffer| buffer.1 = false);
            }
            _ => {}
        }
        Ok(())
    }

    /// Asks for one of the things that the compositor offers, if we use it.
    fn bind(&mut self, mut event: wayland::Event) -> Result<io::Result<()>, OutOfBounds> {
        let (number, name, version) = (event.number()?, event.text()?, event.number()?);
        let id = self.last_id + 1;
        if (name.as_str(), version >= Monitor::VERSION) == ("wl_output", true) {
            self.last_id = id;
            self.monitors.push(Monitor { object: id, pixels: (0, 0), scale: 1 });
            let request = Request::new(self.registry, REGISTRY_BIND).number(number).text(&name);
            return Ok(self.send(request.number(Monitor::VERSION).number(id)));
        }
        let is_it = |global: &(&str, u32, &mut u32)| global.0 == name && global.1 <= version && *global.2 == 0;
        let Some((_, version, object)) = self.globals.list().into_iter().find(is_it) else { return Ok(Ok(())) };
        *object = id;
        self.last_id = id;
        let request = Request::new(self.registry, REGISTRY_BIND).number(number).text(&name);
        Ok(self.send(request.number(version).number(id)))
    }

    /// The keyboard and the mouse may come and go.
    fn find_devices(&mut self, devices: u32) -> io::Result<()> {
        const POINTER: u32 = 1;
        const KEYBOARD: u32 = 2;
        match (devices & POINTER != 0, self.pointer.object) {
            (true, 0) => {
                self.pointer.object = self.make(self.globals.seat, SEAT_POINTER, &[])?;
                self.pointer.shape = self.make(self.globals.shapes, SHAPES_OF, &[self.pointer.object])?;
            }
            (false, _) => self.pointer = Pointer::default(),
            _ => {}
        }
        match (devices & KEYBOARD != 0, self.keyboard.object) {
            (true, 0) => self.keyboard.object = self.make(self.globals.seat, SEAT_KEYBOARD, &[])?,
            (false, _) => self.keyboard = Keyboard::default(),
            _ => {}
        }
        Ok(())
    }

    fn read_keyboard(&mut self, code: u16, mut event: wayland::Event) -> Result<(), OutOfBounds> {
        const DESCRIPTION: u16 = 0;
        const ARRIVED: u16 = 1;
        const LEFT: u16 = 2;
        const KEY: u16 = 3;
        const MODIFIERS: u16 = 4;
        const REPETITION: u16 = 5;
        let keyboard = &mut self.keyboard;
        match code {
            DESCRIPTION => {
                let (_, size) = (event.number()?, event.number()?);
                let mut text = vec![0; size as usize];
                let read = self.files.pop_front().map(|file| File::from(file).read_exact_at(&mut text, 0));
                // Without it, the keys are the ones of an American keyboard, and nothing can be written.
                if let Some(Ok(())) = read {
                    keyboard.characters = wayland::characters(&String::from_utf8_lossy(&text));
                } else {
                    eprintln!("wintux: the description of the keyboard could not be read");
                }
            }
            ARRIVED => self.events.push(Event::Arrived),
            LEFT => {
                keyboard.repeating = None;
                self.events.push(Event::Left);
            }
            KEY => {
                let (_, _, position, is_down) = (event.number()?, event.number()?, event.number()?, event.number()?);
                let Ok(position) = u8::try_from(position) else { return Ok(()) };
                let is_down = is_down != 0;
                if is_down && !is_modifier(position) {
                    keyboard.repeating = keyboard.repetition.map(|(first, _)| (position, Instant::now() + first));
                } else if keyboard.repeating.is_some_and(|(key, _)| key == position) {
                    keyboard.repeating = None;
                }
                self.events.push(keyboard.event(position, is_down));
            }
            MODIFIERS => {
                let (_, down, next, locked) = (event.number()?, event.number()?, event.number()?, event.number()?);
                keyboard.modifiers = down | next | locked;
            }
            REPETITION => {
                let (rate, delay) = (event.number()?, event.number()?);
                let between = 1000_u32.checked_div(rate).map(|time| Duration::from_millis(time.max(1).into()));
                keyboard.repetition = between.map(|between| (Duration::from_millis(delay.into()), between));
            }
            _ => {}
        }
        Ok(())
    }

    /// Returns whether the mouse has just arrived, when it has no shape yet.
    fn read_pointer(&mut self, code: u16, mut event: wayland::Event) -> Result<bool, OutOfBounds> {
        const ENTERED: u16 = 0;
        const LEFT: u16 = 1;
        const MOVED: u16 = 2;
        const BUTTON: u16 = 3;
        const AXIS: u16 = 4;
        /// Most desktops give 15 for each step of the wheel.
        const TIMES: i32 = 4;
        let pointer = &mut self.pointer;
        match code {
            ENTERED | MOVED => {
                let number = event.number()?;
                if code == ENTERED {
                    pointer.entered = number;
                    event.number()?;
                }
                (pointer.x, pointer.y) = (event.fixed()?, event.fixed()?);
                self.events.push(Event::Pointer { x: pointer.x, y: pointer.y });
            }
            LEFT => {
                // It does not say where the mouse went.
                let size = self.windowed_or_full();
                let (x, y) = view::way_out(size, self.pointer.x, self.pointer.y);
                self.events.push(Event::PointerLeft { x, y });
            }
            BUTTON => {
                let (_, _, button, is_down) = (event.number()?, event.number()?, event.number()?, event.number()?);
                // From `input-event-codes.h`.
                let button = match button {
                    0x110 => Button::Left,
                    0x111 => Button::Right,
                    0x112 => Button::Middle,
                    _ => return Ok(false),
                };
                self.events.push(Event::Button { button, is_down: is_down != 0, x: pointer.x, y: pointer.y });
            }
            AXIS => {
                const VERTICAL: u32 = 0;
                let (_, axis, dots) = (event.number()?, event.number()?, event.fixed()?);
                if axis == VERTICAL {
                    self.events.push(Event::Wheel(dots * TIMES));
                }
            }
            _ => {}
        }
        Ok(code == ENTERED)
    }

    /// The size of the window now.
    fn windowed_or_full(&self) -> (u32, u32) {
        if self.wanted.is_full { self.wanted.size } else { self.windowed }
    }

    /// Turns what the compositor wants into events.
    fn accept(&mut self) {
        if !std::mem::take(&mut self.wanted.is_ready) {
            return;
        }
        // Without a size, the choice is ours.
        if self.wanted.size.0 == 0 || self.wanted.size.1 == 0 {
            self.wanted.size = self.windowed;
        }
        let ((width, height), is_full) = (self.wanted.size, self.wanted.is_full);
        if !is_full {
            self.windowed = (width, height);
        }
        self.events.extend([Event::Full(is_full), Event::Size { width, height }]);
    }

    fn set_cursor(&mut self) -> io::Result<()> {
        const USUAL: u32 = 1;
        let Pointer { object, shape, entered, .. } = self.pointer;
        if object == 0 {
            return Ok(());
        }
        self.send(if self.has_cursor {
            Request::new(shape, SHAPE_SET).number(entered).number(USUAL)
        } else {
            Request::new(object, POINTER_CURSOR).number(entered).number(NOTHING).number(0).number(0)
        })
    }
}

impl Memory {
    fn write(&self, index: u32, picture: &Picture) -> io::Result<()> {
        let bytes: Vec<u8> = picture.colors.iter().flat_map(|color| color.to_le_bytes()).collect();
        self.file.write_all_at(&bytes, u64::from(index) * bytes.len() as u64)
    }
}

impl Keyboard {
    fn event(&self, position: u8, is_down: bool) -> Event {
        // The first ones have the same meaning everywhere.
        const SHIFT: u32 = 0x01;
        const CAPS_LOCK: u32 = 0x02;
        const CONTROL: u32 = 0x04;
        const ALT: u32 = 0x08;
        const NUM_LOCK: u32 = 0x10;
        Event::Key {
            position,
            written: self.characters.get(usize::from(position)).copied().unwrap_or_default(),
            is_down,
            modifiers: Modifiers { control: self.modifiers & CONTROL != 0, alt: self.modifiers & ALT != 0 },
            has_num_lock: self.modifiers & NUM_LOCK != 0,
            has_shift: self.modifiers & SHIFT != 0,
            has_caps_lock: self.modifiers & CAPS_LOCK != 0,
        }
    }

    /// In Wayland, it is each program that repeats the key that stays down.
    fn repeat(&mut self) -> Option<Event> {
        let (position, when) = self.repeating?;
        let (_, between) = self.repetition?;
        let now = Instant::now();
        if now < when {
            return None;
        }
        self.repeating = Some((position, (when + between).max(now)));
        Some(self.event(position, true))
    }
}

/// Shift, Control, Alt, the ones of Windows and the ones that lock: these do not repeat.
fn is_modifier(position: u8) -> bool {
    matches!(position, 29 | 42 | 54 | 56 | 58 | 69 | 70 | 97 | 100 | 125 | 126)
}

impl Screen for Wayland {
    fn set_title(&mut self, title: &str) -> io::Result<()> {
        self.send(Request::new(self.toplevel, TOPLEVEL_TITLE).text(title))
    }

    fn set_full(&mut self, is_full: bool) -> io::Result<()> {
        let any_monitor = NOTHING;
        self.send(if is_full {
            Request::new(self.toplevel, TOPLEVEL_FULL).number(any_monitor)
        } else {
            Request::new(self.toplevel, TOPLEVEL_NOT_FULL)
        })
    }

    fn show_cursor(&mut self, is_visible: bool) -> io::Result<()> {
        if self.has_cursor == is_visible {
            return Ok(());
        }
        self.has_cursor = is_visible;
        self.set_cursor()
    }

    fn move_pointer(&mut self, x: u32, y: u32) -> io::Result<()> {
        let Pointer { object, entered, .. } = self.pointer;
        if object == 0 {
            return Ok(());
        }
        let request = Request::new(self.globals.warp, WARP).number(self.surface).number(object);
        self.send(request.fixed(x).fixed(y).number(entered))
    }

    fn resize(&mut self, width: u32, height: u32) -> io::Result<()> {
        self.send(Request::new(self.viewport, VIEWPORT_SIZE).number(width).number(height))?;
        // Without the menu that is open, which may be larger.
        let geometry = Request::new(self.shell_surface, SHELL_GEOMETRY).number(0).number(0);
        self.send(geometry.number(width).number(height))?;
        self.commit(self.surface)
    }

    fn show(&mut self, picture: &Picture, place: Place) -> io::Result<bool> {
        /// One on the screen, one on its way there and one for us.
        const COUNT: u32 = 3;
        let size = (picture.width, picture.height);
        if self.memory.as_ref().is_none_or(|memory| memory.size != size) {
            if let Some(old) = self.memory.take() {
                self.forget(&old)?;
            }
            self.memory = Some(self.share(picture, COUNT)?);
        }
        let Some(memory) = &mut self.memory else { return Ok(false) };
        let free = (0..).zip(&mut memory.buffers).find(|(_, buffer)| !buffer.1);
        let Some((index, (buffer, is_used))) = free else { return Ok(false) };
        *is_used = true;
        let buffer = *buffer;
        memory.write(index, picture)?;
        let mut layer = std::mem::take(&mut self.game);
        let result = self.show_layer(&mut layer, buffer, size, place);
        self.game = layer;
        result.map(|()| true)
    }

    fn show_part(&mut self, part: Part, shown: Option<(Place, &Picture)>) -> io::Result<()> {
        let layer = match part {
            Part::Bar => &mut self.bar,
            Part::Popup(number) => &mut self.popups[number],
        };
        let mut layer = std::mem::take(layer);
        let result = match shown {
            Some((place, picture)) => self.share(picture, 1).and_then(|memory| {
                self.show_layer(&mut layer, memory.buffers[0].0, memory.size, place)?;
                // The compositor keeps it while it is on the screen.
                self.forget(&memory)
            }),
            None if layer.place.take().is_some() => self
                .send(Request::new(layer.surface, SURFACE_ATTACH).number(NOTHING).number(0).number(0))
                .and_then(|()| self.commit(layer.surface)),
            None => Ok(()),
        };
        match part {
            Part::Bar => self.bar = layer,
            Part::Popup(number) => self.popups[number] = layer,
        }
        result
    }

    fn events(&mut self) -> io::Result<Vec<Event>> {
        self.receive()?;
        self.accept();
        let repeated = self.keyboard.repeat();
        self.events.extend(repeated);
        Ok(std::mem::take(&mut self.events))
    }
}

fn runtime_folder() -> io::Result<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).ok_or_else(|| failure("XDG_RUNTIME_DIR is not set"))
}

fn connect() -> io::Result<UnixStream> {
    let name = std::env::var_os("WAYLAND_DISPLAY").unwrap_or_default();
    let name = Path::new(&name);
    let path = if name.is_absolute() { name.to_owned() } else { runtime_folder()?.join(name) };
    UnixStream::connect(&path).map_err(|error| failure(format!("no Wayland at {}: {error}", path.display())))
}

/// A file in memory that only we and who receives it can see, and that ends with us.
fn nameless_file() -> io::Result<File> {
    /// `O_TMPFILE`.
    const WITHOUT_NAME: i32 = 0x41_0000;
    File::options().read(true).write(true).custom_flags(WITHOUT_NAME).open(runtime_folder()?)
}
