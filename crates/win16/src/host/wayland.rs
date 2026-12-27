//! The Wayland side, speaking the protocol directly over the Unix socket (std and three calls of libc).
//!
//! Wayland by itself does not let a program choose where its windows go, and Windows programs place every one of
//! theirs. The KDE desktop has two protocols of its own that do it: `org_kde_plasma_shell` places a window, and
//! `org_kde_plasma_window_management` tells where it is. Without them this side does not start.
//!
//! Each surface of `gui::user` is a toplevel, and each open menu a popup. The mouse and the keyboard become the same
//! input lines as in `host::x11`.

use super::keys::Keymap;
use super::window::{MAP_DELAY, SETTLE, Scale, changed_rows, enlarge};
use crate::gui::cursor::{self, Shape};
use crate::gui::user::{self, Surface};
use std::collections::BTreeMap;
use std::ffi::{c_char, c_void};
use std::fs::File;
use std::io::{Error, ErrorKind};
use std::ops::Range;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

// ---- connection ---------------------------------------------------------------------------

#[repr(C)]
struct IoVec {
    base: *mut u8,
    len: usize,
}

#[repr(C)]
struct MsgHdr {
    name: *mut c_void,
    name_len: u32,
    iov: *mut IoVec,
    iov_len: i32,
    control: *mut u32,
    control_len: u32,
    flags: i32,
}

unsafe extern "C" {
    fn sendmsg(fd: i32, msg: *const MsgHdr, flags: i32) -> isize;
    fn recvmsg(fd: i32, msg: *mut MsgHdr, flags: i32) -> isize;
    fn memfd_create(name: *const c_char, flags: u32) -> i32;
}

const SOL_SOCKET: u32 = 1;
const SCM_RIGHTS: u32 = 1;
/// Length, level and type.
const CMSG_HEADER: usize = 12;
const MSG_NOSIGNAL: i32 = 0x4000;
const MSG_CMSG_CLOEXEC: i32 = 0x4000_0000;

/// Argument of a request.
enum Arg<'a> {
    N(u32),
    S(&'a str),
}
use Arg::{N, S};

fn int(v: i32) -> Arg<'static> {
    N(v as u32)
}

/// A file in memory, which the compositor also sees.
fn shared_file(bytes: usize) -> std::io::Result<File> {
    let fd = unsafe { memfd_create(c"window".as_ptr(), 1) }; // MFD_CLOEXEC
    if fd < 0 {
        return Err(Error::last_os_error());
    }
    let file = unsafe { File::from_raw_fd(fd) };
    file.set_len(bytes as u64)?;
    Ok(file)
}

fn bytes_of(px: &[u32]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(px.as_ptr().cast(), px.len() * 4) }
}

struct Conn {
    s: UnixStream,
    last_id: u32,
    input: Vec<u8>,
    /// Files that came with the events, in order.
    files: std::collections::VecDeque<File>,
}

impl Conn {
    fn connect() -> Result<Conn, String> {
        let name =
            std::env::var_os("WAYLAND_DISPLAY").filter(|n| !n.is_empty()).ok_or("this is not a Wayland session")?;
        let path = std::path::Path::new(&std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default()).join(name);
        let s = UnixStream::connect(&path).map_err(|e| format!("could not connect to {}: {e}", path.display()))?;
        s.set_read_timeout(Some(Duration::from_millis(8))).map_err(|e| e.to_string())?;
        Ok(Conn { s, last_id: 1, input: Vec::new(), files: Default::default() })
    }

