//! Windows 3.x USER.EXE (windows, messages, dialogs, menus), on top of `win32::user32`.
//!
//! Differences handled here: 16-bit handles and parameters, structures (RECT, MSG, WNDCLASS,
//! PAINTSTRUCT, CREATESTRUCT...) with 16-bit fields, 16-bit `wParam` and far pointers.

use super::api::{Call, Impl, far_to_linear};
use super::ldt::{self, Kind};
use super::ne::ResKey;
use super::{atoms, kernel, kernel_ext, trans, window};
use crate::gui::text::Face;
use crate::gui::{cursor, gdi, menu, user as user32};

pub fn pack(ax: u16, dx: u16) -> u32 {
    ax as u32 | (dx as u32) << 16
}

unsafe fn rd16(p: u32) -> i16 {
    unsafe { std::ptr::read_unaligned(p as usize as *const i16) }
}
pub(super) unsafe fn rdu16(p: u32) -> u16 {
    unsafe { std::ptr::read_unaligned(p as usize as *const u16) }
}
pub(super) unsafe fn rd32(p: u32) -> u32 {
    unsafe { std::ptr::read_unaligned(p as usize as *const u32) }
}
pub(super) unsafe fn wr16(p: u32, v: u16) {
    unsafe { std::ptr::write_unaligned(p as usize as *mut u16, v) }
}
pub(super) unsafe fn wr32(p: u32, v: u32) {
    unsafe { std::ptr::write_unaligned(p as usize as *mut u32, v) }
}

pub unsafe fn rect16(p: u32) -> [i32; 4] {
    unsafe { [rd16(p) as i32, rd16(p + 2) as i32, rd16(p + 4) as i32, rd16(p + 6) as i32] }
}

pub unsafe fn put_rect16(p: u32, r: [i32; 4]) {
    unsafe {
        for (i, v) in r.iter().enumerate() {
            wr16(p + i as u32 * 2, *v as u16);
        }
    }
}

unsafe fn cstr_at(p: u32) -> String {
    unsafe {
        if p == 0 {
            String::new()
        } else {
            crate::gui::text::from_ansi(std::ffi::CStr::from_ptr(p as usize as *const i8).to_bytes())
        }
    }
}

fn dgroup() -> u16 {
    kernel::with_process(|p| p.dgroup_sel)
}

// ---- message conversion between Win32 (user32) and Win16 ------------------------------------

/// Resources allocated for a single call only (global blocks and temporary selectors).
#[derive(Default)]
struct Scratch {
    sels: Vec<u16>,
    bufs: Vec<Box<[u8]>>,
}

