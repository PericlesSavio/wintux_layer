//! Input: events from the viewer (or from an `--events` script) become Windows messages.
//!
//! Protocol (one line per event):
//!   `m X Y`  mouse at desktop (X, Y)   `d B` / `u B`  button B (0 left, 1 middle, 2 right) down/up
//!   `kd VK` / `ku VK`  virtual key      `ch C`  character   `wait N`  (script only) wait N frames

use super::*;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

pub(super) enum Ev {
    Move(i32, i32),
    /// Relative move (the X11 window in relative mode, see `relative_mouse`).
    Rel(i32, i32),
    /// The wheel of the mouse, down or up.
    Wheel(bool),
    Down(u32),
    Up(u32),
    /// (vk, explicit scan code: bit 31 = present, bits 0-7 = scancode, bit 8 = extended key)
    KeyDown(u32, u32),
    KeyUp(u32, u32),
    Char(u32),
    /// The pointer is over this top-level window.
    Over(u32),
    /// The host gave the keyboard to this window (0 = to another program).
    Focus(u32),
    /// The window manager moved or resized a window: handle, x, y, width, height.
    Place(u32, [i32; 4]),
    /// Close, minimize or restore, asked from outside the window (taskbar, Alt+F4).
    System(u32, u32),
    /// (script only) Clicks the button with this text in the front window.
    Press(String),
    Wait(u32),
    /// Intermediate capture: saves `<--shot without .png>-N.png` and continues running.
    Shot(u32),
}

static EVENTS: Mutex<VecDeque<Ev>> = Mutex::new(VecDeque::new());
static VERSION: AtomicU64 = AtomicU64::new(1);
pub(super) static CUR_X: AtomicI32 = AtomicI32::new(0);
pub(super) static CUR_Y: AtomicI32 = AtomicI32::new(0);
static BUTTONS: AtomicU32 = AtomicU32::new(0);
static WAITS: AtomicU32 = AtomicU32::new(0);
static VNOW: AtomicU32 = AtomicU32::new(0);
static START: Mutex<Option<Instant>> = Mutex::new(None);

const MK_LBUTTON: u32 = 0x01;
const MK_RBUTTON: u32 = 0x02;
const MK_SHIFT: u32 = 0x04;
const MK_CONTROL: u32 = 0x08;
const MK_MBUTTON: u32 = 0x10;

const WM_SETFOCUS: u32 = 0x07;
const WM_KILLFOCUS: u32 = 0x08;
const WM_KEYDOWN: u32 = 0x100;
const WM_KEYUP: u32 = 0x101;
const WM_CHAR: u32 = 0x102;
const WM_COMMAND: u32 = 0x111;
const WM_INITMENU: u32 = 0x116;
const WM_INITMENUPOPUP: u32 = 0x117;
const CS_DBLCLKS: u32 = 0x08;
const VK_SHIFT: u32 = 16;
const VK_CONTROL: u32 = 17;
const VK_MENU: u32 = 18;
const VK_TAB: u32 = 9;
const VK_RETURN: u32 = 13;
const VK_ESCAPE: u32 = 27;
const ROW_H: i32 = 18;
const SEP_H: i32 = 9;

static CAPTURE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Runs without windows and saves this picture at the end.
pub fn set_capture(file: std::path::PathBuf) {
    let _ = CAPTURE.set(file);
}

/// Whether it runs without windows, for a picture.
pub fn is_capture() -> bool {
    capture_file().is_some()
}

pub(super) fn capture_file() -> Option<String> {
    CAPTURE.get().map(|file| file.to_string_lossy().into_owned())
}

pub fn shot_mode() -> bool {
    CAPTURE.get().is_some()
}

/// Current cursor position on the desktop.
pub(super) fn cursor() -> (i32, i32) {
    (CUR_X.load(Ordering::Relaxed), CUR_Y.load(Ordering::Relaxed))
}

/// The same, for who shows the windows.
pub fn pointer() -> (i32, i32) {
    cursor()
}

/// Flags that the image changed (wakes the viewer).
pub fn touch() {
    VERSION.fetch_add(1, Ordering::Relaxed);
}

pub fn frame_version() -> u64 {
    VERSION.load(Ordering::Relaxed) + ((crate::vga::version() as u64) << 32)
}

/// Process clock in ms. In capture mode it is virtual (advances on each idle frame).
pub fn now_ms() -> u32 {
    if shot_mode() {
        return VNOW.load(Ordering::Relaxed);
    }
    START.lock().unwrap().get_or_insert_with(Instant::now).elapsed().as_millis() as u32
}

/// Real clock in ms since first use (also in capture mode, for busy waits).
pub fn real_ms() -> u32 {
    START.lock().unwrap().get_or_insert_with(Instant::now).elapsed().as_millis() as u32
}

/// Advances the virtual clock (capture mode). No effect in normal mode.
pub fn tick_virtual(ms: u32) {
    if shot_mode() {
        VNOW.fetch_add(ms, Ordering::Relaxed);
    }
}

/// The clock, as a program reads it. In capture mode a program that does nothing but read it is waiting for time to
/// pass, so after some equal answers it does: 1 ms, or `WIN16_BUSY_MS` for those that draw while they wait.
pub fn read_clock() -> u32 {
    static STEP: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    static LAST: AtomicU32 = AtomicU32::new(0);
    static EQUAL: AtomicU32 = AtomicU32::new(0);
    let now = now_ms();
    if LAST.swap(now, Ordering::Relaxed) != now {
        EQUAL.store(0, Ordering::Relaxed);
    } else if EQUAL.fetch_add(1, Ordering::Relaxed) >= 100 {
        let given = || std::env::var("WIN16_BUSY_MS").ok()?.parse().ok();
        tick_virtual(*STEP.get_or_init(|| given().unwrap_or(1)));
    }
    now
}

pub(super) fn advance_virtual(ms: u32) {
    VNOW.fetch_add(ms, Ordering::Relaxed);
}

/// Remaining wait frames of the script; consumes one and returns true if there was one.
pub(super) fn take_wait() -> bool {
    let w = WAITS.load(Ordering::Relaxed);
    if w > 0 {
        WAITS.store(w - 1, Ordering::Relaxed);
        true
    } else {
        false
    }
}

pub(super) fn has_pending() -> bool {
    WAITS.load(Ordering::Relaxed) > 0 || !EVENTS.lock().unwrap().is_empty()
}

pub fn push_events(text: &str) {
    let mut q = EVENTS.lock().unwrap();
    for line in text.split(['\n', ';']) {
        let mut it = line.split_whitespace();
        let Some(cmd) = it.next() else { continue };
        if cmd == "press" {
            q.push_back(Ev::Press(line.trim()[5..].trim().to_string()));
            continue;
        }
        let n: Vec<i64> = it.filter_map(|v| v.parse().ok()).collect();
        let ev = match (cmd, n.as_slice()) {
            ("m", [x, y]) => Ev::Move(*x as i32, *y as i32),
            ("wheel", [down]) => Ev::Wheel(*down != 0),
            ("r", [x, y]) => Ev::Rel(*x as i32, *y as i32),
            ("d", [b]) => Ev::Down(*b as u32),
            ("u", [b]) => Ev::Up(*b as u32),
            ("kd", [k]) => Ev::KeyDown(*k as u32, 0),
            ("ku", [k]) => Ev::KeyUp(*k as u32, 0),
            // with scancode and extended key flag: "kd VK SCAN EXT"
            ("kd", [k, sc, ex]) => Ev::KeyDown(*k as u32, 0x8000_0000 | (*sc as u32 & 0xFF) | ((*ex as u32 & 1) << 8)),
            ("ku", [k, sc, ex]) => Ev::KeyUp(*k as u32, 0x8000_0000 | (*sc as u32 & 0xFF) | ((*ex as u32 & 1) << 8)),
            ("ch", [c]) => Ev::Char(*c as u32),
            ("over", [h]) => Ev::Over(*h as u32),
            ("focus", [h]) => Ev::Focus(*h as u32),
            ("place", [h, x, y, w, hh]) => Ev::Place(*h as u32, [*x as i32, *y as i32, *w as i32, *hh as i32]),
            ("sys", [h, c]) => Ev::System(*h as u32, *c as u32),
            ("wait", [w]) => Ev::Wait(*w as u32),
            ("shot", [n]) => Ev::Shot(*n as u32),
            _ => continue,
        };
        q.push_back(ev);
    }
}

// ---- popup menu state ---------------------------------------------------------------------

pub(super) struct Level {
    pub menu: u32,
    pub x: i32,
    pub y: i32,
    pub hover: Option<usize>,
}

pub(super) struct Popup {
    pub owner: u32,
    pub bar_menu: u32,
    /// Item of the menu bar it hangs from (`None` = the system menu).
    pub bar_index: Option<usize>,
    /// Its commands are WM_SYSCOMMAND.
    pub system: bool,
    pub levels: Vec<Level>,
}