    fn id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id
    }

    fn req(&mut self, object: u32, opcode: u32, args: &[Arg]) -> std::io::Result<()> {
        self.send(object, opcode, args, None)
    }

    fn send(&mut self, object: u32, opcode: u32, args: &[Arg], file: Option<&File>) -> std::io::Result<()> {
        let mut m = Vec::with_capacity(8 + args.len() * 4);
        m.extend_from_slice(&object.to_le_bytes());
        m.extend_from_slice(&[0; 4]);
        for a in args {
            match a {
                N(v) => m.extend_from_slice(&v.to_le_bytes()),
                S(text) => {
                    m.extend_from_slice(&(text.len() as u32 + 1).to_le_bytes());
                    m.extend_from_slice(text.as_bytes());
                    m.push(0);
                    m.resize(m.len().next_multiple_of(4), 0);
                }
            }
        }
        let head = (m.len() as u32) << 16 | opcode;
        m[4..8].copy_from_slice(&head.to_le_bytes());
        let mut control = [CMSG_HEADER as u32 + 4, SOL_SOCKET, SCM_RIGHTS, file.map_or(0, |f| f.as_raw_fd()) as u32];
        let mut sent = 0;
        while sent < m.len() {
            let mut iov = IoVec { base: m[sent..].as_mut_ptr(), len: m.len() - sent };
            let with_file = file.is_some() && sent == 0;
            let msg = MsgHdr {
                name: std::ptr::null_mut(),
                name_len: 0,
                iov: &mut iov,
                iov_len: 1,
                control: if with_file { control.as_mut_ptr() } else { std::ptr::null_mut() },
                control_len: if with_file { 16 } else { 0 },
                flags: 0,
            };
            match unsafe { sendmsg(self.s.as_raw_fd(), &msg, MSG_NOSIGNAL) } {
                n if n >= 0 => sent += n as usize,
                _ => {
                    let e = Error::last_os_error();
                    if e.kind() != ErrorKind::Interrupted {
                        return Err(e);
                    }
                }
            }
        }
        Ok(())
    }

    /// Waits a moment for events. `false` when the compositor is gone.
    fn read(&mut self) -> std::io::Result<bool> {
        let mut data = [0u8; 16384];
        let mut control = [0u32; 32];
        let mut iov = IoVec { base: data.as_mut_ptr(), len: data.len() };
        let mut msg = MsgHdr {
            name: std::ptr::null_mut(),
            name_len: 0,
            iov: &mut iov,
            iov_len: 1,
            control: control.as_mut_ptr(),
            control_len: size_of_val(&control) as u32,
            flags: 0,
        };
        let n = unsafe { recvmsg(self.s.as_raw_fd(), &mut msg, MSG_CMSG_CLOEXEC) };
        if n < 0 {
            let e = Error::last_os_error();
            return match e.kind() {
                ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted => Ok(true),
                _ => Err(e),
            };
        }
        let words = msg.control_len as usize / 4;
        let mut at = 0;
        while at + 3 <= words {
            let len = control[at] as usize;
            if len < CMSG_HEADER {
                break;
            }
            let end = (at + len.div_ceil(4)).min(words);
            if control[at + 1..at + 3] == [SOL_SOCKET, SCM_RIGHTS] {
                for fd in &control[at + 3..end] {
                    self.files.push_back(unsafe { File::from_raw_fd(*fd as i32) });
                }
            }
            at = end;
        }
        self.input.extend_from_slice(&data[..n as usize]);
        Ok(n > 0)
    }

    /// The next whole event: object, opcode and arguments.
    fn event(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        let head = self.input.get(..8)?;
        let (object, word) = (u32le(head, 0), u32le(head, 4));
        let len = ((word >> 16) as usize).max(8);
        let body = self.input.get(8..len)?.to_vec();
        self.input.drain(..len);
        Some((object, word & 0xFFFF, body))
    }
}

/// 0 past the end: a compositor never sends less than the protocol says.
fn u32le(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).map_or(0, |v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
}

fn i32le(b: &[u8], o: usize) -> i32 {
    u32le(b, o) as i32
}

/// Text at `o`, and where the next argument is.
fn text(b: &[u8], o: usize) -> (String, usize) {
    let len = u32le(b, o) as usize;
    let bytes = b.get(o + 4..(o + 4 + len).saturating_sub(1)).unwrap_or(&[]);
    (String::from_utf8_lossy(bytes).into_owned(), o + 4 + len.next_multiple_of(4))
}

