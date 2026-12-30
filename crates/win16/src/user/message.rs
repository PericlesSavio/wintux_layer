//! Messages between the windows of `gui`, whose parameters are those of Win32, and the 16-bit program.

use crate::api::far_to_linear;
use crate::cpu::ldt::{self, Kind};
use crate::cpu::trans;
use crate::gui::user as user32;
use crate::gui::wm::*;
use crate::user::window;
use crate::user::{dgroup, rdu16, trans_call, wr16, wr32};
use std::ffi::CStr;
use std::sync::{Mutex, OnceLock};

// ---- memory for the parameters ----------------------------------------------------------------

/// Where the structures and texts of messages are copied to: always the same memory with the same selector, as making
/// one for each message would mean a `modify_ldt` each time. The last piece taken is the first one given back, because
/// a message sent while another is handled ends before it.
#[derive(Default)]
struct Area {
    /// Where each piece starts, and the stack of this layer when it was taken.
    pieces: Vec<(u32, u32)>,
    used: u32,
}

const AREA_SIZE: u32 = 0x1_0000;

impl Area {
    /// The offset of a new piece, if there is room for it.
    fn take(&mut self, len: u32, stack: u32) -> Option<u32> {
        let start = self.used;
        let end = start.checked_add(len)?.checked_next_multiple_of(4)?;
        if end > AREA_SIZE {
            return None;
        }
        self.pieces.push((start, stack));
        self.used = end;
        Some(start)
    }

    /// Gives back a piece and the ones taken after it.
    fn give_back(&mut self, start: u32) {
        if let Some(i) = self.pieces.iter().position(|piece| piece.0 == start) {
            self.pieces.truncate(i);
            self.used = start;
        }
    }

    /// Gives back what was taken with the stack at `stack` or deeper.
    fn abandon(&mut self, stack: u32) {
        if let Some(&(start, _)) = self.pieces.iter().find(|piece| piece.1 <= stack) {
            self.give_back(start);
        }
    }
}

static AREA: Mutex<Area> = Mutex::new(Area { pieces: Vec::new(), used: 0 });

/// The program jumped to an outer function, whose calls to this layer continue at `stack`: the messages that were being
/// handled since then never end.
pub(crate) fn abandoned(stack: u32) {
    AREA.lock().unwrap().abandon(stack);
}

/// Address and selector of the memory of `Area`.
fn area_memory() -> Option<(u32, u16)> {
    static MEMORY: OnceLock<Option<(u32, u16)>> = OnceLock::new();
    *MEMORY.get_or_init(|| {
        let at = trans::map_rwx(AREA_SIZE as usize) as usize;
        if at as isize == -1 {
            return None;
        }
        ldt::alloc(at as u32, AREA_SIZE - 1, Kind::Data16).ok().map(|sel| (at as u32, sel))
    })
}

/// What the parameters of a single message need, given back at its end.
#[derive(Default)]
struct Scratch {
    /// Selectors only for this message.
    sels: Vec<u16>,
    /// The first piece of `AREA`.
    start: Option<u32>,
    /// Copies that had no room there.
    copies: Vec<Box<[u8]>>,
}

impl Scratch {
    /// A far pointer to memory that is not of the program: for buffers that it fills, of a size that only the sender
    /// knows, and for what has no room in `AREA`.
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

    /// A far pointer to a copy of `bytes`, which lasts as long as this.
    fn far_copy(&mut self, bytes: &[u8]) -> u32 {
        let piece = area_memory().and_then(|(at, sel)| {
            let start = AREA.lock().unwrap().take(bytes.len() as u32, trans::host_stack())?;
            Some((at + start, (sel as u32) << 16 | start, start))
        });
        let Some((to, far, start)) = piece else {
            self.copies.push(bytes.into());
            return self.far_over(self.copies[self.copies.len() - 1].as_ptr() as u32, bytes.len() as u32);
        };
        self.start.get_or_insert(start);
        // SAFETY: `take` gave as many bytes inside the memory of the area to this message alone.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), to as usize as *mut u8, bytes.len()) };
        far
    }

