//! The Wayland side, speaking the protocol directly over the Unix socket (std and three calls of libc).
//!
//! Wayland by itself does not let a program choose where its windows go, and Windows programs place every one of
//! theirs. The KDE desktop has two protocols of its own that do it: `org_kde_plasma_shell` places a window, and
//! `org_kde_plasma_window_management` tells where it is. Without them this side does not start.
//!
//! Each surface of `gui::user` is a toplevel, and each open menu a popup. The mouse and the keyboard become the same
//! input lines as in `host::x11`.

mod connection;
mod input;
mod windows;

use super::keys::Keymap;
use super::window::{MAP_DELAY, SETTLE, Scale, changed_rows, enlarge};
use crate::gui::cursor::{self, Shape};
use crate::gui::user::{self, Surface};
use connection::*;
use std::collections::BTreeMap;
use std::ffi::{c_char, c_void};
use std::fs::File;
use std::io::{Error, ErrorKind};
use std::ops::Range;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

/// What an object of the protocol is. The windows go by the `id` of their `Surface`.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Object {
    Registry,
    Base,
    Frame(u32),
    Toplevel(u32),
    Buffer(u32),
    Seat,
    Pointer,
    Keyboard,
    Output(usize),
    OutputPlace(usize),
    OutputOrder,
    Management,
    /// A window as the desktop sees it, from any program.
    Listed,
}

/// Stands for a window in `Object`: the invisible one that measures the free area.
const PROBE: u32 = u32::MAX;

struct Buffer {
    id: u32,
    file: File,
    /// The compositor is reading it.
    busy: bool,
    /// Rows that are not up to date.
    stale: Range<usize>,
}

/// The objects of a window.
#[derive(Clone, Copy, Default)]
struct Ids {
    surface: u32,
    frame: u32,
    /// Toplevel or popup.
    role: u32,
    /// Of `org_kde_plasma_shell`.
    place: u32,
    /// Of `org_kde_plasma_window_management`, once the desktop lists it.
    listed: u32,
}

struct Win {
    ids: Ids,
    /// What the compositor was last told.
    shown: Surface,
    configured: bool,
    mapped: bool,
    created: Instant,
    /// Last change of position or size on our side.
    changed: Instant,
    /// Where it is on the desktop.
    at: (i32, i32),
    /// It is not where the program put it.
    moved: bool,
    /// Where the program thought it was when it was told of another place, until it knows.
    outdated: Option<(i32, i32)>,
    above: bool,
    minimized: bool,
    /// Picture of the program, and the same enlarged.
    size: (i32, i32),
    px: Vec<u32>,
    large: Vec<u32>,
    damage: Range<usize>,
    buffers: Vec<Buffer>,
}

/// A window of the desktop, while it is not known whose it is.
#[derive(Default)]
struct Listed {
    title: String,
    pid: u32,
    at: Option<(i32, i32)>,
}

#[derive(Default)]
struct Output {
    name: String,
    rect: [i32; 4],
}

/// Objects that exist once.
#[derive(Default)]
struct Globals {
    compositor: u32,
    shm: u32,
    base: u32,
    seat: u32,
    pointer: u32,
    keyboard: u32,
    shell: u32,
    management: u32,
    management_version: u32,
    places: u32,
    cursors: u32,
    cursor_device: u32,
    warp: u32,
    icons: u32,
    order: u32,
}

#[derive(Default)]
struct Pointer {
    /// Window under it (0 = none of ours) and the serial of when it entered.
    over: u32,
    entered: u32,
    /// Last position inside that window, in real pixels.
    at: (i32, i32),
    /// The left button is down: serial of the press and position then.
    pressed: Option<(u32, (i32, i32))>,
    /// Cursor it has.
    cursor: Option<u32>,
    /// What the wheel turned since the last step, in 1/256 of a pixel.
    wheel: i32,
}

struct Repeat {
    key: u8,
    next: Instant,
}

