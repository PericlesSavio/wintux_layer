//! Functions that few programs use, of KERNEL, USER, GDI and the drivers.

use super::api::{Call, Impl};
use super::gdi::{point, points, sides};
use super::kernel::put_text;
use super::kernel_ext::path_arg;
use super::ldt;
use super::text16::key_of;
use super::user::{pack, put_rect16, rdu16, wr16, wr32};
use crate::gui::gdi::{self as gdi32, Oval, Region};
use crate::gui::user as user32;
use crate::gui::{menu, palette};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

fn zero(_c: &mut Call) -> u32 {
    0
}

fn one(_c: &mut Call) -> u32 {
    1
}

fn minus_one(_c: &mut Call) -> u32 {
    u32::MAX
}

fn no_joystick(_c: &mut Call) -> u32 {
    167
}

/// MMSYSERR_NOTSUPPORTED
fn not_supported(_c: &mut Call) -> u32 {
    8
}

fn dc(c: &Call) -> u32 {
    c.w(0) as u32
}

fn pair((x, y): (i32, i32)) -> u32 {
    pack(x as u16, y as u16)
}

// ---- memory ---------------------------------------------------------------------------------

fn change_selector(c: &Call, base: Option<u32>, limit: Option<u32>) -> bool {
    let sel = c.w(0);
    ldt::lookup(sel).is_some_and(|s| ldt::update(sel, base.unwrap_or(s.base), limit.unwrap_or(s.limit)).is_ok())
}

fn set_selector_base(c: &mut Call) -> u32 {
    if change_selector(c, Some(c.l(1)), None) { c.w(0) as u32 } else { 0 }
}

fn set_selector_limit(c: &mut Call) -> u32 {
    change_selector(c, None, Some(c.l(1)));
    0
}

/// SelectorAccessRights(selector, 1 to change them, rights): bytes 5 and 6 of the descriptor.
fn selector_access_rights(c: &mut Call) -> u32 {
    let (sel, new) = (c.w(0), c.w(2));
    if c.w(1) == 0 {
        return ldt::descriptor(sel).map_or(0, |d| u16::from_le_bytes([d[5], d[6] & 0xF0]) as u32);
    }
    if let Some(s) = ldt::lookup(sel) {
        let [access, more] = new.to_le_bytes();
        let _ = ldt::redefine(sel, s.base, s.limit, ldt::kind_of(access, more));
    }
    0
}

/// MouseGetIntVect: the interrupt of the mouse of the PS/2.
fn mouse_interrupt(_c: &mut Call) -> u32 {
    0x74
}

/// MemManInfo: size of the structure, eight amounts in pages or bytes, the pages on the disk and the size of a page.
fn mem_man_info(c: &mut Call) -> u32 {
    const PAGE: u32 = 4096;
    const FREE: u32 = 16 * 1024 * 1024;
    let p = c.ptr(0);
    if p == 0 {
        return 0;
    }
    let pages = FREE / PAGE;
    let all = [FREE, pages, pages, pages * 2, pages, pages, pages * 2, pages, 0];
    unsafe {
        (1..).zip(all).for_each(|(i, v)| wr32(p + i * 4, v));
        wr16(p + 40, PAGE as u16);
    }
    1
}

// ---- windows --------------------------------------------------------------------------------

/// GetClipCursor: the pointer goes anywhere on the screen.
fn get_clip_cursor(c: &mut Call) -> u32 {
    if c.ptr(0) != 0 {
        unsafe { put_rect16(c.ptr(0), [0, 0, user32::GetSystemMetrics(0), user32::GetSystemMetrics(1)]) };
    }
    0
}

/// GetQueueStatus(kinds): the kinds of messages waiting, in both words.
fn get_queue_status(c: &mut Call) -> u32 {
    const INPUT: u16 = 7;
    const OTHERS: u16 = 0x78;
    let input = if user32::input_waiting() { INPUT } else { 0 };
    let found = c.w(0) & (input | if user32::message_waiting() { OTHERS } else { 0 });
    pack(found, found)
}

