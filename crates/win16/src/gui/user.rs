//! user32.dll — windows, classes, message queue. Each window has a pixel buffer for its
//! client area; `gdi32` draws on it and `dump_screenshot` generates a PNG.

pub mod combo;
mod help;
mod input;
pub mod mdi;
pub mod scroll;
mod surface;
mod windows;
pub use help::win_help;
pub use input::*;
pub use surface::{Surface, composite, render, surfaces};
pub use windows::*;

use super::draw::{self, Buf};
use super::{cursor, fnt, gdi as gdi32, listbox, menu, text};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;

// messages
const WM_CREATE: u32 = 0x01;
const WM_DESTROY: u32 = 0x02;
const WM_NCDESTROY: u32 = 0x82;
pub const WS_POPUP: u32 = 0x8000_0000;
const WM_SIZE: u32 = 0x05;
const WM_PAINT: u32 = 0x0F;
const WM_CLOSE: u32 = 0x10;
const WM_QUIT: u32 = 0x12;
const WM_ERASEBKGND: u32 = 0x14;
const WM_NCCREATE: u32 = 0x81;
const WM_DRAWITEM: u32 = 0x2B;
/// Never-painted pixel of a child window (alpha 0): when compositing, shows what is behind it.
pub const TRANSPARENT: u32 = 0x0000_0000;
const WM_COMMAND: u32 = 0x111;
const WM_CHAR: u32 = 0x102;
const WM_LBUTTONDOWN: u32 = 0x201;
const WM_LBUTTONUP: u32 = 0x202;
const WM_LBUTTONDBLCLK: u32 = 0x203;
const WM_INITDIALOG: u32 = 0x110;
pub const WS_TABSTOP: u32 = 0x0001_0000;
pub const DIALOG_CLASS: &str = "#32770";

/// Dialog base unit (x, y): the one of the Windows 3.1 System font.
pub const DLU: (i32, i32) = (8, 16);
const WM_MOUSEMOVE: u32 = 0x200;
const WM_TIMER: u32 = 0x113;
const WM_SETCURSOR: u32 = 0x20;
const WM_SYSCOMMAND: u32 = 0x112;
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
pub const CAPTION_H: i32 = 19;
pub const BORDER: i32 = 4;

/// Upward offset (px) of the buttons of Win16 double-frame dialogs.
const BUTTON_NUDGE: i32 = 6;

/// Width of the frame of a window with a title bar: wide when it can be resized and in dialog boxes, or just a line.
pub fn title_frame(style: u32) -> i32 {
    if style & (WS_THICKFRAME | DS_MODALFRAME) != 0 { BORDER } else { 1 }
}

/// Double frame of a dialog without caption (WS_DLGFRAME): 3 px on each side, outside the client area.
pub fn dlg_frame(style: u32) -> i32 {
    if style & WS_CHILD == 0 && style & WS_CAPTION == 0x40_0000 { 3 } else { 0 }
}
/// Width of the frame of a window without a title bar: double (dialog box), a line (WS_BORDER) or none.
pub fn plain_frame(style: u32) -> i32 {
    match (dlg_frame(style), style & (WS_CHILD | WS_BORDER)) {
        (0, WS_BORDER) => 1,
        (f, _) => f,
    }
}

/// Width of the line around a child window (WS_BORDER) of a class of the program; the controls draw their own.
fn child_frame(kind: &str, proc_: u32, style: u32) -> i32 {
    (kind.is_empty() && proc_ != 0 && style & (WS_CHILD | WS_CAPTION) == WS_CHILD | WS_BORDER) as i32
}

/// A style whose title bar does not count when the window is a control of the system inside another window.
fn style_of_frame(kind: &str, proc_: u32, style: u32) -> u32 {
    if style & WS_CHILD != 0 && !(kind.is_empty() && proc_ != 0) { style & !WS_CAPTION } else { style }
}

/// The program is a screen saver, which here is a program like the others: see `in_window`.
static SAVER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_saver() {
    SAVER.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn is_saver() -> bool {
    SAVER.load(std::sync::atomic::Ordering::Relaxed)
}

/// The window of a screen saver, which covers the screen, as one with a title bar around the same picture, in the middle of
/// the free area: style, position and size.
fn in_window(style: u32, x: i32, y: i32, w: i32, h: i32) -> (u32, i32, i32, i32, i32) {
    let screen = SCREEN.load(std::sync::atomic::Ordering::Relaxed);
    if style & WS_CHILD != 0 || w < (screen >> 16) as i32 || h < (screen & 0xFFFF) as i32 {
        return (style, x, y, w, h);
    }
    let style = style & !WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let (cw, ch) = client_size(style, false, w, h);
    let (w, h) = (2 * w - cw, 2 * h - ch);
    let area = work_area();
    let middle = |from: i32, to: i32, size: i32| from + ((to - from - size) / 2).max(0);
    (style, middle(area.0, area.2, w), middle(area.1, area.3, h), w, h)
}

/// Size of the client area of a window `w`x`h` on the outside.
fn client_size(style: u32, has_menu: bool, w: i32, h: i32) -> (i32, i32) {
    let (cw, ch) = if style & WS_CAPTION == WS_CAPTION {
        (w - 2 * title_frame(style), h - CAPTION_H - 2 * title_frame(style) - if has_menu { MENU_H } else { 0 })
    } else {
        let f = plain_frame(style);
        (w - 2 * f, h - 2 * f)
    };
    (cw.max(0), ch.max(0))
}

const MENU_H: i32 = 19;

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
    visible: bool,
    need_paint: bool,
    /// It is in the middle of its WM_PAINT.
    is_painting: bool,
    need_erase: bool,
    buf: Vec<u32>,
    /// Thread that created it: only that thread's GetMessage/PeekMessage receive its messages.
    thread: u32,
    minimized: bool,
    /// Where the window was before it was maximized (`None` = not maximized).
    restore: Option<(i32, i32, i32, i32)>,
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
    thread_msgs: VecDeque<(u32, Msg)>,
    quit: Option<u32>,
    next_hwnd: u32,
    timers: Vec<input::Timer>,
    /// Expired WM_TIMERs: delivered only when no message or paint is pending (lowest priority).
    timer_msgs: VecDeque<Msg>,
    frames: u32,
    z_next: u64,
    focus: u32,
    active: u32,
    capture: u32,
    popup: Option<input::Popup>,
    /// Window being dragged by the title bar: (hwnd, x offset, y).
    drag: Option<(u32, i32, i32)>,
    /// Window being resized by the frame.
    resize: Option<input::Resize>,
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
    thread_msgs: VecDeque::new(),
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

/// DefDlgProc: the dialog's DLGPROC sees the message first; if it returns 0 (not handled), the
/// system defaults apply.
pub fn def_dlg_proc(hwnd: u32, msg: u32, w: u32, l: u32) -> u32 {
    let (dp, is16) = STATE.lock().unwrap().windows.get(&hwnd).map_or((0, false), |win| (win.dlgproc, win.is_dialog16));
    if msg == WM_INITDIALOG {
        crate::file_box::prepare(hwnd);
    }
    // as in Windows, the dialog procedure only takes part after the window is made
    if dp != 0 && !matches!(msg, WM_NCCREATE | WM_CREATE) {
        let mut r = call_proc(is16, dp, hwnd, msg, w, l);
        if is16 {
            r &= 0xFFFF; // DlgProc returns BOOL (AX only); DX is garbage
        }
        if msg == WM_INITDIALOG {
            crate::file_box::tell_folder(hwnd);
        }
        if r != 0 || msg == WM_INITDIALOG {
            return r;
        }
    }
    if crate::file_box::message(hwnd, msg, w) {
        return 1;
    }
    let is_replaced = STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.is16);
    if (is16 || is_replaced) && msg == WM_ERASEBKGND {
        // also in the boxes of a class of the program, as those of Civilization, whatever the brush of the class
        fill_dialog(hwnd);
        return 1;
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

/// Registers a window class of a Win16 program.
/// `extra`: bytes that the program wants in the class and in each window.
pub fn register_class16(
    name: String,
    proc16: u32,
    (style, extra): (u32, [u32; 2]),
    cursor: u32,
    bg: u32,
    menu_name: u32,
) {
    let mut raw = [0u32; 10];
    raw[0] = style;
    raw[2..4].copy_from_slice(&extra);
    raw[1] = proc16;
    raw[6] = cursor;
    raw[7] = bg;
    raw[8] = menu_name;
    STATE.lock().unwrap().classes.insert(name, Class { proc_: proc16, bg, menu: menu_name, raw, is16: true });
}

/// Native classes (dialog, button, static, edit...) without a program WndProc.
fn builtin_proc(hwnd: u32, msg: u32, w: u32, l: u32) -> u32 {
    let (class, style, id, parent, cw, ch, title, state, focused) = {
        let s = STATE.lock().unwrap();
        match s.windows.get(&hwnd) {
            Some(win) => (
                if win.kind.is_empty() { win.class.to_ascii_lowercase() } else { win.kind.to_string() },
                win.style,
                win.id,
                win.parent,
                win.cw,
                win.ch,
                win.title.clone(),
                win.state,
                s.focus == hwnd,
            ),
            None => return 0,
        }
    };
    if class == "mdiclient"
        && let Some(r) = mdi::message(hwnd, msg, w, l)
    {
        return r;
    }
    if class == "combobox"
        && let Some(r) = combo::message(hwnd, msg, w, l)
    {
        return r;
    }
    if class == "listbox" {
        if let Some(r) = listbox::message(hwnd, style, cw, ch, msg, w, l) {
            set_state_bit(hwnd, 0, false); // only requests a repaint
            return r;
        }
        if msg == WM_LBUTTONDOWN || msg == WM_LBUTTONDBLCLK {
            let (x, y) = ((l & 0xFFFF) as i16 as i32, (l >> 16) as i16 as i32);
            if let Some(changed) = listbox::click(hwnd, style, cw, ch, x, y) {
                set_state_bit(hwnd, 0, false);
                if style & listbox::LBS_NOTIFY != 0 {
                    let code = if msg == WM_LBUTTONDBLCLK {
                        2
                    } else if changed {
                        1
                    } else {
                        0
                    };
                    if code != 0 {
                        send(parent, WM_COMMAND, (code << 16) | id, hwnd);
                    }
                }
            }
            return 0;
        }
    }
    // Messages that are not painting.
    match (class.as_str(), msg) {
        ("button", WM_LBUTTONDOWN) | ("button", WM_LBUTTONDBLCLK) => {
            button_down(hwnd);
            return 0;
        }
        ("button", WM_LBUTTONUP) => {
            button_up(hwnd, l);
            return 0;
        }
        ("button", 0xF0) => return state & 1, // BM_GETCHECK
        ("button", 0xF1) => {
            set_state_bit(hwnd, 1, w != 0); // BM_SETCHECK
            return 0;
        }
        ("button", 0xF2) => return state & 3, // BM_GETSTATE
        ("button", 0xF3) => {
            set_state_bit(hwnd, 2, w != 0); // BM_SETSTATE
            return 0;
        }
        ("edit", WM_LBUTTONDOWN) => {
            set_state_bit(hwnd, EDIT_ALL_SELECTED, false);
            return 0;
        }
        ("edit", 0xB1) => {
            // EM_SETSEL(start, end): only "everything" (0, -1) and "nothing" are kept
            let all = w == 0 && (l as i32 == -1 || l as usize >= title.len());
            set_state_bit(hwnd, EDIT_ALL_SELECTED, all);
            return 0;
        }
        ("edit", WM_CHAR) => {
            edit_char(hwnd, w);
            return 0;
        }
        (DIALOG_CLASS, 0x10) => {
            send(hwnd, WM_COMMAND, 2, 0); // WM_CLOSE on a dialog = IDCANCEL
            return 0;
        }
        _ => {}
    }
    if msg == WM_ERASEBKGND && class == DIALOG_CLASS {
        fill_dialog(hwnd);
        return 1;
    }
    if msg != WM_PAINT
        || !["#32770", "button", "static", "edit", "listbox", "combobox", "scrollbar"].contains(&class.as_str())
    {
        return DefWindowProcA(hwnd, msg, w, l);
    }
    if let Some(win) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        win.need_paint = false;
    }
    let label = text::strip_mnemonic(&title);
    let face = face_of(hwnd);
    let text_y = (ch - face.label_h()) / 2;
    let (checked, pressed) = (state & 1 != 0, state & 2 != 0);
    match class.as_str() {
        DIALOG_CLASS => {
            // 16-bit window: the background was already erased in ShowWindow and the game may have drawn over it.
            let is16 = STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.is16);
            if !is16 {
                with_buf(hwnd, |px, _, _| px.fill(draw::GRAY));
            }
        }
        "button" => {
            let kind = style & 0xF;
            if kind == 0xB {
                // BS_OWNERDRAW: the parent draws via WM_DRAWITEM (DRAWITEMSTRUCT).
                let hdc = gdi32::dc_for_window(hwnd);
                if STATE.lock().unwrap().windows.get(&parent).is_some_and(|w| w.is16) {
                    // the colors that the program answers here are the ones of the texts it draws next
                    send(parent, WM_CTLCOLOR, hdc, CTLCOLOR_BTN << 16 | hwnd);
                }
                let item_state = (pressed as u32) | if focused { 0x10 } else { 0 }; // ODS_SELECTED | ODS_FOCUS
                let dis: [u32; 12] = [4, id, 0, 1, item_state, hwnd, hdc, 0, 0, cw as u32, ch as u32, 0];
                send(parent, WM_DRAWITEM, id, dis.as_ptr() as u32);
                gdi32::release_dc(hdc);
                return 0;
            }
            // controls of a Win16 program (the control itself is a built-in class, so ask its parent)
            let is16 = {
                let st = STATE.lock().unwrap();
                st.windows.get(&hwnd).is_some_and(|w| w.is16 || st.windows.get(&w.parent).is_some_and(|p| p.is16))
            };
            let ink = if is16 || IsWindowEnabled(hwnd) != 0 { draw::BLACK } else { draw::DARK };
            let is_group = kind == GROUP_BOX;
            // only the line and the name of a group: what is inside shows through
            let is_push = matches!(kind, 0 | 1);
            let back = if is_push { draw::GRAY } else { ctl_color(parent, hwnd, CTLCOLOR_BTN).0 };
            with_buf(hwnd, |px, w, h| {
                let mut b = Buf { px, w, h };
                b.fill(0, 0, w, h, if is_group { TRANSPARENT } else { back });
                let ty = text_y.max(0);
                match kind {
                    0 | 1 => {
                        if is16 {
                            b.button_31(w, h, pressed, kind == 1);
                        } else {
                            if pressed {
                                b.sunken(0, 0, w, h)
                            } else {
                                b.raised(0, 0, w, h)
                            }
                            if kind == 1 && !pressed {
                                b.frame(0, 0, w, h, draw::BLACK, draw::BLACK)
                            } // default button
                        }
                        let tw = face.width(&label);
                        let o = pressed as i32;
                        b.text_in(face, (w - tw) / 2 + o, text_y + o, &label, ink);
                    }
                    2 | 3 | 5 | 6 => {
                        if is16 {
                            b.checkbox_31(0, ty, checked);
                        } else {
                            b.sunken(0, ty, 13, ty + 13);
                            b.fill(2, ty + 2, 11, ty + 11, draw::WHITE);
                            if checked {
                                for i in 0..3 {
                                    b.fill(3 + i, ty + 6 + i, 4 + i, ty + 9 + i, draw::BLACK);
                                }
                                for i in 0..5 {
                                    b.fill(6 + i, ty + 8 - i, 7 + i, ty + 11 - i, draw::BLACK);
                                }
                            }
                        }
                        b.text_in(face, 19, text_y, &label, draw::BLACK);
                    }
                    4 | 9 => {
                        if is16 {
                            b.radio_31(0, ty, checked)
                        } else {
                            b.radio_95(0, ty, checked)
                        }
                        b.text_in(face, 19, text_y, &label, draw::BLACK);
                    }
                    GROUP_BOX => {
                        b.frame(0, 6, w, h, draw::DARK, draw::WHITE);
                        b.frame(1, 7, w - 1, h - 1, draw::WHITE, draw::DARK);
                        let tw = face.width(&label);
                        if tw > 0 {
                            b.fill(6, 0, 10 + tw, face.label_h(), back);
                        }
                        b.text_in(face, 8, 0, &label, draw::BLACK);
                    }
                    _ => {}
                }
            });
        }
        "static" => {
            let (back, ink) = ctl_color(GetParent(hwnd), hwnd, CTLCOLOR_STATIC);
            with_buf(hwnd, |px, w, h| {
                let mut b = Buf { px, w, h };
                b.fill(0, 0, w, h, back);
                if style & 0x1F == 3 {
                    // SS_ICON: the one of `set_static_icon` or the program's
                    match cursor::icon_of(state) {
                        Some(icon) => icon.paint(&mut b, 0, 0),
                        None => cursor::icon().iter().for_each(|icon| b.icon(icon)),
                    }
                }
                if style & 0x1F <= 2 {
                    for (i, line) in text::wrap(&label, w, |s| face.width(s)).iter().enumerate() {
                        let tw = face.width(line);
                        let x = match style & 0x1F {
                            1 => (w - tw) / 2,
                            2 => w - tw,
                            _ => 0,
                        };
                        b.text_in(face, x, i as i32 * face.line_h(), line, ink);
                    }
                }
            });
        }
        "listbox" => {
            let colors = listbox_colors(hwnd);
            with_buf(hwnd, |px, w, h| {
                let mut b = Buf { px, w, h };
                listbox::paint(hwnd, style, &mut b, focused, colors);
            });
        }
        "combobox" => combo::paint(hwnd, &label, state & EDIT_ALL_SELECTED != 0, focused),
        "edit" => {
            with_buf(hwnd, |px, w, h| {
                let mut b = Buf { px, w, h };
                b.fill(0, 0, w, h, draw::WHITE);
                b.sunken(0, 0, w, h);
                let all = state & EDIT_ALL_SELECTED != 0 && !label.is_empty();
                if all {
                    let tw = face.width(&label);
                    b.fill(3, 3, 5 + tw, h - 3, 0xFF00_0080); // selection: navy, white text
                }
                let tw = b.text_in(face, 4, text_y.max(2), &label, if all { draw::WHITE } else { draw::BLACK });
                if focused && !all {
                    b.fill(4 + tw, 3, 5 + tw, h - 3, draw::BLACK); // text cursor
                }
            });
        }
        _ => {
            with_buf(hwnd, |px, _, _| px.fill(draw::GRAY));
        }
    }
    0
}