pub(super) fn item_height(it: &menu::Item) -> i32 {
    if it.flags & menu::MF_SEPARATOR != 0 { SEP_H } else { ROW_H }
}

pub(super) fn level_size(menu_h: u32) -> (i32, i32) {
    let items = menu::items(menu_h);
    let (mut lw, mut rw) = (0, 0);
    for i in &items {
        let (a, b) = i.text.split_once('\t').unwrap_or((&i.text, ""));
        lw = lw.max(text::width(&text::strip_mnemonic(a)));
        rw = rw.max(text::width(&text::strip_mnemonic(b)));
    }
    let w = lw + if rw > 0 { rw + 20 } else { 0 } + 40;
    (w, items.iter().map(item_height).sum::<i32>() + 4)
}

/// Index of the item at `ry` pixels from the top of the menu.
fn level_item_at(menu_h: u32, ry: i32) -> Option<usize> {
    let mut y = 2;
    menu::items(menu_h).iter().position(|it| {
        y += item_height(it);
        ry >= 2 && ry < y
    })
}

/// Rectangles (x0, x1) of the window's menu bar items, on screen.
pub(super) fn bar_layout(w: &Window, cx: i32) -> Vec<(i32, i32, menu::Item)> {
    let mut x = cx + 8;
    menu::items(w.menu)
        .into_iter()
        .map(|it| {
            let tw = text::width(&text::strip_mnemonic(&it.text));
            let r = (x, x + tw + 14, it);
            x += tw + 14;
            r
        })
        .collect()
}

// ---- hit test -----------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub(super) enum Hit {
    None,
    Caption(u32),
    Button(u32, surface::Button),
    Frame(u32),
    MenuBar(u32, usize),
    Client(u32),
    Scroll(u32, usize),
}

/// The last key pressed went to an open menu.
static MENU_KEY: AtomicBool = AtomicBool::new(false);
/// Top-level window the host says is under the pointer (0 = unknown: the stacking order decides, as in scripts).
static OVER: AtomicU32 = AtomicU32::new(0);

pub(super) fn deepest(s: &State, parent: u32, x: i32, y: i32) -> u32 {
    let mut kids: Vec<u32> = s
        .windows
        .iter()
        .filter(|(_, w)| w.parent == parent && w.style & WS_CHILD != 0 && w.visible)
        .filter(|(_, w)| w.kind != "button" || w.style & 0xF != GROUP_BOX)
        .map(|(&h, _)| h)
        .collect();
    kids.sort_by_key(|h| std::cmp::Reverse(s.windows[h].z)); // created later stay on top
    for k in kids {
        let c = &s.windows[&k];
        let (ox, oy) = client_origin(s, k);
        if surface::has_caption(c) {
            if frame_part(s, k, c, x, y).is_some() {
                return k;
            }
            if x >= ox && y >= oy && x < ox + c.cw && y < oy + c.ch {
                return deepest(s, k, x, y);
            }
            continue;
        }
        if x >= ox && y >= oy && x < ox + c.w && y < oy + c.h {
            return deepest(s, k, x, y);
        }
    }
    parent
}

/// The part of the frame of a window with a title bar inside another that is at a point of the screen.
fn frame_part(s: &State, h: u32, w: &Window, x: i32, y: i32) -> Option<Hit> {
    let (px, py) = client_origin(s, w.parent);
    let (wx, wy, width, height) = surface::child_rect(s, h, w);
    let (rx, ry) = (x - px - wx, y - py - wy);
    if rx < 0 || ry < 0 || rx >= width || ry >= height {
        return None;
    }
    let f = title_frame(w.style);
    if rx >= f && rx < width - f && ry >= f && ry < f + CAPTION_H {
        let button = surface::buttons(w.style, width).into_iter().find(|(l, r, _)| rx >= *l && rx < *r);
        return Some(button.map_or(Hit::Caption(h), |(_, _, b)| Hit::Button(h, b)));
    }
    let edge = rx < f || ry < f || rx >= width - f || ry >= height - f;
    edge.then_some(Hit::Frame(h))
}

pub(super) fn hit(s: &State, x: i32, y: i32) -> Hit {
    let over = OVER.load(Ordering::Relaxed);
    let mut tops: Vec<(&u32, &Window)> = s
        .windows
        .iter()
        .filter(|&(&h, w)| w.style & WS_CHILD == 0 && w.visible && !w.minimized && (over == 0 || h == over))
        .collect();
    tops.sort_by_key(|(_, w)| std::cmp::Reverse(w.z));
    for (&h, w) in tops {
        let (rx, ry) = (x - w.x, y - w.y);
        if rx < 0 || ry < -w.grip || rx >= w.w || ry >= w.h {
            continue;
        }
        if ry < 0 {
            return Hit::Caption(h);
        }
        let f = title_frame(w.style);
        if surface::has_caption(w) && rx >= f && rx < w.w - f && ry >= f {
            if ry < f + CAPTION_H {
                let button = surface::buttons(w.style, w.w).into_iter().find(|(l, r, _)| rx >= *l && rx < *r);
                return button.map_or(Hit::Caption(h), |(_, _, b)| Hit::Button(h, b));
            }
            if w.menu != 0 && ry < f + CAPTION_H + MENU_H {
                let item = bar_layout(w, f).iter().position(|(x0, x1, _)| rx >= *x0 && rx < *x1);
                return item.map_or(Hit::None, |i| Hit::MenuBar(h, i));
            }
        }
        let (ox, oy) = client_origin(s, h);
        if let Some(bar) = scroll::at(w, x - ox, y - oy) {
            return Hit::Scroll(h, bar);
        }
        if x >= ox && y >= oy && x < ox + w.cw && y < oy + w.ch {
            let child = deepest(s, h, x, y);
            if let Some(part) = s
                .windows
                .get(&child)
                .filter(|c| surface::is_framed_child(c))
                .and_then(|c| frame_part(s, child, c, x, y))
            {
                return part;
            }
            let (cx, cy) = client_origin(s, child);
            let bar = s.windows.get(&child).and_then(|c| scroll::at(c, x - cx, y - cy));
            return bar.map_or(Hit::Client(child), |bar| Hit::Scroll(child, bar));
        }
        return Hit::Frame(h);
    }
    Hit::None
}

pub(super) fn top_of(s: &State, mut h: u32) -> u32 {
    while let Some(w) = s.windows.get(&h) {
        if w.style & WS_CHILD == 0 || w.parent == 0 {
            return h;
        }
        h = w.parent;
    }
    h
}

pub(super) fn activate(s: &mut State, window: u32) {
    let mut top = window;
    while let Some(w) = s.windows.get(&top).filter(|w| w.style & WS_CHILD != 0 && w.parent != 0) {
        let parent = w.parent;
        if surface::has_caption(w) {
            raise(s, top); // above its brothers
        }
        top = parent;
    }
    raise(s, top);
    lift_topmost(s, top);
    s.active = top;
}

/// The windows that stay above the others come to the front again after one of those is raised: on the desktop it is
/// the last one raised that shows.
fn lift_topmost(s: &mut State, raised: u32) {
    if s.windows.get(&raised).is_none_or(|w| w.z & TOPMOST != 0) {
        return;
    }
    let mut above: Vec<(u64, u32)> =
        s.windows.iter().filter(|(_, w)| w.z & TOPMOST != 0 && w.visible).map(|(&h, w)| (w.z, h)).collect();
    above.sort();
    for (_, h) in above {
        s.z_next += 1;
        let z = s.z_next;
        if let Some(w) = s.windows.get_mut(&h) {
            w.z = z | TOPMOST;
        }
    }
}

/// Bit of `z` of the windows that stay above the others (HWND_TOPMOST).
pub(super) const TOPMOST: u64 = 1 << 63;

fn raise(s: &mut State, top: u32) {
    s.z_next += 1;
    let z = s.z_next;
    if let Some(w) = s.windows.get_mut(&top) {
        w.z = z | w.z & TOPMOST;
    }
    // "Owned" windows (popups whose parent is `top`) always stay above the owner, in their existing order.
    let mut owned: Vec<(u64, u32)> =
        s.windows.iter().filter(|(_, w)| w.parent == top && w.style & WS_CHILD == 0).map(|(&h, w)| (w.z, h)).collect();
    owned.sort();
    for (_, h) in owned {
        raise(s, h);
    }
}

