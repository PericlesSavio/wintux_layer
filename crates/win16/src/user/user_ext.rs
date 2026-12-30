//! Less common functions of USER.EXE: formatted text, window state and position, extended creation of windows and dialogs.

use crate::api::{Call, Impl, one, zero};
use crate::gui::user::scroll;
use crate::gui::{gdi, menu, user as user32};
use crate::kernel;
use crate::kernel::kernel_ext;
use crate::kernel::{put_text, text_at};
use crate::program::ne::ResKey;
use crate::user::message::to32;
use crate::user::window;
use crate::user::{
    class_name, create_dialog16, create_window_at, dialog_from_resource, load_menu_from, modal_dialog, put_rect16,
    rd32, rdu16, rect16, trans_call, wr16, wr32,
};

// ---- formatted text -----------------------------------------------------------------------

type Chars<'a> = std::iter::Peekable<std::iter::Copied<std::slice::Iter<'a, u8>>>;

fn number(it: &mut Chars) -> Option<usize> {
    let mut n = None;
    while let Some(d) = it.next_if(u8::is_ascii_digit) {
        n = Some((n.unwrap_or(0) * 10 + (d - b'0') as usize).min(1024));
    }
    n
}

/// wsprintf: `arg(n)` takes the next `n` words (1 or 2) of the arguments.
fn format16(fmt: &[u8], arg: &mut dyn FnMut(usize) -> u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut it = fmt.iter().copied().peekable();
    while let Some(c) = it.next() {
        if c != b'%' {
            out.push(c);
            continue;
        }
        let (mut left, mut alt, mut zero, mut long) = (false, false, false, false);
        while let Some(f) = it.next_if(|f| b"-#0 +".contains(f)) {
            left |= f == b'-';
            alt |= f == b'#';
            zero |= f == b'0';
        }
        let width = number(&mut it).unwrap_or(0);
        let precision = if it.next_if_eq(&b'.').is_some() { Some(number(&mut it).unwrap_or(0)) } else { None };
        while let Some(m) = it.next_if(|m| b"lhFN".contains(m)) {
            long |= m == b'l';
        }
        let Some(kind) = it.next() else { break };
        let mut integer = |signed: bool| {
            let v = arg(if long { 2 } else { 1 });
            match (long, signed) {
                (true, true) => v as i32 as i64,
                (false, true) => v as u16 as i16 as i64,
                _ => v as i64,
            }
        };
        let digits = |s: String| "0".repeat(precision.unwrap_or(0).saturating_sub(s.len())) + &s;
        let (prefix, body): (&str, Vec<u8>) = match kind {
            b'd' | b'i' => {
                let v = integer(true);
                (if v < 0 { "-" } else { "" }, digits(v.abs().to_string()).into_bytes())
            }
            b'u' => ("", digits(integer(false).to_string()).into_bytes()),
            b'x' => (if alt { "0x" } else { "" }, digits(format!("{:x}", integer(false))).into_bytes()),
            b'X' => (if alt { "0X" } else { "" }, digits(format!("{:X}", integer(false))).into_bytes()),
            b'c' => ("", vec![arg(1) as u8]),
            b's' => {
                let p = crate::api::far_to_linear(arg(2));
                let text = if p == 0 {
                    Vec::new()
                } else {
                    unsafe { std::ffi::CStr::from_ptr(p as usize as *const i8) }.to_bytes().to_vec()
                };
                let n = precision.unwrap_or(text.len()).min(text.len());
                ("", text[..n].to_vec())
            }
            other => ("", vec![other]), // includes "%%"
        };
        let pad = width.saturating_sub(prefix.len() + body.len());
        let zeros = zero && !left && b"diuxX".contains(&kind);
        if !left && !zeros {
            out.resize(out.len() + pad, b' ');
        }
        out.extend_from_slice(prefix.as_bytes());
        if zeros {
            out.resize(out.len() + pad, b'0');
        }
        out.extend_from_slice(&body);
        if left {
            out.resize(out.len() + pad, b' ');
        }
    }
    out
}

/// wsprintf writes at most 1024 bytes.
fn print_to(buf: u32, fmt: u32, arg: &mut dyn FnMut(usize) -> u32) -> u32 {
    if buf == 0 || fmt == 0 {
        return 0;
    }
    let fmt = unsafe { std::ffi::CStr::from_ptr(fmt as usize as *const i8) }.to_bytes().to_vec();
    put_text(buf, 1024, &format16(&fmt, arg))
}