/// Fills it with the brush of its procedure, which is white when it gives none.
fn fill_dialog(hwnd: u32) {
    let is_dialog16 = STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.is_dialog16);
    // a message box that the program took over, as CTL3D does, is of the color that it gives to the text
    let text = if is_dialog16 { None } else { find_child(hwnd, 0xFFFF) };
    let (back, _) = text.map_or_else(|| ctl_color(hwnd, hwnd, CTLCOLOR_DLG), |t| ctl_color(hwnd, t, CTLCOLOR_STATIC));
    with_buf(hwnd, |px, _, _| px.fill(back));
}

/// White in the boxes of this layer.
fn listbox_colors(hwnd: u32) -> (u32, u32) {
    let parent = GetParent(hwnd);
    if STATE.lock().unwrap().windows.get(&parent).is_some_and(|w| w.is16) {
        ctl_color(parent, hwnd, CTLCOLOR_LISTBOX)
    } else {
        (draw::WHITE, draw::BLACK)
    }
}

/// The kind of button that is only a line around others.
const GROUP_BOX: u32 = 7;

const WM_CTLCOLOR: u32 = 0x19;
const CTLCOLOR_LISTBOX: u32 = 2;
const CTLCOLOR_BTN: u32 = 3;
const CTLCOLOR_DLG: u32 = 4;
const CTLCOLOR_STATIC: u32 = 6;

/// Background and text colors of a dialog box or of a text in it. A 16-bit program chooses them by
/// answering WM_CTLCOLOR with a brush; otherwise they are black on white, as in Windows 3.1.
/// The dialog boxes this layer shows by itself are gray.
fn ctl_color(dlg: u32, control: u32, kind: u32) -> (u32, u32) {
    if !STATE.lock().unwrap().windows.get(&dlg).is_some_and(|w| w.is16) {
        return (draw::GRAY, draw::BLACK);
    }
    // what the program chooses stays in the DC of a window that has its own: Civilization's texts count on it
    let hdc = GetDC(control);
    let brush = send(dlg, WM_CTLCOLOR, hdc, kind << 16 | control) & 0xFFFF;
    let ink = gdi32::text_color_of(hdc);
    ReleaseDC(control, hdc);
    match gdi32::brush_color(brush) {
        Some(back) => (gdi32::colorref_to_px(back), gdi32::colorref_to_px(ink)),
        None => (draw::WHITE, draw::BLACK),
    }
}

/// The keyboard goes to a dialog box that opens, unless it already chose one of its controls.
pub fn focus_dialog(dlg: u32) {
    let focus = STATE.lock().unwrap().focus;
    if focus != dlg && IsChild(dlg, focus) == 0 {
        STATE.lock().unwrap().focus = dlg;
    }
}

/// Font of a dialog box, or of the one where a control is.
pub fn face_of(hwnd: u32) -> text::Face {
    let s = STATE.lock().unwrap();
    let face = |h: u32| s.windows.get(&h).map(|w| (w.face, w.parent));
    match face(hwnd) {
        Some((text::Face::System, parent)) => face(parent).map_or(text::Face::System, |f| f.0),
        Some((own, _)) => own,
        None => text::Face::System,
    }
}

pub fn set_face(dlg: u32, face: text::Face) {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&dlg) {
        w.face = face;
    }
}

/// The icon that a static control shows.
pub fn set_static_icon(hwnd: u32, icon: u32) {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        w.state = icon;
    }
}

fn set_state_bit(hwnd: u32, bit: u32, on: bool) {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        w.state = if on { w.state | bit } else { w.state & !bit };
        w.need_paint = true;
    }
    touch();
}

fn button_down(hwnd: u32) {
    {
        let mut s = STATE.lock().unwrap();
        let Some(w) = s.windows.get_mut(&hwnd) else { return };
        if !w.enabled {
            return;
        }
        w.state |= 2;
        w.need_paint = true;
        s.capture = hwnd;
    }
    touch();
}

/// Button release: if inside the control, toggles checks and notifies the parent (BN_CLICKED).
fn button_up(hwnd: u32, lparam: u32) {
    let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
    let mut notify = None;
    {
        let mut s = STATE.lock().unwrap();
        if s.capture == hwnd {
            s.capture = 0;
        }
        let Some(w) = s.windows.get_mut(&hwnd) else { return };
        let was_pressed = w.state & 2 != 0;
        w.state &= !2;
        w.need_paint = true;
        if was_pressed && x >= 0 && y >= 0 && x < w.cw && y < w.ch {
            let (kind, id, parent) = (w.style & 0xF, w.id, w.parent);
            match kind {
                3 | 5 => w.state ^= 1, // auto checkbox / 3-state
                9 => w.state |= 1,     // auto radio
                _ => {}
            }
            notify = Some((parent, id, kind));
        }
        if let Some((parent, _, 9)) = notify {
            // unchecks the other radios of the same parent
            let others: Vec<u32> = s
                .windows
                .iter()
                .filter(|&(&h, o)| {
                    h != hwnd && o.parent == parent && o.kind == "button" && matches!(o.style & 0xF, 4 | 9)
                })
                .map(|(&h, _)| h)
                .collect();
            for h in others {
                if let Some(o) = s.windows.get_mut(&h) {
                    o.state &= !1;
                    o.need_paint = true;
                }
            }
        }
    }
    touch();
    if let Some((parent, id, _)) = notify {
        send(parent, WM_COMMAND, id & 0xFFFF, hwnd); // BN_CLICKED = 0
    }
}