/// Order of SetWindowPos: puts a top-level window above all (0), below all (1), always above (-1), no longer so (-2) or
/// right below another one.
pub fn set_order(hwnd: u32, after: i32) {
    let s = &mut *STATE.lock().unwrap();
    if after == 0 && s.windows.get(&hwnd).is_some_and(|w| w.style & WS_CHILD != 0) {
        return raise(s, hwnd); // above its brothers
    }
    let Some(w) = s.windows.get_mut(&hwnd).filter(|w| w.style & WS_CHILD == 0) else { return };
    match after {
        -1 => w.z |= TOPMOST,
        -2 => w.z &= !TOPMOST,
        _ => {}
    }
    let mut order: Vec<(u64, u32)> =
        s.windows.iter().filter(|(_, w)| w.style & WS_CHILD == 0).map(|(&h, w)| (w.z, h)).collect();
    order.sort();
    let kind = s.windows[&hwnd].z & TOPMOST;
    let from = order.iter().position(|o| o.1 == hwnd).unwrap();
    if after <= 0 {
        // already the highest of its kind: nothing to do
        if order.get(from + 1).is_some_and(|o| o.0 & TOPMOST == kind) {
            raise(s, hwnd);
            lift_topmost(s, hwnd);
        }
        return;
    }
    let moved = order.remove(from);
    let at = if after == 1 { Some(0) } else { order.iter().position(|o| o.1 == after as u32) };
    let Some(at) = at.filter(|at| *at != from) else { return };
    order.insert(at, moved);
    for (_, h) in order {
        s.z_next += 1;
        let z = s.z_next;
        if let Some(w) = s.windows.get_mut(&h) {
            w.z = z | w.z & TOPMOST;
        }
    }
}

// ---- input messages -----------------------------------------------------------------------

fn mk_flags(s: &State) -> u32 {
    let mut f = BUTTONS.load(Ordering::Relaxed);
    if s.keys[VK_SHIFT as usize] {
        f |= MK_SHIFT
    }
    if s.keys[VK_CONTROL as usize] {
        f |= MK_CONTROL
    }
    f
}

/// lParam of the commands chosen in a menu while they are in the queue. The program gets 0.
const FROM_MENU: u32 = 0xFFFF_FFFE;

pub(super) fn menu_command(s: &mut State, owner: u32, id: u32) {
    post(s, owner, WM_COMMAND, id & 0xFFFF, FROM_MENU);
}

/// Windows does not open the menu of a disabled window. Here the menu opens even while the program is busy, so a command
/// may be in the queue when the program disables the window to show a box: Civilization II asked whether to leave over the
/// box of its tutorial, and neither closed any more.
pub(super) fn drop_late_commands(s: &mut State) {
    let windows = &s.windows;
    s.queue.retain(|m| m.lparam != FROM_MENU || windows.get(&m.hwnd).is_some_and(|w| w.enabled));
}

pub(super) fn as_delivered(m: Msg) -> Msg {
    Msg { lparam: if m.lparam == FROM_MENU { 0 } else { m.lparam }, ..m }
}

fn post(s: &mut State, hwnd: u32, message: u32, wparam: u32, lparam: u32) {
    s.queue.push_back(Msg { hwnd, message, wparam, lparam });
}

fn mouse_lparam(s: &State, hwnd: u32, x: i32, y: i32) -> u32 {
    let (ox, oy) = client_origin(s, hwnd);
    (((y - oy) as u32 & 0xFFFF) << 16) | ((x - ox) as u32 & 0xFFFF)
}

/// Window that receives the mouse: the captured one, or the one under the point.
fn mouse_target(s: &State, x: i32, y: i32) -> Option<u32> {
    if s.capture != 0 && s.windows.contains_key(&s.capture) {
        return Some(s.capture);
    }
    match hit(s, x, y) {
        Hit::Client(h) => Some(h),
        _ => None,
    }
}

/// Moves a menu that would leave the work area back into it. `flip`: where its bottom goes when it does not fit below.
pub(super) fn place_menu(menu: u32, x: i32, y: i32, flip: i32) -> (i32, i32) {
    let (w, h) = level_size(menu);
    let (ax, ay, aw, ah) = super::work_area();
    let y = if y + h > ay + ah && flip - h >= ay { flip - h } else { y.min(ay + ah - h).max(ay) };
    (x.min(ax + aw - w).max(ax), y)
}

/// Opens item `i` of the menu bar. Returns the messages to send once the lock is released (see `init_menu_msgs`).
fn open_bar(s: &mut State, owner: u32, i: usize) -> Option<(u32, u32, u32, usize)> {
    if commands_held(s, owner) {
        return None;
    }
    let w = s.windows.get(&owner)?;
    let f = title_frame(w.style);
    let (x0, _, it) = bar_layout(w, w.x + f).into_iter().nth(i)?;
    let (bar, top) = (w.menu, w.y + f + CAPTION_H);
    if it.sub == 0 {
        s.popup = None;
        if it.flags & (menu::MF_GRAYED | menu::MF_DISABLED) == 0 {
            menu_command(s, owner, it.id);
        }
        return None;
    }
    let (x, y) = place_menu(it.sub, x0, top + MENU_H - 1, top);
    s.popup = Some(Popup {
        owner,
        bar_menu: bar,
        bar_index: Some(i),
        system: false,
        levels: vec![Level { menu: it.sub, x, y, hover: None }],
    });
    touch();
    Some((owner, bar, it.sub, i))
}

/// A menu opened with the keyboard starts with its first item selected.
fn hover_first(s: &mut State) {
    if let Some(level) = s.popup.as_mut().and_then(|p| p.levels.first_mut()) {
        level.hover = Some(0);
    }
}

/// The system menu of a window, with the commands that it accepts now enabled. The program may have added others.
pub(super) fn system_menu(s: &mut State, owner: u32) -> u32 {
    let Some(w) = s.windows.get_mut(&owner) else { return 0 };
    let commands = [
        ("&Restore", SC_RESTORE, w.restore.is_some()),
        ("Mi&nimize", SC_MINIMIZE, w.style & WS_MINIMIZEBOX != 0),
        ("Ma&ximize", SC_MAXIMIZE, w.style & WS_MAXIMIZEBOX != 0 && w.restore.is_none()),
        ("", 0, true),
        ("&Close\tAlt+F4", SC_CLOSE, true),
    ];
    if !menu::exists(w.system_menu) {
        let item = |(text, id, _): (&str, u32, bool)| {
            let flags = if id == 0 { menu::MF_SEPARATOR } else { 0 };
            menu::Item { id, text: text.into(), flags, sub: 0 }
        };
        w.system_menu = menu::add(commands.into_iter().map(item).collect());
    }
    for (_, id, on) in commands.into_iter().filter(|c| c.1 != 0 && c.1 != SC_CLOSE) {
        menu::with_item(w.system_menu, id, false, |it| {
            it.flags = it.flags & !menu::MF_GRAYED | if on { 0 } else { menu::MF_GRAYED };
        });
    }
    w.system_menu
}

/// Opens the system menu (the box at the left of the title bar).
fn open_system(s: &mut State, owner: u32) {
    let Some(w) = s.windows.get(&owner) else { return };
    let f = title_frame(w.style);
    let (px, top) = (w.x + f - 1, w.y + f);
    let menu = system_menu(s, owner);
    let (x, y) = place_menu(menu, px, top + CAPTION_H - 1, top);
    let levels = vec![Level { menu, x, y, hover: None }];
    s.popup = Some(Popup { owner, bar_menu: 0, bar_index: None, system: true, levels });
    touch();
}

/// Messages the menu owner receives when opening it (so the program can enable/check items).
pub(super) fn init_menu_msgs(owner: u32, bar: u32, popup: u32, idx: usize) {
    send(owner, WM_INITMENU, bar, 0);
    send(owner, WM_INITMENUPOPUP, popup, idx as u32);
}

/// The program runs a command while a screen opened by another is still up, although it cannot handle it.
static ONE_SCREEN_AT_A_TIME: AtomicBool = AtomicBool::new(false);

/// Changes for programs whose own errors would stop them.
pub fn set_quirks(module: &str) {
    // Civilization: every report keeps its picture in the same variable. A second report opened over the first with the
    // menu or a shortcut leaves there the one it has just deleted, and the game stops when the first is closed.
    let civ = module.eq_ignore_ascii_case("CIV");
    ONE_SCREEN_AT_A_TIME.store(civ, Ordering::Relaxed);
    // It also passes the pixels of a 2x2 mark of the World Map with 8 bits, saying that they have those of the screen.
    gdi32::IGNORE_COLOR_BITS.store(civ, Ordering::Relaxed);
}

/// Whether the menu and the shortcuts of `hwnd` have to wait for a screen without title bar to be closed.
fn commands_held(s: &State, hwnd: u32) -> bool {
    ONE_SCREEN_AT_A_TIME.load(Ordering::Relaxed)
        && s.windows
            .iter()
            .any(|(&h, w)| h != hwnd && w.visible && w.style & WS_CHILD == 0 && w.style & WS_CAPTION != WS_CAPTION)
}

