//! The X11 side, speaking the X protocol directly over the Unix socket (std only, no Xlib/XCB).
//! Each surface of `gui::user` is a separate X window: there is no window standing for a desktop. The mouse and the
//! keyboard become the input lines of `gui/user/input.rs` (`m`, `d`, `u`, `kd`, `ku`, `ch`...).
//!
//! It also serves a Wayland session, through XWayland. `host::wayland` does without it, on the desktops that let a
//! program choose where its windows go.

use super::keys::Keymap;
use super::window::{MAP_DELAY, SETTLE, Scale, changed_rows, enlarge};
use crate::gui::cursor::{self, Shape};
use crate::gui::user::{self, Surface};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

struct Conn {
    s: UnixStream,
    max_req_bytes: usize,
}

fn pad4(n: usize) -> usize {
    (n + 3) & !3
}

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Reads (name, data) of the authentication cookie from ~/.Xauthority for display `num`.
fn read_xauth(num: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    let path = std::env::var_os("XAUTHORITY")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".Xauthority")))?;
    let d = std::fs::read(path).ok()?;
    let mut p = 0;
    let host = std::fs::read_to_string("/etc/hostname").unwrap_or_default().trim().to_string();
    let take = |p: &mut usize| -> Option<Vec<u8>> {
        let n = u16::from_be_bytes([*d.get(*p)?, *d.get(*p + 1)?]) as usize;
        let v = d.get(*p + 2..*p + 2 + n)?.to_vec();
        *p += 2 + n;
        Some(v)
    };
    let mut best = None;
    while p + 2 <= d.len() {
        let family = u16::from_be_bytes([d[p], d[p + 1]]);
        p += 2;
        let addr = take(&mut p)?;
        let number = take(&mut p)?;
        let name = take(&mut p)?;
        let data = take(&mut p)?;
        let num_ok = number.is_empty() || number == num.as_bytes();
        let host_ok = family == 0xFFFF || (family == 256 && (addr == host.as_bytes() || host.is_empty()));
        if num_ok && host_ok && name == b"MIT-MAGIC-COOKIE-1" {
            best = Some((name, data));
        }
    }
    best
}

