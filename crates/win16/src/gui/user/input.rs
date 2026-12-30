//! Input: events from the viewer (or from an `--events` script) become Windows messages.
//!
//! Protocol (one line per event):
//!   `m X Y`  mouse at desktop (X, Y)   `d B` / `u B`  button B (0 left, 1 middle, 2 right) down/up
//!   `kd VK` / `ku VK`  virtual key      `ch C`  character   `wait N`  (script only) wait N frames

use super::*;

use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};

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
    /// (script only) Chooses what starts a game in the menu of the front window; F2 when there is no such command.
    Start,
    /// (script only) A click in the front window, in hundredths of its width and of its height.
    Click(i32, i32),
    Wait(u32),
    /// Intermediate capture: saves `<--shot without .png>-N.png` and continues running.
    Shot(u32),
}

pub(super) static EVENTS: Mutex<VecDeque<Ev>> = Mutex::new(VecDeque::new());

static VERSION: AtomicU64 = AtomicU64::new(1);

pub(super) static CUR_X: AtomicI32 = AtomicI32::new(0);

pub(super) static CUR_Y: AtomicI32 = AtomicI32::new(0);

pub(super) static BUTTONS: AtomicU32 = AtomicU32::new(0);

static CAPTURE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Runs without windows and saves this picture at the end.
pub fn set_capture(file: std::path::PathBuf) {
    let _ = CAPTURE.set(file);
}

pub(super) fn capture_file() -> Option<String> {
    CAPTURE.get().map(|file| file.to_string_lossy().into_owned())
}

/// Whether it runs without windows, for a picture.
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
    skip::picture(VERSION.load(Ordering::Relaxed) + ((crate::vga::version() as u64) << 32))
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
            ("start", []) => Ev::Start,
            ("click", [x, y]) => Ev::Click(*x as i32, *y as i32),
            ("wait", [w]) => Ev::Wait(*w as u32),
            ("shot", [n]) => Ev::Shot(*n as u32),
            _ => continue,
        };
        q.push_back(ev);
    }
}

pub(super) fn post(s: &mut State, hwnd: u32, message: u32, wparam: u32, lparam: u32) {
    s.queue.push_back(Msg { hwnd, message, wparam, lparam });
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

pub(super) fn handle(ev: Ev) {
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
        Ev::Start => {
            let found = {
                let s = STATE.lock().unwrap();
                let front = front_window(&s).filter(|h| s.windows[h].enabled);
                front.map(|h| (h, starting_command(s.windows[&h].menu, 0)))
            };
            match found {
                Some((h, Some(item))) => {
                    eprintln!("[script] start: {}", item.text);
                    post(&mut STATE.lock().unwrap(), h, WM_COMMAND, item.id & 0xFFFF, FROM_MENU);
                }
                _ => {
                    const VK_F2: u32 = 0x71;
                    eprintln!("[script] start: F2");
                    let mut q = EVENTS.lock().unwrap();
                    q.push_front(Ev::KeyUp(VK_F2, 0));
                    q.push_front(Ev::Wait(2));
                    q.push_front(Ev::KeyDown(VK_F2, 0));
                }
            }
        }
        Ev::Click(across, down) => {
            let at = {
                let s = STATE.lock().unwrap();
                front_window(&s).map(|h| {
                    let ((x, y), w) = (client_origin(&s, h), &s.windows[&h]);
                    (x + w.cw * across / 100, y + w.ch * down / 100)
                })
            };
            if let Some((x, y)) = at {
                let mut q = EVENTS.lock().unwrap();
                for e in [Ev::Up(0), Ev::Wait(3), Ev::Down(0), Ev::Wait(3), Ev::Move(x, y)] {
                    q.push_front(e);
                }
            }
        }
        Ev::Wait(n) => WAITS.store(n, Ordering::Relaxed),
        Ev::Shot(n) => {
            if let Some(base) = capture_file() {
                let stem = base.strip_suffix(".png").unwrap_or(&base);
                dump_screenshot(&format!("{stem}-{n}.png"));
                let s = STATE.lock().unwrap();
                if let Some(w) = front_window(&s).map(|h| &s.windows[&h]) {
                    eprintln!("[script] shot {n}: {} {} {} {} {:?}", w.x, w.y, w.w, w.h, w.title);
                }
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