fn is_menu(c: &mut Call) -> u32 {
    menu::exists(dc(c)) as u32
}

/// CopyCursor(program, cursor): cursors are never destroyed.
fn copy_cursor(c: &mut Call) -> u32 {
    c.w(1) as u32
}

fn get_caret_blink_time(_c: &mut Call) -> u32 {
    500
}

// ---- keyboard -------------------------------------------------------------------------------

/// The character of a key with these others down.
fn character(vk: u16, shift: bool, control: bool, capitals: bool) -> Option<u8> {
    let letter = (0x41..=0x5A).contains(&vk);
    let shift = shift != (capitals && letter);
    let wanted = match (control, letter) {
        (true, true) => vk | 0x200,
        _ if matches!(vk, 0x08 | 0x09 | 0x0D | 0x1B | 0x20) => vk,
        _ => vk | (shift as u16) << 8,
    };
    (0..=126).find(|ch| key_of(*ch) == wanted)
}

/// ToAscii(key, scan code, state of the keys, characters, menu)
fn to_ascii(c: &mut Call) -> u32 {
    let (keys, to) = (c.ptr(2), c.ptr(3));
    if keys == 0 || to == 0 {
        return 0;
    }
    let key = |vk: u32| unsafe { *((keys + vk) as usize as *const u8) };
    let found = character(c.w(0), key(0x10) & 0x80 != 0, key(0x11) & 0x80 != 0, key(0x14) & 1 != 0);
    let Some(ch) = found else { return 0 };
    unsafe { wr32(to, ch as u32) };
    1
}

/// OemKeyScan(character): its scan code and the other keys it needs.
fn oem_key_scan(c: &mut Call) -> u32 {
    match key_of(c.w(0) as u8) {
        0xFFFF => u32::MAX,
        key => pack(user32::default_scan(key as u32 & 0xFF).0 as u16, key >> 8),
    }
}

/// GetKeyboardType: an enhanced one (4), with 12 function keys.
fn get_keyboard_type(c: &mut Call) -> u32 {
    match c.w(0) {
        0 => 4,
        2 => 12,
        _ => 0,
    }
}

/// The name of a key, by its scan code and whether it is one of those that only the enhanced keyboard has.
fn key_name(scan: u32, extended: bool) -> String {
    let named = match (scan, extended) {
        (0x01, _) => "Esc",
        (0x0E, _) => "Backspace",
        (0x0F, _) => "Tab",
        (0x1C, false) => "Enter",
        (0x1C, true) => "Num Enter",
        (0x1D, false) => "Ctrl",
        (0x1D, true) => "Right Ctrl",
        (0x2A, _) => "Shift",
        (0x36, _) => "Right Shift",
        (0x37, false) => "Num *",
        (0x37, true) => "Prnt Scrn",
        (0x38, false) => "Alt",
        (0x38, true) => "Right Alt",
        (0x39, _) => "Space",
        (0x3A, _) => "Caps Lock",
        (0x45, true) => "Num Lock",
        (0x45, false) => "Pause",
        (0x46, _) => "Scroll Lock",
        (0x47, true) => "Home",
        (0x48, true) => "Up",
        (0x49, true) => "Page Up",
        (0x4B, true) => "Left",
        (0x4D, true) => "Right",
        (0x4F, true) => "End",
        (0x50, true) => "Down",
        (0x51, true) => "Page Down",
        (0x52, true) => "Insert",
        (0x53, true) => "Delete",
        (0x4A, _) => "Num -",
        (0x4E, _) => "Num +",
        (0x53, false) => "Num Del",
        (0x57, _) => "F11",
        (0x58, _) => "F12",
        _ => "",
    };
    const PAD: &[u8] = b"789-456+1230";
    match scan {
        _ if !named.is_empty() => named.into(),
        0x3B..=0x44 => format!("F{}", scan - 0x3A),
        0x47..=0x52 => format!("Num {}", PAD[scan as usize - 0x47] as char),
        _ => {
            let key = (1..256).find(|vk| user32::default_scan(*vk).0 == scan);
            let ch = key.and_then(|vk| character(vk as u16, false, false, true));
            ch.map_or(String::new(), |ch| (ch as char).to_string())
        }
    }
}