impl Conn {
    fn connect() -> Result<(Conn, Setup), String> {
        let display = std::env::var("DISPLAY").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| ":0".into());
        let after = display.rsplit(':').next().unwrap_or("0");
        let num = after.split('.').next().unwrap_or("0");
        if !(display.starts_with(':') || display.starts_with("unix:")) {
            return Err(format!("DISPLAY={display}: only a local display (:N) is supported"));
        }
        let path = format!("/tmp/.X11-unix/X{num}");
        let mut s = UnixStream::connect(&path).map_err(|e| format!("could not connect to {path}: {e}"))?;
        s.set_read_timeout(Some(Duration::from_secs(5))).ok();
        let (aname, adata) = read_xauth(num).unwrap_or_default();
        let mut req = vec![b'l', 0, 11, 0, 0, 0];
        req.extend_from_slice(&(aname.len() as u16).to_le_bytes());
        req.extend_from_slice(&(adata.len() as u16).to_le_bytes());
        req.extend_from_slice(&[0, 0]);
        req.extend_from_slice(&aname);
        req.resize(req.len() + pad4(aname.len()) - aname.len(), 0);
        req.extend_from_slice(&adata);
        req.resize(req.len() + pad4(adata.len()) - adata.len(), 0);
        s.write_all(&req).map_err(|e| e.to_string())?;
        let mut head = [0u8; 8];
        s.read_exact(&mut head).map_err(|e| format!("no response from the X server: {e}"))?;
        let extra = u16le(&head, 6) as usize * 4;
        let mut a = vec![0u8; extra];
        s.read_exact(&mut a).map_err(|e| e.to_string())?;
        if head[0] != 1 {
            let n = (head[1] as usize).min(a.len());
            return Err(format!("X server refused the connection: {}", String::from_utf8_lossy(&a[..n])));
        }
        let setup = Setup::parse(&a)?;
        let max = u16le(&a, 18) as usize * 4;
        Ok((Conn { s, max_req_bytes: max }, setup))
    }

    /// GrabPointer while a menu is open: clicks outside the program's windows also arrive, and close the menu.
    fn grab_pointer(&mut self, win: u32) -> std::io::Result<()> {
        let mut b = Vec::with_capacity(20);
        b.extend_from_slice(&win.to_le_bytes());
        b.extend_from_slice(&(4u16 | 8 | 64).to_le_bytes()); // buttons and motion
        b.extend_from_slice(&[1, 1]); // asynchronous modes
        b.extend_from_slice(&[0; 12]); // confine_to, cursor and time: none, unchanged, now
        self.req(26, 1, &b) // owner_events
    }

    fn ungrab_pointer(&mut self) -> std::io::Result<()> {
        self.req(27, 0, &0u32.to_le_bytes())
    }

    /// Sends a request: opcode, data byte, body (padded to 4 bytes).
    fn req(&mut self, opcode: u8, data: u8, body: &[u8]) -> std::io::Result<()> {
        let total = 4 + pad4(body.len());
        let mut v = Vec::with_capacity(total);
        v.push(opcode);
        v.push(data);
        v.extend_from_slice(&((total / 4) as u16).to_le_bytes());
        v.extend_from_slice(body);
        v.resize(total, 0);
        self.s.write_all(&v)
    }

    /// Reads until a reply arrives (byte 1); discards events that arrive before it.
    fn reply(&mut self) -> Result<Vec<u8>, String> {
        loop {
            let mut h = [0u8; 32];
            self.s.read_exact(&mut h).map_err(|e| format!("reading X reply: {e}"))?;
            match h[0] {
                1 => {
                    let mut v = h.to_vec();
                    let extra = u32le(&h, 4) as usize * 4;
                    let mut more = vec![0u8; extra];
                    self.s.read_exact(&mut more).map_err(|e| e.to_string())?;
                    v.extend(more);
                    return Ok(v);
                }
                0 => return Err(format!("X error: code {} opcode {}", h[1], h[10])),
                _ => {}
            }
        }
    }

    fn intern_atom(&mut self, name: &str) -> Result<u32, String> {
        let mut b = (name.len() as u16).to_le_bytes().to_vec();
        b.extend_from_slice(&[0, 0]);
        b.extend_from_slice(name.as_bytes());
        self.req(16, 0, &b).map_err(|e| e.to_string())?;
        Ok(u32le(&self.reply()?, 8))
    }

    fn change_property(&mut self, win: u32, prop: u32, ty: u32, format: u8, data: &[u8]) -> std::io::Result<()> {
        let mut b = Vec::new();
        b.extend_from_slice(&win.to_le_bytes());
        b.extend_from_slice(&prop.to_le_bytes());
        b.extend_from_slice(&ty.to_le_bytes());
        b.extend_from_slice(&[format, 0, 0, 0]);
        b.extend_from_slice(&((data.len() / (format as usize / 8)) as u32).to_le_bytes());
        b.extend_from_slice(data);
        self.req(18, 0, &b)
    }

    /// Sends 0xAARRGGBB rows `w` pixels wide to the line `y` on, in strips that fit the request limit.
    fn put_rows(&mut self, win: u32, gc: u32, depth: u8, w: usize, mut y: usize, px: &[u32]) -> std::io::Result<()> {
        let per = (self.max_req_bytes.saturating_sub(64) / (w * 4)).max(1);
        for strip in px.chunks(per * w) {
            let n = strip.len() / w;
            let mut b = Vec::with_capacity(20 + strip.len() * 4);
            b.extend_from_slice(&win.to_le_bytes());
            b.extend_from_slice(&gc.to_le_bytes());
            for v in [w as u16, n as u16, 0, y as u16] {
                b.extend_from_slice(&v.to_le_bytes());
            }
            b.extend_from_slice(&[0, depth, 0, 0]);
            for p in strip {
                b.extend_from_slice(&(p & 0xFF_FFFF).to_le_bytes());
            }
            self.req(72, 2, &b)?; // PutImage, ZPixmap
            y += n;
        }
        Ok(())
    }

    /// Request made of 32-bit words.
    fn words(&mut self, opcode: u8, data: u8, words: &[u32]) -> std::io::Result<()> {
        let b: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        self.req(opcode, data, &b)
    }

    /// Property made of 32-bit words.
    fn prop32(&mut self, win: u32, prop: u32, ty: u32, words: &[u32]) -> std::io::Result<()> {
        let b: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        self.change_property(win, prop, ty, 32, &b)
    }

    /// Value of a CARDINAL property, as 32-bit words.
    fn get_prop32(&mut self, win: u32, prop: u32) -> Result<Vec<u32>, String> {
        self.words(20, 0, &[win, prop, 0, 0, 64]).map_err(|e| e.to_string())?;
        let r = self.reply()?;
        let n = if r[1] == 32 { u32le(&r, 16) as usize } else { 0 };
        Ok(r[32..].as_chunks::<4>().0.iter().take(n).map(|c| u32le(c, 0)).collect())
    }

    /// The main monitor, in root coordinates: (x, y, width, height). `None` without RandR 1.5.
    fn primary_monitor(&mut self, root: u32) -> Option<[i32; 4]> {
        let mut b = 5u16.to_le_bytes().to_vec();
        b.extend_from_slice(b"\0\0RANDR");
        self.req(98, 0, &b).ok()?; // QueryExtension
        let r = self.reply().ok()?;
        if r[8] == 0 {
            return None;
        }
        let randr = r[9];
        self.words(randr, 0, &[1, 5]).ok()?; // RRQueryVersion 1.5
        let v = self.reply().ok()?;
        if (u32le(&v, 8), u32le(&v, 12)) < (1, 5) {
            return None;
        }
        self.words(randr, 42, &[root, 1]).ok()?; // RRGetMonitors, active ones
        let r = self.reply().ok()?;
        let mut best = None;
        let mut o = 32;
        for _ in 0..u32le(&r, 12) {
            let m = r.get(o..o + 24)?;
            let rect =
                [u16le(m, 8) as i16 as i32, u16le(m, 10) as i16 as i32, u16le(m, 12) as i32, u16le(m, 14) as i32];
            if best.is_none() || m[4] != 0 {
                best = Some(rect);
            }
            o += 24 + 4 * u16le(m, 6) as usize;
        }
        best
    }
}

