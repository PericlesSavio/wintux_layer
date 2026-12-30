//! user32.dll — windows, classes, message queue. Each window has a pixel buffer for its
//! client area; `gdi32` draws on it and `dump_screenshot` generates a PNG.

mod attributes;
mod clock;
pub mod combo;
mod keyboard;
mod life;
mod mouse;
mod open_menu;
mod order;
mod paint;

mod controls;

mod dialogs;

mod edit;

mod geometry;

mod help;

mod input;

pub mod mdi;

mod queue;

pub mod scroll;

pub mod skip;

mod surface;

pub mod title;

mod windows;

pub use attributes::*;
pub use clock::*;
pub use controls::*;
pub use keyboard::*;
pub use life::*;
pub use mouse::*;
pub use open_menu::*;
pub use order::*;
pub use paint::*;

pub use dialogs::*;

pub use geometry::*;

pub use help::win_help;

pub use input::*;

pub use queue::*;

pub use surface::{Surface, composite, render, surfaces};

pub use windows::*;

use super::draw::{self, Buf};

use super::{cursor, fnt, gdi as gdi32, listbox, menu, text};

use crate::gui::wm::*;

use std::collections::{BTreeMap, VecDeque};

use std::sync::Mutex;

// messages
pub const WS_POPUP: u32 = 0x8000_0000;

/// Never-painted pixel of a child window (alpha 0): when compositing, shows what is behind it.
pub const TRANSPARENT: u32 = 0x0000_0000;

pub const WS_TABSTOP: u32 = 0x0001_0000;

pub const DIALOG_CLASS: &str = "#32770";

/// Dialog base unit (x, y): the one of the Windows 3.1 System font.
pub const DLU: (i32, i32) = (8, 16);

pub const SC_MINIMIZE: u32 = 0xF020;

pub const SC_MAXIMIZE: u32 = 0xF030;

pub const SC_CLOSE: u32 = 0xF060;

pub const SC_RESTORE: u32 = 0xF120;

pub const WS_CAPTION: u32 = 0x00C0_0000;

pub const WS_CHILD: u32 = 0x4000_0000;

pub const WS_VISIBLE: u32 = 0x1000_0000;

const WS_BORDER: u32 = 0x0080_0000;

const WS_SYSMENU: u32 = 0x0008_0000;

/// Frame of a dialog box with a title bar.
const DS_MODALFRAME: u32 = 0x80;

const WS_THICKFRAME: u32 = 0x0004_0000;

const WS_MINIMIZEBOX: u32 = 0x0002_0000;

const WS_MAXIMIZEBOX: u32 = 0x0001_0000;

const CW_USEDEFAULT: i32 = i32::MIN;

const PM_REMOVE: u32 = 1;

/// Virtual desktop size (default 640x480; change with `--screen WxH` before opening windows).
static SCREEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new((640 << 16) | 480);

pub fn set_screen(w: usize, h: usize) {
    SCREEN.store(((w as u32) << 16) | h as u32, std::sync::atomic::Ordering::Relaxed);
}

pub fn desktop_w() -> usize {
    (SCREEN.load(std::sync::atomic::Ordering::Relaxed) >> 16) as usize
}

pub fn desktop_h() -> usize {
    (SCREEN.load(std::sync::atomic::Ordering::Relaxed) & 0xFFFF) as usize
}