/// GetKeyNameText(second parameter of the message of the key, buffer, size)
fn get_key_name_text(c: &mut Call) -> u32 {
    let name = key_name(c.l(0) >> 16 & 0xFF, c.l(0) >> 24 & 1 != 0);
    put_text(c.ptr(1), c.w(2) as usize, name.as_bytes())
}

// ---- drawing --------------------------------------------------------------------------------

fn chord(c: &mut Call) -> u32 {
    gdi32::oval(dc(c), sides(c, dc(c), 1), Oval::Chord(point(c, dc(c), 5), point(c, dc(c), 7)))
}

/// The polygons of argument 1, whose numbers of points are in argument 2.
fn polygons(c: &Call, hdc: u32, (all, counts, n): (u32, u32, u16)) -> Vec<Vec<(i32, i32)>> {
    if c.ptr(0) == 0 && hdc == 0 || all == 0 || counts == 0 {
        return Vec::new();
    }
    let mut at = all;
    let each = |i: u32| {
        let n = unsafe { rdu16(counts + i * 2) } as u32;
        let polygon = unsafe { points(hdc, at, n as usize) };
        at += n * 4;
        polygon
    };
    (0..n as u32).map(each).collect()
}

fn poly_polygon(c: &mut Call) -> u32 {
    let all = polygons(c, dc(c), (c.ptr(1), c.ptr(2), c.w(3)));
    for polygon in all {
        gdi32::polygon(dc(c), &polygon);
    }
    1
}

/// CreatePolyPolygonRgn(points, numbers of points, how many, mode): what is in two of them is out.
fn create_poly_polygon_rgn(c: &mut Call) -> u32 {
    const XOR: u32 = 3;
    let all = polygons(c, 0, (c.ptr(0), c.ptr(1), c.w(2)));
    let region = all.iter().fold(Region::new(), |r, p| gdi32::combine(&r, &gdi32::polygon_region(p), XOR));
    gdi32::new_region(region)
}

fn equal_rgn(c: &mut Call) -> u32 {
    const XOR: u32 = 3;
    let (a, b) = (gdi32::region_of(dc(c)), gdi32::region_of(c.w(1) as u32));
    a.zip(b).is_some_and(|(a, b)| gdi32::combine(&a, &b, XOR).is_empty()) as u32
}

fn offset_clip_rgn(c: &mut Call) -> u32 {
    let (dx, dy) = gdi32::map_of(dc(c)).size_to_device((c.s(1) as i32, c.s(2) as i32));
    let moved = gdi32::new_region(gdi32::shifted(&gdi32::clip_region(dc(c)), dx, dy));
    let kind = gdi32::select_clip(dc(c), moved);
    gdi32::DeleteObject(moved);
    kind
}

/// FastWindowFrame(dc, rectangle, width and height of the lines, raster operation)
fn fast_window_frame(c: &mut Call) -> u32 {
    let p = c.ptr(1);
    if p == 0 {
        return 0;
    }
    let [l, t, r, b] = gdi32::rect_to_device(dc(c), unsafe { super::user::rect16(p) });
    let (w, h) = (c.s(2) as i32, c.s(3) as i32);
    for (x, y, w, h) in
        [(l, t, r - l, h), (l, b - h, r - l, h), (l, t + h, w, b - t - 2 * h), (r - w, t + h, w, b - t - 2 * h)]
    {
        gdi32::BitBlt(dc(c), x, y, w, h, 0, 0, 0, c.l(4));
    }
    1
}

fn reset_dc(c: &mut Call) -> u32 {
    dc(c)
}

fn resize_palette(c: &mut Call) -> u32 {
    palette::resize(dc(c), c.w(1) as usize) as u32
}

/// WinGCreateHalftonePalette: the colors of the system and, in the middle, a cube of 6 x 6 x 6 and grays.
fn wing_create_halftone_palette(_c: &mut Call) -> u32 {
    palette::create(palette::halftone())
}