impl Scratch {
    fn far_over(&mut self, base: u32, len: u32) -> u32 {
        let lim = len.clamp(1, 0x1_0000) - 1;
        match ldt::alloc(base, lim, Kind::Data16) {
            Ok(sel) => {
                self.sels.push(sel);
                (sel as u32) << 16
            }
            Err(_) => 0,
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for s in &self.sels {
            ldt::release(*s);
        }
    }
}

const WM_CREATE: u32 = 0x01;
const WM_NCCREATE: u32 = 0x81;
const WM_SETTEXT: u32 = 0x0C;
const WM_GETTEXT: u32 = 0x0D;
const WM_GETMINMAXINFO: u32 = 0x24;
const WM_DRAWITEM: u32 = 0x2B;
const WM_COMMAND: u32 = 0x111;
const WM_HSCROLL: u32 = 0x114;
const WM_VSCROLL: u32 = 0x115;
const WM_TIMER: u32 = 0x113;

/// Win32 (as user32 sends it) -> arguments of a 16-bit WndProc: (msg, wParam, lParam).
fn to16(msg: u32, w: u32, l: u32, sc: &mut Scratch) -> (u16, u16, u32) {
    match msg {
        WM_COMMAND => ((msg) as u16, w as u16, ((w >> 16) << 16) | (l & 0xFFFF)),
        WM_VSCROLL | WM_HSCROLL => (msg as u16, w as u16, (l << 16) | (w >> 16)),
        WM_CREATE | WM_NCCREATE if l != 0 => {
            // 16-bit CREATESTRUCT (34 bytes) in a temporary block
            let Some(h) = kernel::global_alloc(64) else { return (msg as u16, w as u16, 0) };
            let (base, _) = kernel::global_info(h).unwrap();
            let s32 = l as usize as *const u32;
            let mut text = |i: usize| {
                let p = unsafe { *s32.add(i) };
                let n = if p == 0 { 0 } else { unsafe { cstr_at(p) }.chars().count() as u32 };
                if p == 0 { 0 } else { sc.far_over(p, n + 1) }
            };
            let (title, class) = (text(9), text(10));
            unsafe {
                // lpCreateParams, hInstance, hMenu, hwndParent, cy, cx, y, x, style, lpszName, lpszClass, dwExStyle
                wr32(base, *s32);
                wr16(base + 4, dgroup());
                wr16(base + 6, *s32.add(2) as u16);
                wr16(base + 8, *s32.add(3) as u16);
                wr16(base + 10, *s32.add(4) as u16);
                wr16(base + 12, *s32.add(5) as u16);
                wr16(base + 14, *s32.add(6) as u16);
                wr16(base + 16, *s32.add(7) as u16);
                wr32(base + 18, *s32.add(8));
                wr32(base + 22, title);
                wr32(base + 26, class);
                wr32(base + 30, 0);
            }
            sc.sels.push(h); // freed by Drop? (it is a global block: freed by the caller)
            (msg as u16, w as u16, (h as u32) << 16)
        }
        WM_DRAWITEM if l != 0 => {
            // 16-bit DRAWITEMSTRUCT (26 bytes): CtlType, CtlID, itemID, itemAction, itemState, hwndItem, hDC (words), rcItem (4 words), itemData (dword)
            let s32 = l as usize as *const u32;
            let mut b = vec![0u8; 26].into_boxed_slice();
            unsafe {
                let words = [
                    *s32,
                    *s32.add(1),
                    *s32.add(2),
                    *s32.add(3),
                    *s32.add(4),
                    *s32.add(5),
                    *s32.add(6),
                    *s32.add(7),
                    *s32.add(8),
                    *s32.add(9),
                    *s32.add(10),
                ];
                for (i, v) in words.iter().enumerate() {
                    b[i * 2..i * 2 + 2].copy_from_slice(&(*v as u16).to_le_bytes());
                }
                b[22..26].copy_from_slice(&(*s32.add(11)).to_le_bytes());
            }
            let ptr = b.as_ptr() as u32;
            sc.bufs.push(b);
            (msg as u16, w as u16, sc.far_over(ptr, 26))
        }
        WM_GETMINMAXINFO => {
            // 16-bit MINMAXINFO: ten words, which `call_proc16` copies back
            let b: Vec<u8> =
                (0..10).flat_map(|i| (unsafe { *(l as usize as *const i32).add(i) } as i16).to_le_bytes()).collect();
            let b = b.into_boxed_slice();
            let ptr = b.as_ptr() as u32;
            sc.bufs.push(b);
            (msg as u16, w as u16, sc.far_over(ptr, 20))
        }
        // the WINDOWPOS of `gui` is already the 16-bit one, of seven words
        user32::WM_WINDOWPOSCHANGING | user32::WM_WINDOWPOSCHANGED if l != 0 => {
            (msg as u16, w as u16, sc.far_over(l, 14))
        }
        WM_GETTEXT if l != 0 => (msg as u16, w as u16, sc.far_over(l, w & 0xFFFF)),
        WM_SETTEXT if l != 0 => {
            let n = unsafe { std::ffi::CStr::from_ptr(l as usize as *const i8).to_bytes().len() } as u32 + 1;
            (msg as u16, w as u16, sc.far_over(l, n))
        }
        _ => (msg as u16, w as u16, l),
    }
}

/// Arguments from a Win16 program (SendMessage, DefWindowProc...) -> user32 semantics.
pub(super) fn to32(hwnd: u32, msg: u32, w: u16, l: u32) -> (u32, u32, u32) {
    let w = w as u32;
    match msg {
        WM_COMMAND => (msg, ((l >> 16) << 16) | w, l & 0xFFFF),
        WM_VSCROLL | WM_HSCROLL => (msg, ((l & 0xFFFF) << 16) | w, l >> 16),
        WM_GETTEXT | WM_SETTEXT | user32::WM_WINDOWPOSCHANGING | user32::WM_WINDOWPOSCHANGED => {
            (msg, w, far_to_linear(l))
        }
        0x400..=0x403 if user32::kind_of(hwnd) == "button" => (msg - 0x400 + 0xF0, w, l), // BM_*
        // EM_SETSEL: Win16 WM_USER+1 with lParam = MAKELONG(start, end); Win32 0xB1(start, end)
        0x401 if user32::kind_of(hwnd) == "edit" => (0xB1, l & 0xFFFF, (l >> 16) as u16 as i16 as i32 as u32),
        0x401..=0x423 if user32::kind_of(hwnd) == "listbox" => {
            // LB_*: Win16 WM_USER+n becomes 0x180+n-1; lParam is a far pointer to text/buffer in these messages
            let m32 = msg - 0x401 + 0x180;
            let ptr = matches!(m32, 0x180 | 0x181 | 0x189 | 0x18C | 0x18F | 0x1A2);
            (m32, w, if ptr { far_to_linear(l) } else { l })
        }
        // CB_*: WM_USER+n becomes 0x140+n
        0x400..=0x418 if user32::kind_of(hwnd) == "combobox" => {
            let number = msg - 0x400;
            let ptr = CB_TEXTS.contains(&number) && user32::combo::has_texts(hwnd);
            (0x140 + number, w, if ptr { far_to_linear(l) } else { l })
        }
        _ => (msg, w, l),
    }
}

/// The CB_* messages, from WM_USER on, with a text in lParam: CB_ADDSTRING, CB_GETLBTEXT, CB_INSERTSTRING, CB_FINDSTRING,
/// CB_SELECTSTRING and CB_FINDSTRINGEXACT.
const CB_TEXTS: [u32; 6] = [3, 8, 10, 12, 13, 24];

/// Calls `f` with a far pointer to the 16-bit CREATESTRUCT of a window (`l` is the one of `gui`).
pub(super) fn with_create_struct<R>(l: u32, f: impl FnOnce(u32) -> R) -> R {
    let mut sc = Scratch::default();
    let (_, _, l16) = to16(WM_CREATE, 0, l, &mut sc);
    let block = if l16 != 0 { sc.sels.pop() } else { None };
    let result = f(l16);
    if let Some(block) = block {
        kernel::global_free_pub(block);
    }
    result
}

/// The messages of controls that the program replaced, back to their 16-bit numbers: the opposite of `to32`.
fn control_to16(hwnd: u32, msg: u32, w: u32, l: u32, sc: &mut Scratch) -> Option<(u16, u16, u32)> {
    const LB_GETTEXT: u32 = 0x189;
    match (msg, user32::kind_of(hwnd)) {
        (0xF0..=0xF3, "button") => Some(((msg - 0xF0 + 0x400) as u16, w as u16, l)),
        (0xB1, "edit") => Some((0x401, 0, w & 0xFFFF | l << 16)),
        (0x180..=0x1A2, "listbox") => {
            let size = match msg {
                0x180 | 0x181 | 0x18C | 0x18F | 0x1A2 if l != 0 => {
                    unsafe { std::ffi::CStr::from_ptr(l as usize as *const i8) }.to_bytes().len() as u32 + 1
                }
                LB_GETTEXT if l != 0 => 0x1000,
                _ => return Some(((msg - 0x180 + 0x401) as u16, w as u16, l)),
            };
            Some(((msg - 0x180 + 0x401) as u16, w as u16, sc.far_over(l, size)))
        }
        (0x140..=0x158, "combobox") => {
            let number = msg - 0x140;
            let is_text = l != 0 && CB_TEXTS.contains(&number) && user32::combo::has_texts(hwnd);
            let l = match number {
                8 if is_text => sc.far_over(l, 0x1000),
                _ if is_text => {
                    let text = unsafe { std::ffi::CStr::from_ptr(l as usize as *const i8) }.to_bytes();
                    sc.far_over(l, text.len() as u32 + 1)
                }
                _ => l,
            };
            Some(((number + 0x400) as u16, w as u16, l))
        }
        _ => None,
    }
}

/// `user32` hook: calls a 16-bit WndProc/DlgProc.
pub fn call_proc16(far: u32, hwnd: u32, msg: u32, w: u32, l: u32) -> u32 {
    let mut sc = Scratch::default();
    let (m16, w16, l16) = control_to16(hwnd, msg, w, l, &mut sc).unwrap_or_else(|| to16(msg, w, l, &mut sc));
    // CREATESTRUCT global block, if any (the selector is in sc.sels as a "block", not temporary)
    let created: Option<u16> = if matches!(msg, WM_CREATE | WM_NCCREATE) && l != 0 { sc.sels.pop() } else { None };
    let r = trans_call(far, &[hwnd as u16, m16, w16, (l16 >> 16) as u16, l16 as u16]);
    if let Some(h) = created {
        kernel::global_free_pub(h);
    }
    if msg == WM_GETMINMAXINFO {
        for i in 0..10 {
            unsafe { *(l as usize as *mut i32).add(i) = rd16(sc.bufs[0].as_ptr() as u32 + i as u32 * 2) as i32 };
        }
    }
    r
}

/// Shows a message about to be sent to a hook of type WH_CALLWNDPROC.
pub(super) fn show_sent(proc16: u32, hwnd: u32, msg: u32, w: u32, l: u32) {
    let Some(block) = kernel::global_alloc(10) else { return };
    let mut sc = Scratch::default();
    let (m16, w16, l16) = control_to16(hwnd, msg, w, l, &mut sc).unwrap_or_else(|| to16(msg, w, l, &mut sc));
    let created = if matches!(msg, WM_CREATE | WM_NCCREATE) && l != 0 { sc.sels.pop() } else { None };
    // CWPSTRUCT: lParam, wParam, message and window
    let p = kernel::global_info(block).unwrap().0;
    unsafe {
        wr32(p, l16);
        wr16(p + 4, w16);
        wr16(p + 6, m16);
        wr16(p + 8, hwnd as u16);
    }
    trans_call(proc16, &[0, 0, block, 0]);
    [Some(block), created].into_iter().flatten().for_each(|b| {
        kernel::global_free_pub(b);
    });
}

/// Calls a 16-bit procedure given by a far pointer; returns DX:AX.
pub fn trans_call(far: u32, args: &[u16]) -> u32 {
    let rt = super::rt();
    let (ax, dx) = trans::call16(&rt.thunks, &rt.stack, (far >> 16) as u16, far as u16, dgroup(), args);
    pack(ax, dx)
}

// ---- 16-bit menus ---------------------------------------------------------------------

/// LoadMenuIndirect: a menu from a template in memory.
pub(super) fn load_menu_indirect(c: &mut Call) -> u32 {
    let sel = (c.l(0) >> 16) as u16;
    let room = ldt::lookup(sel).map_or(0, |s| s.size().saturating_sub(c.l(0) & 0xFFFF)).min(0x1_0000);
    if room < 4 {
        return 0;
    }
    let bytes = unsafe { std::slice::from_raw_parts(c.ptr(0) as usize as *const u8, room as usize) };
    let start = 4 + rdu16_at(bytes, 2) as usize;
    crate::gui::menu::add(parse_menu16(bytes, start).0)
}

fn rdu16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn parse_menu16(b: &[u8], mut p: usize) -> (Vec<menu::Item>, usize) {
    let mut items = Vec::new();
    loop {
        if p + 2 > b.len() {
            break;
        }
        let flags = u16::from_le_bytes([b[p], b[p + 1]]) as u32;
        p += 2;
        let popup = flags & menu::MF_POPUP != 0;
        let mut id = 0;
        if !popup {
            id = u16::from_le_bytes([b[p], b[p + 1]]) as u32;
            p += 2;
        }
        let end = b[p..].iter().position(|&c| c == 0).map_or(b.len(), |i| p + i);
        let text = crate::gui::text::from_ansi(&b[p..end]);
        p = end + 1;
        let item = if popup {
            let (sub, np) = parse_menu16(b, p);
            p = np;
            menu::Item { id: 0, text, flags, sub: menu::add(sub) }
        } else if id == 0 && text.is_empty() {
            menu::Item { id: 0, text, flags: flags | menu::MF_SEPARATOR, sub: 0 }
        } else {
            menu::Item { id, text, flags, sub: 0 }
        };
        items.push(item);
        if flags & menu::MF_END != 0 {
            break;
        }
    }
    (items, p)
}

/// Loads menu `name` (RT_MENU 4) of the program; returns the HMENU.
pub fn load_menu16(raw_name: u32) -> u32 {
    load_menu_from(0, raw_name)
}

pub fn load_menu_from(inst: u16, raw_name: u32) -> u32 {
    let Some(b) = kernel_ext::resource_bytes(inst, &ResKey::Id(4), &kernel_ext::key_of_far(raw_name)) else { return 0 };
    let skip = if b.len() >= 4 { 4 + u16::from_le_bytes([b[2], b[3]]) as usize } else { return 0 };
    let (items, _) = parse_menu16(&b, skip);
    menu::add(items)
}

// ---- 16-bit dialogs -------------------------------------------------------------------

/// Reads the text at `p` and moves past it. The bytes are counted in memory: an accent takes more in a String.
unsafe fn next_text(p: &mut u32) -> String {
    unsafe {
        let text = cstr_at(*p);
        *p += std::ffi::CStr::from_ptr(*p as usize as *const i8).to_bytes().len() as u32 + 1;
        text
    }
}

unsafe fn skip_name(p: u32) -> u32 {
    unsafe {
        match *(p as usize as *const u8) {
            0 => p + 1,
            0xFF => p + 3,
            _ => p + std::ffi::CStr::from_ptr(p as usize as *const i8).to_bytes().len() as u32 + 1,
        }
    }
}

pub(super) unsafe fn create_dialog16(tmpl: u32, parent: u32, dlgproc: u32, param: u32) -> u32 {
    unsafe {
        let style = rd32(tmpl);
        let cdit = *((tmpl + 4) as usize as *const u8) as usize;
        let (dcx, dcy) = (rd16(tmpl + 9) as i32, rd16(tmpl + 11) as i32);
        let mut p = skip_name(tmpl + 13); // menu
        let class = match *(p as usize as *const u8) {
            0 | 0xFF => user32::DIALOG_CLASS.to_string(),
            _ => cstr_at(p),
        };
        p = skip_name(p);
        let title = next_text(&mut p);
        let mut face = Face::System;
        if style & 0x40 != 0 {
            let points = rd16(p) as i32;
            p += 2;
            face = Face::of_dialog(points, &next_text(&mut p));
        }
        if std::env::var_os("WIN16_CALLS").is_some() {
            eprintln!("[win16] dialog: style={style:#x} items={cdit} {dcx}x{dcy} title={title:?}");
        }
        let (ux, uy) = face.units();
        let (cw, ch) = (dcx * ux / 4, dcy * uy / 8);
        let caption = style & user32::WS_CAPTION == user32::WS_CAPTION;
        let f = user32::dlg_frame(style);
        let (w, h) = if caption {
            (cw + 2 * user32::title_frame(style), ch + user32::CAPTION_H + 2 * user32::title_frame(style))
        } else {
            (cw + 2 * f, ch + 2 * f)
        };
        let (x, y) = if style & user32::WS_CHILD != 0 {
            // a part of its parent, as the button bar of Comet Busters!: it stays where the program asks
            (rd16(tmpl + 5) as i32 * ux / 4, rd16(tmpl + 7) as i32 * uy / 8)
        } else {
            ((user32::desktop_w() as i32 - w) / 2, (user32::desktop_h() as i32 - h) / 2)
        };
        user32::DLG16.store(true, std::sync::atomic::Ordering::Relaxed);
        let dlg =
            user32::create_window(class, title, style | user32::WS_VISIBLE, x, y, w, h, parent, 0, 0, param, dlgproc);
        user32::DLG16.store(false, std::sync::atomic::Ordering::Relaxed);
        user32::set_face(dlg, face);

        let (mut first, mut first_tab) = (0, 0);
        for _ in 0..cdit {
            let (ix, iy, icx, icy, id) =
                (rd16(p) as i32, rd16(p + 2) as i32, rd16(p + 4) as i32, rd16(p + 6) as i32, rdu16(p + 8) as u32);
            let istyle = rd32(p + 10);
            p += 14;
            let b0 = *(p as usize as *const u8);
            let class = if b0 & 0x80 != 0 {
                p += 1;
                match b0 {
                    0x80 => "button",
                    0x81 => "edit",
                    0x82 => "static",
                    0x83 => "listbox",
                    0x84 => "scrollbar",
                    0x85 => "combobox",
                    _ => "static",
                }
                .to_string()
            } else {
                next_text(&mut p)
            };
            let mut number = None;
            let text = if *(p as usize as *const u8) == 0xFF {
                number = Some(rdu16(p + 1));
                p += 3;
                String::new()
            } else {
                next_text(&mut p)
            };
            p += 1 + *(p as usize as *const u8) as u32; // extra data (1-byte counter)
            if std::env::var_os("WIN16_CALLS").is_some() {
                eprintln!(
                    "[win16]   item id={id} class={class:?} style={istyle:#x} text={text:?} @{ix},{iy} {icx}x{icy}"
                );
            }
            let is_list = ["listbox", "combobox"].contains(&user32::control_kind(&class));
            let (class_is_static, icon_name) = (class.eq_ignore_ascii_case("static"), text.clone());
            let child = user32::create_window(
                class,
                text,
                istyle | user32::WS_CHILD,
                ix * ux / 4,
                iy * uy / 8,
                icx * ux / 4,
                icy * uy / 8,
                dlg,
                id,
                0,
                0,
                0,
            );
            if is_list {
                crate::gui::listbox::set_face(child, face);
            }
            if class_is_static && istyle & 0x1F == 3 {
                // SS_ICON: the text is the name of the icon
                let icon = icon_of_module(dgroup(), &number.map_or(ResKey::Name(icon_name), ResKey::Id));
                user32::set_static_icon(child, icon);
            }
            if first == 0 {
                first = child
            }
            if first_tab == 0 && istyle & user32::WS_TABSTOP != 0 {
                first_tab = child
            }
        }
        let target = if first_tab != 0 { first_tab } else { first };
        if user32::send(dlg, 0x110, target, param) != 0 && target != 0 {
            user32::set_focus_hint(target); // WM_INITDIALOG returned TRUE: default focus
        }
        user32::focus_dialog(dlg);
        user32::erase_dialog(dlg);
        dlg
    }
}

// ---- handlers -----------------------------------------------------------------------------

fn msgbox(c: &mut Call) -> u32 {
    unsafe { user32::MessageBoxA(c.w(0) as u32, c.ptr(1), c.ptr(2), c.w(3) as u32) as u32 }
}

fn get_desktop_window(_c: &mut Call) -> u32 {
    1
}

fn kill_timer(c: &mut Call) -> u32 {
    user32::KillTimer(c.w(0) as u32, c.w(1) as u32) as u32
}

fn set_timer(c: &mut Call) -> u32 {
    // the procedure goes as the raw far address; a window may use the number 0 and the answer still says it worked
    user32::SetTimer(c.w(0) as u32, c.w(1) as u32, c.w(2) as u32, c.l(3)).max(1)
}

fn set_focus(c: &mut Call) -> u32 {
    user32::SetFocus(c.w(0) as u32)
}

fn set_capture(c: &mut Call) -> u32 {
    user32::SetCapture(c.w(0) as u32)
}

fn release_capture(_c: &mut Call) -> u32 {
    user32::ReleaseCapture() as u32
}

fn set_cursor(c: &mut Call) -> u32 {
    kernel_ext::refresh_cursor(c.w(0) as u32);
    cursor::set(c.w(0) as u32)
}

/// A cursor or icon group (the image with most colors): the bytes of the image itself.
fn group_image(inst: u16, group: u16, single: u16, name: &ResKey) -> Option<Vec<u8>> {
    let dir = kernel_ext::resource_bytes(inst, &ResKey::Id(group), name)?;
    // header of 6 bytes and entries of 14, with the bits per pixel at 6 and the number of the image at the end
    let images = dir.get(6..)?.as_chunks::<14>().0;
    let best = images.iter().rev().max_by_key(|e| u16::from_le_bytes([e[6], e[7]]))?;
    kernel_ext::resource_bytes(inst, &ResKey::Id(single), &ResKey::Id(u16::from_le_bytes([best[12], best[13]])))
}

fn load_cursor(c: &mut Call) -> u32 {
    if c.w(0) == 0 {
        return cursor::system(c.l(1));
    }
    let shape = group_image(c.w(0), 12, 1, &kernel_ext::key_of_far(c.l(1))).and_then(|b| cursor::from_resource(&b));
    shape.map_or(cursor::ARROW, cursor::add)
}

/// The first icon loaded also goes to the taskbar.
fn load_icon(c: &mut Call) -> u32 {
    if c.w(0) == 0 { cursor::SYSTEM_ICON } else { icon_of_module(c.w(0), &kernel_ext::key_of_far(c.l(1))) }
}

fn icon_of_module(inst: u16, name: &ResKey) -> u32 {
    let Some(b) = group_image(inst, 14, 3, name) else { return 0 };
    if cursor::icon().is_none() {
        cursor::set_icon(&b);
    }
    cursor::icon_from_resource(&b).map_or(cursor::SYSTEM_ICON, cursor::add_icon)
}

/// LoadIconHandler(block, new format): the icon in a resource that is already in memory.
fn load_icon_handler(c: &mut Call) -> u32 {
    let Some((base, size)) = super::kernel::global_info(c.w(0)) else { return 0 };
    // SAFETY: a block of global memory.
    let resource = unsafe { std::slice::from_raw_parts(base as usize as *const u8, size as usize) };
    cursor::icon_from_resource(resource).map_or(0, cursor::add_icon)
}

fn message_beep(_c: &mut Call) -> u32 {
    crate::host::audio::beep();
    1
}

fn win_help(c: &mut Call) -> u32 {
    const HELP_KEY: u16 = 0x101;
    const HELP_COMMAND: u16 = 0x102;
    const HELP_PARTIALKEY: u16 = 0x105;
    let (command, data) = (c.w(2), c.l(3));
    let has_text = matches!(command, HELP_KEY | HELP_COMMAND | HELP_PARTIALKEY);
    let text = if has_text { unsafe { cstr_at(far_to_linear(data)) } } else { String::new() };
    let file = unsafe { cstr_at(c.ptr(1)) };
    user32::win_help(c.w(0) as u32, &file, command as u32, data, &text) as u32
}

fn get_cursor_pos(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    let mut pt = [0i32; 2];
    unsafe {
        user32::GetCursorPos(pt.as_mut_ptr());
        wr16(p, pt[0] as u16);
        wr16(p + 2, pt[1] as u16);
    }
    0
}

fn screen_to_client(c: &mut Call) -> u32 {
    let (hwnd, p) = (c.w(0) as u32, c.ptr(1));
    unsafe {
        let mut pt = [rd16(p) as i32, rd16(p + 2) as i32];
        user32::ScreenToClient(hwnd, pt.as_mut_ptr());
        wr16(p, pt[0] as u16);
        wr16(p + 2, pt[1] as u16);
    }
    0
}

fn get_window_rect(c: &mut Call) -> u32 {
    let (hwnd, p) = (c.w(0) as u32, c.ptr(1));
    let mut r = [0i32; 4];
    unsafe {
        user32::GetWindowRect(hwnd, r.as_mut_ptr());
        put_rect16(p, r);
    }
    0
}

fn get_client_rect(c: &mut Call) -> u32 {
    let (hwnd, p) = (c.w(0) as u32, c.ptr(1));
    let mut r = [0i32; 4];
    unsafe {
        user32::GetClientRect(hwnd, r.as_mut_ptr());
        put_rect16(p, r);
    }
    0
}

fn enable_window(c: &mut Call) -> u32 {
    user32::EnableWindow(c.w(0) as u32, c.w(1) as i32) as u32
}

fn is_window_enabled(c: &mut Call) -> u32 {
    user32::IsWindowEnabled(c.w(0) as u32) as u32
}

fn get_window_text(c: &mut Call) -> u32 {
    unsafe { user32::GetWindowTextA(c.w(0) as u32, c.ptr(1) as usize as *mut u8, c.w(2) as i32) as u32 }
}

fn set_window_text(c: &mut Call) -> u32 {
    unsafe { user32::SetWindowTextA(c.w(0) as u32, c.ptr(1)) as u32 }
}

fn begin_paint(c: &mut Call) -> u32 {
    let (hwnd, p) = (c.w(0) as u32, c.ptr(1));
    let mut ps = [0u32; 16];
    unsafe {
        let hdc = user32::BeginPaint(hwnd, ps.as_mut_ptr());
        std::ptr::write_bytes(p as usize as *mut u8, 0, 32);
        wr16(p, hdc as u16);
        wr16(p + 2, ps[1] as u16);
        put_rect16(p + 4, [ps[2] as i32, ps[3] as i32, ps[4] as i32, ps[5] as i32]);
        hdc
    }
}

fn end_paint(c: &mut Call) -> u32 {
    let (hwnd, p) = (c.w(0) as u32, c.ptr(1));
    let ps = [unsafe { rdu16(p) } as u32, 0, 0, 0, 0, 0, 0, 0];
    user32::EndPaint(hwnd, ps.as_ptr());
    1
}

fn get_dc(c: &mut Call) -> u32 {
    user32::GetDC(c.w(0) as u32)
}

fn release_dc(c: &mut Call) -> u32 {
    user32::ReleaseDC(c.w(0) as u32, c.w(1) as u32) as u32
}

fn invalidate_rect(c: &mut Call) -> u32 {
    unsafe { user32::InvalidateRect(c.w(0) as u32, 0, c.w(2) as i32) as u32 }
}

fn validate_rect(c: &mut Call) -> u32 {
    let part = (c.ptr(1) != 0).then(|| unsafe { rect16(c.ptr(1)) });
    user32::validate_part(c.w(0) as u32, part) as u32
}

fn update_window(c: &mut Call) -> u32 {
    user32::UpdateWindow(c.w(0) as u32) as u32
}

fn show_window(c: &mut Call) -> u32 {
    user32::ShowWindow(c.w(0) as u32, c.w(1) as u32) as u32
}

fn move_window(c: &mut Call) -> u32 {
    user32::MoveWindow(c.w(0) as u32, c.s(1) as i32, c.s(2) as i32, c.s(3) as i32, c.s(4) as i32, c.w(5) as i32) as u32
}

fn destroy_window(c: &mut Call) -> u32 {
    user32::DestroyWindow(c.w(0) as u32) as u32
}

/// GetParent: the owner counts only for popup windows. Visual Basic turns positions into those of the parent.
fn get_parent(c: &mut Call) -> u32 {
    let window = c.w(0) as u32;
    let style = user32::GetWindowLongA(window, -16);
    if style & (user32::WS_CHILD | user32::WS_POPUP) == 0 { 0 } else { user32::GetParent(window) }
}

fn is_child(c: &mut Call) -> u32 {
    user32::IsChild(c.w(0) as u32, c.w(1) as u32) as u32
}

fn get_dlg_item(c: &mut Call) -> u32 {
    user32::GetDlgItem(c.w(0) as u32, c.w(1) as u32)
}

fn get_dlg_ctrl_id(c: &mut Call) -> u32 {
    user32::GetDlgCtrlID(c.w(0) as u32) as u32
}

fn get_system_metrics(c: &mut Call) -> u32 {
    user32::GetSystemMetrics(c.w(0) as u32) as u32
}

fn get_dialog_base_units(_c: &mut Call) -> u32 {
    user32::GetDialogBaseUnits()
}

fn get_free_system_resources(_c: &mut Call) -> u32 {
    80
}

fn one(_c: &mut Call) -> u32 {
    1
}

fn set_rect(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    unsafe { put_rect16(p, [c.s(1) as i32, c.s(2) as i32, c.s(3) as i32, c.s(4) as i32]) };
    1
}

fn inflate_rect(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    unsafe {
        let mut r = rect16(p);
        user32::InflateRect(r.as_mut_ptr(), c.s(1) as i32, c.s(2) as i32);
        put_rect16(p, r);
    }
    1
}

fn offset_rect(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    unsafe {
        let mut r = rect16(p);
        user32::OffsetRect(r.as_mut_ptr(), c.s(1) as i32, c.s(2) as i32);
        put_rect16(p, r);
    }
    1
}

fn pt_in_rect(c: &mut Call) -> u32 {
    let (p, pt) = (c.ptr(0), c.l(1));
    if p == 0 {
        return 0; // Civilization actually passes a null rectangle
    }
    let r = unsafe { rect16(p) };
    let (x, y) = ((pt as u16 as i16) as i32, ((pt >> 16) as u16 as i16) as i32);
    (x >= r[0] && x < r[2] && y >= r[1] && y < r[3]) as u32
}

fn fill_rect(c: &mut Call) -> u32 {
    let (hdc, p, brush) = (c.w(0) as u32, c.ptr(1), c.w(2) as u32);
    let r = gdi::rect_to_device(hdc, unsafe { rect16(p) });
    user32::fill_rect(hdc, r, brush);
    1
}

fn frame_rect(c: &mut Call) -> u32 {
    let (hdc, p, brush) = (c.w(0) as u32, c.ptr(1), c.w(2) as u32);
    let r = gdi::rect_to_device(hdc, unsafe { rect16(p) });
    unsafe { user32::FrameRect(hdc, r.as_ptr(), brush) as u32 }
}

fn draw_text(c: &mut Call) -> u32 {
    let (hdc, text, n, p, flags) = (c.w(0) as u32, c.ptr(1), c.s(2) as i32, c.ptr(3), c.w(4) as u32);
    let mut r = gdi::rect_to_device(hdc, unsafe { rect16(p) });
    let h = unsafe { user32::DrawTextA(hdc, text as usize as *const u8, n, r.as_mut_ptr(), flags) };
    if flags & 0x400 != 0 {
        unsafe { put_rect16(p, gdi::rect_to_logical(hdc, r)) }; // DT_CALCRECT returns the rectangle
    }
    gdi::size_to_logical(hdc, 0, h).1 as u32
}

/// Writes a message as a 16-bit MSG structure.
unsafe fn put_msg16(p: u32, m: &[u32; 7]) {
    unsafe {
        let mut sc = Scratch::default();
        let (m16, w16, l16) = to16(m[1], m[2], m[3], &mut sc);
        wr16(p, m[0] as u16);
        wr16(p + 2, m16);
        wr16(p + 4, w16);
        wr32(p + 6, l16);
        wr32(p + 10, m[4]);
        window::remember_position(m[4], m[5], m[6]);
        wr16(p + 14, m[5] as u16);
        wr16(p + 16, m[6] as u16);
    }
}

fn get_message(c: &mut Call) -> u32 {
    let mut m = [0u32; 7];
    loop {
        window::play_journal();
        let more = unsafe { user32::get_message(m.as_mut_ptr(), c.w(1) as u32, c.w(2) as u32, c.w(3) as u32) };
        unsafe { put_msg16(c.ptr(0), &m) };
        if window::filter_message(c.l(0), true) {
            return more as u32;
        }
    }
}

fn post_message(c: &mut Call) -> u32 {
    let hwnd = c.w(0) as u32;
    if super::dde::message(c.w(0), c.w(1), c.w(2), c.l(3)) {
        return 1;
    }
    let (m, w, l) = to32(hwnd, c.w(1) as u32, c.w(2), c.l(3));
    user32::post_message(hwnd, m, w, l) as u32
}

fn peek_message(c: &mut Call) -> u32 {
    let (p, remove) = (c.ptr(0), c.w(4) as u32);
    let mut m = [0u32; 7];
    window::play_journal();
    let got = unsafe { user32::PeekMessageA(m.as_mut_ptr(), c.w(1) as u32, c.w(2) as u32, c.w(3) as u32, remove) };
    if got == 0 {
        return 0;
    }
    if std::env::var_os("WIN16_CALLS").is_some() {
        eprintln!("[win16]   PeekMessage -> hwnd={:#x} msg={:#x} w={:#x} l={:#x}", m[0], m[1], m[2], m[3]);
    }
    unsafe { put_msg16(p, &m) };
    window::filter_message(c.l(0), remove & 1 != 0) as u32
}

fn translate_message(_c: &mut Call) -> u32 {
    0
}

fn dispatch_message(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    let (hwnd, msg, w, l, time) =
        unsafe { (rdu16(p) as u32, rdu16(p + 2) as u32, rdu16(p + 4), rd32(p + 6), rd32(p + 10)) };
    if msg == WM_TIMER && l != 0 {
        // SetTimer with TIMERPROC: calls proc(hwnd, WM_TIMER, id, time)
        return trans_call(l, &[hwnd as u16, WM_TIMER as u16, w, (time >> 16) as u16, time as u16]);
    }
    if hwnd == 0 {
        return 0;
    }
    let (m, w32, l32) = to32(hwnd, msg, w, l);
    user32::send(hwnd, m, w32, l32)
}

fn post_quit(c: &mut Call) -> u32 {
    user32::PostQuitMessage(c.w(0) as u32);
    0
}

/// The 16-bit structure of WM_DRAWITEM as the one of `gui`.
fn draw_item32(p: u32) -> [u32; 12] {
    let words: [u32; 11] = std::array::from_fn(|i| unsafe { rdu16(p + i as u32 * 2) } as u32);
    let mut out = [0; 12];
    out[..11].copy_from_slice(&words);
    (7..11).for_each(|i| out[i] = words[i] as i16 as i32 as u32);
    out[11] = unsafe { rd32(p + 22) };
    out
}

fn send_message(c: &mut Call) -> u32 {
    let hwnd = c.w(0) as u32;
    if super::dde::message(c.w(0), c.w(1), c.w(2), c.l(3)) {
        return 0;
    }
    let to_program = || user32::wndproc(hwnd).0 != 0;
    if c.w(1) as u32 == WM_GETMINMAXINFO || matches!(c.w(1), 0x2B..=0x2D | 0x39) && to_program() {
        // the structure of the program (also those of controls that it draws) goes as it is to its own procedure; the
        // system's has nothing to change in it
        return match user32::wndproc(hwnd) {
            (0, _) => 0,
            (proc16, _) => trans_call(proc16, &[c.w(0), c.w(1), c.w(2), (c.l(3) >> 16) as u16, c.l(3) as u16]),
        };
    }
    if c.w(1) as u32 == WM_DRAWITEM && c.ptr(3) != 0 {
        let item = draw_item32(c.ptr(3));
        return user32::send(hwnd, WM_DRAWITEM, c.w(2) as u32, item.as_ptr() as usize as u32);
    }
    let (m, w, l) = to32(hwnd, c.w(1) as u32, c.w(2), c.l(3));
    user32::send(hwnd, m, w, l)
}

fn send_dlg_item_message(c: &mut Call) -> u32 {
    let dlg = c.w(0) as u32;
    let hwnd = user32::GetDlgItem(dlg, c.w(1) as u32);
    if hwnd == 0 {
        return 0;
    }
    let (m, w, l) = to32(hwnd, c.w(2) as u32, c.w(3), c.l(4));
    user32::send(hwnd, m, w, l)
}

fn def_window_proc(c: &mut Call) -> u32 {
    let hwnd = c.w(0) as u32;
    let (m, w, l) = to32(hwnd, c.w(1) as u32, c.w(2), c.l(3));
    user32::DefWindowProcA(hwnd, m, w, l)
}

fn def_dlg_proc(c: &mut Call) -> u32 {
    let hwnd = c.w(0) as u32;
    let (m, w, l) = to32(hwnd, c.w(1) as u32, c.w(2), c.l(3));
    user32::def_dlg_proc(hwnd, m, w, l)
}

/// The class a far pointer, or the number that RegisterClass returned, names.
pub(super) fn class_name(raw: u32) -> String {
    if raw >> 16 == 0 { atoms::name_of(raw as u16).unwrap_or_default() } else { unsafe { cstr_at(far_to_linear(raw)) } }
}

/// Returns the number of the class name, which CreateWindow also accepts.
fn register_class(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    unsafe {
        let extra = [rdu16(p + 6) as u32, rdu16(p + 8) as u32];
        let (style, proc16, cursor, bg, menu_name, name) =
            (rdu16(p) as u32, rd32(p + 2), rdu16(p + 14) as u32, rdu16(p + 16) as u32, rd32(p + 18), rd32(p + 22));
        let name = class_name(name);
        let atom = atoms::add(&name);
        user32::register_class16(name, proc16, (style, extra), cursor, bg, menu_name);
        // up to Windows 3.0 the answer was only yes or no, and some programs check it
        let old = super::modules::version_of(rdu16(p + 10)).is_some_and(|v| v < 0x30A);
        if old { (atom != 0) as u32 } else { atom as u32 }
    }
}

fn create_window16(c: &mut Call) -> u32 {
    create_window_at(c, 0)
}

/// CreateWindow, whose arguments start at number `k`.
pub fn create_window_at(c: &mut Call, k: usize) -> u32 {
    let (class_p, title_p) = (c.ptr(k), c.ptr(k + 1));
    let conv = |v: i16| if v as u16 == 0x8000 { i32::MIN } else { v as i32 };
    unsafe {
        let class = if c.l(k) >> 16 == 0 { class_name(c.l(k)) } else { cstr_at(class_p) };
        let title = cstr_at(title_p);
        user32::create_window(
            class,
            title,
            c.l(k + 2),
            conv(c.s(k + 3)),
            conv(c.s(k + 4)),
            conv(c.s(k + 5)),
            conv(c.s(k + 6)),
            c.w(k + 7) as u32,
            c.w(k + 8) as u32,
            c.w(k + 9) as u32,
            c.l(k + 10),
            0,
        )
    }
}

fn create_dialog(c: &mut Call) -> u32 {
    dialog_from_resource(c, 0)
}

/// CreateDialog and DialogBox: hInstance, template, owner and dialog procedure are the first four arguments.
pub fn dialog_from_resource(c: &mut Call, param: u32) -> u32 {
    let (name, parent, proc16) = (kernel_ext::key_of_far(c.l(1)), c.w(2) as u32, c.l(3));
    let Some(b) = kernel_ext::resource_bytes(c.w(0), &ResKey::Id(5), &name) else { return 0 };
    // the template needs stable memory during creation
    let Some(h) = kernel::global_alloc(b.len() as u32) else { return 0 };
    let (base, _) = kernel::global_info(h).unwrap();
    unsafe {
        std::ptr::copy_nonoverlapping(b.as_ptr(), base as usize as *mut u8, b.len());
        let r = create_dialog16(base, parent, proc16, param);
        kernel::global_free_pub(h);
        r
    }
}

/// DialogBox: returns what the program gives to EndDialog, or -1 without the template.
fn dialog_box(c: &mut Call) -> u32 {
    modal_dialog(create_dialog(c))
}

pub fn modal_dialog(dlg: u32) -> u32 {
    match dlg {
        0 => 0xFFFF,
        dlg => user32::run_modal(dlg) as u32 & 0xFFFF,
    }
}

fn end_dialog(c: &mut Call) -> u32 {
    user32::EndDialog(c.w(0) as u32, c.s(1) as i32 as u32) as u32
}

fn set_dlg_item_text(c: &mut Call) -> u32 {
    let item = user32::GetDlgItem(c.w(0) as u32, c.w(1) as u32);
    unsafe { user32::SetWindowTextA(item, c.ptr(2)) as u32 }
}

fn get_dlg_item_text(c: &mut Call) -> u32 {
    let item = user32::GetDlgItem(c.w(0) as u32, c.w(1) as u32);
    unsafe { user32::GetWindowTextA(item, c.ptr(2) as usize as *mut u8, c.w(3) as i32) as u32 }
}

fn load_bitmap(c: &mut Call) -> u32 {
    // without an instance it is one of the system's bitmaps, which do not exist here
    let dib = if c.w(0) == 0 {
        None
    } else {
        kernel_ext::resource_bytes(c.w(0), &ResKey::Id(2), &kernel_ext::key_of_far(c.l(1)))
    };
    dib.map_or(0, |b| unsafe { gdi::bitmap_from_dib(&b) })
}

fn invert_rect(c: &mut Call) -> u32 {
    let hdc = c.w(0) as u32;
    let [l, t, r, b] = gdi::rect_to_device(hdc, unsafe { rect16(c.ptr(1)) });
    gdi::BitBlt(hdc, l, t, r - l, b - t, hdc, l, t, 0x0055_0009) as u32 // DSTINVERT
}

fn intersect_rect(c: &mut Call) -> u32 {
    unsafe {
        let (a, b) = (rect16(c.ptr(1)), rect16(c.ptr(2)));
        let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
        let any = r[0] < r[2] && r[1] < r[3];
        put_rect16(c.ptr(0), if any { r } else { [0; 4] });
        any as u32
    }
}

fn get_current_time(_c: &mut Call) -> u32 {
    user32::read_clock()
}

fn create_dialog_indirect(c: &mut Call) -> u32 {
    unsafe { create_dialog16(c.ptr(1), c.w(2) as u32, c.l(3), 0) }
}

/// IsDialogMessage(hDlg, lpMsg): if the message belongs to the dialog box or a child, processes
/// (dispatches) it and returns TRUE; the program must then not dispatch it again.
fn is_dialog_message(c: &mut Call) -> u32 {
    let (dlg, p) = (c.w(0) as u32, c.ptr(1));
    let (hwnd, msg, w, l) = unsafe { (rdu16(p) as u32, rdu16(p + 2) as u32, rdu16(p + 4), rd32(p + 6)) };
    if hwnd == 0 || (hwnd != dlg && user32::IsChild(dlg, hwnd) == 0) {
        return 0;
    }
    const WM_KEYDOWN: u32 = 0x100;
    if msg == WM_KEYDOWN && user32::key_for_dialog(dlg, hwnd, w as u32) {
        return 1;
    }
    let (m, w32, l32) = to32(hwnd, msg, w, l);
    user32::send(hwnd, m, w32, l32);
    1
}

fn get_menu(c: &mut Call) -> u32 {
    user32::GetMenu(c.w(0) as u32)
}

fn check_menu_item(c: &mut Call) -> u32 {
    user32::CheckMenuItem(c.w(0) as u32, c.w(1) as u32, c.w(2) as u32) as u32
}

fn enable_menu_item(c: &mut Call) -> u32 {
    user32::EnableMenuItem(c.w(0) as u32, c.w(1) as u32, c.w(2) as u32) as u32
}

fn draw_menu_bar(_c: &mut Call) -> u32 {
    user32::touch();
    1
}

fn modify_menu(c: &mut Call) -> u32 {
    unsafe { user32::ModifyMenuA(c.w(0) as u32, c.w(1) as u32, c.w(2) as u32, c.w(3) as u32, c.ptr(4)) as u32 }
}

/// Extra window memory (cbWndExtra) in 16-bit words: a long takes two words (idx and idx+2).
fn extra_word(hwnd: u32, idx: i32) -> u32 {
    user32::GetWindowLongA(hwnd, idx) & 0xFFFF
}

fn get_window_word(c: &mut Call) -> u32 {
    let (hwnd, idx) = (c.w(0) as u32, c.s(1) as i32);
    if idx < 0 {
        return user32::GetWindowLongA(hwnd, idx) & 0xFFFF;
    }
    extra_word(hwnd, idx)
}

fn set_window_word(c: &mut Call) -> u32 {
    let (hwnd, idx, v) = (c.w(0) as u32, c.s(1) as i32, c.w(2) as u32);
    if idx < 0 {
        return user32::SetWindowLongA(hwnd, idx, v) & 0xFFFF;
    }
    user32::SetWindowLongA(hwnd, idx, v) & 0xFFFF
}

/// GWL_WNDPROC: a system window answers with a procedure the program can call (and even read).
pub(super) fn window_proc(hwnd: u32) -> u32 {
    let name = match user32::wndproc(hwnd) {
        (0, true) => "DEFDLGPROC",
        (0, false) => super::window::procedure_of(user32::kind_of(hwnd)),
        (proc16, _) => return proc16,
    };
    let (sel, off) = super::api::resolve_import(&mut super::rt().thunks, "USER", 0, Some(name));
    super::api::far(sel, off)
}

fn get_window_long(c: &mut Call) -> u32 {
    let (hwnd, idx) = (c.w(0) as u32, c.s(1) as i32);
    if idx == -4 {
        return window_proc(hwnd);
    }
    if idx < 0 {
        return user32::GetWindowLongA(hwnd, idx);
    }
    extra_word(hwnd, idx) | extra_word(hwnd, idx + 2) << 16
}

fn set_window_long(c: &mut Call) -> u32 {
    let (hwnd, idx, v) = (c.w(0) as u32, c.s(1) as i32, c.l(2));
    if idx == -4 {
        let old = window_proc(hwnd);
        user32::set_wndproc(hwnd, v, true);
        return old;
    }
    if idx < 0 {
        return user32::SetWindowLongA(hwnd, idx, v);
    }
    let old = extra_word(hwnd, idx) | extra_word(hwnd, idx + 2) << 16;
    user32::SetWindowLongA(hwnd, idx, v & 0xFFFF);
    user32::SetWindowLongA(hwnd, idx + 2, v >> 16);
    old
}

fn load_accelerators(c: &mut Call) -> u32 {
    let name = kernel_ext::key_of_far(c.l(1));
    let Some(b) = kernel_ext::resource_bytes(c.w(0), &ResKey::Id(9), &name) else { return 0 };
    let Some(h) = kernel::global_alloc(b.len() as u32) else { return 0 };
    let (base, _) = kernel::global_info(h).unwrap();
    unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), base as usize as *mut u8, b.len()) };
    if std::env::var_os("WIN16_CALLS").is_some() {
        for e in b.as_chunks::<5>().0 {
            eprintln!(
                "[win16] accelerator: flags={:#04x} key={:#06x} command={}",
                e[0],
                u16::from_le_bytes([e[1], e[2]]),
                u16::from_le_bytes([e[3], e[4]])
            );
        }
    }
    h as u32
}