/// The command of an accelerator, which works like choosing it in the menu of `hwnd`: the program is told that the menu
/// opens, so that it can disable items, and the command of a disabled one is not sent. Neither is any while the window is
/// disabled. `false`: the mouse is captured, and the key goes to the program as any other (Nitemare-3D leaves the full
/// screen with the same Alt+Enter that is its shortcut to enter it).
pub fn accelerator_command(hwnd: u32, cmd: u32) -> bool {
    let bar = {
        let s = STATE.lock().unwrap();
        let Some(w) = s.windows.get(&hwnd) else { return true };
        if s.capture != 0 {
            return false;
        }
        if !w.enabled || commands_held(&s, hwnd) {
            return true;
        }
        w.menu
    };
    let shows = |menu: u32| menu::with_item(menu, cmd, false, |_| ()).is_some();
    if bar != 0 && shows(bar) {
        let items = menu::items(bar);
        if let Some((i, it)) = items.iter().enumerate().find(|(_, it)| it.sub != 0 && shows(it.sub)) {
            init_menu_msgs(hwnd, bar, it.sub, i);
            let bar_item = menu::items(bar).get(i).map_or(0, |it| it.flags);
            let item = menu::with_item(it.sub, cmd, false, |it| it.flags).unwrap_or(0);
            if (bar_item | item) & (menu::MF_GRAYED | menu::MF_DISABLED) != 0 {
                return true;
            }
        }
    }
    send(hwnd, WM_COMMAND, cmd | (1 << 16), 0);
    true
}

/// Chooses item `i` of the innermost menu that shows it: a command, or its submenu.
fn choose(s: &mut State, level: usize, i: usize) {
    let Some((owner, system, menu)) =
        s.popup.as_ref().and_then(|p| p.levels.get(level).map(|l| (p.owner, p.system, l.menu)))
    else {
        return;
    };
    let Some(it) = menu::items(menu).get(i).cloned() else { return };
    if it.flags & (menu::MF_GRAYED | menu::MF_DISABLED | menu::MF_SEPARATOR) != 0 {
        return;
    }
    if it.sub != 0 {
        open_sub(s, level, i, true);
        return;
    }
    s.popup = None;
    let message = if system || it.id >= 0xF000 { WM_SYSCOMMAND } else { WM_COMMAND };
    post(s, owner, message, it.id & 0xFFFF, FROM_MENU);
}

/// Highlights item `i` of a level and shows its submenu, if it has one.
fn open_sub(s: &mut State, level: usize, i: usize, first: bool) {
    let Some(p) = s.popup.as_mut() else { return };
    p.levels.truncate(level + 1);
    let Some(lv) = p.levels.last_mut() else { return };
    lv.hover = Some(i);
    let items = menu::items(lv.menu);
    let Some(it) = items.get(i).filter(|it| it.sub != 0) else { return };
    let top: i32 = items[..i].iter().map(item_height).sum();
    let (x, y) = (lv.x + level_size(lv.menu).0 - 2, lv.y + top);
    let (x, y) = place_menu(it.sub, x, y, y + ROW_H + 4);
    p.levels.push(Level { menu: it.sub, x, y, hover: first.then_some(0) });
}

/// A key while a menu is open: arrows, Enter, Esc or the underlined letter of an item.
fn popup_key(s: &mut State, vk: u32) -> Option<(u32, u32, u32, usize)> {
    let p = s.popup.as_mut()?;
    let (owner, bar) = (p.owner, p.bar_index);
    let level = p.levels.len() - 1;
    let lv = &mut p.levels[level];
    let items = menu::items(lv.menu);
    let usable = |i: &usize| items[*i].flags & menu::MF_SEPARATOR == 0;
    touch();
    match vk {
        VK_ESCAPE => {
            p.levels.pop();
            if p.levels.is_empty() {
                s.popup = None;
            }
        }
        0x26 => {
            lv.hover =
                (0..lv.hover.unwrap_or(items.len())).rev().find(usable).or_else(|| (0..items.len()).rev().find(usable))
        }
        0x28 => {
            lv.hover =
                (lv.hover.map_or(0, |h| h + 1)..items.len()).find(usable).or_else(|| (0..items.len()).find(usable))
        }
        0x25 if level > 0 => {
            p.levels.pop();
        }
        0x25 | 0x27 => {
            if let (0x27, Some(i)) = (vk, lv.hover.filter(|&i| items[i].sub != 0)) {
                open_sub(s, level, i, true);
                return None;
            }
            let n = s.windows.get(&owner).map_or(0, |w| menu::items(w.menu).len());
            if let (Some(i), true) = (bar, n > 0) {
                let opened = open_bar(s, owner, if vk == 0x27 { (i + 1) % n } else { (i + n - 1) % n });
                hover_first(s);
                return opened;
            }
        }
        VK_RETURN => {
            if let Some(i) = lv.hover {
                choose(s, level, i);
            }
        }
        _ => {
            if let Some(i) = items.iter().position(|it| surface::item_letter(&it.text).map(u32::from) == Some(vk)) {
                choose(s, level, i);
            }
        }
    }
    None
}

/// Menu level and item under a point; the item is `None` over the edges.
fn popup_at(s: &State, x: i32, y: i32) -> Option<(usize, Option<usize>)> {
    let p = s.popup.as_ref()?;
    (0..p.levels.len()).rev().find_map(|i| {
        let lv = &p.levels[i];
        let (w, h) = level_size(lv.menu);
        let inside = x >= lv.x && x < lv.x + w && y >= lv.y && y < lv.y + h;
        inside.then(|| (i, level_item_at(lv.menu, y - lv.y)))
    })
}

/// The mouse moved with a menu open: highlights the item, or changes menu along the bar.
fn popup_move(s: &mut State, x: i32, y: i32) -> Option<(u32, u32, u32, usize)> {
    if let Some((level, item)) = popup_at(s, x, y) {
        let same = s.popup.as_ref().is_some_and(|p| p.levels[level].hover == item);
        match item {
            Some(i) if !same => open_sub(s, level, i, false),
            _ => {}
        }
        return None;
    }
    let (owner, index) = s.popup.as_ref().map(|p| (p.owner, p.bar_index))?;
    match hit(s, x, y) {
        Hit::MenuBar(h, i) if h == owner && index.is_some_and(|k| k != i) => {
            let has_sub = s.windows.get(&h).and_then(|w| menu::items(w.menu).get(i).map(|it| it.sub != 0));
            if has_sub == Some(true) { open_bar(s, h, i) } else { None }
        }
        _ => None,
    }
}

// ---- event processing ---------------------------------------------------------------------

/// The waits of the script also pass for a program that never rests, such as one with a timer of 1 ms.
fn wait_without_rest() {
    static SINCE: AtomicU32 = AtomicU32::new(0);
    const LONG: u32 = 100;
    static LEFT: AtomicU32 = AtomicU32::new(0);
    let (now, left) = (now_ms(), WAITS.load(Ordering::Relaxed));
    if LEFT.swap(left, Ordering::Relaxed) != left {
        SINCE.store(now, Ordering::Relaxed);
    } else if left > 0 && now.wrapping_sub(SINCE.load(Ordering::Relaxed)) >= LONG {
        take_wait();
    }
}

/// Drains the event queue generating messages and fires expired timers.
pub(super) fn pump() {
    crate::host::crash::report_if_requested();
    let tick = HOOK16.lock().unwrap().tick;
    if let Some(f) = tick {
        f();
    }
    if shot_mode() {
        wait_without_rest();
    }
    loop {
        if WAITS.load(Ordering::Relaxed) > 0 {
            break;
        }
        let Some(ev) = EVENTS.lock().unwrap().pop_front() else { break };
        handle(ev);
    }
    announce_active();
    scroll::repeat(&mut STATE.lock().unwrap(), CUR_X.load(Ordering::Relaxed), CUR_Y.load(Ordering::Relaxed));
    fire_timers();
}

/// The keyboard is with another program.
static AWAY: AtomicBool = AtomicBool::new(false);

/// Another program has the keyboard.
pub(super) fn away() -> bool {
    AWAY.load(Ordering::Relaxed)
}
/// Window that was last told it is the active one.
static ANNOUNCED: AtomicU32 = AtomicU32::new(0);
/// The windows of the program heard that it lost the keyboard.
static LOST: AtomicBool = AtomicBool::new(false);

/// Every top-level window hears that the program got or lost the keyboard, not only the active one: a game that pauses
/// with one message and continues with the other would stay paused if a message box got one of them.
fn tell_all(message: u32, on: u32) {
    let top: Vec<u32> = {
        let s = STATE.lock().unwrap();
        s.windows.iter().filter(|(_, w)| w.style & WS_CHILD == 0).map(|(&h, _)| h).collect()
    };
    for h in top {
        send(h, message, on, 0);
    }
}

/// Whether a message comes from the keyboard or the mouse.
pub(super) fn is_hand(message: u32) -> bool {
    matches!(message, 0x100..=0x109 | 0x200..=0x209)
}