/// WinGCreateHalftoneBrush(dc, color, dither): the color itself, without dots of two colors.
fn wing_create_halftone_brush(c: &mut Call) -> u32 {
    gdi32::CreateSolidBrush(c.l(1))
}

// ---- pairs of numbers in structures ---------------------------------------------------------

/// Gives a pair to the pointer in argument `k`.
fn give(c: &Call, k: usize, (x, y): (i32, i32)) -> u32 {
    if c.ptr(k) != 0 {
        unsafe { wr32(c.ptr(k), pair((x, y))) };
    }
    1
}

fn get_bitmap_dimension_ex(c: &mut Call) -> u32 {
    give(c, 1, gdi32::get_bitmap_dim(dc(c)))
}

fn set_bitmap_dimension_ex(c: &mut Call) -> u32 {
    give(c, 3, gdi32::set_bitmap_dim(dc(c), c.s(1) as i32, c.s(2) as i32))
}

fn offset_org(c: &Call, window: bool) -> u32 {
    give(c, 3, gdi32::set_org(dc(c), window, (c.s(1) as i32, c.s(2) as i32), true))
}

fn offset_window_org_ex(c: &mut Call) -> u32 {
    offset_org(c, true)
}

fn offset_viewport_org_ex(c: &mut Call) -> u32 {
    offset_org(c, false)
}

fn scale_window_ext_ex(c: &mut Call) -> u32 {
    give(c, 5, super::region::scale_ext(c, true))
}

fn scale_viewport_ext_ex(c: &mut Call) -> u32 {
    give(c, 5, super::region::scale_ext(c, false))
}

/// ExtractIcon(program, file, number): the icons of other files are not read.
fn extract_icon(c: &mut Call) -> u32 {
    super::journal::warn(&format!("icon {} of {} not read", c.w(2), path_arg(c, 1)));
    0
}

/// SubtractRect(result, one, other): `one` without `other`, when what remains is still a rectangle.
fn subtract_rect(c: &mut Call) -> u32 {
    let read = |p: u32| [0, 2, 4, 6].map(|o| unsafe { rdu16(p + o) } as i16 as i32);
    let (mut r, o) = (read(c.ptr(1)), read(c.ptr(2)));
    let (left, top, right, bottom) = (r[0].max(o[0]), r[1].max(o[1]), r[2].min(o[2]), r[3].min(o[3]));
    if left < right && top < bottom {
        if top <= r[1] && bottom >= r[3] {
            match (left <= r[0], right >= r[2]) {
                (true, true) => r = [0; 4],
                (true, false) => r[0] = right,
                (false, true) => r[2] = left,
                _ => {}
            }
        } else if left <= r[0] && right >= r[2] {
            match (top <= r[1], bottom >= r[3]) {
                (true, false) => r[1] = bottom,
                (false, true) => r[3] = top,
                _ => {}
            }
        }
    }
    unsafe { put_rect16(c.ptr(0), r) };
    (r[0] < r[2] && r[1] < r[3]) as u32
}

/// DirectResAlloc(instance, kind, size): a block for a resource that the program makes by itself.
fn direct_res_alloc(c: &mut Call) -> u32 {
    super::kernel::global_alloc(c.w(2) as u32).unwrap_or(0) as u32
}

/// Window whose drawing the program stopped. It is still drawn here: only the flicker that this avoided may be seen.
static STOPPED: AtomicU32 = AtomicU32::new(0);

/// LockWindowUpdate(window): one at a time, and none to let it draw again.
fn lock_window_update(c: &mut Call) -> u32 {
    let wanted = c.w(0) as u32;
    if wanted == 0 {
        STOPPED.store(0, Ordering::Relaxed);
        return 1;
    }
    STOPPED.compare_exchange(0, wanted, Ordering::Relaxed, Ordering::Relaxed).is_ok() as u32
}

/// Settings that the program gave to each printer port.
static ENVIRONMENTS: Mutex<BTreeMap<String, Vec<u8>>> = Mutex::new(BTreeMap::new());