fn edit_char(hwnd: u32, ch: u32) {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        if w.state & EDIT_ALL_SELECTED != 0 && (ch == 8 || ch >= 32) {
            w.title.clear();
        }
        w.state &= !EDIT_ALL_SELECTED;
        match ch {
            8 => {
                w.title.pop();
            }
            c if c >= 32 => w.title.push(char::from_u32(c).unwrap_or('?')),
            _ => {}
        }
        w.need_paint = true;
    }
    touch();
}

/// Access to the client-area pixel buffer of a window.
pub fn with_buf<R>(hwnd: u32, f: impl FnOnce(&mut [u32], i32, i32) -> R) -> Option<R> {
    touch();
    let mut s = STATE.lock().unwrap();
    let win = s.windows.get_mut(&hwnd)?;
    let (cw, ch) = (win.cw, win.ch);
    Some(f(&mut win.buf, cw, ch))
}

/// Applies `f` to the pixels of every window.
pub fn each_buffer(f: impl Fn(&mut [u32])) {
    STATE.lock().unwrap().windows.values_mut().for_each(|w| f(&mut w.buf));
    touch();
}

fn fill_background(hwnd: u32) {
    fill_background_in(hwnd, [0, 0, i32::MAX, i32::MAX]);
}

/// Paints part of the client area with the brush of the window's class.
fn fill_background_in(hwnd: u32, area: [i32; 4]) {
    let bg = {
        let s = STATE.lock().unwrap();
        let Some(w) = s.windows.get(&hwnd) else { return };
        s.classes.get(&w.class).map_or(0, |c| c.bg)
    };
    if bg != 0 {
        let hdc = gdi32::dc_for_window(hwnd);
        fill_rect(hdc, area, bg);
        gdi32::release_dc(hdc);
    }
}

/// Paints a rectangle, in pixels, with a brush or a system color (its number plus one).
pub fn fill_rect(hdc: u32, rect: [i32; 4], brush: u32) {
    if (1..=31).contains(&brush) {
        gdi32::fill(hdc, rect, gdi32::sys_color(brush - 1));
    } else {
        gdi32::fill_with_brush(hdc, rect, brush);
    }
}

// ---- classes and windows ------------------------------------------------------------------

/// `dlgproc != 0` creates a dialog window (WM_INITDIALOG comes later; WM_CREATE only for who replaced its procedure).
#[allow(clippy::too_many_arguments)]
pub unsafe fn create_window(
    class: String,
    title: String,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    parent: u32,
    menu: u32,
    inst: u32,
    param: u32,
    dlgproc: u32,
) -> u32 {
    // The owner of a window is always a top-level one: given a child, it is the window where the child is. The owner is
    // what a dialog box disables, and what gets the keyboard back when the box closes.
    let parent = if style & WS_CHILD == 0 { input::top_of(&STATE.lock().unwrap(), parent) } else { parent };
    // the bar of a combo box is only in its list
    let style = match control_kind(&class) {
        "combobox" => style & !scroll::WS_VSCROLL,
        // Windows shows them only while a window inside is beyond the edges, and here they would do nothing
        "mdiclient" => style & !(scroll::WS_VSCROLL | scroll::WS_HSCROLL),
        _ => style,
    };
    let (style, x, y, w, h) = if is_saver() { in_window(style, x, y, w, h) } else { (style, x, y, w, h) };
    if trace() {
        eprintln!("[user32] CreateWindowEx class={class:?} title={title:?} style={style:#x} {x},{y} {w}x{h}")
    }
    // Top-level windows: `menu` is an HMENU; without it the class menu applies.
    let hmenu = if style & WS_CHILD != 0 || dlgproc != 0 {
        0
    } else if menu != 0 && menu::exists(menu) {
        menu
    } else {
        let (cm, c16) = STATE.lock().unwrap().classes.get(&class).map_or((0, false), |c| (c.menu, c.is16));
        if cm == 0 {
            0
        } else if c16 {
            let h = HOOK16.lock().unwrap().menu;
            h.map_or(0, |f| f(cm))
        } else {
            0
        }
    };
    let (hwnd, cs);
    {
        let mut s = STATE.lock().unwrap();
        let proc_ = s.classes.get(&class).map_or(0, |c| c.proc_);
        let is16 = s.classes.get(&class).is_some_and(|c| c.is16)
            || (dlgproc != 0 && DLG16.load(std::sync::atomic::Ordering::Relaxed));
        let n = s.windows.len() as i32;
        let (x, y) = if x == CW_USEDEFAULT { (100 + 30 * n, 80 + 30 * n) } else { (x, y) };
        let (w, h) = if w == CW_USEDEFAULT { (400, 300) } else { (w, h) };
        let framed = style_of_frame(control_kind(&class), proc_, style);
        let (mut cw, mut ch) = client_size(framed, hmenu != 0, w, h);
        let line = 2 * child_frame(control_kind(&class), proc_, style);
        (cw, ch) = ((cw - line).max(0), (ch - line).max(0));
        if proc_ != 0 {
            cw = (cw - if style & scroll::WS_VSCROLL != 0 { scroll::SIZE } else { 0 }).max(0);
            ch = (ch - if style & scroll::WS_HSCROLL != 0 { scroll::SIZE } else { 0 }).max(0);
        }
        let st = &mut *s;
        hwnd = super::next_handle(&mut st.next_hwnd, 0x0100, |h| st.windows.contains_key(&h));
        if hwnd == 0 {
            return 0;
        }
        s.z_next += 1;
        let z = s.z_next;
        s.windows.insert(
            hwnd,
            Window {
                kind: control_kind(&class),
                class,
                proc_,
                grip: 0,
                style,
                x,
                y,
                w,
                h,
                cw,
                ch,
                parent,
                id: menu,
                is16,
                is_dialog16: DLG16.load(std::sync::atomic::Ordering::Relaxed),
                size_untold: false,
                own_dc: 0,
                z,
                state: 0,
                enabled: true,
                menu: hmenu,
                system_menu: 0,
                longs: BTreeMap::new(),
                dlgproc,
                ended: None,
                title,
                face: text::Face::System,
                visible: style & WS_VISIBLE != 0,
                need_paint: style & WS_VISIBLE != 0,
                is_painting: false,
                need_erase: true,
                thread: 0,
                restore: None,
                minimized: false,
                scroll: [scroll::Range::NEW, scroll::Range::NEW, scroll::Range { max: 0, ..scroll::Range::NEW }],
                buf: vec![
                    if style & WS_CHILD != 0 && framed & WS_CAPTION != WS_CAPTION {
                        TRANSPARENT
                    } else {
                        0xFFFF_FFFF
                    };
                    (cw * ch) as usize
                ],
            },
        );
        if style & WS_CHILD == 0 {
            s.active = hwnd;
            if s.focus == 0 || !s.windows.contains_key(&s.focus) {
                s.focus = hwnd;
            }
        }
        touch();
        // CREATESTRUCT
        // CREATESTRUCT; the name and class strings stay alive with it
        let text = |t: &str| {
            Box::leak(std::ffi::CString::new(text::to_ansi(&t.replace('\0', ""))).unwrap().into_boxed_c_str()).as_ptr()
                as u32
        };
        let (name_p, class_p) = {
            let w = s.windows.get(&hwnd).unwrap();
            (text(&w.title), text(&w.class))
        };
        cs = Box::leak(Box::new([
            param, inst, menu, parent, h as u32, w as u32, y as u32, x as u32, style, name_p, class_p, 0u32,
        ]));
    }
    let csp = cs.as_ptr() as u32;
    let creating = HOOK16.lock().unwrap().creating;
    if creating.is_some_and(|f| !help::is_ours(hwnd) && !f(hwnd, csp)) {
        destroy(hwnd);
        return 0;
    }
    if dlgproc != 0 && proc_of(hwnd) == 0 {
        // libraries of classes take over the window at the first message that they see
        let sending = HOOK16.lock().unwrap().sending;
        if let Some(f) = sending {
            f(hwnd, WM_NCCREATE, 0, csp);
        }
        // and then expect the ones that follow
        if proc_of(hwnd) != 0
            && (send(hwnd, WM_NCCREATE, 0, csp) == 0 || send(hwnd, WM_CREATE, 0, csp) as u16 == u16::MAX)
        {
            destroy(hwnd);
            return 0;
        }
        return hwnd;
    }
    if style & (WS_CHILD | WS_POPUP) == 0 && STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.is16) {
        limits(hwnd); // the first message of a main window; some programs prepare themselves there
    }
    if send(hwnd, WM_NCCREATE, 0, csp) == 0 && proc_of(hwnd) != 0 {
        destroy(hwnd);
        return 0;
    }
    if send(hwnd, WM_CREATE, 0, csp) == u32::MAX {
        destroy(hwnd);
        return 0;
    }
    let late = style & (WS_CHILD | WS_POPUP | WS_VISIBLE) == 0;
    if late && let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd).filter(|w| w.is16) {
        w.size_untold = true;
        return hwnd;
    }
    tell_size(hwnd);
    hwnd
}

/// WM_SIZE with the size that the window already has.
fn tell_size(hwnd: u32) {
    let (cw, ch) = with_buf(hwnd, |_, w, h| (w, h)).unwrap_or((0, 0));
    send(hwnd, WM_SIZE, 0, (cw as u32 & 0xFFFF) | ((ch as u32) << 16));
}

/// A top-level window is about to disappear: what it covered of the others has to be painted again. Every window keeps
/// its pixels here, but programs rely on this WM_PAINT to show what changed meanwhile. Returns the windows whose
/// uncovered part, in screen coordinates, `erase_exposed` has to erase; none for the classes that ask Windows to keep
/// what they cover, like the one of the dialog boxes.
#[must_use]
fn expose_below(s: &mut State, hwnd: u32) -> Vec<(u32, [i32; 4])> {
    const CS_SAVEBITS: u32 = 0x800;
    let mut exposed = Vec::new();
    let Some(w) = s.windows.get(&hwnd).filter(|w| w.visible && w.style & WS_CHILD == 0) else { return exposed };
    let kept = w.class == DIALOG_CLASS || s.classes.get(&w.class).is_none_or(|c| c.raw[0] & CS_SAVEBITS != 0);
    let (x, y, r, b, z) = (w.x, w.y, w.x + w.w, w.y + w.h, w.z);
    let under = |w: &Window| {
        w.style & WS_CHILD == 0 && w.visible && w.z < z && w.x < r && w.y < b && w.x + w.w > x && w.y + w.h > y
    };
    for (&h, w) in s.windows.iter_mut().filter(|(_, w)| under(w)) {
        w.need_paint = true;
        if w.is16 && !kept {
            exposed.push((h, [x, y, r, b]));
        }
    }
    exposed
}

/// Windows erases what a window uncovers at once, before the WM_PAINT: programs draw over it right away.
fn erase_exposed(exposed: Vec<(u32, [i32; 4])>) {
    for (hwnd, [l, t, r, b]) in exposed {
        let (x, y) = client_position(hwnd);
        let Some(before) = with_buf(hwnd, |px, _, _| px.to_vec()) else { continue };
        erase(hwnd);
        with_buf(hwnd, |px, w, _| {
            if px.len() != before.len() {
                return; // the program changed the size of the window
            }
            for (i, (now, old)) in px.iter_mut().zip(before).enumerate() {
                let (px_x, px_y) = (x + i as i32 % w, y + i as i32 / w);
                if !(l..r).contains(&px_x) || !(t..b).contains(&px_y) {
                    *now = old;
                }
            }
        });
    }
}