struct Setup {
    width: u16,
    height: u16,
    base: u32,
    root: u32,
    depth: u8,
    min_kc: u8,
    max_kc: u8,
}

impl Setup {
    fn parse(a: &[u8]) -> Result<Setup, String> {
        if a.len() < 40 {
            return Err("short setup reply".into());
        }
        let vendor = u16le(a, 16) as usize;
        let nformats = a[21] as usize;
        let screen = 32 + pad4(vendor) + nformats * 8;
        if a.len() < screen + 40 {
            return Err("setup reply without a screen".into());
        }
        let depth = a[screen + 38];
        let ok = (0..nformats).any(|i| {
            let f = 32 + pad4(vendor) + i * 8;
            a[f] == depth && a[f + 1] == 32
        });
        if !ok {
            return Err(format!("the X server does not offer 32 bits per pixel at depth {depth}"));
        }
        if a[22] != 0 {
            return Err("big-endian X server not supported".into());
        }
        Ok(Setup {
            width: u16le(a, screen + 20),
            height: u16le(a, screen + 22),
            base: u32le(a, 4),
            root: u32le(a, screen),
            depth,
            min_kc: a[26],
            max_kc: a[27],
        })
    }
}

// ---- windows ------------------------------------------------------------------------------

struct Win {
    xid: u32,
    /// What the X server was last told.
    shown: Surface,
    mapped: bool,
    created: Instant,
    /// Last change of position or size on our side.
    changed: Instant,
    /// The window manager was asked to keep it above.
    above: bool,
    /// Geometry reported by the window manager, when it differs from ours.
    reported: Option<[i32; 4]>,
    size: (i32, i32),
    px: Vec<u32>,
}

struct Atoms {
    protocols: u32,
    delete: u32,
    motif: u32,
    net_name: u32,
    utf8: u32,
    window_type: u32,
    type_normal: u32,
    type_dialog: u32,
    change_state: u32,
    state: u32,
    state_above: u32,
    activate: u32,
    user_time: u32,
    icon: u32,
}

struct Host {
    c: Conn,
    keymap: Keymap,
    atoms: Atoms,
    root: u32,
    base: u32,
    next_id: u32,
    gc: u32,
    depth: u8,
    /// Root coordinates of the (0, 0) the program sees: the corner of the free area of the main monitor.
    origin: (i32, i32),
    scale: Scale,
    /// WM_CLASS of every window.
    class: Vec<u8>,
    wins: BTreeMap<u32, Win>,
    /// Menu window holding the pointer grab.
    grab: Option<u32>,
    cursors: BTreeMap<u32, u32>,
    /// Cursor each X window has.
    cursor_of: BTreeMap<u32, u32>,
    over: u32,
    /// When the keyboard left our windows (`None` = one of them has it).
    lost_focus: Option<Instant>,
    held: Option<Vec<u8>>,
    /// When one of the windows closed: the window manager then picks one for the keyboard, maybe not the active one.
    closed: Option<Instant>,
}