/// The program is a screen saver, which here is a program like the others: see `in_window`.
static SAVER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_saver() {
    SAVER.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn is_saver() -> bool {
    SAVER.load(std::sync::atomic::Ordering::Relaxed)
}

struct Class {
    proc_: u32,
    bg: u32,
    /// lpszMenuName of the WNDCLASS (ordinal or pointer).
    menu: u32,
    /// Full WNDCLASSA, as registered (for GetClassInfoA).
    raw: [u32; 10],
    /// WndProc is a 16-bit far pointer (class registered by a Win16 program).
    is16: bool,
}

struct Window {
    class: String,
    /// The control of the system it is ("button", "edit"...), also when the program made a class of its own from one;
    /// "" for the others.
    kind: &'static str,
    proc_: u32,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    cw: i32,
    ch: i32,
    /// The first WM_SIZE of the main windows of 16-bit programs only comes when they appear.
    size_untold: bool,
    /// The DC of a window whose class has CS_OWNDC, once it asked for it.
    own_dc: u32,
    parent: u32,
    id: u32,
    /// `proc_` is a 16-bit far pointer.
    is16: bool,
    /// `dlgproc` is one too. Not the same: a program may replace the procedure of a message box, whose `dlgproc` is of
    /// this crate.
    is_dialog16: bool,
    /// Height added above a window that draws its own title bar, see `add_grip`.
    grip: i32,
    /// Stacking order among top-level windows (higher = closer to the front).
    z: u64,
    /// Control state: bit 0 = checked, bit 1 = pressed.
    state: u32,
    enabled: bool,
    /// HMENU of the menu bar (0 = no menu) and of the system menu, made when it is first needed.
    menu: u32,
    system_menu: u32,
    longs: BTreeMap<i32, u32>,
    dlgproc: u32,
    ended: Option<i32>,
    title: String,
    /// Font of the dialog box, also for its controls.
    face: text::Face,
    /// The font that the program chose for a control with WM_SETFONT, and its letters.
    own_font: Option<(u32, text::Face)>,
    visible: bool,
    need_paint: bool,
    /// It is in the middle of its WM_PAINT.
    is_painting: bool,
    need_erase: bool,
    buf: Vec<u32>,
    /// Thread that created it: only that thread's GetMessage/PeekMessage receive its messages.
    minimized: bool,
    /// Where the window was before it was maximized (`None` = not maximized).
    restore: Option<(i32, i32, i32, i32)>,
    /// The part of the text of a box that the program selected last, which it may then replace.
    selection: Option<(u16, u16)>,
    /// Scroll bars: horizontal, vertical and, in a scroll bar control, itself.
    scroll: [scroll::Range; 3],
}

#[derive(Clone, Copy)]
struct Msg {
    hwnd: u32,
    message: u32,
    wparam: u32,
    lparam: u32,
}

struct State {
    classes: BTreeMap<String, Class>,
    windows: BTreeMap<u32, Window>,
    queue: VecDeque<Msg>,
    /// PostThreadMessage: (thread, message).
    quit: Option<u32>,
    next_hwnd: u32,
    timers: Vec<clock::Timer>,
    /// Expired WM_TIMERs: delivered only when no message or paint is pending (lowest priority).
    timer_msgs: VecDeque<Msg>,
    frames: u32,
    z_next: u64,
    focus: u32,
    active: u32,
    capture: u32,
    popup: Option<open_menu::Popup>,
    /// Window being dragged by the title bar: (hwnd, x offset, y).
    drag: Option<(u32, i32, i32)>,
    /// Window being resized by the frame.
    resize: Option<mouse::Resize>,
    /// Scroll bar the mouse button is holding.
    scrolling: Option<scroll::Held>,
    keys: [bool; 256],
    /// Last click: (window, button, time in ms, x, y), to detect double clicks.
    last_click: (u32, u32, u32, i32, i32),
}

static STATE: Mutex<State> = Mutex::new(State {
    classes: BTreeMap::new(),
    windows: BTreeMap::new(),
    queue: VecDeque::new(),
    quit: None,
    next_hwnd: 0x0100,
    timers: Vec::new(),
    timer_msgs: VecDeque::new(),
    frames: 0,
    z_next: 0,
    focus: 0,
    active: 0,
    capture: 0,
    popup: None,
    drag: None,
    resize: None,
    scrolling: None,
    keys: [false; 256],
    last_click: (0, 0, 0, 0, 0),
});

pub unsafe fn cstr(p: u32) -> String {
    unsafe {
        if p == 0 {
            String::new()
        } else if p < 0x10000 {
            format!("#atom{p}") // class atom
        } else {
            text::from_ansi(std::ffi::CStr::from_ptr(p as usize as *const i8).to_bytes())
        }
    }
}

fn trace() -> bool {
    std::env::var_os("WIN16_TRACE").is_some()
}

fn proc_of(hwnd: u32) -> u32 {
    STATE.lock().unwrap().windows.get(&hwnd).map_or(0, |w| w.proc_)
}

/// Sends the message directly to the WndProc (bypassing the queue).
pub fn send(hwnd: u32, msg: u32, w: u32, l: u32) -> u32 {
    let sending = HOOK16.lock().unwrap().sending;
    if let Some(f) = sending
        && !help::is_ours(hwnd)
    {
        f(hwnd, msg, w, l); // it may change the procedure of the window
    }
    let (p, dp, is16) =
        STATE.lock().unwrap().windows.get(&hwnd).map_or((0, 0, false), |win| (win.proc_, win.dlgproc, win.is16));
    if trace() {
        eprintln!("[user32] send hwnd={hwnd:#x} msg={msg:#x} w={w:#x} l={l:#x} proc={p:#x} dlgproc={dp:#x}")
    }
    if p != 0 {
        // Class with its own procedure (including a "#32770" registered by the program): it is the one that
        // calls DefDlgProc, which in turn invokes the DLGPROC.
        let mark = |on: bool| {
            if msg == WM_PAINT
                && let Some(win) = STATE.lock().unwrap().windows.get_mut(&hwnd)
            {
                win.is_painting = on;
            }
        };
        mark(true);
        let answer = call_proc(is16, p, hwnd, msg, w, l);
        mark(false);
        return answer;
    }
    if dp != 0 {
        return def_dlg_proc(hwnd, msg, w, l);
    }
    builtin_proc(hwnd, msg, w, l)
}

/// Calls a WndProc/DlgProc: 32-bit directly; 16-bit through the Win16 layer hook.
fn call_proc(is16: bool, f: u32, hwnd: u32, msg: u32, w: u32, l: u32) -> u32 {
    if is16 {
        let hook = HOOK16.lock().unwrap().call;
        return hook.map_or(0, |h| h(f, hwnd, msg, w, l));
    }
    // SAFETY: native dialog procedures of this crate, created with this signature.
    unsafe { call4(f, hwnd, msg, w, l) }
}

/// Calls a 16-bit procedure: its address, window, message and the two parameters.
type CallProcedure = fn(u32, u32, u32, u32, u32) -> u32;

/// Hooks registered by the Win16 layer: calling 16-bit procedures and loading NE menus.
pub struct Hooks {
    pub call: Option<CallProcedure>,
    pub menu: Option<fn(u32) -> u32>,
    /// Called each time the program looks at its messages.
    pub tick: Option<fn()>,
    /// Called for each new window, with its CREATESTRUCT, before its first message. False: the program refuses it.
    pub creating: Option<fn(u32, u32) -> bool>,
    /// Called before each message that is sent, with the same arguments. Only while the program wants it.
    pub sending: Option<fn(u32, u32, u32, u32)>,
}

pub static HOOK16: Mutex<Hooks> =
    Mutex::new(Hooks { call: None, menu: None, tick: None, creating: None, sending: None });
/// When true, dialog windows created with `dlgproc` use a 16-bit procedure.
pub static DLG16: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_win16_hooks(call: fn(u32, u32, u32, u32, u32) -> u32, menu: fn(u32) -> u32, tick: fn()) {
    let mut h = HOOK16.lock().unwrap();
    h.call = Some(call);
    h.menu = Some(menu);
    h.tick = Some(tick);
}

pub fn set_sending_hook(f: Option<fn(u32, u32, u32, u32)>) {
    HOOK16.lock().unwrap().sending = f;
}

pub fn set_creation_hook(f: fn(u32, u32) -> bool) {
    HOOK16.lock().unwrap().creating = Some(f);
}

#[allow(non_snake_case)]
pub extern "stdcall" fn DefWindowProcA(hwnd: u32, msg: u32, _w: u32, _l: u32) -> u32 {
    match msg {
        WM_NCCREATE => 1,
        0x0C => {
            // WM_SETTEXT
            set_text(hwnd, unsafe { cstr(_l) });
            1
        }
        0x0D => unsafe { copy_title(hwnd, _l as usize as *mut u8, _w as i32) as u32 }, // WM_GETTEXT
        0x0E => STATE.lock().unwrap().windows.get(&hwnd).map_or(0, |w| w.title.chars().count() as u32), // WM_GETTEXTLENGTH
        WM_PAINT => {
            // a program with nothing to draw still has the background of its class: SimAnt
            let erases = STATE.lock().unwrap().windows.get_mut(&hwnd).is_some_and(|w| {
                w.need_paint = false;
                std::mem::take(&mut w.need_erase)
            });
            if erases {
                paint::erase(hwnd);
            }
            0
        }
        WM_ERASEBKGND => {
            fill_background(hwnd);
            1
        }
        WM_SETCURSOR => {
            let class = STATE.lock().unwrap().windows.get(&hwnd).map(|w| w.class.clone()).unwrap_or_default();
            let own = STATE.lock().unwrap().classes.get(&class).map_or(cursor::ARROW, |c| c.raw[6]);
            if own != 0 {
                cursor::set(own); // the program sets the cursor itself when its class has none
            }
            0
        }
        WM_SYSCOMMAND => {
            match _w & 0xFFF0 {
                SC_CLOSE => {
                    send(hwnd, WM_CLOSE, 0, 0);
                }
                SC_MINIMIZE => set_minimized(hwnd, !crate::screen::is_inside()),
                SC_MAXIMIZE => {
                    // the command of the user; the program itself can maximize any window with ShowWindow
                    if STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.style & WS_MAXIMIZEBOX != 0) {
                        set_maximized(hwnd, true);
                    }
                }
                SC_RESTORE => {
                    let was_minimized = STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.minimized);
                    if was_minimized { set_minimized(hwnd, false) } else { set_maximized(hwnd, false) }
                }
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            destroy(hwnd);
            0
        }
        WM_CANCELMODE => {
            let mut s = STATE.lock().unwrap();
            if s.capture == hwnd {
                s.capture = 0;
            }
            0
        }
        _ => 0,
    }
}