/// The window that becomes active when the active one goes away: its owner or, if it has none, the front one.
fn next_active(s: &State, owner: u32) -> u32 {
    if let Some(w) = s.windows.get(&owner).filter(|w| w.visible) {
        return if w.style & WS_CHILD == 0 { owner } else { next_active(s, w.parent) };
    }
    s.windows
        .iter()
        .filter(|(_, w)| w.style & WS_CHILD == 0 && w.visible)
        .max_by_key(|(_, w)| w.z)
        .map_or(0, |(&h, _)| h)
}

/// The active top-level window.
pub fn active_window() -> u32 {
    STATE.lock().unwrap().active
}

pub fn destroy(hwnd: u32) {
    leave_focus(hwnd);
    tell_destroyed(hwnd);
    remove(hwnd);
}

fn children(hwnd: u32) -> Vec<u32> {
    STATE.lock().unwrap().windows.iter().filter(|(_, w)| w.parent == hwnd).map(|(&h, _)| h).collect()
}

/// The keyboard goes from a child window that is about to disappear to its parent.
fn leave_focus(hwnd: u32) {
    let parent = {
        let s = STATE.lock().unwrap();
        let Some(w) = s.windows.get(&hwnd).filter(|w| w.style & WS_CHILD != 0) else { return };
        if s.focus != hwnd && !is_descendant(&s, s.focus, hwnd) {
            return;
        }
        w.parent
    };
    input::SetFocus(parent);
}

fn tell_destroyed(hwnd: u32) {
    send(hwnd, WM_DESTROY, 0, 0);
    for c in children(hwnd) {
        tell_destroyed(c);
    }
}

/// The last message of each window, the children first, and its end.
fn remove(hwnd: u32) {
    for c in children(hwnd) {
        remove(c);
    }
    send(hwnd, WM_NCDESTROY, 0, 0);
    let mut s = STATE.lock().unwrap();
    let parent = s.windows.get(&hwnd).map_or(0, |w| w.parent);
    let exposed = expose_below(&mut s, hwnd);
    if let Some(w) = s.windows.remove(&hwnd) {
        gdi32::release_dc(w.own_dc);
        menu::remove(w.menu); // a window takes its menus with it
        menu::remove(w.system_menu);
    }
    windows::forget(hwnd);
    listbox::remove(hwnd);
    combo::remove(hwnd);
    if s.focus == hwnd {
        s.focus = if s.windows.contains_key(&parent) { parent } else { 0 }
    }
    if s.active == hwnd {
        s.active = next_active(&s, parent)
    }
    if s.capture == hwnd {
        s.capture = 0
    }
    if s.popup.as_ref().is_some_and(|p| p.owner == hwnd) {
        s.popup = None
    }
    if s.drag.is_some_and(|d| d.0 == hwnd) {
        s.drag = None
    }
    s.scrolling = s.scrolling.filter(|h| h.hwnd != hwnd);
    if s.resize.is_some_and(|r| r.hwnd == hwnd) {
        s.resize = None
    }
    drop(s);
    erase_exposed(exposed);
    touch();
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
            if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
                w.need_paint = false;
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
        _ => 0,
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn ShowWindow(hwnd: u32, cmd: u32) -> i32 {
    // SW_MAXIMIZE / SW_SHOWMAXIMIZED, and SW_RESTORE of a maximized window
    let zoomed = STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.restore.is_some());
    if cmd == 3 || (cmd == 9 && zoomed) {
        let was = ShowWindow(hwnd, 5);
        set_maximized(hwnd, cmd == 3);
        return was;
    }
    let changes = |w: &Window| w.is16 && w.visible != (cmd != 0);
    if STATE.lock().unwrap().windows.get(&hwnd).is_some_and(changes) {
        // Visual Basic arranges the other windows of a form when it gets this one
        const WM_SHOWWINDOW: u32 = 0x18;
        send(hwnd, WM_SHOWWINDOW, (cmd != 0) as u32, 0);
    }
    let mut s = STATE.lock().unwrap();
    let exposed = if cmd == 0 { expose_below(&mut s, hwnd) } else { Vec::new() };
    let Some(w) = s.windows.get_mut(&hwnd) else { return 0 };
    let was = w.visible;
    w.visible = cmd != 0;
    match cmd {
        2 | 6 | 7 => w.minimized = !crate::screen::is_inside(), // SW_SHOWMINIMIZED, SW_MINIMIZE, SW_SHOWMINNOACTIVE
        1 | 3 | 9 => w.minimized = false,                       // SW_SHOWNORMAL, SW_SHOWMAXIMIZED, SW_RESTORE
        _ => {}
    }
    // a dialog box is visible here since it was made, before the program gave it its size and showed it
    let erase_now = w.visible && (!was || w.dlgproc != 0) && w.is16 && w.need_erase;
    if w.visible {
        w.need_paint = true;
    }
    if erase_now {
        w.need_erase = false;
    }
    let owner = w.parent;
    if cmd == 0 && s.active == hwnd {
        s.active = next_active(&s, owner);
    }
    // the commands that also activate a window which appears: SW_SHOWNORMAL, SW_SHOWMAXIMIZED, SW_SHOW, SW_RESTORE
    if !was && matches!(cmd, 1 | 3 | 5 | 9) && s.windows[&hwnd].style & WS_CHILD == 0 {
        input::activate(&mut s, hwnd);
    }
    drop(s);
    erase_exposed(exposed);
    if erase_now {
        erase(hwnd);
    }
    let untold = |w: &mut Window| std::mem::take(&mut w.size_untold);
    if cmd != 0 && STATE.lock().unwrap().windows.get_mut(&hwnd).is_some_and(untold) {
        tell_size(hwnd);
    }
    if !was && cmd != 0 {
        add_grip(hwnd);
    }
    touch();
    was as i32
}

/// Whether a point of the screen is in the title bar that a window without one draws by itself.
fn own_title_at(hwnd: u32, x: i32, y: i32) -> bool {
    const WM_NCHITTEST: u32 = 0x84;
    const HTCAPTION: u32 = 2;
    let own = STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| {
        w.is16 && w.enabled && w.style & WS_CHILD == 0 && !surface::has_caption(w) && !w.class.starts_with('#')
    });
    own && send(hwnd, WM_NCHITTEST, 0, (x as u32 & 0xFFFF) | ((y as u32) << 16)) & 0xFFFF == HTCAPTION
}

/// Such title bars were made for 640x480 and are some 8 pixels high, too little to grab today: this layer extends them
/// upwards, to the height of the others.
fn add_grip(hwnd: u32) {
    const GRIP: i32 = 12;
    let Some((x, y)) = ({
        let s = STATE.lock().unwrap();
        s.windows.get(&hwnd).filter(|w| w.grip == 0).map(|w| (w.x + w.w / 2, w.y + 3))
    }) else {
        return;
    };
    if !own_title_at(hwnd, x, y) {
        return;
    }
    let mut s = STATE.lock().unwrap();
    let Some(w) = s.windows.get_mut(&hwnd) else { return };
    w.grip = GRIP;
    // room for it at the top of the screen: the windows of the program keep their arrangement
    let down = GRIP - w.y;
    if (1..=GRIP).contains(&down) {
        s.windows.values_mut().filter(|w| w.style & WS_CHILD == 0).for_each(|w| w.y += down);
    }
}

/// Windows erases the background when a window appears; WM_PAINT comes later, without erasing.
fn erase(hwnd: u32) {
    let hdc = GetDC(hwnd);
    if send(hwnd, WM_ERASEBKGND, hdc, 0) == 0 {
        fill_background(hwnd);
    }
    ReleaseDC(hwnd, hdc);
}