/// GetEnvironment(port, result, size): how many bytes; without a result, how many there are.
fn get_environment(c: &mut Call) -> u32 {
    let all = ENVIRONMENTS.lock().unwrap();
    let Some(settings) = all.get(&path_arg(c, 0).to_uppercase()) else { return 0 };
    if c.ptr(1) == 0 {
        return settings.len() as u32;
    }
    let n = settings.len().min(c.w(2) as usize);
    // SAFETY: the program gives that many bytes.
    unsafe { std::ptr::copy_nonoverlapping(settings.as_ptr(), c.ptr(1) as usize as *mut u8, n) };
    n as u32
}

/// SetEnvironment(port, settings, size): without a size, there are none any more.
fn set_environment(c: &mut Call) -> u32 {
    let (port, from, size) = (path_arg(c, 0).to_uppercase(), c.ptr(1), c.w(2));
    let mut all = ENVIRONMENTS.lock().unwrap();
    if size == 0 || from == 0 {
        all.remove(&port);
        return u32::MAX;
    }
    // SAFETY: the program gives that many bytes.
    let settings = unsafe { std::slice::from_raw_parts(from as usize as *const u8, size as usize) }.to_vec();
    all.insert(port, settings);
    size as u32
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "KERNEL", name: "DIRECTRESALLOC", sig: "www", f: direct_res_alloc },
    Impl { module: "USER", name: "LOCKWINDOWUPDATE", sig: "w", f: lock_window_update },
    Impl { module: "GDI", name: "GETENVIRONMENT", sig: "ppw", f: get_environment },
    Impl { module: "GDI", name: "SETENVIRONMENT", sig: "ppw", f: set_environment },
    Impl { module: "GDI", name: "QUERYABORT", sig: "ww", f: one }, // go on printing
    Impl { module: "SHELL", name: "ORD13", sig: "wp", f: zero },   // DragQueryPoint: nothing is ever dropped
    Impl { module: "KERNEL", name: "SELECTORACCESSRIGHTS", sig: "www", f: selector_access_rights },
    Impl { module: "KERNEL", name: "GETWINDEBUGINFO", sig: "pw", f: zero }, // only the debugging Windows has it
    Impl { module: "KERNEL", name: "SETWINDEBUGINFO", sig: "p", f: zero },
    Impl { module: "KERNEL", name: "LOCALNOTIFY", sig: "l", f: zero },
    Impl { module: "MOUSE", name: "MOUSEGETINTVECT", sig: "", f: mouse_interrupt },
    Impl { module: "TOOLHELP", name: "ORD51", sig: "pw", f: zero }, // GlobalFirst: no list of blocks
    Impl { module: "TOOLHELP", name: "ORD52", sig: "pw", f: zero },
    Impl { module: "TOOLHELP", name: "ORD53", sig: "p", f: zero },
    Impl { module: "USER", name: "WNETADDCONNECTION", sig: "ppp", f: one }, // no network
    Impl { module: "GDI", name: "CREATESCALABLEFONTRESOURCE", sig: "wppp", f: one }, // its fonts are replaced by others
    Impl { module: "GDI", name: "GETOUTLINETEXTMETRICS", sig: "wwp", f: zero },
    Impl { module: "MMSYSTEM", name: "JOYSETTHRESHOLD", sig: "ww", f: no_joystick },
    Impl { module: "MMSYSTEM", name: "WAVEOUTGETID", sig: "wp", f: not_supported },
    Impl { module: "MMSYSTEM", name: "WAVEOUTGETPITCH", sig: "wp", f: not_supported },
    Impl { module: "MMSYSTEM", name: "WAVEOUTSETPITCH", sig: "wl", f: not_supported },
    Impl { module: "MMSYSTEM", name: "WAVEOUTGETPLAYBACKRATE", sig: "wp", f: not_supported },
    Impl { module: "MMSYSTEM", name: "WAVEOUTSETPLAYBACKRATE", sig: "wl", f: not_supported },
    Impl { module: "USER", name: "SUBTRACTRECT", sig: "ppp", f: subtract_rect },
    Impl { module: "USER", name: "ENABLEHARDWAREINPUT", sig: "w", f: one },
    Impl { module: "KERNEL", name: "SETSELECTORBASE", sig: "wl", f: set_selector_base },
    Impl { module: "KERNEL", name: "SETSELECTORLIMIT", sig: "wl", f: set_selector_limit },
    Impl { module: "KERNEL", name: "LOCKCURRENTTASK", sig: "w", f: zero },
    Impl { module: "KERNEL", name: "DIRECTEDYIELD", sig: "w", f: zero },
    Impl { module: "KERNEL", name: "_DEBUGOUTPUT", sig: "", f: zero }, // the caller takes its arguments back
    Impl { module: "TOOLHELP", name: "ORD59", sig: "p", f: zero },     // ModuleFirst: the lists are empty
    Impl { module: "TOOLHELP", name: "ORD60", sig: "p", f: zero },
    Impl { module: "TOOLHELP", name: "ORD72", sig: "p", f: mem_man_info },
    // the text cursor is not drawn
    Impl { module: "USER", name: "CREATECARET", sig: "wwww", f: one },
    Impl { module: "USER", name: "SETCARETBLINKTIME", sig: "w", f: zero },
    Impl { module: "USER", name: "GETCARETBLINKTIME", sig: "", f: get_caret_blink_time },
    Impl { module: "USER", name: "SETDOUBLECLICKTIME", sig: "w", f: zero },
    // no other program sends messages nor uses the clipboard
    Impl { module: "USER", name: "INSENDMESSAGE", sig: "", f: zero },
    Impl { module: "USER", name: "REPLYMESSAGE", sig: "l", f: zero },
    Impl { module: "USER", name: "SETCLIPBOARDVIEWER", sig: "w", f: zero },
    Impl { module: "USER", name: "GETCLIPBOARDVIEWER", sig: "", f: zero },
    Impl { module: "USER", name: "CHANGECLIPBOARDCHAIN", sig: "ww", f: zero },
    Impl { module: "USER", name: "GETCLIPBOARDOWNER", sig: "", f: zero },
    Impl { module: "USER", name: "GETOPENCLIPBOARDWINDOW", sig: "", f: zero },
    Impl { module: "USER", name: "COUNTCLIPBOARDFORMATS", sig: "", f: zero },
    Impl { module: "USER", name: "GETCLIPBOARDFORMATNAME", sig: "wpw", f: zero },
    Impl { module: "USER", name: "EXITWINDOWSEXEC", sig: "pp", f: super::more::exit_windows },
    Impl { module: "USER", name: "GETCLIPCURSOR", sig: "p", f: get_clip_cursor },
    Impl { module: "USER", name: "GETQUEUESTATUS", sig: "w", f: get_queue_status },
    Impl { module: "USER", name: "ISMENU", sig: "w", f: is_menu },
    Impl { module: "USER", name: "HILITEMENUITEM", sig: "wwww", f: one },
    Impl { module: "USER", name: "COPYCURSOR", sig: "ww", f: copy_cursor },
    // there are no serial ports
    Impl { module: "USER", name: "TRANSMITCOMMCHAR", sig: "ww", f: minus_one },
    Impl { module: "USER", name: "SETCOMMBREAK", sig: "w", f: minus_one },
    Impl { module: "USER", name: "CLEARCOMMBREAK", sig: "w", f: minus_one },
    Impl { module: "USER", name: "SETCOMMEVENTMASK", sig: "ww", f: zero },
    Impl { module: "USER", name: "ENABLECOMMNOTIFICATION", sig: "wwww", f: zero },
    Impl { module: "KEYBOARD", name: "ORD4", sig: "wwppw", f: to_ascii },
    Impl { module: "KEYBOARD", name: "ORD128", sig: "w", f: oem_key_scan },
    Impl { module: "KEYBOARD", name: "ORD130", sig: "w", f: get_keyboard_type },
    Impl { module: "KEYBOARD", name: "ORD133", sig: "lpw", f: get_key_name_text },
    Impl { module: "GDI", name: "CHORD", sig: "wwwwwwwww", f: chord },
    Impl { module: "GDI", name: "POLYPOLYGON", sig: "wppw", f: poly_polygon },
    Impl { module: "GDI", name: "CREATEPOLYPOLYGONRGN", sig: "ppww", f: create_poly_polygon_rgn },
    Impl { module: "GDI", name: "EQUALRGN", sig: "ww", f: equal_rgn },
    Impl { module: "GDI", name: "OFFSETCLIPRGN", sig: "www", f: offset_clip_rgn },
    Impl { module: "GDI", name: "FASTWINDOWFRAME", sig: "wpwwl", f: fast_window_frame },
    Impl { module: "GDI", name: "RESETDC", sig: "wp", f: reset_dc },
    Impl { module: "GDI", name: "RESIZEPALETTE", sig: "ww", f: resize_palette },
    Impl { module: "GDI", name: "GETBITMAPDIMENSIONEX", sig: "wp", f: get_bitmap_dimension_ex },
    Impl { module: "GDI", name: "SETBITMAPDIMENSIONEX", sig: "wwwp", f: set_bitmap_dimension_ex },
    Impl { module: "GDI", name: "OFFSETWINDOWORGEX", sig: "wwwp", f: offset_window_org_ex },
    Impl { module: "GDI", name: "OFFSETVIEWPORTORGEX", sig: "wwwp", f: offset_viewport_org_ex },
    Impl { module: "GDI", name: "SCALEWINDOWEXTEX", sig: "wwwwwp", f: scale_window_ext_ex },
    Impl { module: "GDI", name: "SCALEVIEWPORTEXTEX", sig: "wwwwwp", f: scale_viewport_ext_ex },
    Impl { module: "GDI", name: "SETTEXTCHARACTEREXTRA", sig: "ww", f: zero }, // the text keeps its own spaces
    Impl { module: "GDI", name: "GETKERNINGPAIRS", sig: "wwp", f: zero },
    Impl { module: "GDI", name: "GETGLYPHOUTLINE", sig: "wwwplpp", f: minus_one },
    Impl { module: "GDI", name: "ABORTDOC", sig: "w", f: minus_one }, // there is no printer
    Impl { module: "GDI", name: "DELETEJOB", sig: "ww", f: minus_one },
    Impl { module: "WING", name: "WINGCREATEHALFTONEPALETTE", sig: "", f: wing_create_halftone_palette },
    Impl { module: "WING", name: "WINGCREATEHALFTONEBRUSH", sig: "wlw", f: wing_create_halftone_brush },
    Impl { module: "SHELL", name: "ORD34", sig: "wpw", f: extract_icon },
    Impl { module: "COMMDLG", name: "ORD11", sig: "p", f: zero }, // FindText: as if the user gave up
    Impl { module: "COMMDLG", name: "ORD12", sig: "p", f: zero }, // ReplaceText
    Impl { module: "SOUND", name: "ORD6", sig: "www", f: zero },  // SetVoiceEnvelope
    Impl { module: "SOUND", name: "ORD7", sig: "ww", f: zero },   // SetSoundNoise
    Impl { module: "MMSYSTEM", name: "JOYSETCALIBRATION", sig: "wpppppp", f: zero },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_give_their_characters() {
        let plain = |vk| character(vk, false, false, false);
        assert_eq!(
            (plain(0x41), plain(0x31), plain(0x20), plain(0x0D)),
            (Some(b'a'), Some(b'1'), Some(b' '), Some(13))
        );
        assert_eq!(character(0x41, true, false, false), Some(b'A'));
        assert_eq!(character(0x41, true, false, true), Some(b'a'));
        assert_eq!(character(0x31, true, false, false), Some(b'!'));
        assert_eq!(character(0x43, false, true, false), Some(3));
        assert_eq!(plain(0x70), None);
    }

    #[test]
    fn keys_have_names() {
        let names = [(0x1E, false), (0x4B, true), (0x4B, false), (0x3B, false), (0x39, false), (0x02, false)];
        assert_eq!(names.map(|(s, e)| key_name(s, e)), ["A", "Left", "Num 4", "F1", "Space", "1"]);
    }
}