// ---- sizes of the system ----------------------------------------------------------------

#[allow(non_snake_case)]
pub extern "stdcall" fn GetSystemMetrics(i: u32) -> i32 {
    match i {
        0 => desktop_w() as i32,              // SM_CXSCREEN
        1 => desktop_h() as i32,              // SM_CYSCREEN
        2 | 3 => 16,                          // SM_CXVSCROLL / SM_CYHSCROLL
        4 => CAPTION_H,                       // SM_CYCAPTION
        5 | 6 => 1,                           // SM_CXBORDER / SM_CYBORDER
        7 | 8 => 3,                           // SM_CXDLGFRAME / SM_CYDLGFRAME
        9 | 10 => 16,                         // SM_CYVTHUMB / SM_CXHTHUMB
        11..=14 => 32,                        // SM_CXICON, CYICON, CXCURSOR, CYCURSOR
        15 => 19,                             // SM_CYMENU
        16 => desktop_w() as i32,             // SM_CXFULLSCREEN
        17 => desktop_h() as i32 - CAPTION_H, // SM_CYFULLSCREEN
        19 => 1,                              // SM_MOUSEPRESENT
        20 | 21 => 16,                        // SM_CYVSCROLL / SM_CXHSCROLL
        28 | 34 => 100,                       // SM_CXMIN / SM_CXMINTRACK
        29 | 35 => CAPTION_H + 2 * BORDER,    // SM_CYMIN / SM_CYMINTRACK
        30 | 31 => 18,                        // SM_CXSIZE / SM_CYSIZE
        32 | 33 => BORDER,                    // SM_CXFRAME / SM_CYFRAME
        36 | 37 => 4,                         // SM_CXDOUBLECLK / SM_CYDOUBLECLK
        38 | 39 => 75,                        // SM_CXICONSPACING / SM_CYICONSPACING
        _ => 0,
    }
}