/// Tells the windows of the program which one is active: games start, pause and continue with these messages.
fn announce_active() {
    const WM_ACTIVATE: u32 = 0x0006;
    const WM_ACTIVATEAPP: u32 = 0x001C;
    let now = {
        let s = STATE.lock().unwrap();
        let shown = s.windows.get(&s.active).is_some_and(|w| w.visible);
        if shown && !AWAY.load(Ordering::Relaxed) { s.active } else { 0 }
    };
    if super::is_saver() && ANNOUNCED.load(Ordering::Relaxed) != 0 {
        return; // it ends when it stops being the active one
    }
    let before = ANNOUNCED.swap(now, Ordering::Relaxed);
    if before == now {
        return;
    }
    if before != 0 {
        send(before, WM_ACTIVATE, 0, now);
        if now == 0 {
            LOST.store(true, Ordering::Relaxed);
            tell_all(WM_ACTIVATEAPP, 0);
        }
    }
    if now != 0 {
        if before == 0 && LOST.swap(false, Ordering::Relaxed) {
            tell_all(WM_ACTIVATEAPP, 1);
        } else if before == 0 {
            // The first time only the active window hears it. Windows tells all of them, but while the window is being
            // created; here it is later, and SimTower would bring its main window above its opening picture.
            send(now, WM_ACTIVATEAPP, 1, 0);
        }
        send(now, WM_ACTIVATE, 1, before);
    }
}

fn handle(ev: Ev) {
    if !matches!(ev, Ev::Move(..) | Ev::Over(_)) {
        touch();
    }
    match ev {
        Ev::Over(h) => OVER.store(h, Ordering::Relaxed),
        Ev::Focus(0) => {
            AWAY.store(true, Ordering::Relaxed);
            let mut s = STATE.lock().unwrap();
            s.popup = None;
            s.keys = [false; 256];
        }
        Ev::Focus(h) => {
            AWAY.store(false, Ordering::Relaxed);
            let mut s = STATE.lock().unwrap();
            if s.active != h && s.windows.get(&h).is_some_and(|w| w.enabled) {
                activate(&mut s, h);
            }
        }
        Ev::Place(h, [x, mut y, w, mut hh]) => {
            let resized = {
                let mut s = STATE.lock().unwrap();
                let Some(win) = s.windows.get_mut(&h) else { return };
                (y, hh) = (y + win.grip, hh - win.grip); // the program does not know about it
                let resized = (win.w, win.h) != (w, hh);
                if !resized {
                    (win.x, win.y) = (x, y);
                }
                resized
            };
            if resized {
                let (w, hh) = super::limits(h).clamp(w, hh);
                super::MoveWindow(h, x, y, w, hh, 1);
            }
        }
        Ev::System(h, command) => {
            let mut s = STATE.lock().unwrap();
            if s.windows.get(&h).is_some_and(|w| w.enabled) {
                post(&mut s, h, WM_SYSCOMMAND, command, 0);
            }
        }
        Ev::Press(text) => {
            let at = {
                let s = STATE.lock().unwrap();
                let found = s.windows.iter().filter(|(_, w)| {
                    w.style & WS_CHILD != 0
                        && w.visible
                        && w.enabled
                        && text::strip_mnemonic(&w.title).eq_ignore_ascii_case(&text::to_ansi(&text))
                });
                let front = found.max_by_key(|&(&h, _)| s.windows.get(&top_of(&s, h)).map_or(0, |t| t.z));
                front.map(|(&h, w)| {
                    let (x, y) = client_origin(&s, h);
                    (x + w.cw / 2, y + w.ch / 2)
                })
            };
            let Some((x, y)) = at else {
                eprintln!("[script] no button {text:?}");
                return;
            };
            // the game looks at where the pointer was some messages ago: one step at a time
            let mut q = EVENTS.lock().unwrap();
            for e in [
                Ev::Wait(4),
                Ev::Up(0),
                Ev::Wait(3),
                Ev::Down(0),
                Ev::Wait(3),
                Ev::Move(x, y),
                Ev::Wait(3),
                Ev::Move(x - 1, y),
            ] {
                q.push_front(e);
            }
        }
        Ev::Wait(n) => WAITS.store(n, Ordering::Relaxed),
        Ev::Shot(n) => {
            if let Some(base) = capture_file() {
                let stem = base.strip_suffix(".png").unwrap_or(&base);
                dump_screenshot(&format!("{stem}-{n}.png"));
            }
        }
        Ev::Move(x, y) => {
            CUR_X.store(x, Ordering::Relaxed);
            CUR_Y.store(y, Ordering::Relaxed);
            let mut s = STATE.lock().unwrap();
            if s.resize.is_some() {
                touch(); // the frame follows the pointer
                return; // the size only changes when the button is released
            }
            if let Some((h, dx, dy)) = s.drag {
                touch();
                if let Some(w) = s.windows.get_mut(&h) {
                    w.x = x - dx;
                    w.y = y - dy;
                }
                return;
            }
            if s.popup.is_some() {
                let pending = popup_move(&mut s, x, y);
                drop(s);
                if let Some((h, bar, sub, i)) = pending {
                    init_menu_msgs(h, bar, sub, i);
                }
                return;
            }
            if scroll::drag(&mut s, x, y) {
                return;
            }
            cursor::set_frame(frame_cursor(&s, x, y));
            if let Some(t) = mouse_target(&s, x, y) {
                let lp = mouse_lparam(&s, t, x, y);
                let f = mk_flags(&s);
                // merges consecutive moves
                if let Some(last) = s.queue.back_mut()
                    && last.hwnd == t
                    && last.message == WM_MOUSEMOVE
                {
                    *last = Msg { hwnd: t, message: WM_MOUSEMOVE, wparam: f, lparam: lp };
                    return;
                }
                post(&mut s, t, WM_MOUSEMOVE, f, lp);
            }
        }
        Ev::Wheel(down) => {
            let mut s = STATE.lock().unwrap();
            let over = mouse_target(&s, CUR_X.load(Ordering::Relaxed), CUR_Y.load(Ordering::Relaxed));
            if over.is_some_and(|h| help::owns(&s, h)) {
                help::wheel(&mut s, down);
            }
        }
        Ev::Rel(dx, dy) => {
            // applied here, in order with the program's SetCursorPos, so that no recentering is lost
            let x = (CUR_X.load(Ordering::Relaxed) + dx).clamp(0, super::desktop_w() as i32 - 1);
            let y = (CUR_Y.load(Ordering::Relaxed) + dy).clamp(0, super::desktop_h() as i32 - 1);
            handle(Ev::Move(x, y));
        }
        Ev::Down(b) => on_button(b, true),
        Ev::Up(b) => on_button(b, false),
        Ev::KeyDown(vk, sc) => on_key(vk, true, sc),
        Ev::KeyUp(vk, sc) => on_key(vk, false, sc),
        Ev::Char(_) if MENU_KEY.load(Ordering::Relaxed) => {} // the key was for the menu
        Ev::Char(c) => {
            let (target, _) = {
                let s = STATE.lock().unwrap();
                (if s.focus != 0 { s.focus } else { s.active }, 0)
            };
            if target != 0 {
                let mut s = STATE.lock().unwrap();
                post(&mut s, target, WM_CHAR, c, 1);
            }
        }
    }
}

/// The window being moved by its title bar, for a host that can leave it to the window manager.
pub fn dragged() -> Option<u32> {
    STATE.lock().unwrap().drag.map(|d| d.0)
}

/// Cursor over the frame of a window: the arrows of the sides that would move (0 = over a client area).
fn frame_cursor(s: &State, x: i32, y: i32) -> u32 {
    if s.capture != 0 {
        return 0;
    }
    let h = match hit(s, x, y) {
        Hit::Client(_) => return 0,
        Hit::Frame(h) => h,
        _ => return cursor::ARROW,
    };
    match Resize::start(s, h, x, y) {
        Some(r) if (r.left && r.top) || (r.right && r.bottom) => cursor::SIZE_NWSE,
        Some(r) if (r.right && r.top) || (r.left && r.bottom) => cursor::SIZE_NESW,
        Some(r) if r.left || r.right => cursor::SIZE_WE,
        Some(_) => cursor::SIZE_NS,
        None => cursor::ARROW,
    }
}

fn button_msgs(b: u32) -> (u32, u32, u32, u32) {
    // (MK mask, DOWN, UP, DBLCLK)
    match b {
        0 => (MK_LBUTTON, 0x201, 0x202, 0x203),
        2 => (MK_RBUTTON, 0x204, 0x205, 0x206),
        _ => (MK_MBUTTON, 0x207, 0x208, 0x209),
    }
}

/// Within this distance of a corner, the drag moves both sides.
const CORNER: i32 = 16;
pub(super) const MIN_W: i32 = 120;
pub(super) const MIN_H: i32 = 80;