/// _wsprintf(lpOut, lpFmt, ...): the caller removes the arguments, and the first one is at the lowest address.
fn wsprintf(c: &mut Call) -> u32 {
    let word = |c: &Call, i: usize| c.vararg(i * 2) as u32;
    let far = |c: &Call, i: usize| crate::api::far_to_linear(word(c, i) | word(c, i + 1) << 16);
    let (buf, fmt) = (far(c, 0), far(c, 2));
    let mut at = 4;
    print_to(buf, fmt, &mut |n| {
        at += n;
        word(c, at - n) | if n == 2 { word(c, at - 1) << 16 } else { 0 }
    })
}

fn wvsprintf(c: &mut Call) -> u32 {
    let mut at = c.ptr(2);
    print_to(c.ptr(0), c.ptr(1), &mut |n| {
        at += n as u32 * 2;
        unsafe { if n == 2 { rd32(at - 4) } else { rdu16(at - 2) as u32 } }
    })
}

/// LoadString: strings are in blocks of 16 (type 6), each one with its length before it.
fn load_string(c: &mut Call) -> u32 {
    let (id, buf, size) = (c.w(1), c.ptr(2), c.s(3).max(0) as usize);
    let Some(b) = kernel_ext::resource_bytes(c.w(0), &ResKey::Id(6), &ResKey::Id(id / 16 + 1)) else {
        return put_text(buf, size, b"");
    };
    let mut rest = &b[..];
    for _ in 0..id % 16 {
        rest = rest.get(1 + rest.first().copied().unwrap_or(0) as usize..).unwrap_or(&[]);
    }
    let n = rest.first().copied().unwrap_or(0) as usize;
    put_text(buf, size, rest.get(1..1 + n).unwrap_or(&[]))
}

fn lstrcmpi(c: &mut Call) -> u32 {
    let (a, b) = (text_at(c.ptr(0)).to_lowercase(), text_at(c.ptr(1)).to_lowercase());
    a.cmp(&b) as i32 as u32 & 0xFFFF
}

// ---- windows ------------------------------------------------------------------------------

fn create_window_ex(c: &mut Call) -> u32 {
    create_window_at(c, 1)
}

fn create_dialog_param(c: &mut Call) -> u32 {
    dialog_from_resource(c, c.l(4))
}

fn dialog_box_param(c: &mut Call) -> u32 {
    modal_dialog(dialog_from_resource(c, c.l(4)))
}

fn load_menu(c: &mut Call) -> u32 {
    load_menu_from(c.w(0), c.l(1))
}

fn is_window(c: &mut Call) -> u32 {
    const DESKTOP: u16 = 1;
    (c.w(0) == DESKTOP || user32::is_window(c.w(0) as u32)) as u32
}

fn is_iconic(c: &mut Call) -> u32 {
    user32::is_minimized(c.w(0) as u32) as u32
}

fn is_zoomed(c: &mut Call) -> u32 {
    user32::is_maximized(c.w(0) as u32) as u32
}

/// CloseWindow minimizes; OpenIcon brings the window back.
fn close_window(c: &mut Call) -> u32 {
    user32::set_minimized(c.w(0) as u32, true);
    1
}

fn open_icon(c: &mut Call) -> u32 {
    user32::set_minimized(c.w(0) as u32, false);
    1
}

fn get_focus(_c: &mut Call) -> u32 {
    user32::focused()
}

fn get_key_state(c: &mut Call) -> u32 {
    if user32::input_key_down(c.w(0) as i32) { 0xFF80 } else { 0 }
}

fn get_tick_count(_c: &mut Call) -> u32 {
    user32::read_clock()
}