/// Connects to the X server and tells `gui::user` the size of the screen. `name` groups the windows in the taskbar;
/// `size` overrides the screen size the program sees, and `scale` is how many times larger everything is shown.
pub fn start(name: &str, size: Option<(usize, usize)>, scale: f32) -> Result<(), String> {
    let (mut c, setup) = Conn::connect()?;
    let io = |e: std::io::Error| e.to_string();
    let mut atom = |n: &str| c.intern_atom(n);
    let atoms = Atoms {
        protocols: atom("WM_PROTOCOLS")?,
        delete: atom("WM_DELETE_WINDOW")?,
        motif: atom("_MOTIF_WM_HINTS")?,
        net_name: atom("_NET_WM_NAME")?,
        utf8: atom("UTF8_STRING")?,
        window_type: atom("_NET_WM_WINDOW_TYPE")?,
        type_normal: atom("_NET_WM_WINDOW_TYPE_NORMAL")?,
        type_dialog: atom("_NET_WM_WINDOW_TYPE_DIALOG")?,
        change_state: atom("WM_CHANGE_STATE")?,
        state: atom("_NET_WM_STATE")?,
        state_above: atom("_NET_WM_STATE_ABOVE")?,
        activate: atom("_NET_ACTIVE_WINDOW")?,
        user_time: atom("_NET_WM_USER_TIME")?,
        icon: atom("_NET_WM_ICON")?,
    };
    let work_atom = atom("_NET_WORKAREA")?;
    let monitor = c.primary_monitor(setup.root).unwrap_or([0, 0, setup.width as i32, setup.height as i32]);
    let work = c.get_prop32(setup.root, work_atom)?;
    let work = match work.get(..4) {
        Some(w) => intersect(monitor, [w[0] as i32, w[1] as i32, w[2] as i32, w[3] as i32]).unwrap_or(monitor),
        None => monitor,
    };
    // what the panels leave free is the whole screen for the program: it puts windows against the edges
    let scale = Scale::new(scale);
    let (free_w, free_h) = (scale.down(work[2]), scale.down(work[3]));
    let (w, h) = size.unwrap_or((free_w as usize, free_h as usize));
    user::set_screen(w, h);
    user::set_work_area((0, 0, free_w, free_h));

    // Keyboard map (keycode -> keysym).
    c.req(101, 0, &[setup.min_kc, setup.max_kc - setup.min_kc + 1, 0, 0]).map_err(io)?;
    let r = c.reply()?;
    let keymap = Keymap {
        per: (r[1] as usize).max(1),
        min: setup.min_kc,
        syms: r[32..].as_chunks::<4>().0.iter().map(|q| u32le(q, 0)).collect(),
    };
    let gc = setup.base | 1;
    c.words(55, 0, &[gc, setup.root, 0]).map_err(io)?; // CreateGC
    c.s.set_read_timeout(Some(Duration::from_millis(8))).ok();

    let mut class = super::name().as_bytes().to_vec();
    class.push(0);
    class.extend_from_slice(name.as_bytes());
    class.push(0);
    let mut host = Host {
        c,
        keymap,
        atoms,
        root: setup.root,
        base: setup.base,
        next_id: 1,
        gc,
        depth: setup.depth,
        origin: (work[0], work[1]),
        scale,
        class,
        wins: BTreeMap::new(),
        grab: None,
        cursors: BTreeMap::new(),
        cursor_of: BTreeMap::new(),
        over: 0,
        lost_focus: None,
        held: None,
        closed: None,
    };
    std::thread::spawn(move || {
        if let Err(e) = host.run() {
            eprintln!("[{}] X11: {e}", super::name());
        }
        std::process::exit(0); // connection lost: there is nothing left to show
    });
    Ok(())
}

pub fn intersect(a: [i32; 4], b: [i32; 4]) -> Option<[i32; 4]> {
    let (x, y) = (a[0].max(b[0]), a[1].max(b[1]));
    let (r, t) = ((a[0] + a[2]).min(b[0] + b[2]), (a[1] + a[3]).min(b[1] + b[3]));
    (r > x && t > y).then(|| [x, y, r - x, t - y])
}