/// Frame drag: which sides move and the geometry at the start.
#[derive(Clone, Copy)]
pub(super) struct Resize {
    pub(super) hwnd: u32,
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
    start: (i32, i32),
    rect: (i32, i32, i32, i32),
    limits: Limits,
}

impl Resize {
    /// `None` if the window is not resizable.
    fn start(s: &State, hwnd: u32, x: i32, y: i32) -> Option<Resize> {
        let w = s.windows.get(&hwnd)?;
        if w.style & WS_THICKFRAME == 0 {
            return None;
        }
        let (ox, oy) = if w.style & WS_CHILD != 0 { client_origin(s, w.parent) } else { (0, 0) };
        let (sx, sy) = (x, y);
        let (x, y) = (x - ox, y - oy);
        let (dl, dr, dt, db) = (x - w.x, w.x + w.w - x, y - w.y, w.y + w.h - y);
        let near_x = dl < CORNER || dr <= CORNER;
        let near_y = dt < CORNER || db <= CORNER;
        let (left, right) = (dl < BORDER || (near_y && dl < CORNER), dr <= BORDER || (near_y && dr <= CORNER));
        let (top, bottom) = (dt < BORDER || (near_x && dt < CORNER), db <= BORDER || (near_x && db <= CORNER));
        // The empty area of the menu bar also counts as frame, but it is not an edge.
        (left || right || top || bottom).then_some(Resize {
            hwnd,
            left,
            right,
            top,
            bottom,
            start: (sx, sy),
            rect: (w.x, w.y, w.w, w.h),
            limits: Limits::NONE,
        })
    }

    /// New geometry with the cursor at (x, y); the opposite side stays still even at minimum size.
    pub(super) fn geometry(&self, x: i32, y: i32) -> (i32, i32, i32, i32) {
        let (mut l, mut t, w, h) = self.rect;
        let (dx, dy) = (x - self.start.0, y - self.start.1);
        let (r, b) = (l + w, t + h);
        let (dw, dh) = (if self.left { -dx } else { dx }, if self.top { -dy } else { dy });
        let nw = if self.left || self.right { self.limits.clamp(w + dw, h).0 } else { w };
        let nh = if self.top || self.bottom { self.limits.clamp(w, h + dh).1 } else { h };
        if self.left {
            l = r - nw;
        }
        if self.top {
            t = b - nh;
        }
        (l, t, nw, nh)
    }
}

/// Moves a window by the title bar it draws by itself, the part inside its client area.
fn drag_by_own_title(x: i32, y: i32) -> bool {
    let window = {
        let s = STATE.lock().unwrap();
        match hit(&s, x, y) {
            Hit::Client(h) if s.popup.is_none() && s.capture == 0 => h,
            _ => return false,
        }
    };
    if !super::own_title_at(window, x, y) {
        return false;
    }
    let s = &mut *STATE.lock().unwrap();
    let Some((wx, wy)) = s.windows.get(&window).map(|w| (w.x, w.y)) else { return false };
    activate(s, window);
    s.drag = Some((window, x - wx, y - wy));
    true
}

fn on_button(b: u32, down: bool) {
    let (mk, m_down, m_up, m_dbl) = button_msgs(b);
    let (x, y) = (CUR_X.load(Ordering::Relaxed), CUR_Y.load(Ordering::Relaxed));
    if down {
        BUTTONS.fetch_or(mk, Ordering::Relaxed);
    } else {
        BUTTONS.fetch_and(!mk, Ordering::Relaxed);
    }
    let mut pending_init: Option<(u32, u32, u32, usize)> = None;
    if down && b == 0 && drag_by_own_title(x, y) {
        return;
    }
    let mut inside = 0; // the window pressed, which may be inside another with a title bar
    let mut sizing: Option<u32> = None; // window being resized, to be asked for its limits
    let mut toggle: Option<u32> = None; // window to maximize or restore once the lock is released
    {
        let mut s = STATE.lock().unwrap();
        if !down {
            // As on Windows of the era, a single WM_SIZE on release: programs recreate bitmaps on each message,
            // and one per mouse move exhausts the memory of 16-bit games.
            if let Some(r) = s.resize.take() {
                drop(s);
                let (nx, ny, nw, nh) = r.geometry(x, y);
                super::MoveWindow(r.hwnd, nx, ny, nw, nh, 1);
                return;
            }
            if s.drag.take().is_some() || scroll::release(&mut s) {
                return;
            }
            if s.popup.is_some() {
                // press, drag to the item and release chooses it, as well as two separate clicks
                if let Some((level, Some(i))) = popup_at(&s, x, y) {
                    choose(&mut s, level, i);
                }
                return;
            }
            if let Some(t) = mouse_target(&s, x, y) {
                let lp = mouse_lparam(&s, t, x, y);
                let f = mk_flags(&s);
                post(&mut s, t, m_up, f, lp);
            }
            return;
        }
        let mut closed = None; // menu that this click closes
        if s.popup.is_some() {
            if popup_at(&s, x, y).is_some() {
                return; // the item is chosen on release
            }
            closed = s.popup.take().map(|p| (p.owner, p.bar_index));
        }
        // with capture active the click goes straight to the captured window
        if s.capture != 0 {
            if let Some(t) = mouse_target(&s, x, y) {
                let lp = mouse_lparam(&s, t, x, y);
                let f = mk_flags(&s);
                post(&mut s, t, m_down, f, lp);
            }
            return;
        }
        if super::trace() {
            eprintln!("[input] click at ({x},{y}) -> {:x?}; capture={:#x}", hit(&s, x, y), s.capture);
        }
        // a disabled window ignores the mouse: a dialog box of its program is open
        if let Hit::Caption(h) | Hit::Button(h, _) | Hit::Frame(h) | Hit::MenuBar(h, _) = hit(&s, x, y)
            && s.windows.get(&h).is_some_and(|w| !w.enabled)
        {
            return;
        }
        if let Hit::Caption(h) | Hit::Button(h, _) | Hit::Frame(h) | Hit::Client(h) | Hit::Scroll(h, _) = hit(&s, x, y)
        {
            inside = h;
        }
        match hit(&s, x, y) {
            Hit::None => {}
            Hit::Frame(h) => {
                activate(&mut s, h);
                if !s.windows[&h].minimized {
                    s.resize = Resize::start(&s, h, x, y);
                    sizing = s.resize.is_some().then_some(h);
                }
            }
            Hit::Caption(h) => {
                activate(&mut s, h);
                // a double click on the title bar maximizes or restores the window
                let now = now_ms();
                let double = s.last_click.0 == h
                    && s.last_click.1 == b
                    && now.wrapping_sub(s.last_click.2) < 500
                    && (s.last_click.3 - x).abs() < 4
                    && (s.last_click.4 - y).abs() < 4;
                s.last_click = (h, b, now, x, y);
                if s.windows[&h].minimized {
                    if double {
                        post(&mut s, h, WM_SYSCOMMAND, SC_RESTORE, 0);
                    }
                } else if double && s.windows[&h].style & WS_MAXIMIZEBOX != 0 {
                    s.last_click = (0, 0, 0, 0, 0);
                    toggle = Some(h);
                } else if s.windows[&h].restore.is_none() {
                    let w = &s.windows[&h];
                    s.drag = Some((h, x - w.x, y - w.y));
                }
            }
            Hit::Button(h, surface::Button::System) => {
                activate(&mut s, h);
                let now = now_ms();
                let double = s.last_click.0 == h && now.wrapping_sub(s.last_click.2) < 500;
                s.last_click = (h, b, now, x, y);
                if double {
                    post(&mut s, h, WM_SYSCOMMAND, SC_CLOSE, 0);
                } else if closed != Some((h, None)) {
                    open_system(&mut s, h);
                }
            }
            Hit::Button(h, kind) => {
                activate(&mut s, h);
                let zoomed = s.windows[&h].restore.is_some();
                let command = match kind {
                    surface::Button::Minimize => SC_MINIMIZE,
                    _ if zoomed => SC_RESTORE,
                    _ => SC_MAXIMIZE,
                };
                post(&mut s, h, WM_SYSCOMMAND, command, 0);
            }
            Hit::MenuBar(h, i) => {
                activate(&mut s, h);
                if closed != Some((h, Some(i))) {
                    pending_init = open_bar(&mut s, h, i);
                }
            }
            Hit::Scroll(t, bar) => {
                let top = top_of(&s, t);
                if s.windows[&top].enabled {
                    activate(&mut s, top);
                    if b == 0 {
                        scroll::press(&mut s, t, bar, x, y);
                    }
                }
            }
            Hit::Client(t) => {
                let top = top_of(&s, t);
                if !s.windows[&top].enabled {
                    return; // a dialog box is open: only it takes the mouse
                }
                activate(&mut s, top);
                let info = s.windows.get(&t).map(|w| {
                    (
                        w.kind,
                        w.enabled,
                        s.classes.get(&w.class).map_or(w.kind == "listbox", |c| c.raw[0] & CS_DBLCLKS != 0),
                    )
                });
                if let Some((kind, enabled, dbl_ok)) = info {
                    if matches!(kind, "edit" | "button" | "listbox" | "combobox") && enabled || s.focus == 0 {
                        s.focus = t;
                    }
                    let now = now_ms();
                    let is_dbl = dbl_ok
                        && s.last_click.0 == t
                        && s.last_click.1 == b
                        && now.wrapping_sub(s.last_click.2) < 500
                        && (s.last_click.3 - x).abs() < 4
                        && (s.last_click.4 - y).abs() < 4;
                    s.last_click = (t, b, now, x, y);
                    if enabled {
                        let lp = mouse_lparam(&s, t, x, y);
                        let f = mk_flags(&s);
                        post(&mut s, t, if is_dbl { m_dbl } else { m_down }, f, lp);
                    }
                }
            }
        }
    }
    mdi::pressed(inside);
    combo::pressed(inside);
    if let Some((h, bar, sub, i)) = pending_init {
        init_menu_msgs(h, bar, sub, i);
    }
    if let Some(h) = toggle {
        super::toggle_maximized(h);
    }
    if let Some(h) = sizing {
        let limits = super::limits(h);
        if let Some(r) = &mut STATE.lock().unwrap().resize {
            r.limits = limits;
        }
    }
}