/// SetWindowPos: `area` is the position and the size.
pub(crate) fn place_window(hwnd: u32, after: i32, area: [i32; 4], flags: u16) -> u32 {
    const SWP_NOSIZE: u16 = 1;
    const SWP_NOMOVE: u16 = 2;
    const SWP_NOZORDER: u16 = 4;
    const SWP_SHOWWINDOW: u16 = 0x40;
    const SWP_HIDEWINDOW: u16 = 0x80;
    let Some((x, y, w, h)) = user32::placement(hwnd) else { return 0 };
    let (nx, ny) = if flags & SWP_NOMOVE != 0 { (x, y) } else { (area[0], area[1]) };
    let (nw, nh) = if flags & SWP_NOSIZE != 0 { (w, h) } else { (area[2], area[3]) };
    if (nx, ny, nw, nh) != (x, y, w, h) {
        user32::MoveWindow(hwnd, nx, ny, nw, nh, 1);
    }
    if flags & SWP_NOZORDER == 0 {
        user32::set_order(hwnd, after);
    }
    if flags & (SWP_SHOWWINDOW | SWP_HIDEWINDOW) != 0 {
        user32::ShowWindow(hwnd, if flags & SWP_SHOWWINDOW != 0 { 8 } else { 0 });
    }
    1
}

fn set_window_pos(c: &mut Call) -> u32 {
    place_window(c.w(0) as u32, c.s(1) as i32, [2, 3, 4, 5].map(|i| c.s(i) as i32), c.w(6))
}

/// GetClassInfo: fills a 16-bit WNDCLASS for the classes of the program.
fn get_class_info(c: &mut Call) -> u32 {
    let (inst, p) = (c.w(0), c.ptr(2));
    let name = class_name(c.l(1));
    // a class of the system: programs take its procedure and make their own from it
    let system = if c.l(1) == DIALOG_CLASS {
        Some(window::dialog_class())
    } else {
        window::system_class(user32::control_kind(&name))
    };
    let Some(raw) = user32::class_info(&name).or(system) else { return 0 };
    unsafe {
        wr16(p, raw[0] as u16); // style
        wr32(p + 2, raw[1]); // window procedure
        wr16(p + 6, raw[2] as u16); // extra bytes of the class and of the window
        wr16(p + 8, raw[3] as u16);
        wr16(p + 10, inst);
        wr16(p + 12, 0); // icon
        wr16(p + 14, raw[6] as u16); // cursor
        wr16(p + 16, raw[7] as u16); // background
        wr32(p + 18, raw[8]); // menu name
        wr32(p + 22, c.l(1)); // class name
    }
    1
}

/// The class of the dialog boxes, by its number.
const DIALOG_CLASS: u32 = 0x8002;

/// The procedure of the system's controls, which has no name in USER.EXE.
fn control_proc(c: &mut Call) -> u32 {
    let (m, w, l) = to32(c.w(0) as u32, c.w(1) as u32, c.w(2), c.l(3));
    user32::control_proc(c.w(0) as u32, m, w, l)
}

fn call_window_proc(c: &mut Call) -> u32 {
    let (proc16, hwnd, msg, w, l) = (c.l(0), c.w(1), c.w(2), c.w(3), c.l(4));
    trans_call(proc16, &[hwnd, msg, w, (l >> 16) as u16, l as u16])
}

fn def_mdi_child_proc(c: &mut Call) -> u32 {
    let (m, w, l) = to32(c.w(0) as u32, c.w(1) as u32, c.w(2), c.l(3));
    user32::mdi::def_child(c.w(0) as u32, m, w, l)
}

fn get_current_task(_c: &mut Call) -> u32 {
    kernel::with_process(|p| p.psp_sel as u32)
}

/// EnumTaskWindows(task, procedure, lParam): the only task is the program.
fn enum_task_windows(c: &mut Call) -> u32 {
    window::enumerate(user32::top_windows(), c.l(1), c.l(2))
}

/// DialogBoxIndirect(hInstance, template, owner, procedure): the template is in a global block.
fn dialog_box_from_block(c: &mut Call, param: u32) -> u32 {
    let Some((base, _)) = kernel::global_info(c.w(1)) else { return 0xFFFF };
    modal_dialog(unsafe { create_dialog16(base, c.w(2) as u32, c.l(3), param) })
}

fn dialog_box_indirect(c: &mut Call) -> u32 {
    dialog_box_from_block(c, 0)
}

fn dialog_box_indirect_param(c: &mut Call) -> u32 {
    dialog_box_from_block(c, c.l(4))
}