impl Host {
    fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.base | self.next_id
    }

    /// From the screen of the program to the root window, and back.
    fn to_root(&self, x: i32, y: i32) -> (i32, i32) {
        (self.scale.up(x) + self.origin.0, self.scale.up(y) + self.origin.1)
    }

    fn to_program(&self, x: i32, y: i32) -> (i32, i32) {
        (self.scale.down(x - self.origin.0), self.scale.down(y - self.origin.1))
    }

    fn run(&mut self) -> Result<(), String> {
        let mut buf: Vec<u8> = Vec::new();
        let mut tmp = [0u8; 8192];
        let mut version = 0;
        loop {
            match self.c.s.read(&mut tmp) {
                Ok(0) => return Ok(()),
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => return Err(e.to_string()),
            }
            let mut lines: Vec<String> = Vec::new();
            let mut used = 0;
            while buf.len() - used >= 32 {
                let ev: [u8; 32] = buf[used..used + 32].try_into().unwrap();
                let extra = if ev[0] == 1 { u32le(&ev, 4) as usize * 4 } else { 0 };
                if buf.len() - used < 32 + extra {
                    break;
                }
                used += 32 + extra;
                self.event(&ev, &mut lines)?;
            }
            buf.drain(..used);
            self.flush_release(&mut lines);
            self.window_manager_changes(&mut lines);
            if !lines.is_empty() {
                user::push_events(&lines.join(";"));
            }
            if let Some((x, y)) = user::take_warp() {
                let (x, y) = self.to_root(x, y);
                let to = (x as u32 & 0xFFFF) | (y as u32) << 16;
                self.c.words(41, 0, &[0, self.root, 0, 0, to]).map_err(|e| e.to_string())?; // WarpPointer
            }
            let v = user::frame_version();
            let waiting = self.wins.values().any(|w| !w.mapped);
            if v != version || waiting {
                version = v;
                self.sync().map_err(|e| e.to_string())?;
            }
            self.update_cursor().map_err(|e| e.to_string())?;
        }
    }

    // ---- surfaces -> X windows ----

    fn sync(&mut self) -> std::io::Result<()> {
        let list = user::surfaces();
        let gone: Vec<u32> = self.wins.keys().filter(|id| !list.iter().any(|f| f.id == **id)).copied().collect();
        for id in gone {
            if let Some(w) = self.wins.remove(&id) {
                self.cursor_of.remove(&w.xid);
                self.c.words(4, 0, &[w.xid])?; // DestroyWindow
                if self.grab == Some(id) {
                    self.grab = None;
                    self.c.ungrab_pointer()?;
                }
                if !w.shown.is_menu {
                    self.closed = Some(Instant::now());
                }
            }
        }
        for f in &list {
            if !self.wins.contains_key(&f.id) {
                self.create(f)?;
            }
            self.update(f)?;
        }
        if let Some(menu) = list.iter().find(|f| f.is_menu)
            && self.grab.is_none()
            && self.wins[&menu.id].mapped
        {
            self.grab = Some(menu.id);
            let xid = self.wins[&menu.id].xid;
            self.c.grab_pointer(xid)?;
        }
        Ok(())
    }

    fn create(&mut self, f: &Surface) -> std::io::Result<()> {
        let xid = self.id();
        let (x, y) = self.to_root(f.x, f.y);
        let (width, height) = (self.scale.up(f.w), self.scale.up(f.h));
        let mut b = Vec::new();
        b.extend_from_slice(&xid.to_le_bytes());
        b.extend_from_slice(&self.root.to_le_bytes());
        for v in [x as i16 as u16, y as i16 as u16, width as u16, height as u16, 0, 1] {
            b.extend_from_slice(&v.to_le_bytes()); // no border, InputOutput
        }
        // KeyPress, KeyRelease, ButtonPress, ButtonRelease, PointerMotion, Exposure, StructureNotify, FocusChange
        let events = 1u32 | 2 | 4 | 8 | 0x40 | 0x8000 | 0x2_0000 | 0x20_0000;
        // visual of the parent; BitGravity (keeps the pixels on resize), OverrideRedirect, EventMask
        for v in [0, 0x10 | 0x200 | 0x800, 1, f.is_menu as u32, events] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        self.c.req(1, 0, &b)?; // CreateWindow
        if !f.is_menu {
            let a = &self.atoms;
            let kind = if f.owner != 0 { a.type_dialog } else { a.type_normal };
            let (motif, window_type, protocols, delete, icon) = (a.motif, a.window_type, a.protocols, a.delete, a.icon);
            // the frame is part of the picture (Windows 3.1 look): the window manager adds none
            self.c.prop32(xid, motif, motif, &[2, 0, 0, 0, 0])?;
            self.c.prop32(xid, window_type, 4, &[kind])?;
            self.c.prop32(xid, protocols, 4, &[delete])?;
            self.c.prop32(xid, 35, 35, &[1, 1, 0, 0, 0, 0, 0, 0, 0])?; // WM_HINTS: takes the keyboard
            let class = self.class.clone();
            self.c.change_property(xid, 67, 31, 8, &class)?; // WM_CLASS
            if let Some(px) = cursor::icon() {
                self.c.prop32(xid, icon, 6, &px)?;
            }
        }
        let blank = Surface {
            id: f.id,
            x: f.x,
            y: f.y,
            w: f.w,
            h: f.h,
            title: String::new(),
            owner: 0,
            is_menu: f.is_menu,
            minimized: false,
            above: false,
            z: f.z,
        };
        let now = Instant::now();
        self.wins.insert(
            f.id,
            Win {
                xid,
                shown: blank,
                mapped: false,
                created: now,
                changed: now,
                above: false,
                reported: None,
                size: (0, 0),
                px: Vec::new(),
            },
        );
        self.hints(f)
    }

    /// WM_NORMAL_HINTS: the program chose this position and size.
    fn hints(&mut self, f: &Surface) -> std::io::Result<()> {
        let xid = self.wins[&f.id].xid;
        let mut h = [0u32; 18];
        h[0] = 1 | 2 | 4 | 8; // USPosition, USSize, PPosition, PSize
        let (x, y) = self.to_root(f.x, f.y);
        (h[1], h[2], h[3], h[4]) = (x as u32, y as u32, self.scale.up(f.w) as u32, self.scale.up(f.h) as u32);
        self.c.prop32(xid, 40, 41, &h)
    }

    fn update(&mut self, f: &Surface) -> std::io::Result<()> {
        let Some(w) = self.wins.get(&f.id) else { return Ok(()) };
        let (xid, old, mapped) = (w.xid, w.shown.clone(), w.mapped);
        if f.title != old.title {
            self.c.change_property(
                xid,
                39,
                31,
                8,
                &f.title.chars().map(|c| if (c as u32) < 256 { c as u8 } else { b'?' }).collect::<Vec<_>>(),
            )?;
            let (name, utf8) = (self.atoms.net_name, self.atoms.utf8);
            self.c.change_property(xid, name, utf8, 8, f.title.as_bytes())?;
        }
        if f.owner != old.owner && !f.is_menu {
            let owner = self.wins.get(&f.owner).map_or(0, |o| o.xid);
            if owner != 0 {
                self.c.prop32(xid, 68, 33, &[owner])?; // WM_TRANSIENT_FOR
            }
        }
        if (f.x, f.y, f.w, f.h) != (old.x, old.y, old.w, old.h) {
            if !f.is_menu && (f.w, f.h) != (old.w, old.h) {
                self.hints(f)?;
            }
            let (x, y) = self.to_root(f.x, f.y);
            let (width, height) = (self.scale.up(f.w), self.scale.up(f.h));
            self.c.words(12, 0, &[xid, 0xF, x as u32, y as u32, width as u32, height as u32])?; // ConfigureWindow
            if let Some(w) = self.wins.get_mut(&f.id) {
                w.changed = Instant::now();
                w.reported = None;
            }
        }
        if mapped && f.z > old.z && !f.is_menu {
            self.c.words(12, 0, &[xid, 0x40, 0])?; // raise
        }
        if mapped && f.minimized != old.minimized {
            if f.minimized {
                self.ask_manager(xid, self.atoms.change_state, [3, 0])?; // IconicState
            } else {
                self.c.words(8, 0, &[xid])?; // MapWindow brings it back
            }
        }
        if let Some(w) = self.wins.get_mut(&f.id) {
            w.shown = f.clone();
        }
        let ready = self.wins[&f.id].created.elapsed() >= MAP_DELAY || f.is_menu;
        if !mapped && ready {
            if !f.is_menu && f.id != user::active_window() {
                let user_time = self.atoms.user_time;
                self.c.prop32(xid, user_time, 6, &[0])?; // does not take the keyboard when it appears
            }
            self.c.words(8, 0, &[xid])?; // MapWindow
            if let Some(w) = self.wins.get_mut(&f.id) {
                w.mapped = true;
                w.changed = Instant::now();
                w.px.clear();
            }
        }
        let w = &self.wins[&f.id];
        if w.mapped && !f.is_menu && w.above != f.above {
            self.ask_manager(xid, self.atoms.state, [f.above as u32, self.atoms.state_above])?; // 1 adds, 0 removes
            if let Some(w) = self.wins.get_mut(&f.id) {
                w.above = f.above;
            }
        }
        if self.wins[&f.id].mapped {
            self.paint(f.id)?;
        }
        Ok(())
    }

    /// ClientMessage to the window manager.
    fn ask_manager(&mut self, xid: u32, message: u32, value: [u32; 2]) -> std::io::Result<()> {
        let mut b = self.root.to_le_bytes().to_vec();
        b.extend_from_slice(&0x18_0000u32.to_le_bytes()); // SubstructureRedirect | SubstructureNotify
        b.extend_from_slice(&[33, 32, 0, 0]);
        for v in [xid, message, value[0], value[1], 0, 0, 0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        self.c.req(25, 0, &b) // SendEvent
    }

    fn request_focus(&mut self, id: u32) -> std::io::Result<()> {
        let xid = self.wins[&id].xid;
        self.ask_manager(xid, self.atoms.activate, [1, 0]) // asked by the program itself
    }

    /// Sends the rows that changed since the last time.
    fn paint(&mut self, id: u32) -> std::io::Result<()> {
        let Some((pw, ph, px)) = user::render(id) else { return Ok(()) };
        let Some(w) = self.wins.get_mut(&id) else { return Ok(()) };
        let rows = if w.size == (pw, ph) && w.px.len() == px.len() {
            changed_rows(&w.px, &px, pw as usize)
        } else {
            Some(0..ph as usize)
        };
        if let Some(rows) = rows {
            let (first, large) = self.scale.rows(&px, pw as usize, rows);
            self.c.put_rows(w.xid, self.gc, self.depth, self.scale.up(pw) as usize, first, &large)?;
            w.size = (pw, ph);
            w.px = px;
        }
        Ok(())
    }

    fn update_cursor(&mut self) -> std::io::Result<()> {
        let want = cursor::current();
        let xcur = match self.cursors.get(&want) {
            Some(&x) => x,
            None => {
                let x = self.make_cursor(cursor::shape(want))?;
                self.cursors.insert(want, x);
                x
            }
        };
        let stale: Vec<u32> = self
            .wins
            .values()
            .filter(|w| w.mapped)
            .map(|w| w.xid)
            .filter(|x| self.cursor_of.get(x) != Some(&xcur))
            .collect();
        for xid in stale {
            self.c.words(2, 0, &[xid, 0x4000, xcur])?; // ChangeWindowAttributes: cursor
            self.cursor_of.insert(xid, xcur);
        }
        Ok(())
    }

    fn make_cursor(&mut self, shape: Shape) -> std::io::Result<u32> {
        match shape {
            Shape::Arrow => Ok(0), // the desktop's own arrow
            Shape::Font(glyph) => {
                let (font, cur) = (self.id(), self.id());
                let mut b = font.to_le_bytes().to_vec();
                b.extend_from_slice(&[6, 0, 0, 0]);
                b.extend_from_slice(b"cursor");
                self.c.req(45, 0, &b)?; // OpenFont
                let mut g = Vec::new();
                for v in [cur, font, font] {
                    g.extend_from_slice(&v.to_le_bytes());
                }
                for v in [glyph, glyph + 1, 0, 0, 0, 0xFFFF, 0xFFFF, 0xFFFF] {
                    g.extend_from_slice(&v.to_le_bytes()); // black on white
                }
                self.c.req(94, 0, &g)?; // CreateGlyphCursor
                Ok(cur)
            }
            Shape::Bitmap { w, h, hot, black, mask } => {
                let scale = self.scale.whole();
                let (black, mask) = (enlarge(&black, w, scale), enlarge(&mask, w, scale));
                let (w, h, hot) = (w * scale, h * scale, (hot.0 * scale, hot.1 * scale));
                let (source, mask_id, gc, cur) = (self.id(), self.id(), self.id(), self.id());
                for (id, bits) in [(source, &black), (mask_id, &mask)] {
                    let mut b = id.to_le_bytes().to_vec();
                    b.extend_from_slice(&self.root.to_le_bytes());
                    b.extend_from_slice(&(w as u16).to_le_bytes());
                    b.extend_from_slice(&(h as u16).to_le_bytes());
                    self.c.req(53, 1, &b)?; // CreatePixmap, depth 1
                    if id == source {
                        self.c.words(55, 0, &[gc, source, 4 | 8, 1, 0])?; // CreateGC: foreground 1, background 0
                    }
                    let stride = w.div_ceil(32) * 4;
                    let mut data = vec![0u8; stride * h];
                    for (i, _) in bits.iter().enumerate().filter(|(_, on)| **on) {
                        data[i / w * stride + i % w / 8] |= 1 << (i % w % 8); // least significant bit first
                    }
                    let mut p = id.to_le_bytes().to_vec();
                    p.extend_from_slice(&gc.to_le_bytes());
                    for v in [w as u16, h as u16, 0, 0] {
                        p.extend_from_slice(&v.to_le_bytes());
                    }
                    p.extend_from_slice(&[0, 1, 0, 0]);
                    p.extend_from_slice(&data);
                    self.c.req(72, 0, &p)?; // PutImage, XYBitmap
                }
                let mut b = Vec::new();
                for v in [cur, source, mask_id] {
                    b.extend_from_slice(&v.to_le_bytes());
                }
                for v in [0u16, 0, 0, 0xFFFF, 0xFFFF, 0xFFFF, hot.0 as u16, hot.1 as u16] {
                    b.extend_from_slice(&v.to_le_bytes());
                }
                self.c.req(93, 0, &b)?; // CreateCursor
                Ok(cur)
            }
        }
    }

    // ---- X events -> input lines ----

    fn surface_of(&self, xid: u32) -> Option<u32> {
        self.wins.iter().find(|(_, w)| w.xid == xid).map(|(&id, _)| id)
    }

    fn event(&mut self, ev: &[u8; 32], lines: &mut Vec<String>) -> Result<(), String> {
        let code = ev[0] & 0x7F;
        if code != 2 {
            self.flush_release(lines);
        }
        match code {
            // errors about a window that has just been destroyed are expected
            0 if std::env::var_os("WIN16_TRACE").is_some() => eprintln!("[x11] error {} on request {}", ev[1], ev[10]),
            2 | 3 => self.key(ev, lines),
            4..=6 => {
                self.pointer(ev, lines);
                if code != 6 && (1..=3).contains(&ev[1]) {
                    lines.push(format!("{} {}", if code == 4 { "d" } else { "u" }, ev[1] - 1));
                }
                if code == 4 && matches!(ev[1], 4 | 5) {
                    lines.push(format!("wheel {}", ev[1] - 4));
                }
            }
            9 if ev[1] != 5 => {
                self.lost_focus = None;
                if let Some(id) = self.surface_of(u32le(ev, 4)) {
                    if self.closed.take().is_some_and(|when| when.elapsed() < SETTLE) {
                        let want = user::active_window();
                        if want != id && self.wins.contains_key(&want) {
                            if self.wins[&want].mapped {
                                self.request_focus(want).map_err(|e| e.to_string())?;
                            } // else it takes the keyboard when it appears
                            return Ok(());
                        }
                    }
                    let w = &self.wins[&id];
                    if w.shown.minimized && w.changed.elapsed() >= SETTLE {
                        lines.push(format!("sys {id} {}", user::SC_RESTORE));
                    }
                    lines.push(format!("focus {id}"));
                }
            }
            10 if ev[1] != 5 && ev[8] != 1 => self.lost_focus = Some(Instant::now()),
            12 => {
                if let Some(id) = self.surface_of(u32le(ev, 4)) {
                    if let Some(w) = self.wins.get_mut(&id) {
                        w.px.clear(); // Expose: send everything again
                    }
                    user::touch();
                }
            }
            22 => {
                // ConfigureNotify. The position is in root coordinates only when the window manager sent it
                if let Some(id) = self.surface_of(u32le(ev, 8)) {
                    let synthetic = ev[0] & 0x80 != 0;
                    let at = |o: usize| u16le(ev, o) as i16 as i32;
                    let ((x, y), scale) = (self.to_program(at(16), at(18)), self.scale);
                    if let Some(w) = self.wins.get_mut(&id).filter(|w| synthetic && !w.shown.is_menu) {
                        let r = [x, y, scale.down(u16le(ev, 20) as i32), scale.down(u16le(ev, 22) as i32)];
                        let f = &w.shown;
                        w.reported = (r != [f.x, f.y, f.w, f.h]).then_some(r);
                    }
                }
            }
            33 if u32le(ev, 12) == self.atoms.delete => {
                if let Some(id) = self.surface_of(u32le(ev, 4)) {
                    lines.push(format!("sys {id} {}", user::SC_CLOSE));
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Positions the user gave through the window manager, and the keyboard going to another program.
    fn window_manager_changes(&mut self, lines: &mut Vec<String>) {
        for (id, w) in &mut self.wins {
            if w.mapped
                && w.changed.elapsed() >= SETTLE
                && let Some(r) = w.reported.take()
            {
                lines.push(format!("place {id} {} {} {} {}", r[0], r[1], r[2], r[3]));
                (w.shown.x, w.shown.y, w.shown.w, w.shown.h) = (r[0], r[1], r[2], r[3]);
            }
        }
        if self.lost_focus.is_some_and(|t| t.elapsed() >= Duration::from_millis(60)) {
            self.lost_focus = None;
            lines.push("focus 0".into());
        }
    }

    fn pointer(&mut self, ev: &[u8; 32], lines: &mut Vec<String>) {
        let id = self.surface_of(u32le(ev, 12)).unwrap_or(0);
        // a menu holds the pointer: outside our windows its events say nothing about what is under it
        let over = if self.wins.get(&id).is_some_and(|w| w.shown.is_menu) { 1 } else { id };
        if over != self.over {
            self.over = over;
            lines.push(format!("over {over}"));
        }
        let (x, y) = self.to_program(u16le(ev, 20) as i16 as i32, u16le(ev, 22) as i16 as i32);
        if lines.last().is_some_and(|p| p.starts_with("m ")) {
            lines.pop();
        }
        lines.push(format!("m {x} {y}"));
    }

    /// Auto-repeat arrives as a release and a press with the same time: such a release is dropped.
    fn flush_release(&mut self, lines: &mut Vec<String>) {
        if let Some(ev) = self.held.take() {
            self.keymap.release(ev[1], u16le(&ev, 28), lines);
        }
    }

    fn key(&mut self, ev: &[u8; 32], lines: &mut Vec<String>) {
        if ev[0] & 0x7F == 3 {
            self.flush_release(lines);
            self.held = Some(ev.to_vec());
            return;
        }
        if self.held.as_ref().is_some_and(|h| h[1] == ev[1] && h[4..8] == ev[4..8]) {
            self.held = None;
        }
        self.flush_release(lines);
        self.keymap.press(ev[1], u16le(ev, 28), lines);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_area_is_cut_to_the_monitor() {
        assert_eq!(intersect([1280, 0, 1920, 1080], [0, 36, 3200, 800]), Some([1280, 36, 1920, 800]));
        assert_eq!(intersect([0, 0, 10, 10], [20, 0, 10, 10]), None);
    }
}