/// Keypad digit of a navigation key (the keypad layout: 7 8 9 / 4 5 6 / 1 2 3).
fn keypad_digit(vk: u32) -> Option<u32> {
    Some(match vk {
        0x24 => b'7', // Home
        0x26 => b'8', // Up
        0x21 => b'9', // Page Up
        0x25 => b'4', // Left
        0x0C => b'5', // Clear (keypad 5 without NumLock)
        0x27 => b'6', // Right
        0x23 => b'1', // End
        0x28 => b'2', // Down
        0x22 => b'3', // Page Down
        _ => return None,
    } as u32)
}

fn vk_index(vk: u32) -> usize {
    (vk & 0xFF) as usize
}

/// Scan code (PC/AT set 1) and extended key flag of a virtual key, for when
/// the key sender did not provide it (test scripts, browser). Programs like Civilization use
/// this to tell the numeric keypad arrows apart.
pub fn default_scan(vk: u32) -> (u32, u32) {
    const ROW_Q: &[u8] = b"QWERTYUIOP";
    const ROW_A: &[u8] = b"ASDFGHJKL";
    const ROW_Z: &[u8] = b"ZXCVBNM";
    let c = vk as u8;
    if let Some(i) = ROW_Q.iter().position(|&k| k as u32 == vk) {
        return (0x10 + i as u32, 0);
    }
    if let Some(i) = ROW_A.iter().position(|&k| k as u32 == vk) {
        return (0x1E + i as u32, 0);
    }
    if let Some(i) = ROW_Z.iter().position(|&k| k as u32 == vk) {
        return (0x2C + i as u32, 0);
    }
    match vk {
        0x31..=0x39 => (0x02 + (c - 0x31) as u32, 0),
        0x30 => (0x0B, 0),
        0x70..=0x79 => (0x3B + (vk - 0x70), 0),
        0x7A => (0x57, 0),
        0x7B => (0x58, 0),
        0x60 => (0x52, 0),
        0x61 => (0x4F, 0),
        0x62 => (0x50, 0),
        0x63 => (0x51, 0),
        0x64 => (0x4B, 0),
        0x65 => (0x4C, 0),
        0x66 => (0x4D, 0),
        0x67 => (0x47, 0),
        0x68 => (0x48, 0),
        0x69 => (0x49, 0),
        0x6A => (0x37, 0),
        0x6B => (0x4E, 0),
        0x6D => (0x4A, 0),
        0x6E => (0x53, 0),
        0x6F => (0x35, 1),
        0x25 => (0x4B, 1),
        0x26 => (0x48, 1),
        0x27 => (0x4D, 1),
        0x28 => (0x50, 1),
        0x24 => (0x47, 1),
        0x23 => (0x4F, 1),
        0x21 => (0x49, 1),
        0x22 => (0x51, 1),
        0x2D => (0x52, 1),
        0x2E => (0x53, 1),
        0x0D => (0x1C, 0),
        0x1B => (0x01, 0),
        0x20 => (0x39, 0),
        0x09 => (0x0F, 0),
        0x08 => (0x0E, 0),
        0x10 => (0x2A, 0),
        0x11 => (0x1D, 0),
        0x12 => (0x38, 0),
        _ => (0, 0),
    }
}

/// A key that the program itself presses (see `play_journal`), as if it came from the keyboard.
pub fn play_key(vk: u32, down: bool) {
    on_key(vk, down, 0);
}

fn on_key(vk: u32, down: bool, explicit: u32) {
    if down && combo::takes_key(vk) {
        return;
    }
    let mut dialog_action: Option<(u32, u32)> = None; // (dialog, command id)
    {
        let mut s = STATE.lock().unwrap();
        let was = s.keys[vk_index(vk)];
        s.keys[vk_index(vk)] = down;
        let target = if s.focus != 0 && s.windows.contains_key(&s.focus) { s.focus } else { s.active };
        if target == 0 {
            return;
        }
        if down {
            MENU_KEY.store(s.popup.is_some(), Ordering::Relaxed);
        }
        if s.popup.is_some() {
            let pending = if down { popup_key(&mut s, vk) } else { None };
            drop(s);
            if let Some((h, bar, sub, i)) = pending {
                init_menu_msgs(h, bar, sub, i);
            }
            return;
        }
        // Alt+letter opens a menu of the active window; Alt+F4 closes it
        if down && s.keys[VK_MENU as usize] && vk != VK_MENU {
            let top = top_of(&s, s.active);
            let Some(w) = s.windows.get(&top).filter(|w| w.enabled) else { return };
            let item = menu::items(w.menu).iter().position(|it| surface::mnemonic(&it.text).map(u32::from) == Some(vk));
            if let Some(i) = item {
                let pending = open_bar(&mut s, top, i);
                hover_first(&mut s);
                drop(s);
                if let Some((h, bar, sub, i)) = pending {
                    init_menu_msgs(h, bar, sub, i);
                }
                return;
            }
            if vk == 0x73 {
                post(&mut s, top, WM_SYSCOMMAND, SC_CLOSE, 0);
                return;
            }
        }
        // Dialog keys: Enter/Esc/Tab, handled before delivering the key.
        if down {
            let top = top_of(&s, target);
            let is_dialog = s.windows.get(&top).is_some_and(|w| w.class == DIALOG_CLASS);
            if is_dialog {
                match dialog_key(&mut s, top, vk) {
                    DialogKey::Command(id) => dialog_action = Some((top, id)),
                    DialogKey::Moved => return,
                    DialogKey::Other => {}
                }
            }
        }
        if dialog_action.is_none() {
            let (scan, ext) =
                if explicit & 0x8000_0000 != 0 { (explicit & 0xFF, (explicit >> 8) & 1) } else { default_scan(vk) };
            let base = 1 | (scan << 16) | (ext << 24);
            let (m, lp) = if down {
                (WM_KEYDOWN, base | if was { 1 << 30 } else { 0 })
            } else {
                (WM_KEYUP, base | (1 << 30) | (1 << 31))
            };
            post(&mut s, target, m, vk, lp);
            // Win16 games (Civilization) move with the keypad digits, which arrive as WM_CHAR with
            // NumLock on. The arrows and the keypad without NumLock also type the digit there, as
            // long as the focus is the program's own window (in a text box they stay arrows). Not in Visual Basic,
            // whose programs get the arrows by themselves: in Mordor the digits are other commands.
            if down && let Some(digit) = keypad_digit(vk) {
                let is_basic = |w: &Window| w.class.get(..7).is_some_and(|c| c.eq_ignore_ascii_case("thunder"));
                let own = s
                    .windows
                    .get(&target)
                    .is_some_and(|w| w.is16 && w.kind.is_empty() && w.class != DIALOG_CLASS && !is_basic(w));
                if own {
                    post(&mut s, target, WM_CHAR, digit, base);
                }
            }
        }
    }
    if let Some((dlg, id)) = dialog_action {
        dialog_command(dlg, id);
    }
}

/// What a key does in a dialog box.
enum DialogKey {
    /// Enter and Esc: the command of a button.
    Command(u32),
    /// Tab: the keyboard went to another control.
    Moved,
    Other,
}