struct Host {
    c: Conn,
    objects: BTreeMap<u32, Object>,
    g: Globals,
    outputs: Vec<(u32, Output)>,
    /// Name of the main monitor.
    main_output: String,
    /// Desktop coordinates of the (0, 0) the program sees: the corner of the free area of the main monitor.
    origin: (i32, i32),
    scale: Scale,
    name: String,
    icon: u32,
    wins: BTreeMap<u32, Win>,
    listed: BTreeMap<u32, Listed>,
    /// Size the compositor gave to the invisible window, and where it is.
    probe: [Option<(i32, i32)>; 2],
    /// That window as the desktop lists it.
    probe_listed: u32,
    pointer: Pointer,
    /// Window the window manager is moving.
    moving: Option<u32>,
    /// When it left the window: the new position comes a moment later.
    landing: Option<Instant>,
    cursor_surface: u32,
    /// Buffer and hot spot of each cursor drawn by the program.
    cursors: BTreeMap<u32, (u32, (i32, i32))>,
    keymaps: Vec<Keymap>,
    /// Modifiers and layout in use.
    state: (u16, usize),
    /// Keys per second (0 = none) and the wait before the first one, in ms.
    repeat_info: (u32, u32),
    repeat: Option<Repeat>,
    lost_focus: Option<Instant>,
    /// The keyboard is with a window of the program: the one that measures the screen loses it too, and that says nothing.
    focused: bool,
    /// When one of the windows closed or appeared: the window manager then picks one for the keyboard, maybe not the
    /// active one.
    unsettled: Option<Instant>,
}

const NONE: Range<usize> = 0..0;

fn union(a: &Range<usize>, b: &Range<usize>) -> Range<usize> {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.clone(),
        (_, true) => a.clone(),
        _ => a.start.min(b.start)..a.end.max(b.end),
    }
}

/// Connects and starts showing the windows. An error means that this session does not have what is needed.
pub fn start(name: &str, size: Option<(usize, usize)>, scale: f32) -> Result<(), String> {
    let mut host = Host {
        c: Conn::connect()?,
        objects: BTreeMap::new(),
        g: Globals::default(),
        outputs: Vec::new(),
        main_output: String::new(),
        origin: (0, 0),
        scale: Scale::new(scale),
        name: name.to_string(),
        icon: 0,
        wins: BTreeMap::new(),
        listed: BTreeMap::new(),
        probe: [None, None],
        probe_listed: 0,
        pointer: Pointer::default(),
        moving: None,
        landing: None,
        cursor_surface: 0,
        cursors: BTreeMap::new(),
        keymaps: Vec::new(),
        state: (0, 0),
        repeat_info: (25, 600),
        repeat: None,
        lost_focus: None,
        focused: false,
        unsettled: None,
    };
    let registry = host.object(Object::Registry);
    host.c.req(1, 1, &[N(registry)]).map_err(|e| e.to_string())?; // get_registry
    // the list of globals, and then what each one tells about itself
    host.settle()?;
    host.settle()?;
    let g = &host.g;
    for (object, what) in [
        (g.compositor, "wl_compositor"),
        (g.shm, "wl_shm"),
        (g.base, "xdg_wm_base"),
        (g.seat, "wl_seat"),
        (g.shell, "org_kde_plasma_shell"),
        (g.management, "org_kde_plasma_window_management"),
    ] {
        if object == 0 {
            return Err(format!("this desktop does not offer {what}, needed to place the windows; use X11"));
        }
    }
    let work = host.measure()?;
    host.origin = (work[0], work[1]);
    let (free_w, free_h) = (host.scale.down(work[2]), host.scale.down(work[3]));
    let (w, h) = size.unwrap_or((free_w as usize, free_h as usize));
    user::set_screen(w, h);
    user::set_work_area((0, 0, free_w, free_h));
    if tracing() {
        eprintln!("[wayland] free area {work:?}, {} monitors, main {:?}", host.outputs.len(), host.main_output);
    }
    std::thread::spawn(move || {
        if let Err(e) = host.run() {
            eprintln!("[{}] Wayland: {e}", super::name());
        }
        std::process::exit(0); // connection lost: there is nothing left to show
    });
    Ok(())
}

fn tracing() -> bool {
    std::env::var_os("WIN16_TRACE").is_some()
}

impl Host {
    fn object(&mut self, what: Object) -> u32 {
        let id = self.c.id();
        self.objects.insert(id, what);
        id
    }

    /// Reads events until there are no more.
    fn settle(&mut self) -> Result<(), String> {
        let limit = Instant::now() + Duration::from_secs(5);
        let mut quiet = 0;
        while quiet < 5 && Instant::now() < limit {
            let before = self.c.input.len();
            if !self.c.read().map_err(|e| e.to_string())? {
                return Err("the compositor closed the connection".into());
            }
            quiet = if self.c.input.len() == before { quiet + 1 } else { 0 };
            self.dispatch(&mut Vec::new())?;
        }
        Ok(())
    }

    fn dispatch(&mut self, lines: &mut Vec<String>) -> Result<(), String> {
        while let Some((object, opcode, body)) = self.c.event() {
            self.event(object, opcode, &body, lines)?;
        }
        Ok(())
    }