const GCW_STYLE: i16 = -26;
const GCW_CBWNDEXTRA: i16 = -18;
const GCW_CBCLSEXTRA: i16 = -20;
const GCW_HMODULE: i16 = -16;
const GCW_HBRBACKGROUND: i16 = -10;
const GCW_HCURSOR: i16 = -12;

fn set_class_word(c: &mut Call) -> u32 {
    match c.s(1) {
        i @ (GCW_HCURSOR | GCW_HBRBACKGROUND) => {
            user32::set_class_value(c.w(0) as u32, i == GCW_HCURSOR, c.w(2) as u32)
        }
        _ => 0,
    }
}

/// WNDCLASS of the class of a window, of the program or of the system.
fn class_of(hwnd: u32) -> Option<[u32; 10]> {
    user32::class_of_window(hwnd).or_else(|| window::system_class(user32::kind_of(hwnd)))
}

fn get_class_word(c: &mut Call) -> u32 {
    match c.s(1) {
        i @ (GCW_HCURSOR | GCW_HBRBACKGROUND) => user32::class_value(c.w(0) as u32, i == GCW_HCURSOR),
        GCW_STYLE => user32::class_of_window(c.w(0) as u32).map_or(0, |r| r[0] & 0xFFFF),
        GCW_CBWNDEXTRA => class_of(c.w(0) as u32).map_or(0, |r| r[3]),
        GCW_CBCLSEXTRA => user32::class_of_window(c.w(0) as u32).map_or(0, |r| r[2]),
        GCW_HMODULE => kernel::with_process(|p| p.dgroup_sel as u32),
        _ => 0,
    }
}

pub(crate) fn optional_rect(p: u32) -> Option<[i32; 4]> {
    (p != 0).then(|| unsafe { rect16(p) })
}

/// ScrollDC(hdc, dx, dy, area, clip, region to be painted, rectangle to be painted)
fn scroll_dc(c: &mut Call) -> u32 {
    let (dx, dy) = (c.s(1) as i32, c.s(2) as i32);
    let left = user32::scroll_pixels(c.w(0) as u32, dx, dy, optional_rect(c.ptr(3)), optional_rect(c.ptr(4)));
    if c.ptr(6) != 0 {
        unsafe { put_rect16(c.ptr(6), left) };
    }
    1
}

// ---- scroll bars --------------------------------------------------------------------------

fn set_scroll_pos(c: &mut Call) -> u32 {
    scroll::set_pos(c.w(0) as u32, c.w(1) as usize, c.s(2) as i32) as u16 as u32
}

fn get_scroll_pos(c: &mut Call) -> u32 {
    scroll::range(c.w(0) as u32, c.w(1) as usize).map_or(0, |r| r.pos as u16 as u32)
}

fn set_scroll_range(c: &mut Call) -> u32 {
    scroll::set_range(c.w(0) as u32, c.w(1) as usize, c.s(2) as i32, c.s(3) as i32);
    0
}

fn get_scroll_range(c: &mut Call) -> u32 {
    let r = scroll::range(c.w(0) as u32, c.w(1) as usize).map_or((0, 0), |r| (r.min, r.max));
    unsafe {
        wr16(c.ptr(2), r.0 as u16);
        wr16(c.ptr(3), r.1 as u16);
    }
    0
}

// ---- menus --------------------------------------------------------------------------------

/// An item from the arguments of InsertMenu and AppendMenu: `id` is a number or, with MF_POPUP, a submenu.
pub(crate) fn menu_item(flags: u32, id: u32, text: u32) -> menu::Item {
    let (sub, id) = if flags & menu::MF_POPUP != 0 { (id, 0) } else { (0, id) };
    let has_text = flags & (menu::MF_SEPARATOR | 0x100 | 0x4) == 0; // MF_OWNERDRAW, MF_BITMAP
    let text = if has_text { text_at(text) } else { String::new() };
    menu::Item { id, text, flags: flags & !menu::MF_BYPOSITION, sub }
}

/// InsertMenu(menu, before, flags, id or submenu, text)
fn insert_menu(c: &mut Call) -> u32 {
    let flags = c.w(2) as u32;
    let item = menu_item(flags, c.w(3) as u32, c.ptr(4));
    user32::touch();
    menu::insert(c.w(0) as u32, c.w(1) as u32, flags & menu::MF_BYPOSITION != 0, item) as u32
}