/// A dialog box created already visible appears once WM_INITDIALOG has run.
pub fn erase_dialog(dlg: u32) {
    let pending =
        STATE.lock().unwrap().windows.get_mut(&dlg).is_some_and(|w| w.visible && std::mem::take(&mut w.need_erase));
    if pending {
        erase(dlg);
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn UpdateWindow(hwnd: u32) -> i32 {
    let pending = STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.need_paint);
    if pending && is_shown(hwnd) {
        send(hwnd, WM_PAINT, 0, 0);
    }
    1
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn InvalidateRect(hwnd: u32, _rect: u32, erase: i32) -> i32 {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        w.need_paint = true;
        w.need_erase |= erase != 0;
    }
    1
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn GetClientRect(hwnd: u32, rect: *mut i32) -> i32 {
    unsafe {
        if hwnd == 1 {
            *rect = 0;
            *rect.add(1) = 0;
            *rect.add(2) = desktop_w() as i32;
            *rect.add(3) = desktop_h() as i32;
            return 1;
        }
        match with_buf(hwnd, |_, w, h| (w, h)) {
            Some((w, h)) => {
                *rect = 0;
                *rect.add(1) = 0;
                *rect.add(2) = w;
                *rect.add(3) = h;
                1
            }
            None => 0,
        }
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn MoveWindow(hwnd: u32, x: i32, y: i32, w: i32, h: i32, _repaint: i32) -> i32 {
    move_window_kind(hwnd, x, y, w, h, 0)
}

const SIZE_RESTORED: u32 = 0;
const SIZE_MAXIMIZED: u32 = 2;

/// Maximizes a window (it fills the desktop) or puts it back where it was. The program gets WM_SIZE with
/// SIZE_MAXIMIZED or SIZE_RESTORED. Does nothing when the window is already in that state.
pub fn set_maximized(hwnd: u32, on: bool) {
    let inside = {
        let s = STATE.lock().unwrap();
        s.windows.get(&hwnd).filter(|w| surface::is_framed_child(w)).map(|w| mdi::full_size(&s, w))
    };
    let full = inside.unwrap_or_else(|| if on { limits(hwnd).maximized } else { (0, 0, 0, 0) });
    let target = {
        let mut s = STATE.lock().unwrap();
        let Some(w) = s.windows.get_mut(&hwnd) else { return };
        if on == w.restore.is_some() || (on && w.style & WS_CHILD != 0 && inside.is_none()) {
            return;
        }
        if on {
            w.restore = Some((w.x, w.y, w.w, w.h));
            full
        } else {
            w.restore.take().unwrap()
        }
    };
    move_window_kind(hwnd, target.0, target.1, target.2, target.3, if on { SIZE_MAXIMIZED } else { SIZE_RESTORED });
    touch();
}

/// Sizes the program accepts for a window.
#[derive(Clone, Copy)]
pub(super) struct Limits {
    maximized: (i32, i32, i32, i32),
    min: (i32, i32),
    max: (i32, i32),
}

impl Limits {
    const NONE: Limits =
        Limits { maximized: (0, 0, 0, 0), min: (input::MIN_W, input::MIN_H), max: (i32::MAX, i32::MAX) };

    fn clamp(&self, w: i32, h: i32) -> (i32, i32) {
        (w.min(self.max.0).max(self.min.0), h.min(self.max.1).max(self.min.1))
    }
}

/// Asks the program with WM_GETMINMAXINFO, whose answer may be smaller than the screen: some programs only have room
/// for that much.
pub(super) fn limits(hwnd: u32) -> Limits {
    const WM_GETMINMAXINFO: u32 = 0x24;
    const FREE: i32 = 0x7FFF;
    let (x, y, w, h) = work_area();
    // reserved, maximized size, maximized position, smallest and largest size when resizing
    let mut m = [0, 0, w, h, x, y, input::MIN_W, input::MIN_H, FREE, FREE];
    send(hwnd, WM_GETMINMAXINFO, 0, m.as_mut_ptr() as usize as u32);
    let free = |v: i32| if v <= 0 || v == FREE { i32::MAX } else { v };
    let max = (free(m[8]), free(m[9]));
    Limits {
        maximized: (m[4], m[5], m[2].min(max.0), m[3].min(max.1)),
        min: (m[6].max(input::MIN_W), m[7].max(input::MIN_H)),
        max,
    }
}

/// Part of the screen free of panels, for maximized windows: (x, y, width, height).
static WORK_AREA: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);

pub fn set_work_area(r: (i32, i32, i32, i32)) {
    *WORK_AREA.lock().unwrap() = Some(r);
}

pub fn work_area() -> (i32, i32, i32, i32) {
    WORK_AREA.lock().unwrap().unwrap_or((0, 0, desktop_w() as i32, desktop_h() as i32))
}

/// Minimizes a window or brings it back.
pub fn set_minimized(hwnd: u32, on: bool) {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        w.minimized = on;
    }
    touch();
}

pub fn toggle_maximized(hwnd: u32) {
    let state = STATE.lock().unwrap().windows.get(&hwnd).map(|w| (w.restore.is_none(), w.style & WS_MAXIMIZEBOX != 0));
    match state {
        Some((true, false)) | None => {} // no button for the user to maximize it
        Some((on, _)) => set_maximized(hwnd, on),
    }
}

pub const WM_WINDOWPOSCHANGING: u32 = 0x46;
pub const WM_WINDOWPOSCHANGED: u32 = 0x47;

/// MoveWindow, telling the program how the size changed (`size_kind` is the WM_SIZE wParam).
fn move_window_kind(hwnd: u32, x: i32, y: i32, w: i32, h: i32, size_kind: u32) -> i32 {
    let before = STATE.lock().unwrap().windows.get(&hwnd).filter(|w| w.proc_ != 0).map(|w| (w.x, w.y, w.w, w.h));
    // WINDOWPOS of 16 bits: the window, the one it goes after, place, size, and what does not change. Before the change, while the
    // window still has the old size, the program may choose other values.
    let mut pos = [hwnd as i16, 0, x as i16, y as i16, w as i16, h as i16, 0];
    let told = before.is_some_and(|b| b != (x, y, w, h));
    if let Some(b) = before.filter(|_| told) {
        const SWP_NOZORDER_NOACTIVATE: i16 = 0x14;
        pos[6] = SWP_NOZORDER_NOACTIVATE | ((b.2, b.3) == (w, h)) as i16 | (((b.0, b.1) == (x, y)) as i16) << 1;
        send(hwnd, WM_WINDOWPOSCHANGING, 0, pos.as_mut_ptr() as usize as u32);
    }
    let [_, _, x, y, w, h, _] = pos.map(i32::from);
    let changed = |mut pos: [i16; 7]| {
        if told {
            send(hwnd, WM_WINDOWPOSCHANGED, 0, pos.as_mut_ptr() as usize as u32);
        }
    };
    let (cw, ch);
    {
        let mut s = STATE.lock().unwrap();
        let nudge = {
            // buttons of Win16 double-frame dialogs (e.g. OK/Go Back in Civilization) move up
            // BUTTON_NUDGE px from what the program requests (adjustment requested by the user)
            let w0 = s.windows.get(&hwnd);
            let parent_framed = w0.is_some_and(|c| {
                c.kind == "button"
                    && c.style & WS_CHILD != 0
                    && s.windows.get(&c.parent).is_some_and(|p| p.is16 && dlg_frame(p.style) > 0)
            });
            if parent_framed { BUTTON_NUDGE } else { 0 }
        };
        let Some(win) = s.windows.get_mut(&hwnd) else { return 0 };
        win.x = x;
        win.y = y - nudge;
        win.w = w;
        win.h = h;
        let (inner_w, inner_h) = client_size(style_of_frame(win.kind, win.proc_, win.style), win.menu != 0, w, h);
        let (horizontal, vertical) = scroll::bars(win);
        let line = 2 * child_frame(win.kind, win.proc_, win.style);
        cw = (inner_w - line - if vertical { scroll::SIZE } else { 0 }).max(0);
        ch = (inner_h - line - if horizontal { scroll::SIZE } else { 0 }).max(0);
        if size_kind == SIZE_RESTORED && (cw, ch) == (win.cw, win.ch) {
            // programs that place a window when they are told its size would never end
            drop(s);
            touch();
            changed(pos);
            return 1;
        }
        win.cw = cw;
        win.ch = ch;
        win.size_untold = false;
        let empty = if win.style & WS_CHILD != 0 && !surface::has_caption(win) { TRANSPARENT } else { 0xFFFF_FFFF };
        win.buf = vec![empty; (cw * ch) as usize];
        win.need_paint = true;
        win.need_erase = true;
    }
    changed(pos);
    send(hwnd, WM_SIZE, size_kind, (cw as u32 & 0xFFFF) | ((ch as u32) << 16));
    1
}

// ---- message queue ------------------------------------------------------------------------

unsafe fn write_msg(out: *mut u32, m: Msg) {
    unsafe {
        *out = m.hwnd;
        *out.add(1) = m.message;
        *out.add(2) = m.wparam;
        *out.add(3) = m.lparam;
        *out.add(4) = now_ms();
        let (cx, cy) = input::cursor();
        *out.add(5) = cx as u32;
        *out.add(6) = cy as u32;
    }
}

/// Next message: queue, then pending WM_PAINT, then WM_QUIT.
fn next_message(remove: bool) -> Option<Msg> {
    next_message_filtered(remove, 0, 0, 0)
}

/// Like `next_message`, honoring the window filter (`hwnd`, 0 = any) and the message range filter
/// (`min..=max`, both 0 = all), like `PeekMessage`/`GetMessage`.
fn is_descendant(s: &State, mut h: u32, root: u32) -> bool {
    for _ in 0..16 {
        match s.windows.get(&h) {
            Some(w) if w.parent != 0 => h = w.parent,
            _ => return false,
        }
        if h == root {
            return true;
        }
    }
    false
}

fn next_message_filtered(remove: bool, hwnd: u32, min: u32, max: u32) -> Option<Msg> {
    input::pump(); // pending input and expired timers become messages
    help::run();
    let in_range = |m: u32| (min == 0 && max == 0) || (m >= min && m <= max);
    let mut s = STATE.lock().unwrap();
    if is_saver() {
        s.queue.retain(|m| !input::is_hand(m.message)); // any of them would end it
    }
    input::drop_late_commands(&mut s);
    let me = 0;
    // Messages of a thread (PostThreadMessage) go to it alone.
    if (hwnd == 0 || hwnd == u32::MAX)
        && let Some(i) = s.thread_msgs.iter().position(|(t, m)| *t == me && in_range(m.message))
    {
        let m = s.thread_msgs[i].1;
        if remove {
            s.thread_msgs.remove(i);
        }
        return Some(m);
    }
    // The window filter includes children (as on Windows); a window's messages go to the thread that
    // created it (MFC keeps its window objects per thread).
    let for_window = |s: &State, h: u32| {
        (hwnd == 0 || h == hwnd || is_descendant(s, h, hwnd)) && s.windows.get(&h).is_none_or(|w| w.thread == me)
    };
    if let Some(i) = s.queue.iter().position(|m| in_range(m.message) && for_window(&s, m.hwnd)) {
        let m = input::as_delivered(s.queue[i]);
        if remove {
            s.queue.remove(i);
            if m.message == WM_MOUSEMOVE && s.capture == 0 {
                drop(s);
                send(m.hwnd, WM_SETCURSOR, m.hwnd, 1 | (WM_MOUSEMOVE << 16)); // HTCLIENT
            }
        }
        return Some(m);
    }
    if in_range(WM_PAINT)
        && let Some((&h, _)) = s.windows.iter().find(|&(&h, w)| w.need_paint && w.visible && for_window(&s, h))
    {
        return Some(Msg { hwnd: h, message: WM_PAINT, wparam: 0, lparam: 0 });
    }
    if let Some(i) = s.timer_msgs.iter().position(|m| in_range(m.message) && for_window(&s, m.hwnd)) {
        let m = s.timer_msgs[i];
        if remove {
            s.timer_msgs.remove(i);
        }
        return Some(m);
    }
    if in_range(WM_QUIT) {
        // WM_QUIT is delivered once: a program that keeps polling after it has seen it does not get it again
        let code = if remove { s.quit.take() } else { s.quit };
        return code.map(|code| Msg { hwnd: 0, message: WM_QUIT, wparam: code, lparam: 0 });
    }
    None
}

/// Called when there is nothing to do. In capture mode (`--shot`) time is virtual: advances
/// frames (`wait` script, timers) and, once exhausted, saves the PNG and exits. With a viewer, sleeps.
fn idle() {
    if shot_mode() {
        // Yields real time to the program threads (program time is virtual, theirs is not).
        std::thread::sleep(std::time::Duration::from_millis(5));
        if input::take_wait() {
            input::advance_virtual(50);
            return;
        }
        if input::has_pending() {
            return;
        }
        let max_frames: u32 = std::env::var("WIN16_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(30);
        {
            let mut s = STATE.lock().unwrap();
            if !s.timers.is_empty() && s.frames < max_frames {
                s.frames += 1;
                drop(s);
                input::advance_virtual(50);
                return;
            }
        }
        if let Some(path) = capture_file() {
            dump_screenshot(&path);
        }
        crate::host::exit(0)
    }
    // a program that took the screen already rests while it waits for the retrace, in each picture
    let rest = if crate::vga::rest() { 1 } else { 8 };
    std::thread::sleep(std::time::Duration::from_millis(rest));
}

/// Empty looks at the queue that go without a rest.
static BUSY_LOOKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The program read from a disk. Some look at the queue for each byte of what they have just read: resting in each look
/// would turn a moment into half a minute.
pub fn has_read() {
    BUSY_LOOKS.store(2048, std::sync::atomic::Ordering::Relaxed);
}

fn still_reading() -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    BUSY_LOOKS.try_update(Relaxed, Relaxed, |n| n.checked_sub(1)).is_ok()
}

/// Whether this empty look goes without a rest because the program does nothing but look, again and again: it is busy with
/// a long calculation (Civilization II looks for each square of the world that it makes, tens of thousands of times). One
/// look of each 32 still rests, as a program that only waits does the same.
fn still_working() -> bool {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static LAST: AtomicU32 = AtomicU32::new(0);
    static IN_A_ROW: AtomicU32 = AtomicU32::new(0);
    let calls = crate::api::CALLS.load(Relaxed);
    let alone = calls.wrapping_sub(LAST.swap(calls, Relaxed)) == 1;
    let row = if alone { IN_A_ROW.load(Relaxed).wrapping_add(1) } else { 0 };
    IN_A_ROW.store(row, Relaxed);
    goes_on(row)
}

fn goes_on(row: u32) -> bool {
    row > 16 && !row.is_multiple_of(32)
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn PeekMessageA(out: *mut u32, hwnd: u32, min: u32, max: u32, remove: u32) -> i32 {
    unsafe {
        match next_message_filtered(remove & PM_REMOVE != 0, hwnd, min, max) {
            Some(m) => {
                write_msg(out, m);
                1
            }
            None => {
                if shot_mode() || !still_reading() && !still_working() {
                    idle();
                }
                0
            }
        }
    }
}

/// GetMessage: waits for the next message; 0 when it is WM_QUIT.
pub unsafe fn get_message(out: *mut u32, hwnd: u32, min: u32, max: u32) -> i32 {
    unsafe {
        loop {
            if let Some(m) = next_message_filtered(true, hwnd, min, max) {
                write_msg(out, m);
                return (m.message != WM_QUIT) as i32;
            }
            idle();
        }
    }
}

pub fn post_message(hwnd: u32, message: u32, wparam: u32, lparam: u32) -> i32 {
    let mut s = STATE.lock().unwrap();
    if hwnd != 0 && !s.windows.contains_key(&hwnd) {
        return 0;
    }
    s.queue.push_back(Msg { hwnd, message, wparam, lparam });
    1
}

#[allow(non_snake_case)]
pub extern "stdcall" fn PostQuitMessage(code: u32) {
    STATE.lock().unwrap().quit = Some(code);
}

// ---- painting -----------------------------------------------------------------------------

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn BeginPaint(hwnd: u32, ps: *mut u32) -> u32 {
    unsafe {
        let hdc = GetDC(hwnd);
        let (erase, cw, ch) = {
            let mut s = STATE.lock().unwrap();
            let Some(w) = s.windows.get_mut(&hwnd) else { return 0 };
            w.need_paint = false;
            (std::mem::take(&mut w.need_erase), w.cw, w.ch)
        };
        if erase && send(hwnd, WM_ERASEBKGND, hdc, 0) == 0 {
            fill_background(hwnd);
        }
        // PAINTSTRUCT: hdc, fErase, rcPaint(4), fRestore, fIncUpdate, rgbReserved[32]
        std::ptr::write_bytes(ps as *mut u8, 0, 64);
        *ps = hdc;
        *ps.add(1) = erase as u32;
        *ps.add(4) = cw as u32;
        *ps.add(5) = ch as u32;
        hdc
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn EndPaint(hwnd: u32, ps: *const u32) -> i32 {
    ReleaseDC(hwnd, unsafe { *ps })
}

#[allow(non_snake_case)]
pub extern "stdcall" fn GetDC(hwnd: u32) -> u32 {
    const CS_OWNDC: u32 = 0x20;
    // a class can ask for one DC per window, which keeps its fonts and colors from one use to the next
    let mut s = STATE.lock().unwrap();
    let own = s
        .windows
        .get(&hwnd)
        .is_some_and(|w| w.is16 && s.classes.get(&w.class).is_some_and(|c| c.raw[0] & CS_OWNDC != 0));
    match s.windows.get_mut(&hwnd).filter(|_| own) {
        Some(w) => {
            if w.own_dc == 0 {
                w.own_dc = gdi32::dc_for_window(hwnd);
            }
            w.own_dc
        }
        None => gdi32::dc_for_window(hwnd),
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn ReleaseDC(_hwnd: u32, hdc: u32) -> i32 {
    if !STATE.lock().unwrap().windows.values().any(|w| w.own_dc == hdc) {
        gdi32::release_dc(hdc);
    }
    1
}

// ---- resources, dialogs, menus (stubs) ----------------------------------------------------

/// Buttons of a message box, by the low 4 bits of its type (MB_OK, MB_OKCANCEL, ...): (id, text).
fn box_buttons(kind: u32) -> &'static [(u32, &'static str)] {
    match kind & 0xF {
        1 => &[(1, "OK"), (2, "Cancel")],
        2 => &[(3, "Abort"), (4, "Retry"), (5, "Ignore")],
        3 => &[(6, "Yes"), (7, "No"), (2, "Cancel")],
        4 => &[(6, "Yes"), (7, "No")],
        5 => &[(4, "Retry"), (2, "Cancel")],
        _ => &[(1, "OK")],
    }
}

/// `--answer`: the button pressed in every message box that has it (0 = ask).
static ANSWER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn MessageBoxA(hwnd: u32, text: u32, caption: u32, kind: u32) -> i32 {
    unsafe {
        let (caption, text) = (if caption == 0 { "Error".into() } else { cstr(caption) }, cstr(text));
        eprintln!("[MessageBox] {caption}\n{text}");
        let buttons = box_buttons(kind);
        let answer = ANSWER.load(std::sync::atomic::Ordering::Relaxed);
        if buttons.iter().any(|b| b.0 == answer) {
            return answer as i32;
        }
        let default = buttons[((kind >> 8) as usize & 3).min(buttons.len() - 1)].0;
        if shot_mode() && std::env::var_os("WIN16_SHOW_BOXES").is_none() {
            // nobody to ask, so a program that insists on the same question would never end
            static BOXES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let shown = BOXES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if shown == 0 && std::env::var_os("WIN16_BOX_REPORT").is_some() || shown == 50 {
                crate::host::crash::report("none, the program showed a message", "", crate::trans::program_position());
                crate::host::crash::finished();
            }
            if shown == 50 {
                crate::host::exit(1);
            }
            return default as i32;
        }
        message_dialog(hwnd, &caption, &text, buttons, default)
    }
}

extern "stdcall" fn msgbox_proc(hwnd: u32, msg: u32, w: u32, _l: u32) -> u32 {
    if msg != WM_COMMAND {
        return 0;
    }
    if find_child(hwnd, w & 0xFFFF).is_some() {
        EndDialog(hwnd, w & 0xFFFF);
    }
    1
}

/// Position of a box of this layer: over the active window of the program, not in the middle of the screen, where
/// other windows of the desktop could hide it.
fn centered(w: i32, h: i32) -> (i32, i32) {
    let s = STATE.lock().unwrap();
    let (x, y, ow, oh) = match s.windows.get(&s.active).filter(|a| a.visible && !a.minimized) {
        Some(a) => (a.x, a.y, a.w, a.h),
        None => (0, 0, desktop_w() as i32, desktop_h() as i32),
    };
    (x + (ow - w) / 2, y + (oh - h) / 2)
}

/// The modal window of MessageBox: the text, one static per line, and the buttons under it.
fn message_dialog(parent: u32, title: &str, text: &str, buttons: &[(u32, &str)], default: u32) -> i32 {
    const COLUMNS: usize = 56;
    let mut lines: Vec<String> = Vec::new();
    // Visual Basic programs often break the lines with only a carriage return
    for line in text.replace("\r\n", "\n").replace('\r', "\n").lines() {
        let mut cur = String::new();
        for word in line.split(' ') {
            if !cur.is_empty() && cur.chars().count() + 1 + word.chars().count() > COLUMNS {
                lines.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(word);
        }
        lines.push(cur);
    }
    let columns = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0).max(title.chars().count()) as i32;
    let n = buttons.len() as i32;
    let w = (columns * 8 + 32).max(n * 96 + 24).min(desktop_w() as i32);
    let h = CAPTION_H + 16 + lines.len() as i32 * 18 + 12 + 26 + 14;
    let (x, y) = centered(w, h);
    let dlg = unsafe {
        create_window(
            DIALOG_CLASS.into(),
            title.to_string(),
            0x8000_0000 | WS_CAPTION | 0x80 | WS_VISIBLE,
            x,
            y,
            w,
            h,
            parent,
            0,
            0,
            0,
            msgbox_proc as *const () as usize as u32,
        )
    };
    let child = |class: &str, text: &str, style: u32, x: i32, y: i32, w: i32, h: i32, id: u32| unsafe {
        create_window(class.into(), text.to_string(), style | WS_CHILD | WS_VISIBLE, x, y, w, h, dlg, id, 0, 0, 0)
    };
    for (i, line) in lines.iter().enumerate() {
        child("static", &line.replace('&', "&&"), 0, 16, 16 + i as i32 * 18, w - 24, 18, 0xFFFF);
    }
    let left = (w - (n * 96 - 8)) / 2;
    for (i, &(id, text)) in buttons.iter().enumerate() {
        child(
            "button",
            text,
            (id == default) as u32 | WS_TABSTOP,
            left + i as i32 * 96,
            16 + lines.len() as i32 * 18 + 12,
            88,
            26,
            id,
        );
    }
    if STATE.lock().unwrap().windows.get(&dlg).is_some_and(|w| w.is16) {
        // the program took over the box, as CTL3D does, and gives it another background
        fill_dialog(dlg);
    }
    STATE.lock().unwrap().focus = find_child(dlg, default).unwrap_or(0);
    let r = run_modal(dlg);
    if r == 0 { default as i32 } else { r }
}

// ---- wsprintfA (cdecl, variadic) ----------------------------------------------------------

// ---- screen capture -----------------------------------------------------------------------

/// The picture of a program that is still busy when the time of the test ends.
pub fn save_late_shot() {
    if let Some(path) = input::capture_file() {
        dump_screenshot(&path);
    }
}

pub fn dump_screenshot(path: &str) {
    if std::env::var_os("WIN16_TRACE").is_some() {
        for (h, w) in &STATE.lock().unwrap().windows {
            eprintln!(
                "[window {h:#x}] class={:?} title={:?} pos=({}, {}) size={}x{} client={}x{} style={:#x} visible={} parent={:#x}",
                w.class, w.title, w.x, w.y, w.w, w.h, w.cw, w.ch, w.style, w.visible, w.parent
            );
        }
    }
    let (w, h, desk) = composite();
    let n = STATE.lock().unwrap().windows.len();
    match crate::host::png::write(path, w, h, &desk) {
        Ok(()) => eprintln!("[{}] capture saved to {path} ({n} windows)", crate::host::name()),
        Err(e) => eprintln!("[{}] failed to save {path}: {e}", crate::host::name()),
    }
}

// ---- dialogs ------------------------------------------------------------------------------

/// Runs a dialog until EndDialog and destroys it; 0 when the program is quitting.
pub fn run_modal(dlg: u32) -> i32 {
    // the owner does not take input while the dialog box is open
    let owner = GetParent(dlg);
    let was_enabled = owner != 0 && EnableWindow(owner, 0) == 0;
    let result = modal_loop(dlg);
    if was_enabled {
        EnableWindow(owner, 1);
    }
    result
}

fn modal_loop(dlg: u32) -> i32 {
    loop {
        let ended = STATE.lock().unwrap().windows.get(&dlg).and_then(|w| w.ended);
        if let Some(r) = ended {
            destroy(dlg);
            return r;
        }
        match next_message(true) {
            Some(m) if m.message == WM_QUIT => {
                destroy(dlg);
                return 0; // WM_QUIT stays flagged and ends the main loop
            }
            Some(m) => {
                send(m.hwnd, m.message, m.wparam, m.lparam);
            }
            None => idle(),
        }
    }
}

// ---- file dialog (GetOpenFileName / GetSaveFileName) ------------------------------------------

static FILE_PICK: Mutex<Option<String>> = Mutex::new(None);

fn child_text(dlg: u32, id: u32) -> String {
    find_child(dlg, id).and_then(|c| STATE.lock().unwrap().windows.get(&c).map(|w| w.title.clone())).unwrap_or_default()
}

/// File dialog procedure (native): OK/Cancel, selection and double click on the list.
extern "stdcall" fn filedlg_proc(hwnd: u32, msg: u32, w: u32, _l: u32) -> u32 {
    if msg != WM_COMMAND {
        return 0;
    }
    let (id, code) = (w & 0xFFFF, w >> 16);
    match id {
        1 => {
            let name = child_text(hwnd, 1000).trim().to_string();
            if !name.is_empty() {
                *FILE_PICK.lock().unwrap() = Some(name);
                EndDialog(hwnd, 1);
            }
            1
        }
        2 => {
            EndDialog(hwnd, 0);
            1
        }
        1001 if code == 1 || code == 2 => {
            if let Some(list) = find_child(hwnd, 1001) {
                let sel = listbox::selection(list);
                let mut buf = [0u8; 260];
                if sel >= 0 && send(list, 0x189, sel as u32, buf.as_mut_ptr() as u32) != u32::MAX {
                    let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
                    set_text(find_child(hwnd, 1000).unwrap_or(0), text::from_ansi(&buf[..n]));
                    if code == 2 {
                        return filedlg_proc(hwnd, WM_COMMAND, 1, 0);
                    }
                }
            }
            1
        }
        _ => 0,
    }
}

/// Shows a modal "open/save" dialog. `dir` is a program path (empty = root C:\), `ext` is the
/// filter extension (without dot; empty or "*" = all). Returns the typed/chosen name.
pub fn file_dialog(parent: u32, title: &str, dir: &str, ext: &str, default_name: &str, save: bool) -> Option<String> {
    // the program may name no owner: without one, its other windows could cover the dialog box
    let parent = if parent != 0 && IsWindowEnabled(parent) != 0 { parent } else { active_window() };
    let (w, h) = (372, 246 + CAPTION_H);
    let (x, y) = centered(w, h);
    let dlg = unsafe {
        create_window(
            DIALOG_CLASS.into(),
            title.to_string(),
            0x8000_0000 | WS_CAPTION | 0x80 | WS_VISIBLE,
            x,
            y,
            w,
            h,
            parent,
            0,
            0,
            0,
            filedlg_proc as *const () as usize as u32,
        )
    };
    let child = |class: &str, text: &str, style: u32, x: i32, y: i32, w: i32, h: i32, id: u32| unsafe {
        create_window(class.into(), text.to_string(), style | WS_CHILD | WS_VISIBLE, x, y, w, h, dlg, id, 0, 0, 0)
    };
    child("static", "File name:", 0, 10, 8, 120, 16, 0xFFFF);
    child("edit", default_name, 0x0080_0000 | 0x80 | WS_TABSTOP, 10, 26, 250, 22, 1000);
    let listing_dir = crate::host::files::host_path(dir);
    child("static", if save { "Existing saved games:" } else { "Files:" }, 0, 10, 56, 250, 16, 0xFFFF);
    let list = child("listbox", "", 0x0080_0000 | 0x20_0000 | 0x3 | WS_TABSTOP, 10, 74, 250, 160, 1001);
    let pattern_ext = ext.trim_start_matches("*.").trim_start_matches('*').trim_start_matches('.');
    if let Ok(rd) = std::fs::read_dir(&listing_dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let ok = e.path().is_file()
                && (pattern_ext.is_empty()
                    || name.rsplit_once('.').is_some_and(|(_, x)| x.eq_ignore_ascii_case(pattern_ext)));
            if ok {
                let c = std::ffi::CString::new(text::to_ansi(&name)).unwrap_or_default();
                send(list, 0x180, 0, c.as_ptr() as u32);
            }
        }
    }
    child("button", "OK", 1, 274, 26, 88, 26, 1);
    child("button", "Cancel", 0, 274, 60, 88, 26, 2);
    *FILE_PICK.lock().unwrap() = None;
    STATE.lock().unwrap().focus = find_child(dlg, 1000).unwrap_or(0);
    if run_modal(dlg) == 1 { FILE_PICK.lock().unwrap().take() } else { None }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn EndDialog(dlg: u32, result: u32) -> i32 {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&dlg) {
        w.ended = Some(result as i32);
    }
    1
}

fn find_child(dlg: u32, id: u32) -> Option<u32> {
    STATE.lock().unwrap().windows.iter().find(|(_, w)| w.parent == dlg && w.id == id).map(|(&h, _)| h)
}

#[allow(non_snake_case)]
pub extern "stdcall" fn GetDlgItem(dlg: u32, id: u32) -> u32 {
    find_child(dlg, id).unwrap_or(0)
}

pub fn set_text(hwnd: u32, text: String) {
    touch();
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        w.title = text;
        w.need_paint = true;
    }
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn SetWindowTextA(hwnd: u32, text: u32) -> i32 {
    unsafe {
        set_text(hwnd, cstr(text));
        1
    }
}

pub unsafe fn copy_title(hwnd: u32, buf: *mut u8, max: i32) -> i32 {
    unsafe {
        let t = STATE.lock().unwrap().windows.get(&hwnd).map(|w| text::to_ansi(&w.title)).unwrap_or_default();
        let n = t.len().min((max.max(1) - 1) as usize);
        std::ptr::copy_nonoverlapping(t.as_ptr(), buf, n);
        *buf.add(n) = 0;
        n as i32
    }
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn GetWindowTextA(hwnd: u32, buf: *mut u8, max: i32) -> i32 {
    unsafe { copy_title(hwnd, buf, max) }
}

// ---- strings, text and metrics ------------------------------------------------------------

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

const DT_WORDBREAK: u32 = 0x10;
const DT_SINGLELINE: u32 = 0x20;

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn DrawTextA(hdc: u32, s: *const u8, n: i32, rect: *mut i32, flags: u32) -> i32 {
    unsafe {
        let Some((fg, bk)) = gdi32::text_style(hdc) else { return 0 };
        let bytes = if n < 0 {
            std::ffi::CStr::from_ptr(s as *const i8).to_bytes()
        } else {
            std::slice::from_raw_parts(s, n as usize)
        };
        let label = text::strip_mnemonic(&text::from_ansi(bytes));
        let (l, t, r, b) = (*rect, *rect.add(1), *rect.add(2), *rect.add(3));
        let font = fnt::get(gdi32::font_idx(hdc));
        let width = |s: &[u8]| font.as_ref().map_or_else(|| text::width(s), |f| f.width(s));
        let line_h = font.as_ref().map_or(text::LINE_H, |f| f.height);
        let lines = match flags & (DT_SINGLELINE | DT_WORDBREAK) {
            0 => text::wrap(&label, i32::MAX, width),
            DT_WORDBREAK => text::wrap(&label, r - l, width),
            _ => vec![label],
        };
        let (tw, lh) = (lines.iter().map(|s| width(s)).max().unwrap_or(0), line_h * lines.len() as i32);
        if flags & 0x400 != 0 {
            // DT_CALCRECT
            *rect.add(2) = l + tw;
            *rect.add(3) = t + lh;
            return lh;
        }
        // where a line starts: DT_CENTER / DT_RIGHT
        let start = |tw: i32| match flags & 3 {
            0 => l,
            2 => r - tw,
            _ => l + (r - l - tw) / 2,
        };
        // DT_VCENTER, which Windows only obeys in texts of a single line
        let y = if flags & 4 != 0 && flags & DT_SINGLELINE != 0 { t + (b - t - lh) / 2 } else { t };
        // SetTextAlign: the current position replaces the rectangle's corner, and y can be the baseline
        let align = gdi32::GetTextAlign(hdc);
        let from = (align & 1 != 0).then(|| gdi32::advance_position(hdc, tw));
        let y = from.map_or(y, |p| p.1);
        let ascent = font.as_ref().map_or(text::ASCENT, |f| f.ascent);
        let y = if align & 24 == 24 { y - ascent } else { y };
        gdi32::with_dc_target(hdc, |px, w, h| {
            // the part outside the rectangle is not drawn (except with DT_NOCLIP)
            let whole = flags & 0x100 != 0;
            let (cl, ct) = if whole { (0, 0) } else { (l.max(0), t.max(0)) };
            let (cr, cb) = if whole { (w, h) } else { (r.min(w), b.min(h)) };
            if cl >= cr || ct >= cb {
                return;
            }
            let row = |y: i32| (y * w + cl) as usize..(y * w + cr) as usize;
            let mut part: Vec<u32> = (ct..cb).flat_map(|y| px[row(y)].iter().copied()).collect();
            let (cw, ch) = (cr - cl, cb - ct);
            let mut bf = Buf { px: &mut part, w: cw, h: ch };
            for (i, line) in lines.iter().enumerate() {
                let tw = width(line);
                let (x, y) = (from.map_or_else(|| start(tw), |p| p.0) - cl, y - ct + i as i32 * line_h);
                if let Some(c) = bk {
                    bf.fill(x, y, x + tw, y + line_h, gdi32::colorref_to_px(c));
                }
                match &font {
                    Some(f) => {
                        f.draw(bf.px, bf.w, bf.h, x, y, line, gdi32::colorref_to_px(fg));
                    }
                    None => {
                        bf.text(x, y, line, gdi32::colorref_to_px(fg));
                    }
                }
            }
            for (y, line) in (ct..cb).zip(part.chunks_exact(cw as usize)) {
                px[row(y)].copy_from_slice(line);
            }
        });
        lh
    }
}

// ---- input and miscellaneous (stubs until real input exists) ------------------------------

// ---- window geometry and attributes -------------------------------------------------------

/// Origin (in screen coordinates) of the client area of `hwnd`.
fn client_origin(s: &State, hwnd: u32) -> (i32, i32) {
    let Some(w) = s.windows.get(&hwnd) else { return (0, 0) };
    if w.style & WS_CHILD != 0 {
        let (px, py) = client_origin(s, w.parent);
        if surface::has_caption(w) {
            let ((x, y, ..), (dx, dy)) = (surface::child_rect(s, hwnd, w), surface::client_offset(w));
            return (px + x + dx, py + y + dy);
        }
        let line = child_frame(w.kind, w.proc_, w.style);
        (px + w.x + line, py + w.y + line)
    } else {
        let (dx, dy) = surface::client_offset(w);
        (w.x + dx, w.y + dy)
    }
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn GetWindowRect(hwnd: u32, r: *mut i32) -> i32 {
    unsafe {
        if hwnd == 1 {
            // desktop
            *r = 0;
            *r.add(1) = 0;
            *r.add(2) = desktop_w() as i32;
            *r.add(3) = desktop_h() as i32;
            return 1;
        }
        let s = STATE.lock().unwrap();
        let Some(w) = s.windows.get(&hwnd) else { return 0 };
        let (x, y) = if w.style & WS_CHILD != 0 { client_origin(&s, w.parent) } else { (0, 0) };
        *r = x + w.x;
        *r.add(1) = y + w.y;
        *r.add(2) = x + w.x + w.w;
        *r.add(3) = y + w.y + w.h;
        1
    }
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn ScreenToClient(hwnd: u32, pt: *mut i32) -> i32 {
    unsafe {
        let (ox, oy) = client_origin(&STATE.lock().unwrap(), hwnd);
        *pt -= ox;
        *pt.add(1) -= oy;
        1
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn DestroyWindow(hwnd: u32) -> i32 {
    if !STATE.lock().unwrap().windows.contains_key(&hwnd) {
        return 0;
    }
    destroy(hwnd);
    1
}

#[allow(non_snake_case)]
pub extern "stdcall" fn GetWindowLongA(hwnd: u32, idx: i32) -> u32 {
    let s = STATE.lock().unwrap();
    let Some(w) = s.windows.get(&hwnd) else { return 0 };
    match idx {
        -4 => {
            let p = w.dlgproc.max(w.proc_); // GWL_WNDPROC
            if p == 0 { builtin_wndproc as *const () as usize as u32 } else { p }
        }
        -16 => w.style, // GWL_STYLE
        -12 => w.id,    // GWL_ID
        -8 => w.parent, // GWL_HWNDPARENT
        i => w.longs.get(&i).copied().unwrap_or(0),
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn SetWindowLongA(hwnd: u32, idx: i32, v: u32) -> u32 {
    let mut s = STATE.lock().unwrap();
    let Some(w) = s.windows.get_mut(&hwnd) else { return 0 };
    match idx {
        -4 => std::mem::replace(&mut w.proc_, v),
        -16 => std::mem::replace(&mut w.style, v),
        -12 => std::mem::replace(&mut w.id, v),
        i => w.longs.insert(i, v).unwrap_or(0),
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn GetParent(hwnd: u32) -> u32 {
    STATE.lock().unwrap().windows.get(&hwnd).map_or(0, |w| w.parent)
}

#[allow(non_snake_case)]
pub extern "stdcall" fn EnableWindow(hwnd: u32, enable: i32) -> i32 {
    STATE
        .lock()
        .unwrap()
        .windows
        .get_mut(&hwnd)
        .map_or(0, |w| std::mem::replace(&mut w.enabled, enable != 0) as i32 ^ 1)
}

#[allow(non_snake_case)]
pub extern "stdcall" fn IsWindowEnabled(hwnd: u32) -> i32 {
    STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.enabled) as i32
}

/// ValidateRect; `None`: the whole window. Outside of WM_PAINT, a program that drew a part of the window still has to be
/// told to paint the rest, as in Windows. What is missing is not kept, so the whole window is painted then.
pub fn validate_part(hwnd: u32, part: Option<[i32; 4]>) -> i32 {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        let is_whole = part.is_none_or(|[l, t, r, b]| l <= 0 && t <= 0 && r >= w.cw && b >= w.ch);
        if is_whole || w.is_painting {
            w.need_paint = false;
        }
    }
    1
}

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

// ---- menus --------------------------------------------------------------------------------

#[allow(non_snake_case)]
pub extern "stdcall" fn GetMenu(hwnd: u32) -> u32 {
    STATE.lock().unwrap().windows.get(&hwnd).map_or(0, |w| w.menu)
}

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

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn ModifyMenuA(m: u32, id: u32, flags: u32, new_id: u32, new_item: u32) -> i32 {
    unsafe {
        let text =
            if flags & (menu::MF_SEPARATOR | 0x100 | 0x4) == 0 && new_item != 0 { Some(cstr(new_item)) } else { None };
        menu::with_item(m, id, flags & menu::MF_BYPOSITION != 0, |it| {
            if let Some(t) = text {
                it.text = t
            }
            if it.sub == 0 {
                it.id = new_id
            }
        })
        .is_some() as i32
    }
}

// ---- rectangles, props, hooks and miscellaneous -------------------------------------------

#[allow(non_snake_case)]
pub extern "stdcall" fn IsChild(parent: u32, child: u32) -> i32 {
    let s = STATE.lock().unwrap();
    let mut cur = child;
    while let Some(w) = s.windows.get(&cur) {
        if w.parent == parent && parent != 0 {
            return 1;
        }
        cur = w.parent;
    }
    0
}

#[allow(non_snake_case)]
pub extern "stdcall" fn GetDlgCtrlID(hwnd: u32) -> i32 {
    STATE.lock().unwrap().windows.get(&hwnd).map_or(0, |w| w.id as i32)
}

/// WndProc of the native classes (button, edit...), available to the program for subclassing.
extern "stdcall" fn builtin_wndproc(hwnd: u32, msg: u32, w: u32, l: u32) -> u32 {
    builtin_proc(hwnd, msg, w, l)
}

// ---- ANSI strings, rectangles, dynamic menus ----------------------------------------------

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

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn FrameRect(hdc: u32, r: *const i32, brush: u32) -> i32 {
    unsafe {
        let color =
            if (1..=31).contains(&brush) { Some(gdi32::sys_color(brush - 1)) } else { gdi32::brush_color(brush) };
        let Some(c) = color else { return 1 };
        let (l, t, rt, b) = (*r, *r.add(1), *r.add(2), *r.add(3));
        let px = gdi32::colorref_to_px(c);
        gdi32::with_dc_target(hdc, |buf, w, h| {
            let mut bf = Buf { px: buf, w, h };
            bf.fill(l, t, rt, t + 1, px);
            bf.fill(l, b - 1, rt, b, px);
            bf.fill(l, t, l + 1, b, px);
            bf.fill(rt - 1, t, rt, b, px);
        });
        1
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn GetDialogBaseUnits() -> u32 {
    let (x, y) = DLU;
    ((y as u32) << 16) | x as u32
}

/// Replaces the WndProc of a window; returns the previous one. `is16` marks a 16-bit far pointer.
pub fn set_wndproc(hwnd: u32, f: u32, is16: bool) -> u32 {
    let mut s = STATE.lock().unwrap();
    match s.windows.get_mut(&hwnd) {
        Some(w) => {
            w.is16 = is16;
            std::mem::replace(&mut w.proc_, f)
        }
        None => 0,
    }
}

pub fn is_window(hwnd: u32) -> bool {
    STATE.lock().unwrap().windows.contains_key(&hwnd)
}

pub fn is_minimized(hwnd: u32) -> bool {
    STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.minimized)
}

pub fn is_maximized(hwnd: u32) -> bool {
    STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.restore.is_some())
}

pub fn focused() -> u32 {
    STATE.lock().unwrap().focus
}

/// SetClassWord of the cursor (`GCW_HCURSOR`) or the background brush (`GCW_HBRBACKGROUND`): returns the previous one.
pub fn set_class_value(hwnd: u32, cursor: bool, value: u32) -> u32 {
    let s = &mut *STATE.lock().unwrap();
    let Some(c) = s.windows.get(&hwnd).and_then(|w| s.classes.get_mut(&w.class)) else { return 0 };
    if !cursor {
        c.bg = value;
    }
    std::mem::replace(&mut c.raw[if cursor { 6 } else { 7 }], value)
}

/// Changes the procedure of the class of a window, and returns the previous one; `None` for the controls.
pub fn set_class_proc(hwnd: u32, proc_: u32) -> Option<u32> {
    let s = &mut *STATE.lock().unwrap();
    let c = s.windows.get(&hwnd).and_then(|w| s.classes.get_mut(&w.class)).filter(|c| c.is16)?;
    c.proc_ = proc_;
    Some(std::mem::replace(&mut c.raw[1], proc_))
}

pub fn class_value(hwnd: u32, cursor: bool) -> u32 {
    let s = STATE.lock().unwrap();
    s.windows.get(&hwnd).and_then(|w| s.classes.get(&w.class)).map_or(0, |c| c.raw[if cursor { 6 } else { 7 }])
}

/// Top-level windows of the program, front to back.
pub fn top_windows() -> Vec<u32> {
    let s = STATE.lock().unwrap();
    let mut all: Vec<(u64, u32)> =
        s.windows.iter().filter(|(_, w)| w.style & WS_CHILD == 0).map(|(&h, w)| (w.z, h)).collect();
    all.sort_by(|a, b| b.cmp(a));
    all.into_iter().map(|(_, h)| h).collect()
}

/// Screen coordinates of the client area's top left corner.
pub fn client_position(hwnd: u32) -> (i32, i32) {
    client_origin(&STATE.lock().unwrap(), hwnd)
}

/// ScrollDC and ScrollWindow: moves the pixels of `area`; returns the rectangle left to be painted.
pub fn scroll_pixels(hdc: u32, dx: i32, dy: i32, area: Option<[i32; 4]>, clip: Option<[i32; 4]>) -> [i32; 4] {
    gdi32::with_dc_target(hdc, |px, w, h| {
        let whole = [0, 0, w, h];
        let meet = |a: [i32; 4], b: [i32; 4]| [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
        let clip = meet(whole, clip.unwrap_or(whole));
        let [l, t, r, b] = meet(clip, area.unwrap_or(whole));
        let before = px.to_vec();
        for y in clip[1]..clip[3] {
            for x in clip[0]..clip[2] {
                let (fx, fy) = (x - dx, y - dy);
                if fx >= l && fx < r && fy >= t && fy < b {
                    px[(y * w + x) as usize] = before[(fy * w + fx) as usize];
                }
            }
        }
        match (dx, dy) {
            (0, d) if d > 0 => [l, t, r, (t + d).min(b)],
            (0, d) if d < 0 => [l, (b + d).max(t), r, b],
            (d, 0) if d > 0 => [l, t, (l + d).min(r), b],
            (d, 0) if d < 0 => [(r + d).max(l), t, r, b],
            _ => [l, t, r, b],
        }
    })
    .unwrap_or([0; 4])
}

/// Position (in the parent) and size of a window.
pub fn placement(hwnd: u32) -> Option<(i32, i32, i32, i32)> {
    STATE.lock().unwrap().windows.get(&hwnd).map(|w| (w.x, w.y, w.w, w.h))
}

/// WNDCLASS of a class registered by the program.
pub fn class_info(name: &str) -> Option<[u32; 10]> {
    STATE.lock().unwrap().classes.get(name).map(|c| c.raw)
}

/// Window procedure of a window (0 = the system's own), and whether it is a dialog box with a dialog procedure.
pub fn wndproc(hwnd: u32) -> (u32, bool) {
    STATE.lock().unwrap().windows.get(&hwnd).map_or((0, false), |w| (w.proc_, w.dlgproc != 0))
}

/// The system's own procedure of a control, for programs that replaced it.
pub fn control_proc(hwnd: u32, msg: u32, w: u32, l: u32) -> u32 {
    builtin_proc(hwnd, msg, w, l)
}

/// The control of the system with this class name ("" for the other classes).
pub fn control_kind(class: &str) -> &'static str {
    const CONTROLS: [&str; 7] = ["edit", "button", "listbox", "combobox", "scrollbar", "static", "mdiclient"];
    CONTROLS.into_iter().find(|c| class.eq_ignore_ascii_case(c)).unwrap_or("")
}

/// The control a window is.
pub fn kind_of(hwnd: u32) -> &'static str {
    STATE.lock().unwrap().windows.get(&hwnd).map_or("", |w| w.kind)
}

/// A window whose class came from a control of the system passes its messages to that control's procedure.
pub fn becomes(hwnd: u32, kind: &'static str) {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd).filter(|w| w.kind.is_empty()) {
        if child_frame(w.kind, w.proc_, w.style) != 0 {
            (w.cw, w.ch) = (w.cw + 2, w.ch + 2); // it draws the line itself
            w.buf = vec![TRANSPARENT; (w.cw * w.ch) as usize];
        }
        w.kind = kind;
        if kind == "combobox" && w.style & scroll::WS_VSCROLL != 0 {
            // as in `create_window`: the bar is only in the list
            let had = scroll::bars(w).1;
            w.style &= !scroll::WS_VSCROLL;
            if had {
                w.cw += scroll::SIZE;
                w.buf = vec![TRANSPARENT; (w.cw * w.ch) as usize];
            }
        }
    }
}

/// Class name of a window ("" if it does not exist).
pub fn class_of(hwnd: u32) -> String {
    STATE.lock().unwrap().windows.get(&hwnd).map(|w| w.class.clone()).unwrap_or_default()
}

/// Gives initial focus to a dialog control (without sending messages).
pub fn set_focus_hint(hwnd: u32) {
    let mut s = STATE.lock().unwrap();
    s.focus = hwnd;
    select_all(&mut s, hwnd);
}

/// Edit state bit: all of the text is selected (typing replaces it).
const EDIT_ALL_SELECTED: u32 = 0x10;

/// The dialog manager selects all of an edit's text when it gets the focus by default or with Tab.
fn select_all(s: &mut State, hwnd: u32) {
    if let Some(w) = s.windows.get_mut(&hwnd)
        && matches!(w.kind, "edit" | "combobox")
    {
        w.state |= EDIT_ALL_SELECTED;
        w.need_paint = true;
    }
}

/// Tab moved the focus inside a dialog.
fn tab_focus(s: &mut State, hwnd: u32) {
    s.focus = hwnd;
    select_all(s, hwnd);
}

// ---- enumeration, placement, display modes, images ----------------------------------------

/// Calls a native window or dialog procedure of this crate through its address.
unsafe fn call4(f: u32, a: u32, b: u32, c: u32, d: u32) -> u32 {
    unsafe {
        let f: extern "stdcall" fn(u32, u32, u32, u32) -> u32 = std::mem::transmute(f as usize);
        f(a, b, c, d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_opened_from_a_child_belongs_to_its_window() {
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
    fn a_message_box_keeps_its_own_procedure_when_the_program_replaces_the_one_of_the_window() {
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
        let window = unsafe { create_window("static".into(), String::new(), WS_VISIBLE, 0, 0, 40, 40, 0, 0, 0, 0, 0) };
        let next = || next_message_filtered(true, window, WM_COMMAND, WM_COMMAND).map(|m| (m.wparam, m.lparam));
        input::menu_command(&mut STATE.lock().unwrap(), window, 7);
        assert_eq!(next(), Some((7, 0)));
        input::menu_command(&mut STATE.lock().unwrap(), window, 7);
        EnableWindow(window, 0);
        let posted = Msg { hwnd: window, message: WM_COMMAND, wparam: 8, lparam: 0 };
        STATE.lock().unwrap().queue.push_back(posted);
        assert_eq!((next(), next()), (Some((8, 0)), None));
        DestroyWindow(window);
    }

    #[test]
    fn a_window_hears_of_its_new_size_before_and_after() {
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
    fn a_window_drawn_in_part_still_has_to_be_painted() {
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
        const WM_MDIRESTORE: u32 = 0x223;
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