    /// A far pointer to a copy of a text that ends in a zero, at `p`.
    fn far_text(&mut self, p: u32) -> u32 {
        // SAFETY: the texts of messages end in a zero.
        self.far_copy(unsafe { CStr::from_ptr(p as usize as *const i8) }.to_bytes_with_nul())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        self.sels.iter().for_each(|sel| ldt::release(*sel));
        if let Some(start) = self.start {
            AREA.lock().unwrap().give_back(start);
        }
    }
}

// ---- conversion -------------------------------------------------------------------------------

/// Win32 (as user32 sends it) -> arguments of a 16-bit WndProc: (msg, wParam, lParam).
fn to16(msg: u32, w: u32, l: u32, sc: &mut Scratch) -> (u16, u16, u32) {
    match msg {
        WM_COMMAND => ((msg) as u16, w as u16, ((w >> 16) << 16) | (l & 0xFFFF)),
        WM_VSCROLL | WM_HSCROLL => (msg as u16, w as u16, (l << 16) | (w >> 16)),
        WM_CREATE | WM_NCCREATE if l != 0 => {
            // 16-bit CREATESTRUCT: lpCreateParams (dword), hInstance, hMenu, hwndParent, cy, cx, y, x (words), style,
            // lpszName, lpszClass and dwExStyle (dwords)
            // SAFETY: the CREATESTRUCT of `gui`, of twelve dwords.
            let s32 = unsafe { std::slice::from_raw_parts(l as usize as *const u32, 12) };
            let mut text = |p: u32| if p == 0 { 0 } else { sc.far_text(p) };
            let (title, class) = (text(s32[9]), text(s32[10]));
            let mut b = s32[0].to_le_bytes().to_vec();
            b.extend(dgroup().to_le_bytes());
            b.extend(s32[2..8].iter().flat_map(|v| (*v as u16).to_le_bytes()));
            b.extend([s32[8], title, class, 0].iter().flat_map(|v| v.to_le_bytes()));
            (msg as u16, w as u16, sc.far_copy(&b))
        }
        WM_DRAWITEM if l != 0 => {
            // 16-bit DRAWITEMSTRUCT: CtlType, CtlID, itemID, itemAction, itemState, hwndItem, hDC, rcItem (words) and
            // itemData (dword)
            // SAFETY: the DRAWITEMSTRUCT of `gui`, of twelve dwords.
            let s32 = unsafe { std::slice::from_raw_parts(l as usize as *const u32, 12) };
            let mut b: Vec<u8> = s32[..11].iter().flat_map(|v| (*v as u16).to_le_bytes()).collect();
            b.extend(s32[11].to_le_bytes());
            (msg as u16, w as u16, sc.far_copy(&b))
        }
        WM_GETMINMAXINFO if l != 0 => {
            // 16-bit MINMAXINFO: ten words, which `bring_back` returns
            // SAFETY: the MINMAXINFO of `gui`, of ten dwords.
            let s32 = unsafe { std::slice::from_raw_parts(l as usize as *const i32, 10) };
            let b: Vec<u8> = s32.iter().flat_map(|v| (*v as i16).to_le_bytes()).collect();
            (msg as u16, w as u16, sc.far_copy(&b))
        }
        // the WINDOWPOS of `gui` is already the 16-bit one, of seven words, which `bring_back` returns
        WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED if l != 0 => {
            // SAFETY: see above.
            (msg as u16, w as u16, sc.far_copy(unsafe { std::slice::from_raw_parts(l as usize as *const u8, 14) }))
        }
        WM_GETTEXT if l != 0 => (msg as u16, w as u16, sc.far_over(l, w & 0xFFFF)),
        WM_SETTEXT if l != 0 => (msg as u16, w as u16, sc.far_text(l)),
        _ => (msg as u16, w as u16, l),
    }
}

/// What the program changed in the copy (`l16`) of a structure of `gui` (`l`) whose fields are also answers.
fn bring_back(msg: u32, l: u32, l16: u32) {
    if l == 0 || !matches!(msg, WM_GETMINMAXINFO | WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED) {
        return;
    }
    let from = far_to_linear(l16);
    if from == 0 {
        return;
    }
    // SAFETY: the sizes of `to16`, which made the copy.
    unsafe {
        if msg == WM_GETMINMAXINFO {
            (0..10).for_each(|i| *(l as usize as *mut i32).add(i) = rdu16(from + i as u32 * 2) as i16 as i32);
        } else {
            std::ptr::copy_nonoverlapping(from as usize as *const u8, l as usize as *mut u8, 14);
        }
    }
}