    /// The part of the main monitor that the panels leave free: what a maximized window gets. The window that asks is
    /// transparent.
    fn measure(&mut self) -> Result<[i32; 4], String> {
        let main = self.outputs.iter().find(|(_, o)| o.name == self.main_output).or(self.outputs.first());
        let screen = main.map(|(_, o)| o.rect).ok_or("no monitor")?;
        let io = |e: Error| e.to_string();
        let ids = self.toplevel(PROBE, "", (screen[0], screen[1])).map_err(io)?;
        for opcode in [5, 9] {
            self.c.req(ids.place, opcode, &[N(1)]).map_err(io)?; // not in the task bar nor in the switcher
        }
        self.c.req(ids.role, 9, &[]).map_err(io)?; // set_maximized
        self.c.req(ids.surface, 6, &[]).map_err(io)?;
        let limit = Instant::now() + Duration::from_secs(1);
        let mut buffer = None;
        while self.probe[1].is_none() && Instant::now() < limit {
            if !self.c.read().map_err(io)? {
                return Err("the compositor closed the connection".into());
            }
            self.dispatch(&mut Vec::new())?;
            if let (Some((w, h)), None) = (self.probe[0], &buffer) {
                let made = self.buffer(PROBE, w, h, 0).map_err(io)?;
                self.show(ids.surface, made.0, w, 0..h as usize).map_err(io)?;
                buffer = Some(made);
            }
        }
        let listed = std::mem::take(&mut self.probe_listed);
        self.destroy(&Ids { listed, ..ids }).map_err(io)?;
        if let Some((id, _)) = buffer {
            self.drop_buffer(id).map_err(io)?;
        }
        Ok(match self.probe {
            [Some((w, h)), Some((x, y))] => super::x11::intersect(screen, [x, y, w, h]).unwrap_or(screen),
            _ => screen,
        })
    }

    /// From the screen of the program to the desktop.
    fn to_desktop(&self, x: i32, y: i32) -> (i32, i32) {
        (self.scale.up(x) + self.origin.0, self.scale.up(y) + self.origin.1)
    }

    fn to_program(&self, x: i32, y: i32) -> (i32, i32) {
        (self.scale.down(x - self.origin.0), self.scale.down(y - self.origin.1))
    }

    fn run(&mut self) -> Result<(), String> {
        let io = |e: Error| e.to_string();
        let mut version = 0;
        loop {
            if !self.c.read().map_err(io)? {
                return Ok(());
            }
            let mut lines: Vec<String> = Vec::new();
            self.dispatch(&mut lines)?;
            self.repeat_key(&mut lines);
            self.land(false, &mut lines);
            self.places(&mut lines);
            if self.lost_focus.is_some_and(|t| t.elapsed() >= Duration::from_millis(60)) {
                self.lost_focus = None;
                lines.push("focus 0".into());
            }
            if !lines.is_empty() {
                if tracing() {
                    eprintln!("[wayland] {}", lines.join(";"));
                }
                user::push_events(&lines.join(";"));
            }
            self.start_move().map_err(io)?;
            if let Some((x, y)) = user::take_warp() {
                self.warp(x, y).map_err(io)?;
            }
            let v = user::frame_version();
            let waiting = self.wins.values().any(|w| !w.mapped || !w.damage.is_empty());
            if v != version || waiting {
                version = v;
                self.sync().map_err(io)?;
            }
            self.update_cursor().map_err(io)?;
        }
    }