// ---- windows ------------------------------------------------------------------------------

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

    // ---- surfaces -> windows ----

    fn sync(&mut self) -> std::io::Result<()> {
        let list = user::surfaces();
        // the last ones first: a menu goes before the window it belongs to
        let gone: Vec<u32> = self.wins.keys().filter(|id| !list.iter().any(|f| f.id == **id)).copied().collect();
        for id in gone.into_iter().rev() {
            self.remove(id)?;
        }
        for f in &list {
            // a menu that moved is another one
            let moved =
                |w: &Win| w.shown.is_menu && (w.shown.x, w.shown.y, w.shown.w, w.shown.h) != (f.x, f.y, f.w, f.h);
            if self.wins.get(&f.id).is_some_and(moved) {
                self.remove(f.id)?;
            }
            if !self.wins.contains_key(&f.id) && !self.create(f)? {
                continue;
            }
            self.update(f)?;
        }
        Ok(())
    }

    fn remove(&mut self, id: u32) -> std::io::Result<()> {
        let Some(w) = self.wins.remove(&id) else { return Ok(()) };
        self.destroy(&w.ids)?;
        for b in &w.buffers {
            self.drop_buffer(b.id)?;
        }
        if !w.shown.is_menu {
            self.unsettled = Some(Instant::now());
        }
        if self.moving == Some(id) {
            self.moving = None;
        }
        if self.pointer.over == id {
            self.pointer.over = 0;
        }
        Ok(())
    }

    fn destroy(&mut self, ids: &Ids) -> std::io::Result<()> {
        if ids.listed != 0 {
            self.c.req(ids.listed, 7, &[])?;
        }
        for id in [ids.place, ids.role, ids.frame, ids.surface] {
            if id != 0 {
                self.c.req(id, 0, &[])?;
            }
        }
        for id in [ids.listed, ids.place, ids.role, ids.frame, ids.surface] {
            self.objects.remove(&id);
        }
        Ok(())
    }

    /// Surface and `xdg_surface`.
    fn frame(&mut self, id: u32) -> std::io::Result<Ids> {
        let surface = self.c.id();
        self.c.req(self.g.compositor, 0, &[N(surface)])?;
        let frame = self.object(Object::Frame(id));
        self.c.req(self.g.base, 2, &[N(frame), N(surface)])?;
        Ok(Ids { surface, frame, ..Default::default() })
    }

    fn toplevel(&mut self, id: u32, title: &str, at: (i32, i32)) -> std::io::Result<Ids> {
        let mut ids = self.frame(id)?;
        ids.role = self.object(Object::Toplevel(id));
        self.c.req(ids.frame, 1, &[N(ids.role)])?;
        self.c.req(ids.role, 2, &[S(title)])?;
        let class = format!("{}.{}", super::name(), self.name);
        self.c.req(ids.role, 3, &[S(&class)])?;
        ids.place = self.c.id();
        self.c.req(self.g.shell, 0, &[N(ids.place), N(ids.surface)])?;
        self.c.req(ids.place, 2, &[int(at.0), int(at.1)])?;
        Ok(ids)
    }

    /// `false` if it has to wait for another window.
    fn create(&mut self, f: &Surface) -> std::io::Result<bool> {
        let at = self.to_desktop(f.x, f.y);
        let ids = if f.is_menu {
            let Some(ids) = self.popup(f)? else { return Ok(false) };
            ids
        } else {
            let ids = self.toplevel(f.id, &f.title, at)?;
            self.fix_size(ids.role, f)?;
            if self.icon == 0 {
                self.make_icon()?;
            }
            if self.icon != 0 {
                self.c.req(self.g.icons, 2, &[N(ids.role), N(self.icon)])?;
            }
            ids
        };
        self.c.req(ids.surface, 6, &[])?; // asks for the first configure
        let now = Instant::now();
        let mut shown = f.clone();
        (shown.owner, shown.minimized) = (0, false);
        self.wins.insert(
            f.id,
            Win {
                ids,
                shown,
                configured: false,
                mapped: false,
                created: now,
                changed: now,
                at,
                moved: false,
                outdated: None,
                above: false,
                minimized: false,
                size: (0, 0),
                px: Vec::new(),
                large: Vec::new(),
                damage: NONE,
                buffers: Vec::new(),
            },
        );
        Ok(true)
    }

    fn popup(&mut self, f: &Surface) -> std::io::Result<Option<Ids>> {
        let shows = |id: &u32| self.wins.get(id).is_some_and(|w| w.mapped && !w.shown.is_menu);
        let Some(owner) = [f.owner, user::active_window()].into_iter().find(shows) else { return Ok(None) };
        let owner = &self.wins[&owner];
        let (parent, at) = (owner.ids.frame, owner.at);
        let (x, y) = self.to_desktop(f.x, f.y);
        let mut ids = self.frame(f.id)?;
        let positioner = self.c.id();
        self.c.req(self.g.base, 1, &[N(positioner)])?;
        self.c.req(positioner, 1, &[int(self.scale.up(f.w)), int(self.scale.up(f.h))])?;
        self.c.req(positioner, 2, &[N(0), N(0), N(1), N(1)])?; // from the corner of the window
        self.c.req(positioner, 3, &[N(5)])?; // anchor: top left
        self.c.req(positioner, 4, &[N(8)])?; // gravity: bottom right
        self.c.req(positioner, 6, &[int(x - at.0), int(y - at.1)])?;
        ids.role = self.c.id();
        // without a grab: a click in another program takes the keyboard away, and that closes the menu
        self.c.req(ids.frame, 2, &[N(ids.role), N(parent), N(positioner)])?;
        self.c.req(positioner, 0, &[])?;
        Ok(Some(ids))
    }

    /// Only the program changes the size: the frame of the window is part of the picture.
    fn fix_size(&mut self, role: u32, f: &Surface) -> std::io::Result<()> {
        let (w, h) = (self.scale.up(f.w), self.scale.up(f.h));
        self.c.req(role, 7, &[int(w), int(h)])?;
        self.c.req(role, 8, &[int(w), int(h)])
    }

    fn make_icon(&mut self) -> std::io::Result<()> {
        let Some(px) = cursor::icon().filter(|_| self.g.icons != 0) else { return Ok(()) };
        let (w, h) = (px[0], px[1]);
        if w != h || px.len() != 2 + (w * h) as usize {
            return Ok(());
        }
        let (buffer, file) = self.buffer(0, w as i32, h as i32, 0)?;
        file.write_all_at(bytes_of(&px[2..]), 0)?;
        self.icon = self.c.id();
        self.c.req(self.g.icons, 1, &[N(self.icon)])?;
        self.c.req(self.icon, 2, &[N(buffer), N(1)])
    }

    fn update(&mut self, f: &Surface) -> std::io::Result<()> {
        let mut f = f.clone();
        let Some(w) = self.wins.get(&f.id) else { return Ok(()) };
        let (ids, old) = (w.ids, w.shown.clone());
        let mut commit = false;
        if user::dragged() == Some(f.id) || self.moving == Some(f.id) {
            (f.x, f.y) = (old.x, old.y); // it is the window manager that moves it
        } else if w.outdated == Some((f.x, f.y)) {
            (f.x, f.y) = (old.x, old.y);
        } else if w.outdated.is_some() {
            self.wins.get_mut(&f.id).unwrap().outdated = None;
        }
        if !f.is_menu {
            if f.title != old.title {
                self.c.req(ids.role, 2, &[S(&f.title)])?;
            }
            if f.owner != old.owner {
                match self.wins.get(&f.owner).filter(|o| o.mapped) {
                    Some(owner) => {
                        let parent = owner.ids.role;
                        self.c.req(ids.role, 1, &[N(parent)])?;
                    }
                    None => f.owner = old.owner, // when it appears
                }
            }
            if (f.w, f.h) != (old.w, old.h) {
                self.fix_size(ids.role, &f)?;
                commit = true;
            }
            if (f.x, f.y) != (old.x, old.y) {
                let (x, y) = self.to_desktop(f.x, f.y);
                self.c.req(ids.place, 2, &[int(x), int(y)])?;
                commit = true;
            }
        }
        let mapped = self.wins[&f.id].mapped;
        let win = self.wins.get_mut(&f.id).unwrap();
        if commit {
            win.changed = Instant::now();
            win.moved = false;
        }
        win.shown = f.clone();
        if !mapped {
            if !win.configured || (win.created.elapsed() < MAP_DELAY && !f.is_menu) {
                if commit {
                    self.c.req(ids.surface, 6, &[])?;
                }
                return Ok(());
            }
            win.mapped = true;
            win.changed = Instant::now();
            if !f.is_menu {
                self.unsettled = Some(Instant::now());
            }
        }
        let painted = self.paint(f.id)?;
        if commit && !painted {
            self.c.req(ids.surface, 6, &[])?;
        }
        if ids.listed != 0 {
            if f.z > old.z && f.id == user::active_window() && self.lost_focus.is_none() && mapped {
                self.set_state(ids.listed, 1, true)?; // to the front
            }
            let win = &self.wins[&f.id];
            let (above, minimized) = (win.above, win.minimized);
            if f.above != above {
                self.set_state(ids.listed, 0x10, f.above)?;
            }
            if f.minimized != old.minimized && f.minimized != minimized {
                self.set_state(ids.listed, 2, f.minimized)?;
            }
            self.wins.get_mut(&f.id).unwrap().above = f.above;
        } else if !f.is_menu {
            // the desktop has not listed it yet: next time
            self.wins.get_mut(&f.id).unwrap().shown.minimized = false;
        }
        Ok(())
    }

    /// State of a window: 1 active, 2 minimized, 0x10 above the others.
    fn set_state(&mut self, listed: u32, flag: u32, on: bool) -> std::io::Result<()> {
        self.c.req(listed, 0, &[N(flag), N(if on { flag } else { 0 })])
    }

    /// A buffer of zeros. Format 0 has transparency and 1 does not.
    fn buffer(&mut self, of: u32, w: i32, h: i32, format: u32) -> std::io::Result<(u32, File)> {
        let bytes = w * h * 4;
        let file = shared_file(bytes as usize)?;
        let pool = self.c.id();
        self.c.send(self.g.shm, 0, &[N(pool), int(bytes)], Some(&file))?;
        let id = self.object(Object::Buffer(of));
        self.c.req(pool, 0, &[N(id), N(0), int(w), int(h), int(w * 4), N(format)])?;
        self.c.req(pool, 1, &[])?;
        Ok((id, file))
    }

    fn drop_buffer(&mut self, id: u32) -> std::io::Result<()> {
        self.objects.remove(&id);
        self.c.req(id, 0, &[])
    }

    fn show(&mut self, surface: u32, buffer: u32, w: i32, rows: Range<usize>) -> std::io::Result<()> {
        self.c.req(surface, 1, &[N(buffer), N(0), N(0)])?;
        self.c.req(surface, 9, &[N(0), N(rows.start as u32), int(w), N(rows.len() as u32)])?;
        self.c.req(surface, 6, &[])
    }

    /// Sends the rows that changed since the last time. `false` if there was nothing to send, or no free buffer.
    fn paint(&mut self, id: u32) -> std::io::Result<bool> {
        let Some((pw, ph, px)) = user::render(id) else { return Ok(false) };
        let scale = self.scale;
        let (width, height) = (scale.up(pw), scale.up(ph));
        let Some(w) = self.wins.get_mut(&id) else { return Ok(false) };
        let mut old = Vec::new();
        let rows = if w.size == (pw, ph) {
            changed_rows(&w.px, &px, pw as usize)
        } else {
            old = std::mem::take(&mut w.buffers);
            w.large = vec![0; (width * height) as usize];
            Some(0..ph as usize)
        };
        if let Some(rows) = rows {
            let (first, large) = scale.rows(&px, pw as usize, rows);
            let start = first * width as usize;
            w.large[start..start + large.len()].copy_from_slice(&large);
            let changed = first..first + large.len() / width as usize;
            w.damage = if w.size == (pw, ph) { union(&w.damage, &changed) } else { changed.clone() };
            for b in &mut w.buffers {
                b.stale = union(&b.stale, &changed);
            }
            (w.size, w.px) = ((pw, ph), px);
        }
        if w.damage.is_empty() {
            return Ok(false);
        }
        let free = match w.buffers.iter().position(|b| !b.busy) {
            Some(i) => i,
            None if w.buffers.len() < 3 => {
                let (buffer, file) = self.buffer(id, width, height, 1)?;
                let w = self.wins.get_mut(&id).unwrap();
                w.buffers.push(Buffer { id: buffer, file, busy: false, stale: 0..height as usize });
                w.buffers.len() - 1
            }
            None => return Ok(false), // the compositor still has them all
        };
        let w = self.wins.get_mut(&id).unwrap();
        let b = &mut w.buffers[free];
        let line = width as usize;
        let stale = std::mem::replace(&mut b.stale, NONE);
        b.file
            .write_all_at(bytes_of(&w.large[stale.start * line..stale.end * line]), (stale.start * line * 4) as u64)?;
        b.busy = true;
        let (buffer, surface) = (b.id, w.ids.surface);
        let damage = std::mem::replace(&mut w.damage, NONE);
        self.show(surface, buffer, width, damage)?;
        for b in old {
            self.drop_buffer(b.id)?;
        }
        Ok(true)
    }

    // ---- pointer ----

    /// Hands a window that is being dragged by its title bar to the window manager, once the pointer moves.
    fn start_move(&mut self) -> std::io::Result<()> {
        const STILL: i32 = 3;
        if self.moving.is_some() {
            return Ok(());
        }
        if let Some((serial, from)) = self.pointer.pressed
            && (self.pointer.at.0 - from.0).abs().max((self.pointer.at.1 - from.1).abs()) >= STILL
            && let Some(id) = user::dragged()
            && let Some(w) = self.wins.get(&id)
        {
            // the pointer already left the point where it took the window
            let to = (w.at.0 + self.pointer.at.0 - from.0, w.at.1 + self.pointer.at.1 - from.1);
            let ids = w.ids;
            self.c.req(ids.place, 2, &[int(to.0), int(to.1)])?;
            self.c.req(ids.surface, 6, &[])?;
            self.c.req(ids.role, 5, &[N(self.g.seat), N(serial)])?;
            self.moving = Some(id);
            if tracing() {
                eprintln!("[wayland] window {id} moves with the window manager");
            }
        }
        Ok(())
    }

    /// Windows that are not where the program put them: the user moved them.
    fn places(&mut self, lines: &mut Vec<String>) {
        let (scale, origin) = (self.scale, self.origin);
        let mut list = None;
        for (id, w) in &mut self.wins {
            if w.moved && w.mapped && !w.shown.is_menu && w.changed.elapsed() >= SETTLE {
                w.moved = false;
                let (x, y) = (scale.down(w.at.0 - origin.0), scale.down(w.at.1 - origin.1));
                if (x, y) != (w.shown.x, w.shown.y) {
                    let known = list.get_or_insert_with(user::surfaces).iter().find(|f| f.id == *id);
                    w.outdated = known.map(|f| (f.x, f.y)).filter(|at| *at != (x, y));
                    lines.push(format!("place {id} {x} {y} {} {}", w.shown.w, w.shown.h));
                    (w.shown.x, w.shown.y) = (x, y);
                }
            }
        }
    }

    /// Ends a move made by the window manager, which had the mouse and kept the release of the button: the program is
    /// told of the new position first.
    fn land(&mut self, at_once: bool, lines: &mut Vec<String>) {
        const LONGEST: Duration = Duration::from_millis(100);
        let Some(id) = self.moving else { return };
        let is_known = self.wins.get(&id).is_none_or(|w| w.moved);
        if !at_once && !self.landing.is_some_and(|t| is_known || t.elapsed() >= LONGEST) {
            return;
        }
        (self.moving, self.landing) = (None, None);
        self.places(lines);
        if self.pointer.pressed.take().is_some() {
            lines.push("u 0".into());
        }
        let (x, y) = self.pointer.at;
        self.pointer_moved(x * 256, y * 256, lines);
    }

    fn pointer_moved(&mut self, x: i32, y: i32, lines: &mut Vec<String>) {
        // positions come in 1/256 of a pixel, from the corner of the window
        self.pointer.at = (x.div_euclid(256), y.div_euclid(256));
        let Some(w) = self.wins.get(&self.pointer.over).filter(|_| self.moving.is_none()) else { return };
        let (x, y) = self.to_program(w.at.0 + self.pointer.at.0, w.at.1 + self.pointer.at.1);
        if lines.last().is_some_and(|p| p.starts_with("m ")) {
            lines.pop();
        }
        lines.push(format!("m {x} {y}"));
    }

    fn pointer_event(&mut self, opcode: u32, b: &[u8], lines: &mut Vec<String>) {
        match opcode {
            0 => {
                // enter
                let surface = u32le(b, 4);
                let id = self.wins.iter().find(|(_, w)| w.ids.surface == surface).map_or(0, |(&id, _)| id);
                self.pointer.over = id;
                self.pointer.entered = u32le(b, 0);
                self.pointer.cursor = None;
                if self.moving.is_some() {
                    self.landing = Some(Instant::now());
                }
                let is_menu = self.wins.get(&id).is_some_and(|w| w.shown.is_menu);
                lines.push(format!("over {}", if is_menu { 1 } else { id }));
                self.pointer_moved(i32le(b, 8), i32le(b, 12), lines);
            }
            1 => {
                self.pointer.over = 0;
                lines.push("over 0".into());
            }
            2 => self.pointer_moved(i32le(b, 4), i32le(b, 8), lines),
            3 => {
                let button = match u32le(b, 8) {
                    0x110 => 0,
                    0x111 => 2,
                    0x112 => 1,
                    _ => return,
                };
                let is_down = u32le(b, 12) == 1;
                if self.moving.is_some() {
                    self.land(true, lines);
                    if button == 0 && !is_down {
                        return; // already told
                    }
                }
                if button == 0 {
                    self.pointer.pressed = is_down.then_some((u32le(b, 0), self.pointer.at));
                }
                lines.push(format!("{} {button}", if is_down { "d" } else { "u" }));
            }
            4 if u32le(b, 4) == 0 => {
                // a step of the wheel is some 15 pixels, and a touchpad tells less at a time
                const STEP: i32 = 12 * 256;
                self.pointer.wheel += i32le(b, 8);
                if self.pointer.wheel.abs() >= STEP {
                    lines.push(format!("wheel {}", (self.pointer.wheel > 0) as u8));
                    self.pointer.wheel = 0;
                }
            }
            _ => {}
        }
    }

    /// Puts the pointer where the program wants it, if it is over one of the windows.
    fn warp(&mut self, x: i32, y: i32) -> std::io::Result<()> {
        let (x, y) = self.to_desktop(x, y);
        let Some(w) = self.wins.get(&self.pointer.over).filter(|_| self.g.warp != 0) else { return Ok(()) };
        let (x, y) = (x - w.at.0, y - w.at.1);
        if x < 0 || y < 0 || x >= self.scale.up(w.shown.w) || y >= self.scale.up(w.shown.h) {
            return Ok(());
        }
        let surface = w.ids.surface;
        let (pointer, serial) = (self.g.pointer, self.pointer.entered);
        self.c.req(self.g.warp, 1, &[N(surface), N(pointer), int(x * 256), int(y * 256), N(serial)])
    }

    fn update_cursor(&mut self) -> std::io::Result<()> {
        let want = cursor::current();
        if self.pointer.over == 0 || self.pointer.cursor == Some(want) || self.g.pointer == 0 {
            return Ok(());
        }
        self.pointer.cursor = Some(want);
        let serial = self.pointer.entered;
        // the names of wp_cursor_shape_device_v1 for the glyphs of the X11 cursor font
        let named = match cursor::shape(want) {
            Shape::Arrow => 1,
            Shape::Font(152) => 9,
            Shape::Font(150) => 6,
            Shape::Font(34) => 8,
            Shape::Font(114) => 19,
            Shape::Font(52) => 32,
            Shape::Font(14) => 29,
            Shape::Font(12) => 28,
            Shape::Font(108) => 26,
            Shape::Font(116) => 27,
            Shape::Font(60) => 4,
            Shape::Font(_) => 1,
            Shape::Bitmap { w, h, hot, black, mask } => {
                let times = self.scale.whole();
                let (buffer, hot) = match self.cursors.get(&want) {
                    Some(&c) => c,
                    None => {
                        let (black, mask) = (enlarge(&black, w, times), enlarge(&mask, w, times));
                        let px: Vec<u32> = black
                            .iter()
                            .zip(&mask)
                            .map(|(&black, &on)| if !on { 0 } else { 0xFF00_0000 | if black { 0 } else { 0xFF_FFFF } })
                            .collect();
                        let (buffer, file) = self.buffer(0, (w * times) as i32, (h * times) as i32, 0)?;
                        file.write_all_at(bytes_of(&px), 0)?;
                        let made = (buffer, ((hot.0 * times) as i32, (hot.1 * times) as i32));
                        self.cursors.insert(want, made);
                        made
                    }
                };
                if self.cursor_surface == 0 {
                    self.cursor_surface = self.c.id();
                    self.c.req(self.g.compositor, 0, &[N(self.cursor_surface)])?;
                }
                let surface = self.cursor_surface;
                self.c.req(self.g.pointer, 0, &[N(serial), N(surface), int(hot.0), int(hot.1)])?;
                return self.show(surface, buffer, (w * times) as i32, 0..h * times);
            }
        };
        if self.g.cursor_device != 0 {
            self.c.req(self.g.cursor_device, 1, &[N(serial), N(named)])?;
        }
        Ok(())
    }

    // ---- keyboard ----

    fn keyboard_event(&mut self, opcode: u32, b: &[u8], lines: &mut Vec<String>) -> std::io::Result<()> {
        match opcode {
            0 => {
                if let Some(file) = self.c.files.pop_front() {
                    let mut text = vec![0; u32le(b, 4) as usize];
                    file.read_exact_at(&mut text, 0)?;
                    self.keymaps = Keymap::from_xkb(&String::from_utf8_lossy(&text));
                }
            }
            1 => {
                self.lost_focus = None;
                let surface = u32le(b, 4);
                self.focused = self.wins.values().any(|w| w.ids.surface == surface);
                let found = self.wins.iter().find(|(_, w)| w.ids.surface == surface && !w.shown.is_menu);
                if let Some((&id, _)) = found {
                    if self.unsettled.take().is_some_and(|when| when.elapsed() < SETTLE) {
                        let want = user::active_window();
                        if want != id
                            && let Some(w) = self.wins.get(&want)
                        {
                            let listed = w.ids.listed;
                            if listed != 0 {
                                self.set_state(listed, 1, true)?;
                            } // else it takes the keyboard when it appears
                            return Ok(());
                        }
                    }
                    lines.push(format!("focus {id}"));
                }
            }
            2 => {
                self.repeat = None;
                if std::mem::take(&mut self.focused) {
                    self.lost_focus = Some(Instant::now());
                }
            }
            3 => {
                let key = (u32le(b, 8) + 8).min(255) as u8; // the codes of X11 start at 8
                let Some(map) = self.keymaps.get(self.state.1).or(self.keymaps.first()) else { return Ok(()) };
                if u32le(b, 12) == 0 {
                    map.release(key, self.state.0, lines);
                    self.repeat.take_if(|r| r.key == key);
                } else {
                    map.press(key, self.state.0, lines);
                    if map.repeats(key) && self.repeat_info.0 > 0 {
                        let wait = Duration::from_millis(self.repeat_info.1 as u64);
                        self.repeat = Some(Repeat { key, next: Instant::now() + wait });
                    }
                }
            }
            4 => {
                let all = u32le(b, 4) | u32le(b, 8) | u32le(b, 12);
                self.state = (all as u16, u32le(b, 16) as usize);
            }
            5 => self.repeat_info = (u32le(b, 0), u32le(b, 4)),
            _ => {}
        }
        Ok(())
    }

    /// In Wayland each program repeats the key that is held.
    fn repeat_key(&mut self, lines: &mut Vec<String>) {
        if let Some(r) = &mut self.repeat
            && Instant::now() >= r.next
            && let Some(map) = self.keymaps.get(self.state.1).or(self.keymaps.first())
        {
            r.next = Instant::now() + Duration::from_millis(1000 / self.repeat_info.0.max(1) as u64);
            map.press(r.key, self.state.0, lines);
        }
    }

    // ---- events ----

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