/// Arguments from a Win16 program (SendMessage, DefWindowProc...) -> user32 semantics.
pub(crate) fn to32(hwnd: u32, msg: u32, w: u16, l: u32) -> (u32, u32, u32) {
    let w = w as u32;
    match msg {
        WM_COMMAND => (msg, ((l >> 16) << 16) | w, l & 0xFFFF),
        WM_VSCROLL | WM_HSCROLL => (msg, ((l & 0xFFFF) << 16) | w, l >> 16),
        WM_GETTEXT | WM_SETTEXT | WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED => (msg, w, far_to_linear(l)),
        0x400..=0x403 if user32::kind_of(hwnd) == "button" => (msg - 0x400 + 0xF0, w, l), // BM_*
        0x400 | 0x401 if user32::kind_of(hwnd) == "static" => (msg - 0x400 + user32::STM_SETICON, w, l), // STM_*
        // EM_SETSEL: Win16 WM_USER+1 with lParam = MAKELONG(start, end); Win32 0xB1(start, end)
        0x401 if user32::kind_of(hwnd) == "edit" => (0xB1, l & 0xFFFF, (l >> 16) as u16 as i16 as i32 as u32),
        // EM_LINESCROLL(0, MAKELONG(lines, columns)) has the lines in the second parameter in Win32
        0x406 if user32::kind_of(hwnd) == "edit" => (EM_LINESCROLL, l >> 16, l as i16 as i32 as u32),
        0x414 if user32::kind_of(hwnd) == "edit" => (EM_GETLINE, w, far_to_linear(l)),
        0x412 if user32::kind_of(hwnd) == "edit" => (EM_REPLACESEL, w, far_to_linear(l)),
        0x400..=0x41E if EM_PLAIN.contains(&(msg - 0x400)) && user32::kind_of(hwnd) == "edit" => {
            (msg - 0x400 + 0xB0, w, l)
        }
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

const EM_LINESCROLL: u32 = 0xB6;
const EM_GETLINE: u32 = 0xC4;
const EM_REPLACESEL: u32 = 0xC2;
/// The EM_* messages, from WM_USER on, whose parameters are the same in Win32: EM_GETSEL, EM_SCROLL, EM_GETLINECOUNT, EM_LINEINDEX,
/// EM_LINELENGTH, EM_LINEFROMCHAR and EM_GETFIRSTVISIBLELINE.
const EM_PLAIN: [u32; 7] = [0, 5, 10, 11, 17, 25, 30];

/// The CB_* messages, from WM_USER on, with a text in lParam: CB_ADDSTRING, CB_GETLBTEXT, CB_INSERTSTRING, CB_FINDSTRING,
/// CB_SELECTSTRING and CB_FINDSTRINGEXACT.
const CB_TEXTS: [u32; 6] = [3, 8, 10, 12, 13, 24];

/// Calls `f` with a far pointer to the 16-bit CREATESTRUCT of a window (`l` is the one of `gui`).
pub(crate) fn with_create_struct<R>(l: u32, f: impl FnOnce(u32) -> R) -> R {
    let mut sc = Scratch::default();
    let (_, _, l16) = to16(WM_CREATE, 0, l, &mut sc);
    f(l16)
}

/// The messages of controls that the program replaced, back to their 16-bit numbers: the opposite of `to32`.
fn control_to16(hwnd: u32, msg: u32, w: u32, l: u32, sc: &mut Scratch) -> Option<(u16, u16, u32)> {
    const LB_GETTEXT: u32 = 0x189;
    match (msg, user32::kind_of(hwnd)) {
        (0xF0..=0xF3, "button") => Some(((msg - 0xF0 + 0x400) as u16, w as u16, l)),
        (user32::STM_SETICON | user32::STM_GETICON, "static") => {
            Some(((msg - user32::STM_SETICON + 0x400) as u16, w as u16, l))
        }
        (0xB1, "edit") => Some((0x401, 0, w & 0xFFFF | l << 16)),
        (EM_LINESCROLL, "edit") => Some((0x406, 0, l & 0xFFFF | w << 16)),
        (EM_GETLINE, "edit") if l != 0 => {
            let size = unsafe { rdu16(l) }.max(2) as u32;
            Some((0x414, w as u16, sc.far_over(l, size)))
        }
        (EM_REPLACESEL, "edit") if l != 0 => Some((0x412, w as u16, sc.far_text(l))),
        (0xB0..=0xCE, "edit") if EM_PLAIN.contains(&(msg - 0xB0)) => Some(((msg - 0xB0 + 0x400) as u16, w as u16, l)),
        (0x180..=0x1A2, "listbox") => {
            let l = match msg {
                0x180 | 0x181 | 0x18C | 0x18F | 0x1A2 if l != 0 => sc.far_text(l),
                LB_GETTEXT if l != 0 => sc.far_over(l, 0x1000),
                _ => l,
            };
            Some(((msg - 0x180 + 0x401) as u16, w as u16, l))
        }
        (0x140..=0x158, "combobox") => {
            let number = msg - 0x140;
            let is_text = l != 0 && CB_TEXTS.contains(&number) && user32::combo::has_texts(hwnd);
            let l = match number {
                8 if is_text => sc.far_over(l, 0x1000),
                _ if is_text => sc.far_text(l),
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
    let r = trans_call(far, &[hwnd as u16, m16, w16, (l16 >> 16) as u16, l16 as u16]);
    bring_back(msg, l, l16);
    r
}

/// Shows a message about to be sent to a hook of type WH_CALLWNDPROC.
pub(crate) fn show_sent(proc16: u32, hwnd: u32, msg: u32, w: u32, l: u32) {
    let mut sc = Scratch::default();
    let (m16, w16, l16) = control_to16(hwnd, msg, w, l, &mut sc).unwrap_or_else(|| to16(msg, w, l, &mut sc));
    // CWPSTRUCT: lParam, wParam, message and window
    let words = [l16 as u16, (l16 >> 16) as u16, w16, m16, hwnd as u16];
    let shown = sc.far_copy(&words.map(u16::to_le_bytes).concat());
    trans_call(proc16, &[0, 0, (shown >> 16) as u16, shown as u16]);
    bring_back(msg, l, l16);
}

/// Writes a message (window, number, parameters, time and position) as a 16-bit MSG structure.
pub(crate) fn put_msg16(p: u32, m: &[u32; 7]) {
    let mut sc = Scratch::default();
    let (m16, w16, l16) = to16(m[1], m[2], m[3], &mut sc);
    window::remember_position(m[4], m[5], m[6]);
    // SAFETY: the program gave the address of its MSG.
    unsafe {
        wr16(p, m[0] as u16);
        wr16(p + 2, m16);
        wr16(p + 4, w16);
        wr32(p + 6, l16);
        wr32(p + 10, m[4]);
        wr16(p + 14, m[5] as u16);
        wr16(p + 16, m[6] as u16);
    }
}

/// These tests do not reach the kernel: they only count bytes.
#[cfg(test)]
mod area {
    use super::*;

    #[test]
    fn pieces_do_not_overlap_and_are_used_again() {
        let mut area = Area::default();
        assert_eq!(area.take(14, 900), Some(0));
        assert_eq!(area.take(5, 900), Some(16));
        assert_eq!(area.take(34, 800), Some(24));
        area.give_back(24);
        assert_eq!(area.take(1, 800), Some(24));
        area.give_back(0); // with the ones taken after it
        assert_eq!((area.used, area.pieces.len()), (0, 0));
    }

    #[test]
    fn a_full_area_refuses_and_keeps_what_it_has() {
        let mut area = Area::default();
        assert_eq!(area.take(AREA_SIZE - 4, 900), Some(0));
        assert_eq!(area.take(5, 900), None);
        assert_eq!(area.take(u32::MAX, 900), None);
        assert_eq!(area.take(4, 900), Some(AREA_SIZE - 4));
        assert_eq!(area.take(1, 900), None);
        area.give_back(AREA_SIZE - 4);
        assert_eq!(area.used, AREA_SIZE - 4);
    }

    #[test]
    fn a_jump_to_an_outer_function_gives_back_the_messages_left() {
        let mut area = Area::default();
        for stack in [900, 800, 700] {
            area.take(8, stack);
        }
        area.abandon(600); // nothing so deep
        assert_eq!(area.used, 24);
        area.abandon(800); // the message sent from there, and the one inside it
        assert_eq!((area.used, area.pieces.len()), (8, 1));
    }
}