fn delete_menu(c: &mut Call) -> u32 {
    user32::touch();
    menu::delete(c.w(0) as u32, c.w(1) as u32, c.w(2) as u32 & menu::MF_BYPOSITION != 0) as u32
}

fn get_menu_item_count(c: &mut Call) -> u32 {
    let h = c.w(0) as u32;
    if menu::exists(h) { menu::items(h).len() as u32 } else { 0xFFFF }
}

fn get_sub_menu(c: &mut Call) -> u32 {
    menu::items(c.w(0) as u32).get(c.w(1) as usize).map_or(0, |i| i.sub)
}

// ---- rectangles, points, colors -----------------------------------------------------------

fn is_empty(r: [i32; 4]) -> bool {
    r[0] >= r[2] || r[1] >= r[3]
}

fn union_rect(c: &mut Call) -> u32 {
    let (a, b) = unsafe { (rect16(c.ptr(1)), rect16(c.ptr(2))) };
    let r = match (is_empty(a), is_empty(b)) {
        (true, true) => [0; 4],
        (true, false) => b,
        (false, true) => a,
        _ => [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])],
    };
    unsafe { put_rect16(c.ptr(0), r) };
    !is_empty(r) as u32
}

fn equal_rect(c: &mut Call) -> u32 {
    unsafe { (rect16(c.ptr(0)) == rect16(c.ptr(1))) as u32 }
}

fn is_rect_empty(c: &mut Call) -> u32 {
    is_empty(unsafe { rect16(c.ptr(0)) }) as u32
}

fn copy_rect(c: &mut Call) -> u32 {
    unsafe { put_rect16(c.ptr(0), rect16(c.ptr(1))) };
    1
}

fn set_rect_empty(c: &mut Call) -> u32 {
    unsafe { put_rect16(c.ptr(0), [0; 4]) };
    1
}

fn client_to_screen(c: &mut Call) -> u32 {
    let (p, (x, y)) = (c.ptr(1), user32::client_position(c.w(0) as u32));
    unsafe {
        wr16(p, rdu16(p).wrapping_add(x as u16));
        wr16(p + 2, rdu16(p + 2).wrapping_add(y as u16));
    }
    0
}

fn get_sys_color(c: &mut Call) -> u32 {
    gdi::sys_color(c.w(0) as u32)
}

/// DrawFocusRect: a dotted outline that a second call removes.
fn draw_focus_rect(c: &mut Call) -> u32 {
    let [l, t, r, b] = gdi::rect_to_device(c.w(0) as u32, unsafe { rect16(c.ptr(1)) });
    gdi::with_dc_target(c.w(0) as u32, |px, w, h| {
        for y in t.max(0)..b.min(h) {
            for x in l.max(0)..r.min(w) {
                if (x == l || x == r - 1 || y == t || y == b - 1) && (x + y) & 1 == 0 {
                    let p = &mut px[(y * w + x) as usize];
                    *p = !*p | 0xFF00_0000;
                }
            }
        }
    });
    1
}

/// GetWindowDC: the frames are drawn by this layer, so the program only reaches the client area.
fn get_window_dc(c: &mut Call) -> u32 {
    user32::GetDC(c.w(0) as u32)
}

// ---- active window, keyboard and mouse ----------------------------------------------------

fn get_active_window(_c: &mut Call) -> u32 {
    user32::active_window()
}

fn set_active_window(c: &mut Call) -> u32 {
    let (old, new) = (user32::active_window(), c.w(0) as u32);
    // one that is already active keeps the keyboard where it is, in a window inside it
    if old != new {
        user32::SetFocus(new);
    }
    old
}

fn get_top_window(c: &mut Call) -> u32 {
    match c.w(0) {
        0 => user32::top_windows().first().copied().unwrap_or(0),
        h => user32::related(h as u32, 5), // GW_CHILD
    }
}

fn get_async_key_state(c: &mut Call) -> u32 {
    if user32::input_key_down_now(c.w(0) as i32) { 0x8000 } else { 0 }
}

/// keybd_event, which takes its arguments in registers: the key in AL, whether it goes up in the highest bit of AX, and
/// the number that the keyboard gives to the key in BX, which is not needed here.
fn keybd_event(c: &mut Call) -> u32 {
    let key = c.reg(crate::cpu::trans::FRAME_EAX);
    user32::play_key(u32::from(key & 0xFF), key & 0x8000 == 0);
    0
}