    fn event(&mut self, object: u32, opcode: u32, b: &[u8], lines: &mut Vec<String>) -> Result<(), String> {
        let io = |e: Error| e.to_string();
        if object == 1 {
            // wl_display: 0 is an error, and 1 an id that is free again (they are not used twice)
            return match opcode {
                0 => Err(format!("error {} on object {}: {}", u32le(b, 4), u32le(b, 0), text(b, 8).0)),
                _ => Ok(()),
            };
        }
        let Some(&what) = self.objects.get(&object) else { return Ok(()) };
        match what {
            Object::Registry if opcode == 0 => self.global(object, b).map_err(io)?,
            Object::Base => self.c.req(object, 3, &[N(u32le(b, 0))]).map_err(io)?, // pong
            Object::Frame(id) => {
                self.c.req(object, 4, &[N(u32le(b, 0))]).map_err(io)?; // ack_configure
                if let Some(w) = self.wins.get_mut(&id) {
                    w.configured = true;
                }
            }
            Object::Toplevel(PROBE) if opcode == 0 && i32le(b, 0) > 0 => {
                self.probe[0] = Some((i32le(b, 0), i32le(b, 4)));
            }
            Object::Toplevel(id) if opcode == 1 => lines.push(format!("sys {id} {}", user::SC_CLOSE)),
            Object::Buffer(id) if opcode == 0 => {
                let of = self.wins.get_mut(&id).and_then(|w| w.buffers.iter_mut().find(|b| b.id == object));
                if let Some(b) = of {
                    b.busy = false;
                }
            }
            Object::Seat if opcode == 0 => {
                let can = u32le(b, 0);
                if can & 1 != 0 && self.g.pointer == 0 {
                    self.g.pointer = self.object(Object::Pointer);
                    self.c.req(object, 0, &[N(self.g.pointer)]).map_err(io)?;
                    self.cursor_device().map_err(io)?;
                }
                if can & 2 != 0 && self.g.keyboard == 0 {
                    self.g.keyboard = self.object(Object::Keyboard);
                    self.c.req(object, 1, &[N(self.g.keyboard)]).map_err(io)?;
                }
            }
            Object::Pointer => self.pointer_event(opcode, b, lines),
            Object::Keyboard => self.keyboard_event(opcode, b, lines).map_err(io)?,
            Object::Output(i) => match opcode {
                0 if self.outputs[i].1.rect[2] == 0 => {
                    (self.outputs[i].1.rect[0], self.outputs[i].1.rect[1]) = (i32le(b, 0), i32le(b, 4));
                }
                1 if u32le(b, 0) & 1 != 0 && self.g.places == 0 => {
                    (self.outputs[i].1.rect[2], self.outputs[i].1.rect[3]) = (i32le(b, 4), i32le(b, 8));
                }
                4 => self.outputs[i].1.name = text(b, 0).0,
                _ => {}
            },
            Object::OutputPlace(i) => match opcode {
                0 => (self.outputs[i].1.rect[0], self.outputs[i].1.rect[1]) = (i32le(b, 0), i32le(b, 4)),
                1 => (self.outputs[i].1.rect[2], self.outputs[i].1.rect[3]) = (i32le(b, 0), i32le(b, 4)),
                _ => {}
            },
            Object::OutputOrder if opcode == 0 && self.main_output.is_empty() => self.main_output = text(b, 0).0,
            Object::Management => {
                // window (up to version 12) or window_with_uuid
                let id = match opcode {
                    1 if self.g.management_version < 13 => {
                        let id = self.object(Object::Listed);
                        self.c.req(object, 1, &[N(id), N(u32le(b, 0))]).map_err(io)?;
                        id
                    }
                    4 => {
                        let id = self.object(Object::Listed);
                        self.c.req(object, 2, &[N(id), S(&text(b, 4).0)]).map_err(io)?;
                        id
                    }
                    _ => return Ok(()),
                };
                self.listed.insert(id, Listed::default());
            }
            Object::Listed => self.listed_event(object, opcode, b, lines).map_err(io)?,
            _ => {}
        }
        Ok(())
    }

    fn cursor_device(&mut self) -> std::io::Result<()> {
        if self.g.cursors != 0 && self.g.pointer != 0 && self.g.cursor_device == 0 {
            self.g.cursor_device = self.c.id();
            self.c.req(self.g.cursors, 1, &[N(self.g.cursor_device), N(self.g.pointer)])?;
        }
        Ok(())
    }

    /// Binds what the compositor offers and this side uses.
    fn global(&mut self, registry: u32, b: &[u8]) -> std::io::Result<()> {
        let name = u32le(b, 0);
        let (interface, next) = text(b, 4);
        let offered = u32le(b, next);
        let outputs = self.outputs.len();
        let (version, what) = match interface.as_str() {
            "wl_compositor" => (4, None),
            "wl_shm" => (1, None),
            "xdg_wm_base" => (3, Some(Object::Base)),
            "wl_seat" => (5, Some(Object::Seat)),
            "wl_output" => (4, Some(Object::Output(outputs))),
            "zxdg_output_manager_v1" => (3, None),
            "org_kde_plasma_shell" => (8, None),
            "org_kde_plasma_window_management" => (16, Some(Object::Management)),
            "kde_output_order_v1" => (1, Some(Object::OutputOrder)),
            "wp_cursor_shape_manager_v1" => (1, None),
            "wp_pointer_warp_v1" => (1, None),
            "xdg_toplevel_icon_manager_v1" => (1, None),
            _ => return Ok(()),
        };
        let version = version.min(offered);
        let id = self.c.id();
        if let Some(what) = what {
            self.objects.insert(id, what);
        }
        self.c.req(registry, 0, &[N(name), S(&interface), N(version), N(id)])?;
        let g = &mut self.g;
        match interface.as_str() {
            "wl_compositor" => g.compositor = id,
            "wl_shm" => g.shm = id,
            "xdg_wm_base" => g.base = id,
            "wl_seat" => g.seat = id,
            "org_kde_plasma_shell" => g.shell = id,
            "org_kde_plasma_window_management" => (g.management, g.management_version) = (id, version),
            "kde_output_order_v1" => g.order = id,
            "wp_pointer_warp_v1" => g.warp = id,
            "xdg_toplevel_icon_manager_v1" => g.icons = id,
            "wp_cursor_shape_manager_v1" => {
                g.cursors = id;
                self.cursor_device()?;
            }
            "zxdg_output_manager_v1" => {
                g.places = id;
                for i in 0..outputs {
                    self.output_place(i)?;
                }
            }
            _ => {
                self.outputs.push((id, Output::default()));
                if self.g.places != 0 {
                    self.output_place(outputs)?;
                }
            }
        }
        Ok(())
    }