fn dialog_key(s: &mut State, dlg: u32, vk: u32) -> DialogKey {
    match vk {
        VK_RETURN => {
            let def = s.windows.values().find(|w| w.parent == dlg && w.kind == "button" && w.style & 0xF == 1);
            DialogKey::Command(def.map_or(1, |w| w.id))
        }
        VK_ESCAPE => DialogKey::Command(2),
        VK_TAB => {
            let mut tabs: Vec<u32> = s
                .windows
                .iter()
                .filter(|(_, w)| w.parent == dlg && w.style & WS_TABSTOP != 0 && w.enabled && w.visible)
                .map(|(&h, _)| h)
                .collect();
            tabs.sort();
            if let Some(pos) = tabs.iter().position(|&h| h == s.focus) {
                let step = if s.keys[VK_SHIFT as usize] { tabs.len() - 1 } else { 1 };
                let next = tabs[(pos + step) % tabs.len()];
                super::tab_focus(s, next);
            } else if let Some(&f) = tabs.first() {
                super::tab_focus(s, f);
            }
            DialogKey::Moved
        }
        _ => DialogKey::Other,
    }
}

/// The notification comes from the control with that id (lParam = its handle), which programs may check to tell a button
/// from a menu or an accelerator.
fn dialog_command(dlg: u32, id: u32) {
    let from = |(_, w): &(&u32, &Window)| w.parent == dlg && w.id == id && w.enabled;
    let ctl = STATE.lock().unwrap().windows.iter().find(from).map_or(0, |(&h, _)| h);
    send(dlg, WM_COMMAND, id & 0xFFFF, ctl);
}

/// IsDialogMessage: Enter, Esc and Tab for a window whose program asks for the keys of a dialog box. The boxes on top of
/// the others never come here with them, as the keyboard already did the same.
pub fn key_for_dialog(dlg: u32, hwnd: u32, vk: u32) -> bool {
    const WM_GETDLGCODE: u32 = 0x87;
    const WANTS_ALL: u32 = 4;
    const WANTS_TAB: u32 = 2;
    if !matches!(vk, VK_RETURN | VK_ESCAPE | VK_TAB) {
        return false;
    }
    let wants = send(hwnd, WM_GETDLGCODE, 0, 0);
    if wants & WANTS_ALL != 0 || vk == VK_TAB && wants & WANTS_TAB != 0 {
        return false;
    }
    let key = dialog_key(&mut STATE.lock().unwrap(), dlg, vk);
    match key {
        DialogKey::Command(id) => dialog_command(dlg, id),
        DialogKey::Moved => {}
        DialogKey::Other => return false,
    }
    true
}

// ---- timers -------------------------------------------------------------------------------

pub(super) struct Timer {
    pub hwnd: u32,
    pub id: u32,
    pub interval: u32,
    pub due: u32,
    pub proc_: u32,
}

fn fire_timers() {
    let now = now_ms();
    let mut s = STATE.lock().unwrap();
    let mut fire = Vec::new();
    for t in s.timers.iter_mut() {
        if now.wrapping_sub(t.due) < 0x8000_0000 {
            t.due = now + t.interval;
            fire.push(Msg { hwnd: t.hwnd, message: WM_TIMER, wparam: t.id, lparam: t.proc_ });
        }
    }
    for m in fire {
        // at most one pending WM_TIMER per timer
        if !s.timer_msgs.iter().any(|q| q.hwnd == m.hwnd && q.wparam == m.wparam) {
            s.timer_msgs.push_back(m);
        }
    }
}

// ---- exported API -------------------------------------------------------------------------

#[allow(non_snake_case)]
pub extern "stdcall" fn SetTimer(hwnd: u32, id: u32, ms: u32, proc_: u32) -> u32 {
    let mut s = STATE.lock().unwrap();
    let id = if hwnd == 0 && id == 0 {
        (0x1000..0xFFFF).find(|id| !s.timers.iter().any(|t| t.hwnd == 0 && t.id == *id)).unwrap_or(0)
    } else {
        id
    };
    s.timers.retain(|t| !(t.hwnd == hwnd && t.id == id));
    let interval = ms.max(10);
    let due = now_ms() + interval;
    s.timers.push(Timer { hwnd, id, interval, due, proc_ });
    id
}

#[allow(non_snake_case)]
pub extern "stdcall" fn KillTimer(hwnd: u32, id: u32) -> i32 {
    let mut s = STATE.lock().unwrap();
    let n = s.timers.len();
    s.timers.retain(|t| !(t.hwnd == hwnd && t.id == id));
    s.timer_msgs.retain(|m| !(m.hwnd == hwnd && m.wparam == id));
    (s.timers.len() != n) as i32
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn GetCursorPos(pt: *mut i32) -> i32 {
    unsafe {
        *pt = CUR_X.load(Ordering::Relaxed);
        *pt.add(1) = CUR_Y.load(Ordering::Relaxed);
        1
    }
}

fn key_down(vk: u32) -> bool {
    match vk {
        1 => BUTTONS.load(Ordering::Relaxed) & MK_LBUTTON != 0,
        2 => BUTTONS.load(Ordering::Relaxed) & MK_RBUTTON != 0,
        4 => BUTTONS.load(Ordering::Relaxed) & MK_MBUTTON != 0,
        _ => STATE.lock().unwrap().keys[vk_index(vk)],
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn SetFocus(hwnd: u32) -> u32 {
    let old = {
        let mut s = STATE.lock().unwrap();
        if !s.windows.contains_key(&hwnd) {
            return 0;
        }
        let top = top_of(&s, hwnd);
        if top != s.active && s.windows.get(&top).is_some_and(|w| w.visible) {
            activate(&mut s, top); // the focus only exists inside the active window
        }
        std::mem::replace(&mut s.focus, hwnd)
    };
    if old != hwnd {
        if old != 0 {
            send(old, WM_KILLFOCUS, hwnd, 0);
        }
        send(hwnd, WM_SETFOCUS, old, 0);
    }
    old
}

#[allow(non_snake_case)]
pub extern "stdcall" fn SetCapture(hwnd: u32) -> u32 {
    std::mem::replace(&mut STATE.lock().unwrap().capture, hwnd)
}

#[allow(non_snake_case)]
pub extern "stdcall" fn ReleaseCapture() -> i32 {
    STATE.lock().unwrap().capture = 0;
    1
}

// ---- accelerators -------------------------------------------------------------------------

/// Virtual key pressed (for the Win16 layer and accelerators).
pub fn input_key_down(vk: i32) -> bool {
    key_down(vk as u32)
}

/// The same, for GetAsyncKeyState: also what has arrived and was not taken yet, for a program that waits for a key
/// without asking for messages.
pub fn input_key_down_now(vk: i32) -> bool {
    let events = EVENTS.lock().unwrap();
    let last = if WAITS.load(Ordering::Relaxed) == 0 { last_change(&events, vk as u32) } else { None };
    drop(events);
    last.unwrap_or_else(|| key_down(vk as u32))
}

/// Whether the key, or button of the mouse, ends up pressed; `None` when nothing happens to it.
fn last_change(events: &VecDeque<Ev>, vk: u32) -> Option<bool> {
    let button = |b: &u32| match b {
        0 => 1,
        2 => 2,
        _ => 4,
    };
    let soon = events.iter().take_while(|e| !matches!(e, Ev::Wait(_)));
    soon.filter_map(|e| match e {
        Ev::KeyDown(k, _) if *k == vk => Some(true),
        Ev::KeyUp(k, _) if *k == vk => Some(false),
        Ev::Down(b) if button(b) == vk => Some(true),
        Ev::Up(b) if button(b) == vk => Some(false),
        Ev::Focus(0) => Some(false),
        _ => None,
    })
    .last()
}

#[cfg(test)]
mod key_tests {
    use super::{Ev, last_change};

    #[test]
    fn keys_not_taken_yet_already_count() {
        let events = [Ev::KeyDown(0x20, 0), Ev::Down(0), Ev::KeyUp(0x20, 0), Ev::Wait(1), Ev::Down(1)].into();
        assert_eq!([0x20, 1, 2, 0x41].map(|vk| last_change(&events, vk)), [Some(false), Some(true), None, None]);
    }
}

#[cfg(test)]
mod resize_tests {
    use super::{Limits, Resize};

    fn r(left: bool, right: bool, top: bool, bottom: bool) -> Resize {
        Resize { hwnd: 1, left, right, top, bottom, start: (0, 0), rect: (100, 100, 300, 200), limits: Limits::NONE }
    }

    #[test]
    fn bottom_right_corner_only_changes_size() {
        assert_eq!(r(false, true, false, true).geometry(50, 20), (100, 100, 350, 220));
    }

    #[test]
    fn left_edge_moves_origin_and_respects_minimum() {
        assert_eq!(r(true, false, false, false).geometry(-40, 0), (60, 100, 340, 200));
        assert_eq!(r(true, false, false, false).geometry(1000, 0), (280, 100, 120, 200));
    }

    #[test]
    fn the_program_may_limit_the_size() {
        let mut r = r(true, false, false, true);
        r.limits.max = (350, 250);
        assert_eq!(r.geometry(-500, 500), (50, 100, 350, 250));
    }
}