/// SwapMouseButton: programs call it to know the setting, so it is only remembered.
fn swap_mouse_button(c: &mut Call) -> u32 {
    static SWAPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    SWAPPED.swap(c.w(0) != 0, std::sync::atomic::Ordering::Relaxed) as u32
}

fn set_dlg_item_int(c: &mut Call) -> u32 {
    let text = if c.w(3) != 0 { c.s(2).to_string() } else { c.w(2).to_string() };
    user32::set_text(user32::GetDlgItem(c.w(0) as u32, c.w(1) as u32), text);
    0
}

/// GetDlgItemInt(dialog, item, whether it was a number, signed)
fn get_dlg_item_int(c: &mut Call) -> u32 {
    let mut buf = [0u8; 32];
    let item = user32::GetDlgItem(c.w(0) as u32, c.w(1) as u32);
    let n = unsafe { user32::copy_title(item, buf.as_mut_ptr(), buf.len() as i32) };
    let text = String::from_utf8_lossy(&buf[..n as usize]).trim().to_string();
    let value = if c.w(3) != 0 { text.parse::<i16>().map(|v| v as u16).ok() } else { text.parse().ok() };
    if c.ptr(2) != 0 {
        unsafe { wr16(c.ptr(2), value.is_some() as u16) };
    }
    value.unwrap_or(0) as u32
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "USER", name: "_WSPRINTF", sig: "", f: wsprintf },
    Impl { module: "USER", name: "WVSPRINTF", sig: "ppp", f: wvsprintf },
    Impl { module: "USER", name: "LOADSTRING", sig: "wwpw", f: load_string },
    Impl { module: "USER", name: "LSTRCMPI", sig: "pp", f: lstrcmpi },
    Impl { module: "USER", name: "CREATEWINDOWEX", sig: "lpplwwwwwwwl", f: create_window_ex },
    Impl { module: "USER", name: "CREATEDIALOGPARAM", sig: "wlwll", f: create_dialog_param },
    Impl { module: "USER", name: "DIALOGBOXPARAM", sig: "wlwll", f: dialog_box_param },
    Impl { module: "USER", name: "LOADMENU", sig: "wl", f: load_menu },
    Impl { module: "USER", name: "ISWINDOW", sig: "w", f: is_window },
    Impl { module: "USER", name: "ISICONIC", sig: "w", f: is_iconic },
    Impl { module: "USER", name: "ISZOOMED", sig: "w", f: is_zoomed },
    Impl { module: "USER", name: "CLOSEWINDOW", sig: "w", f: close_window },
    Impl { module: "USER", name: "OPENICON", sig: "w", f: open_icon },
    Impl { module: "USER", name: "GETFOCUS", sig: "", f: get_focus },
    Impl { module: "USER", name: "GETKEYSTATE", sig: "w", f: get_key_state },
    Impl { module: "USER", name: "GETTICKCOUNT", sig: "", f: get_tick_count },
    Impl { module: "USER", name: "SETWINDOWPOS", sig: "wwwwwww", f: set_window_pos },
    Impl { module: "USER", name: "GETCLASSINFO", sig: "wpp", f: get_class_info },
    Impl { module: "USER", name: "CALLWINDOWPROC", sig: "lwwwl", f: call_window_proc },
    Impl { module: "USER", name: "CONTROLPROC", sig: "wwwl", f: control_proc },
    Impl { module: "USER", name: "DEFMDICHILDPROC", sig: "wwwl", f: def_mdi_child_proc },
    Impl { module: "KERNEL", name: "GETCURRENTTASK", sig: "", f: get_current_task },
    Impl { module: "USER", name: "ENUMTASKWINDOWS", sig: "wll", f: enum_task_windows },
    Impl { module: "USER", name: "DIALOGBOXINDIRECT", sig: "wwwl", f: dialog_box_indirect },
    Impl { module: "USER", name: "DIALOGBOXINDIRECTPARAM", sig: "wwwll", f: dialog_box_indirect_param },
    Impl { module: "USER", name: "SETCLASSWORD", sig: "www", f: set_class_word },
    Impl { module: "USER", name: "GETCLASSWORD", sig: "ww", f: get_class_word },
    Impl { module: "USER", name: "SCROLLDC", sig: "wwwppwp", f: scroll_dc },
    Impl { module: "USER", name: "SETSCROLLPOS", sig: "wwww", f: set_scroll_pos },
    Impl { module: "USER", name: "GETSCROLLPOS", sig: "ww", f: get_scroll_pos },
    Impl { module: "USER", name: "SETSCROLLRANGE", sig: "wwwww", f: set_scroll_range },
    Impl { module: "USER", name: "GETSCROLLRANGE", sig: "wwpp", f: get_scroll_range },
    Impl { module: "USER", name: "INSERTMENU", sig: "wwwwp", f: insert_menu },
    Impl { module: "USER", name: "DELETEMENU", sig: "www", f: delete_menu },
    Impl { module: "USER", name: "GETMENUITEMCOUNT", sig: "w", f: get_menu_item_count },
    Impl { module: "USER", name: "GETSUBMENU", sig: "ww", f: get_sub_menu },
    Impl { module: "USER", name: "UNIONRECT", sig: "ppp", f: union_rect },
    Impl { module: "USER", name: "EQUALRECT", sig: "pp", f: equal_rect },
    Impl { module: "USER", name: "ISRECTEMPTY", sig: "p", f: is_rect_empty },
    Impl { module: "USER", name: "COPYRECT", sig: "pp", f: copy_rect },
    Impl { module: "USER", name: "SETRECTEMPTY", sig: "p", f: set_rect_empty },
    Impl { module: "USER", name: "CLIENTTOSCREEN", sig: "wp", f: client_to_screen },
    Impl { module: "USER", name: "GETSYSCOLOR", sig: "w", f: get_sys_color },
    Impl { module: "USER", name: "DRAWFOCUSRECT", sig: "wp", f: draw_focus_rect },
    Impl { module: "USER", name: "GETACTIVEWINDOW", sig: "", f: get_active_window },
    Impl { module: "USER", name: "SETACTIVEWINDOW", sig: "w", f: set_active_window },
    Impl { module: "USER", name: "GETTOPWINDOW", sig: "w", f: get_top_window },
    Impl { module: "USER", name: "GETASYNCKEYSTATE", sig: "w", f: get_async_key_state },
    Impl { module: "USER", name: "KEYBD_EVENT", sig: "", f: keybd_event },
    // IsTwoByteCharPrefix, not documented: no letter of the western alphabets takes two bytes
    Impl { module: "USER", name: "BEAR51", sig: "w", f: zero },
    Impl { module: "USER", name: "SWAPMOUSEBUTTON", sig: "w", f: swap_mouse_button },
    Impl { module: "USER", name: "CLIPCURSOR", sig: "p", f: one }, // the pointer is the desktop's, not the program's
    Impl { module: "USER", name: "DESTROYCURSOR", sig: "w", f: one }, // cursors are kept: the same one can be loaded again
    Impl { module: "USER", name: "GETWINDOWDC", sig: "w", f: get_window_dc },
    Impl { module: "USER", name: "SETDLGITEMINT", sig: "wwww", f: set_dlg_item_int },
    Impl { module: "USER", name: "GETDLGITEMINT", sig: "wwpw", f: get_dlg_item_int },
    Impl { module: "USER", name: "TRANSLATEMDISYSACCEL", sig: "wp", f: zero },
    Impl { module: "USER", name: "FINDWINDOW", sig: "pp", f: zero }, // no other program's windows
];

#[cfg(test)]
mod tests {
    use super::format16;

    fn fmt(f: &str, args: &[u32]) -> String {
        let mut it = args.iter();
        String::from_utf8(format16(f.as_bytes(), &mut |_| *it.next().unwrap())).unwrap()
    }

    #[test]
    fn numbers_follow_width_sign_and_size() {
        assert_eq!(fmt("Score: %lu", &[70_000]), "Score: 70000");
        assert_eq!(fmt("%d%%", &[0xFFFF]), "-1%");
        assert_eq!(fmt("[%5d|%-5d|%05d]", &[42, 42, 0xFFD6]), "[   42|42   |-0042]");
        assert_eq!(fmt("%04X %#x %c", &[0xAB, 0x1F, 65]), "00AB 0x1f A");
    }
}