    /// Asks for the place of a monitor in the coordinates of the desktop.
    fn output_place(&mut self, i: usize) -> std::io::Result<()> {
        let id = self.object(Object::OutputPlace(i));
        self.c.req(self.g.places, 1, &[N(id), N(self.outputs[i].0)])
    }

    /// What the desktop tells about one of its windows.
    fn listed_event(&mut self, object: u32, opcode: u32, b: &[u8], lines: &mut Vec<String>) -> std::io::Result<()> {
        if let Some(l) = self.listed.get_mut(&object) {
            match opcode {
                0 => l.title = text(b, 0).0,
                8 => l.at = Some((i32le(b, 0), i32le(b, 4))),
                10 => l.pid = u32le(b, 0),
                6 => {
                    // that was all: whose is it?
                    let l = self.listed.remove(&object).unwrap_or_default();
                    let is_ours = l.pid == std::process::id();
                    // the desktop lists a window as soon as it is created, before it appears
                    let waiting = || self.wins.iter().filter(|(_, w)| !w.shown.is_menu && w.ids.listed == 0);
                    let same_title = waiting().find(|(_, w)| w.shown.title == l.title);
                    let found = same_title.or_else(|| waiting().min_by_key(|(_, w)| w.created)).map(|(&id, _)| id);
                    match found {
                        Some(id) if is_ours => {
                            let w = self.wins.get_mut(&id).unwrap();
                            w.ids.listed = object;
                            if let Some(at) = l.at {
                                w.moved = at != w.at;
                                w.at = at;
                            }
                            user::touch(); // minimized or above the others from the start
                            return Ok(());
                        }
                        None if is_ours => {
                            self.probe_listed = object;
                            return Ok(());
                        }
                        _ => {}
                    }
                    self.objects.remove(&object);
                    return self.c.req(object, 7, &[]);
                }
                _ => {}
            }
            return Ok(());
        }
        if object == self.probe_listed && opcode == 8 {
            self.probe[1] = Some((i32le(b, 0), i32le(b, 4)));
        }
        let Some((&id, w)) = self.wins.iter_mut().find(|(_, w)| w.ids.listed == object) else { return Ok(()) };
        match opcode {
            2 => {
                let minimized = u32le(b, 0) & 2 != 0;
                if w.minimized && !minimized && w.shown.minimized {
                    lines.push(format!("sys {id} {}", user::SC_RESTORE)); // from the task bar
                }
                w.minimized = minimized;
            }
            5 => {
                w.ids.listed = 0;
                self.objects.remove(&object);
                self.c.req(object, 7, &[])?;
            }
            8 => {
                let at = (i32le(b, 0), i32le(b, 4));
                w.moved |= at != w.at;
                w.at = at;
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_of_events() {
        // "ab" and its zero take 4 bytes; what follows starts after them
        let b = [3, 0, 0, 0, b'a', b'b', 0, 0, 7, 0, 0, 0];
        let (t, next) = text(&b, 0);
        assert_eq!((t.as_str(), u32le(&b, next)), ("ab", 7));
        assert_eq!(text(&[0; 4], 0), (String::new(), 4));
    }

    #[test]
    fn rows_to_send_add_up() {
        assert_eq!(union(&NONE, &(3..5)), 3..5);
        assert_eq!(union(&(3..5), &NONE), 3..5);
        assert_eq!(union(&(3..5), &(1..4)), 1..5);
    }
}