/// TranslateAccelerator(hwnd, haccel, lpmsg): 5-byte entries (flags, key, command).
fn translate_accelerator(c: &mut Call) -> u32 {
    let (hwnd, h, p) = (c.w(0) as u32, c.w(1), c.ptr(2));
    let Some((base, size)) = kernel::global_info(h) else { return 0 };
    let (msg, w) = unsafe { (rdu16(p + 2) as u32, rdu16(p + 4)) };
    if msg != 0x100 && msg != 0x102 {
        return 0;
    }
    let key_state = |vk: i32| user32::input_key_down(vk);
    let (ctrl, shift, alt) = (key_state(17), key_state(16), key_state(18));
    let mut o = 0u32;
    while o + 5 <= size {
        let (flags, key, cmd) =
            unsafe { (*((base + o) as usize as *const u8), rdu16(base + o + 1), rdu16(base + o + 3)) };
        let virt = flags & 1 != 0;
        let mods = (flags & 8 != 0) == ctrl && (flags & 4 != 0) == shift && (flags & 0x10 != 0) == alt;
        // the desktop gives no character for Ctrl with a letter, so the key itself is enough
        let control = msg == 0x100 && ctrl && !alt && (0x41..=0x5A).contains(&w) && key == w - 0x40;
        let hit = if virt { msg == 0x100 && key == w && mods } else { msg == 0x102 && key == w || control };
        if hit {
            return user32::accelerator_command(hwnd, cmd as u32) as u32;
        }
        if flags & 0x80 != 0 {
            break;
        }
        o += 5;
    }
    0
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "USER", name: "GETMESSAGE", sig: "pwww", f: get_message },
    Impl { module: "USER", name: "POSTMESSAGE", sig: "wwwl", f: post_message },
    Impl { module: "USER", name: "GETCURRENTTIME", sig: "", f: get_current_time },
    Impl { module: "USER", name: "LOADBITMAP", sig: "wl", f: load_bitmap },
    Impl { module: "USER", name: "INTERSECTRECT", sig: "ppp", f: intersect_rect },
    Impl { module: "USER", name: "INVERTRECT", sig: "wp", f: invert_rect },
    Impl { module: "USER", name: "DIALOGBOX", sig: "wlwl", f: dialog_box },
    Impl { module: "USER", name: "ENDDIALOG", sig: "ww", f: end_dialog },
    Impl { module: "USER", name: "SETDLGITEMTEXT", sig: "wwp", f: set_dlg_item_text },
    Impl { module: "USER", name: "GETDLGITEMTEXT", sig: "wwpw", f: get_dlg_item_text },
    Impl { module: "USER", name: "INITAPP", sig: "w", f: one },
    Impl { module: "USER", name: "MESSAGEBOX", sig: "wppw", f: msgbox },
    Impl { module: "USER", name: "GETDESKTOPWINDOW", sig: "", f: get_desktop_window },
    Impl { module: "USER", name: "KILLTIMER", sig: "ww", f: kill_timer },
    Impl { module: "USER", name: "SETTIMER", sig: "wwwl", f: set_timer },
    Impl { module: "USER", name: "SETFOCUS", sig: "w", f: set_focus },
    Impl { module: "USER", name: "SETCAPTURE", sig: "w", f: set_capture },
    Impl { module: "USER", name: "RELEASECAPTURE", sig: "", f: release_capture },
    Impl { module: "USER", name: "SETCURSOR", sig: "w", f: set_cursor },
    Impl { module: "USER", name: "LOADCURSOR", sig: "wl", f: load_cursor },
    Impl { module: "USER", name: "LOADICON", sig: "wl", f: load_icon },
    Impl { module: "USER", name: "LOADICONHANDLER", sig: "ww", f: load_icon_handler },
    Impl { module: "USER", name: "MESSAGEBEEP", sig: "w", f: message_beep },
    Impl { module: "USER", name: "WINHELP", sig: "wpwl", f: win_help },
    Impl { module: "USER", name: "GETCURSORPOS", sig: "p", f: get_cursor_pos },
    Impl { module: "USER", name: "SCREENTOCLIENT", sig: "wp", f: screen_to_client },
    Impl { module: "USER", name: "GETWINDOWRECT", sig: "wp", f: get_window_rect },
    Impl { module: "USER", name: "GETCLIENTRECT", sig: "wp", f: get_client_rect },
    Impl { module: "USER", name: "ENABLEWINDOW", sig: "ww", f: enable_window },
    Impl { module: "USER", name: "ISWINDOWENABLED", sig: "w", f: is_window_enabled },
    Impl { module: "USER", name: "GETWINDOWTEXT", sig: "wpw", f: get_window_text },
    Impl { module: "USER", name: "SETWINDOWTEXT", sig: "wp", f: set_window_text },
    Impl { module: "USER", name: "BEGINPAINT", sig: "wp", f: begin_paint },
    Impl { module: "USER", name: "ENDPAINT", sig: "wp", f: end_paint },
    Impl { module: "USER", name: "GETDC", sig: "w", f: get_dc },
    Impl { module: "USER", name: "RELEASEDC", sig: "ww", f: release_dc },
    Impl { module: "USER", name: "INVALIDATERECT", sig: "wpw", f: invalidate_rect },
    Impl { module: "USER", name: "VALIDATERECT", sig: "wp", f: validate_rect },
    Impl { module: "USER", name: "UPDATEWINDOW", sig: "w", f: update_window },
    Impl { module: "USER", name: "SHOWWINDOW", sig: "ww", f: show_window },
    Impl { module: "USER", name: "MOVEWINDOW", sig: "wwwwww", f: move_window },
    Impl { module: "USER", name: "DESTROYWINDOW", sig: "w", f: destroy_window },
    Impl { module: "USER", name: "GETPARENT", sig: "w", f: get_parent },
    Impl { module: "USER", name: "ISCHILD", sig: "ww", f: is_child },
    Impl { module: "USER", name: "GETDLGITEM", sig: "ww", f: get_dlg_item },
    Impl { module: "USER", name: "GETDLGCTRLID", sig: "w", f: get_dlg_ctrl_id },
    Impl { module: "USER", name: "GETSYSTEMMETRICS", sig: "w", f: get_system_metrics },
    Impl { module: "USER", name: "GETDIALOGBASEUNITS", sig: "", f: get_dialog_base_units },
    Impl { module: "USER", name: "GETFREESYSTEMRESOURCES", sig: "w", f: get_free_system_resources },
    Impl { module: "USER", name: "SETRECT", sig: "pwwww", f: set_rect },
    Impl { module: "USER", name: "INFLATERECT", sig: "pww", f: inflate_rect },
    Impl { module: "USER", name: "OFFSETRECT", sig: "pww", f: offset_rect },
    Impl { module: "USER", name: "PTINRECT", sig: "pl", f: pt_in_rect },
    Impl { module: "USER", name: "FILLRECT", sig: "wpw", f: fill_rect },
    Impl { module: "USER", name: "FRAMERECT", sig: "wpw", f: frame_rect },
    Impl { module: "USER", name: "DRAWTEXT", sig: "wpwpw", f: draw_text },
    Impl { module: "USER", name: "PEEKMESSAGE", sig: "pwwww", f: peek_message },
    Impl { module: "USER", name: "TRANSLATEMESSAGE", sig: "p", f: translate_message },
    Impl { module: "USER", name: "DISPATCHMESSAGE", sig: "p", f: dispatch_message },
    Impl { module: "USER", name: "POSTQUITMESSAGE", sig: "w", f: post_quit },
    Impl { module: "USER", name: "SENDMESSAGE", sig: "wwwl", f: send_message },
    Impl { module: "USER", name: "SENDDLGITEMMESSAGE", sig: "wwwwl", f: send_dlg_item_message },
    Impl { module: "USER", name: "DEFWINDOWPROC", sig: "wwwl", f: def_window_proc },
    Impl { module: "USER", name: "DEFDLGPROC", sig: "wwwl", f: def_dlg_proc },
    Impl { module: "USER", name: "REGISTERCLASS", sig: "p", f: register_class },
    Impl { module: "USER", name: "CREATEWINDOW", sig: "pplwwwwwwwl", f: create_window16 },
    Impl { module: "USER", name: "CREATEDIALOG", sig: "wlwl", f: create_dialog },
    Impl { module: "USER", name: "CREATEDIALOGINDIRECT", sig: "wpwl", f: create_dialog_indirect },
    Impl { module: "USER", name: "ISDIALOGMESSAGE", sig: "wp", f: is_dialog_message },
    Impl { module: "USER", name: "GETMENU", sig: "w", f: get_menu },
    Impl { module: "USER", name: "CHECKMENUITEM", sig: "www", f: check_menu_item },
    Impl { module: "USER", name: "ENABLEMENUITEM", sig: "www", f: enable_menu_item },
    Impl { module: "USER", name: "DRAWMENUBAR", sig: "w", f: draw_menu_bar },
    Impl { module: "USER", name: "MODIFYMENU", sig: "wwwwl", f: modify_menu },
    Impl { module: "USER", name: "GETWINDOWWORD", sig: "ww", f: get_window_word },
    Impl { module: "USER", name: "SETWINDOWWORD", sig: "www", f: set_window_word },
    Impl { module: "USER", name: "SETWINDOWLONG", sig: "wwl", f: set_window_long },
    Impl { module: "USER", name: "GETWINDOWLONG", sig: "ww", f: get_window_long },
    Impl { module: "USER", name: "LOADACCELERATORS", sig: "wl", f: load_accelerators },
    Impl { module: "USER", name: "TRANSLATEACCELERATOR", sig: "wwp", f: translate_accelerator },
];

/// Registers the `user32` hooks (calling 16-bit WndProc, loading NE menus).
/// Called each time the program looks at its messages.
fn tick() {
    super::wavmix::tell_ended();
    super::mmsystem::tick();
}

pub fn install_hooks() {
    user32::set_win16_hooks(call_proc16, load_menu16, tick);
    user32::set_creation_hook(window::creating);
}