// ---- rectangles -------------------------------------------------------------------------

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn InflateRect(r: *mut i32, dx: i32, dy: i32) -> i32 {
    unsafe {
        *r -= dx;
        *r.add(1) -= dy;
        *r.add(2) += dx;
        *r.add(3) += dy;
        1
    }
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn OffsetRect(r: *mut i32, dx: i32, dy: i32) -> i32 {
    unsafe {
        *r += dx;
        *r.add(2) += dx;
        *r.add(1) += dy;
        *r.add(3) += dy;
        1
    }
}

// ---- menus --------------------------------------------------------------------------------

/// Previous state of the item (flags) or -1 if it does not exist.
fn item_flags(menu_h: u32, id: u32, flags: u32, set: u32, mask: u32) -> i32 {
    menu::with_item(menu_h, id, flags & menu::MF_BYPOSITION != 0, |it| {
        let prev = it.flags & mask;
        it.flags = (it.flags & !mask) | (set & mask);
        prev as i32
    })
    .unwrap_or(-1)
}

#[allow(non_snake_case)]
pub extern "stdcall" fn EnableMenuItem(m: u32, id: u32, flags: u32) -> i32 {
    let mask = menu::MF_GRAYED | menu::MF_DISABLED;
    item_flags(m, id, flags, flags, mask)
}

#[allow(non_snake_case)]
pub extern "stdcall" fn CheckMenuItem(m: u32, id: u32, flags: u32) -> i32 {
    item_flags(m, id, flags, flags, menu::MF_CHECKED)
}

/// Calls a native window or dialog procedure of this crate through its address.
unsafe fn call4(f: u32, a: u32, b: u32, c: u32, d: u32) -> u32 {
    unsafe {
        let f: extern "stdcall" fn(u32, u32, u32, u32) -> u32 = std::mem::transmute(f as usize);
        f(a, b, c, d)
    }
}

/// The windows are the same ones for all the tests, so one that makes them runs while the others wait.
#[cfg(test)]
fn alone() -> std::sync::MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_window_always_has_a_title_bar() {
        let asked = WS_SYSMENU | WS_MINIMIZEBOX; // Romance of the Three Kingdoms IV
        assert_eq!(style_with_title(asked), asked | WS_CAPTION);
        // it makes room for the title bar, the menu and two lines around its map of 1024x720
        let (w, h) = (1024 + 2, 720 + CAPTION_H + MENU_H + 2);
        assert_eq!(client_size(style_with_title(asked), true, w, h), (1024, 720));
        assert_eq!(style_with_title(WS_POPUP | asked), WS_POPUP | asked);
        assert_eq!(style_with_title(WS_CHILD), WS_CHILD);
    }

    #[test]
    fn a_new_window_does_not_get_the_messages_of_an_old_one() {
        let _alone = alone();
        // SAFETY: the window is destroyed here.
        let hwnd = unsafe { create_window("static".into(), String::new(), 0, 0, 0, 9, 9, 0, 0, 0, 0, 0) };
        post_message(hwnd, 0x3BD, 1, 2);
        DestroyWindow(hwnd);
        assert!(!STATE.lock().unwrap().queue.iter().any(|m| m.hwnd == hwnd));
    }

    #[test]
    fn a_hidden_window_does_not_become_the_active_one() {
        let _alone = alone();
        // SAFETY: the windows are destroyed here.
        let window = |style| unsafe { create_window("static".into(), String::new(), style, 0, 0, 9, 9, 0, 0, 0, 0, 0) };
        let shown = window(WS_VISIBLE);
        assert_eq!(active_window(), shown);
        let hidden = window(0);
        assert_eq!(active_window(), shown);
        ShowWindow(hidden, 5);
        assert_eq!(active_window(), hidden);
        DestroyWindow(hidden);
        DestroyWindow(shown);
    }

    #[test]
    fn a_window_inside_another_may_have_the_frame_of_a_dialog_box() {
        const DLG_FRAME: u32 = 0x40_0000;
        assert_eq!(outside_of([0, 0, 512, 342], WS_CHILD | DLG_FRAME, false), [-4, -4, 516, 346]); // SimAnt
        assert_eq!(outside_of([0, 0, 9, 9], WS_CHILD | WS_BORDER, false), [-1, -1, 10, 10]);
        assert_eq!(outside_of([0, 0, 9, 9], WS_CHILD, false), [0, 0, 9, 9]);
        assert_eq!(child_frame("", 1, WS_CHILD | DLG_FRAME), 4);
        assert_eq!(["button", ""].map(|kind| child_frame(kind, 0, WS_CHILD | DLG_FRAME)), [0, 0]);
    }

    #[test]
    fn a_window_that_paints_nothing_has_the_background_of_its_class() {
        const COLOR_APPWORKSPACE: u32 = 12;
        let _alone = alone();
        register_class16("AntRoot".into(), 0, (0, [0; 2]), 0, COLOR_APPWORKSPACE + 1, 0);
        // SAFETY: the window is destroyed here.
        let hwnd = unsafe { create_window("AntRoot".into(), String::new(), WS_VISIBLE, 0, 0, 90, 90, 0, 0, 0, 0, 0) };
        with_buf(hwnd, |px, _, _| px.fill(0xFFFF_FFFF));
        let paint = || {
            DefWindowProcA(hwnd, WM_PAINT, 0, 0);
            with_buf(hwnd, |px, w, h| px[(w * h / 2 + w / 2) as usize]).unwrap()
        };
        unsafe { InvalidateRect(hwnd, 0, 0) };
        STATE.lock().unwrap().windows.get_mut(&hwnd).unwrap().need_erase = false;
        assert_eq!(paint(), 0xFFFF_FFFF); // only what has to be erased
        unsafe { InvalidateRect(hwnd, 0, 1) };
        assert_eq!(paint(), gdi32::colorref_to_px(0x80_8080));
        DestroyWindow(hwnd);
    }

    #[test]
    fn a_new_title_does_not_paint_the_window_again() {
        assert!(!shows_text_inside("", WS_CAPTION | WS_SYSMENU));
        assert!(shows_text_inside("", WS_CHILD)); // a control of a library of classes
        assert!(shows_text_inside("button", WS_CHILD | WS_CAPTION));
    }

    #[test]
    fn the_end_comes_before_the_messages_that_wait() {
        post_message(0, 0x3BC, 0, 0);
        PostQuitMessage(7);
        let seen = [0, 0].map(|_| next_message_filtered(true, 0, 0, 0).map(|m| (m.message, m.wparam)));
        assert_eq!(seen, [Some((WM_QUIT, 7)), Some((0x3BC, 0))]);
    }

    #[test]
    fn a_box_opened_from_a_child_belongs_to_its_window() {
        let _alone = alone();
        let window = |style: u32, parent: u32| unsafe {
            create_window("static".into(), String::new(), style, 0, 0, 40, 40, parent, 0, 0, 0, 0)
        };
        let top = window(0x8000_0000, 0);
        let child = window(WS_CHILD, top);
        let dialog = window(0x8000_0000, child);
        assert_eq!((GetParent(child), GetParent(dialog)), (top, top));
        // the keyboard goes back to the window, not to the part of it that opened the box
        STATE.lock().unwrap().focus = dialog;
        DestroyWindow(dialog);
        assert_eq!(STATE.lock().unwrap().focus, top);
        DestroyWindow(top);
    }

    #[test]
    fn what_a_child_covered_is_painted_again() {
        let _alone = alone();
        let window = |style: u32, x: i32, size: i32, parent: u32| {
            // SAFETY: the windows are destroyed here.
            let h =
                unsafe { create_window("static".into(), String::new(), style, x, 0, size, size, parent, 0, 0, 0, 0) };
            STATE.lock().unwrap().windows.get_mut(&h).unwrap().is16 = true;
            h
        };
        let shown = WS_CHILD | WS_VISIBLE;
        let top = window(0x8000_0000 | WS_VISIBLE, 0, 100, 0);
        let (behind, apart) = (window(shown, 0, 20, top), window(shown, 80, 20, top));
        let (title, outside) = (window(shown, 0, 60, top), window(shown, 500, 20, top));
        let seen = |act: &dyn Fn()| {
            for h in [top, behind, apart] {
                STATE.lock().unwrap().windows.get_mut(&h).unwrap().need_paint = false;
            }
            act();
            [top, behind, apart].map(|h| STATE.lock().unwrap().windows[&h].need_paint)
        };
        assert_eq!(seen(&|| _ = DestroyWindow(outside)), [false; 3]);
        assert_eq!(seen(&|| _ = ShowWindow(title, 0)), [true, true, false]);
        assert_eq!(seen(&|| _ = DestroyWindow(title)), [false; 3]); // it was hidden
        DestroyWindow(top);
    }

    #[test]
    fn a_message_box_keeps_its_own_procedure_when_the_program_replaces_the_one_of_the_window() {
        let _alone = alone();
        extern "stdcall" fn own(_: u32, _: u32, w: u32, _: u32) -> i32 {
            w as i32 + 1
        }
        let class = DIALOG_CLASS.to_string();
        let own = own as *const () as usize as u32;
        let dialog = unsafe { create_window(class, String::new(), 0x8000_0000, 0, 0, 40, 40, 0, 0, 0, 0, own) };
        set_wndproc(dialog, 0x000F_1234, true);
        assert_eq!(def_dlg_proc(dialog, 0x400, 6, 0), 7);
        DestroyWindow(dialog);
    }

    #[test]
    fn a_menu_command_is_lost_when_its_window_is_disabled_before_hearing_it() {
        let _alone = alone();
        let window = unsafe { create_window("static".into(), String::new(), WS_VISIBLE, 0, 0, 40, 40, 0, 0, 0, 0, 0) };
        let next = || next_message_filtered(true, window, WM_COMMAND, WM_COMMAND).map(|m| (m.wparam, m.lparam));
        open_menu::menu_command(&mut STATE.lock().unwrap(), window, 7);
        assert_eq!(next(), Some((7, 0)));
        open_menu::menu_command(&mut STATE.lock().unwrap(), window, 7);
        EnableWindow(window, 0);
        let posted = Msg { hwnd: window, message: WM_COMMAND, wparam: 8, lparam: 0 };
        STATE.lock().unwrap().queue.push_back(posted);
        assert_eq!((next(), next()), (Some((8, 0)), None));
        DestroyWindow(window);
    }

    #[test]
    fn a_window_hears_of_its_new_size_before_and_after() {
        let _alone = alone();
        static HEARD: Mutex<Vec<(u32, i32)>> = Mutex::new(Vec::new());
        extern "stdcall" fn procedure(hwnd: u32, msg: u32, w: u32, l: u32) -> u32 {
            if matches!(msg, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED | WM_SIZE) {
                let width = STATE.lock().unwrap().windows[&hwnd].w;
                HEARD.lock().unwrap().push((msg, width));
            }
            if msg == WM_WINDOWPOSCHANGING {
                unsafe { *(l as usize as *mut i16).add(4) += 1 }; // the program may choose another width
            }
            DefWindowProcA(hwnd, msg, w, l)
        }
        let class = Class { proc_: procedure as *const () as usize as u32, bg: 0, menu: 0, raw: [0; 10], is16: false };
        STATE.lock().unwrap().classes.insert("told".into(), class);
        let window = unsafe { create_window("told".into(), String::new(), WS_VISIBLE, 0, 0, 40, 40, 0, 0, 0, 0, 0) };
        HEARD.lock().unwrap().clear();
        MoveWindow(window, 0, 0, 80, 40, 1);
        assert_eq!(*HEARD.lock().unwrap(), [(WM_WINDOWPOSCHANGING, 40), (WM_WINDOWPOSCHANGED, 81), (WM_SIZE, 81)]);
        HEARD.lock().unwrap().clear();
        MoveWindow(window, 0, 0, 81, 40, 1);
        assert!(HEARD.lock().unwrap().is_empty());
        DestroyWindow(window);
    }

    #[test]
    fn a_dialog_box_takes_the_mouse_from_the_window_that_holds_it() {
        let _alone = alone();
        let window = |parent: u32, style: u32| unsafe {
            create_window("static".into(), String::new(), style | WS_VISIBLE, 0, 0, 40, 40, parent, 0, 0, 0, 0)
        };
        let (main, dlg) = (window(0, 0), window(0, 0));
        let button = window(dlg, WS_CHILD);
        for (holder, after) in [(main, 0), (dlg, dlg), (button, button)] {
            STATE.lock().unwrap().capture = holder;
            cancel_capture(dlg);
            assert_eq!(std::mem::take(&mut STATE.lock().unwrap().capture), after);
        }
        DestroyWindow(dlg);
        DestroyWindow(main);
    }

    #[test]
    fn a_window_that_waits_for_a_dialog_box_does_not_see_the_mouse() {
        let _alone = alone();
        let window = |parent: u32, style: u32| unsafe {
            create_window("static".into(), String::new(), style | WS_VISIBLE, 3000, 3000, 40, 40, parent, 0, 0, 0, 0)
        };
        let main = window(0, 0x8000_0000);
        // under one lock: the other tests share the windows and the capture
        let receives = |enabled: bool| {
            let mut s = STATE.lock().unwrap();
            let capture = std::mem::take(&mut s.capture);
            s.windows.get_mut(&main).unwrap().enabled = enabled;
            let target = mouse::mouse_target(&s, 3020, 3020);
            s.capture = capture;
            target
        };
        assert_eq!(receives(true), Some(main));
        assert_eq!(receives(false), None);
        DestroyWindow(main);
    }

    #[test]
    fn a_window_drawn_in_part_still_has_to_be_painted() {
        let _alone = alone();
        let window = unsafe { create_window("static".into(), String::new(), WS_VISIBLE, 0, 0, 40, 40, 0, 0, 0, 0, 0) };
        let pending = || STATE.lock().unwrap().windows[&window].need_paint;
        validate_part(window, Some([0, 0, 10, 10]));
        assert!(pending());
        validate_part(window, None);
        assert!(!pending());
        DestroyWindow(window);
    }

    #[test]
    fn restoring_a_hidden_window_inside_another_shows_it() {
        let _alone = alone();
        let window = |class: &str, style: u32, parent: u32| unsafe {
            create_window(class.into(), String::new(), style, 0, 0, 40, 40, parent, 0, 0, 0, 0)
        };
        let top = window("static", 0x8000_0000 | WS_VISIBLE, 0);
        let client = window("mdiclient", WS_CHILD | WS_VISIBLE, top);
        let child = window("static", WS_CHILD, client);
        assert!(!is_shown(child));
        send(client, WM_MDIRESTORE, child, 0);
        assert!(is_shown(child));
        DestroyWindow(top);
    }
}
