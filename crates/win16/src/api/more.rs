//! Smaller functions of several modules: checks of pointers, TOOLHELP, sizes given in
//! structures, and waves and music that only answer questions.

use crate::api::{Call, Impl, one, same, zero};
use crate::cpu::ldt;
use crate::gdi::create_bitmap_of;
use crate::gdi::gdi_ext::pair;
use crate::gdi::region::sized_region;
use crate::gui::gdi as gdi32;
use crate::gui::text::to_ansi;
use crate::gui::user as user32;
use crate::host::files;
use crate::kernel::atoms;
use crate::kernel::{global_info, local_blocks, put_text, text_at};
use crate::program::modules;
use crate::user::load_menu_indirect;
use crate::user::{put_rect16, rd32, rdu16, rect16, wr16, wr32};

/// The word -1: an error of functions that give a number of 16 bits.
fn minus_one_word(_c: &mut Call) -> u32 {
    0xFFFF
}

// ---- pointers and selectors -----------------------------------------------------------------

/// Whether `size` bytes from a far pointer are not all inside its segment.
fn is_bad(far: u32, size: u32) -> bool {
    let (sel, off) = ((far >> 16) as u16, far & 0xFFFF);
    ldt::lookup(sel).is_none_or(|s| size != 0 && off.saturating_add(size - 1) > s.limit)
}

/// IsBadReadPtr, IsBadWritePtr (pointer, size)
fn is_bad_ptr(c: &mut Call) -> u32 {
    is_bad(c.l(0), c.w(1) as u32) as u32
}

fn is_bad_huge_ptr(c: &mut Call) -> u32 {
    is_bad(c.l(0), c.l(1)) as u32
}

fn is_bad_string_ptr(c: &mut Call) -> u32 {
    is_bad(c.l(0), 1) as u32
}

fn get_selector_limit(c: &mut Call) -> u32 {
    ldt::lookup(c.w(0)).map_or(0, |s| s.limit)
}

fn global_find_atom(c: &mut Call) -> u32 {
    if c.l(0) >> 16 == 0 { c.l(0) } else { atoms::find(&text_at(c.ptr(0))) as u32 }
}

// ---- TOOLHELP -------------------------------------------------------------------------------

/// SystemHeapInfo: size, free percentages of USER and GDI, and their heaps.
fn system_heap_info(c: &mut Call) -> u32 {
    if c.ptr(0) == 0 {
        return 0;
    }
    unsafe {
        wr16(c.ptr(0) + 4, 80);
        wr16(c.ptr(0) + 6, 80);
    }
    1
}

/// TimerCount: size, milliseconds since the start and of this virtual machine.
fn timer_count(c: &mut Call) -> u32 {
    if c.ptr(0) == 0 {
        return 0;
    }
    let now = user32::read_clock();
    unsafe {
        wr32(c.ptr(0) + 4, now);
        wr32(c.ptr(0) + 8, now);
    }
    1
}

/// ExitWindows and ExitWindowsExec: installers ask for Windows to start again when they finish. Here it ends with them.
pub(crate) fn exit_windows(_c: &mut Call) -> u32 {
    crate::host::exit(0)
}

/// How much of `count` bytes from `at` fits in a segment, and the address of the first one.
fn reach(s: ldt::Seg, at: u32, count: u32) -> Option<(u32, usize)> {
    let left = s.size().checked_sub(at).filter(|n| *n > 0)?;
    Some((s.base.wrapping_add(at), left.min(count) as usize))
}

/// MemoryRead(selector, where in it, buffer, count): any segment, up to its end. The answer is how much was read.
fn memory_read(c: &mut Call) -> u32 {
    copy_memory(c, false)
}

/// MemoryWrite, the same in the other direction: also in segments of code.
fn memory_write(c: &mut Call) -> u32 {
    copy_memory(c, true)
}

fn copy_memory(c: &Call, write: bool) -> u32 {
    let buffer = c.ptr(2);
    let there = ldt::lookup(c.w(0)).and_then(|s| reach(s, c.l(1), c.l(3)));
    let Some((at, n)) = there.filter(|_| buffer != 0) else { return 0 };
    let (from, to) = if write { (buffer, at) } else { (at, buffer) };
    // SAFETY: inside the segment, and the program says how much its buffer holds.
    unsafe { std::ptr::copy(from as usize as *const u8, to as usize as *mut u8, n) };
    n as u32
}

/// LocalInfo(LOCALINFO, segment): how many blocks its heap has.
fn local_info(c: &mut Call) -> u32 {
    let (p, blocks) = (c.ptr(0), local_blocks(c.w(1)));
    let Some(n) = blocks.filter(|_| p != 0) else { return 0 };
    // SAFETY: the program gives a LOCALINFO, whose first number is its size.
    unsafe { wr16(p + 4, n as u16) };
    1
}

/// ModuleFindName(MODULEENTRY, name): at 4 its name, at 14 its handle, at 16 how many use it, at 18 the file and at 274
/// the next one.
fn module_find_name(c: &mut Call) -> u32 {
    const NAME: usize = 10;
    const PATH: usize = 256;
    let (p, name) = (c.ptr(0), text_at(c.ptr(1)));
    let handle = modules::module_handle(&name);
    if p == 0 || handle == 0 {
        return 0;
    }
    let own = modules::with(handle, |m| (m.name.clone(), m.path.clone()));
    let (name, path) = own.unwrap_or_else(|| {
        let name = name.to_uppercase();
        let path = format!("{}\\{name}.DLL", files::system_folder().trim_end_matches('\\'));
        (name, path)
    });
    put_text(p + 4, NAME, &to_ansi(&name));
    put_text(p + 18, PATH, &to_ansi(&path));
    // SAFETY: the program gives a MODULEENTRY, of 276 bytes.
    unsafe { [(14, handle), (16, 1), (274, 0)].iter().for_each(|&(at, v)| wr16(p + at, v)) };
    handle as u32
}

fn terminate_app(_c: &mut Call) -> u32 {
    crate::host::exit(1)
}

// ---- windows --------------------------------------------------------------------------------

/// WINDOWPLACEMENT: size, flags, how it is shown, two points and the rectangle when it is not maximized.
fn get_window_placement(c: &mut Call) -> u32 {
    let (hwnd, p) = (c.w(0) as u32, c.ptr(1));
    if p == 0 || !user32::is_window(hwnd) {
        return 0;
    }
    let shown = match (user32::is_minimized(hwnd), user32::is_maximized(hwnd)) {
        (true, _) => 2,
        (_, true) => 3,
        _ => 1,
    };
    let mut rect = [0i32; 4];
    unsafe {
        user32::GetWindowRect(hwnd, rect.as_mut_ptr());
        wr16(p, 22);
        wr16(p + 2, 0);
        wr16(p + 4, shown);
        (0..4).for_each(|i| wr16(p + 6 + i * 2, 0xFFFF));
        put_rect16(p + 14, rect);
    }
    1
}

fn set_window_placement(c: &mut Call) -> u32 {
    let (hwnd, p) = (c.w(0) as u32, c.ptr(1));
    if p == 0 || !user32::is_window(hwnd) {
        return 0;
    }
    let ([l, t, r, b], shown) = unsafe { (rect16(p + 14), rdu16(p + 4) as u32) };
    if r > l && b > t {
        user32::MoveWindow(hwnd, l, t, r - l, b - t, 1);
    }
    user32::ShowWindow(hwnd, shown);
    1
}

/// MapDialogRect(dialog, rectangle): from units of dialog boxes to pixels.
fn map_dialog_rect(c: &mut Call) -> u32 {
    let ((x, y), p) = (user32::face_of(c.w(0) as u32).units(), c.ptr(1));
    if p != 0 {
        let [l, t, r, b] = unsafe { rect16(p) };
        unsafe { put_rect16(p, [l * x / 4, t * y / 8, r * x / 4, b * y / 8]) };
    }
    0
}

fn set_parent(c: &mut Call) -> u32 {
    user32::set_parent(c.w(0) as u32, c.w(1) as u32)
}

fn is_char_upper(c: &mut Call) -> u32 {
    (c.w(0) as u8 as char).is_uppercase() as u32
}

fn is_char_lower(c: &mut Call) -> u32 {
    (c.w(0) as u8 as char).is_lowercase() as u32
}

// ---- GDI ------------------------------------------------------------------------------------

/// CreateBitmapIndirect(BITMAP): type, width, height, bytes of a line, planes, bits of a pixel and the picture.
fn create_bitmap_indirect(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    if p == 0 {
        return 0;
    }
    let (w, h, depth, bits) = unsafe { (rdu16(p + 2), rdu16(p + 4), rdu16(p + 8), rd32(p + 10)) };
    create_bitmap_of(w as i16, h as i16, depth & 0xFF, depth >> 8, crate::api::far_to_linear(bits))
}

/// CreateDIBPatternBrush(block with a whole DIB, usage)
fn create_dib_pattern_brush(c: &mut Call) -> u32 {
    global_info(c.w(0)).map_or(0, |(base, _)| unsafe { gdi32::dib_brush(base) })
}

/// A function that answers with a pair of numbers (x, y), given to argument `k` as a POINT or SIZE.
fn give_pair(c: &Call, k: usize, pair: u32) -> u32 {
    if c.ptr(k) != 0 {
        unsafe { wr32(c.ptr(k), pair) };
    }
    1
}

fn move_to_ex(c: &mut Call) -> u32 {
    let old = crate::gdi::move_to(c);
    give_pair(c, 3, old)
}

fn get_current_position_ex(c: &mut Call) -> u32 {
    let now = crate::gdi::get_current_position(c);
    give_pair(c, 1, now)
}

fn set_window_ext_ex(c: &mut Call) -> u32 {
    let old = gdi32::set_ext(c.w(0) as u32, true, (c.s(1) as i32, c.s(2) as i32));
    give_pair(c, 3, pair(old))
}

fn set_viewport_ext_ex(c: &mut Call) -> u32 {
    let old = gdi32::set_ext(c.w(0) as u32, false, (c.s(1) as i32, c.s(2) as i32));
    give_pair(c, 3, pair(old))
}

fn set_viewport_org_ex(c: &mut Call) -> u32 {
    let old = gdi32::set_org(c.w(0) as u32, false, (c.s(1) as i32, c.s(2) as i32), false);
    give_pair(c, 3, pair(old))
}

fn set_window_org_ex(c: &mut Call) -> u32 {
    let old = gdi32::set_org(c.w(0) as u32, true, (c.s(1) as i32, c.s(2) as i32), false);
    give_pair(c, 3, pair(old))
}

fn get_viewport_org_ex(c: &mut Call) -> u32 {
    give_pair(c, 1, pair(gdi32::map_of(c.w(0) as u32).view_org))
}

fn get_window_org_ex(c: &mut Call) -> u32 {
    give_pair(c, 1, pair(gdi32::map_of(c.w(0) as u32).window_org))
}

fn get_viewport_ext_ex(c: &mut Call) -> u32 {
    give_pair(c, 1, pair(gdi32::map_of(c.w(0) as u32).view_ext))
}

fn get_window_ext_ex(c: &mut Call) -> u32 {
    give_pair(c, 1, pair(gdi32::map_of(c.w(0) as u32).window_ext))
}

fn get_rgn_box(c: &mut Call) -> u32 {
    let Some(region) = gdi32::region_of(c.w(0) as u32) else { return 0 };
    let bounds = region.iter().copied().reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
    if c.ptr(1) != 0 {
        unsafe { put_rect16(c.ptr(1), bounds.unwrap_or_default()) };
    }
    region.len().clamp(1, 3) as u32
}

/// CreateRoundRectRgn(left, top, right, bottom, width and height of the corners)
fn create_round_rect_rgn(c: &mut Call) -> u32 {
    let [l, t, r, b, w, h] = [0, 1, 2, 3, 4, 5].map(|i| c.s(i) as i32);
    sized_region([l, t, r, b], w, h)
}

// ---- multimedia -----------------------------------------------------------------------------

/// TIMECAPS: the shortest and the longest period, in milliseconds.
fn time_get_dev_caps(c: &mut Call) -> u32 {
    if c.ptr(0) != 0 {
        unsafe {
            wr16(c.ptr(0), 1);
            wr16(c.ptr(0) + 2, 0xFFFF);
        }
    }
    0
}

/// MMTIME: what the number is (1 = milliseconds) and the number.
fn time_get_system_time(c: &mut Call) -> u32 {
    if c.ptr(0) != 0 {
        unsafe {
            wr16(c.ptr(0), 1);
            wr32(c.ptr(0) + 2, user32::read_clock());
        }
    }
    0
}

fn get_version(_c: &mut Call) -> u32 {
    0x030A
}

fn no_device(_c: &mut Call) -> u32 {
    2
}

fn get_volume(c: &mut Call) -> u32 {
    if c.ptr(1) != 0 {
        unsafe { wr32(c.ptr(1), u32::MAX) };
    }
    0
}

fn get_error_text(c: &mut Call) -> u32 {
    put_text(c.ptr(1), c.w(2) as usize, b"This device is not available.");
    0
}

fn copy_icon(c: &mut Call) -> u32 {
    c.w(1) as u32 // icons are never destroyed
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "KERNEL", name: "ISBADREADPTR", sig: "lw", f: is_bad_ptr },
    Impl { module: "KERNEL", name: "ISBADWRITEPTR", sig: "lw", f: is_bad_ptr },
    Impl { module: "KERNEL", name: "ISBADHUGEREADPTR", sig: "ll", f: is_bad_huge_ptr },
    Impl { module: "KERNEL", name: "ISBADHUGEWRITEPTR", sig: "ll", f: is_bad_huge_ptr },
    Impl { module: "KERNEL", name: "ISBADSTRINGPTR", sig: "lw", f: is_bad_string_ptr },
    Impl { module: "KERNEL", name: "ISBADCODEPTR", sig: "l", f: is_bad_string_ptr },
    Impl { module: "KERNEL", name: "GETSELECTORLIMIT", sig: "w", f: get_selector_limit },
    Impl { module: "KERNEL", name: "ISTASK", sig: "w", f: crate::program::exec::is_task },
    Impl { module: "KERNEL", name: "GLOBALNOTIFY", sig: "l", f: zero },
    Impl { module: "USER", name: "GLOBALFINDATOM", sig: "p", f: global_find_atom },
    Impl { module: "KERNEL", name: "FINDATOM", sig: "p", f: global_find_atom },
    Impl { module: "TOOLHELP", name: "ORD50", sig: "w", f: same }, // GlobalHandleToSel
    Impl { module: "TOOLHELP", name: "ORD54", sig: "pw", f: zero }, // GlobalEntryHandle
    Impl { module: "TOOLHELP", name: "ORD62", sig: "pw", f: zero }, // ModuleFindHandle
    Impl { module: "TOOLHELP", name: "ORD71", sig: "p", f: system_heap_info },
    Impl { module: "TOOLHELP", name: "ORD73", sig: "wlw", f: one }, // NotifyRegister
    Impl { module: "TOOLHELP", name: "ORD74", sig: "w", f: one },
    Impl { module: "TOOLHELP", name: "ORD75", sig: "wl", f: one }, // InterruptRegister
    Impl { module: "TOOLHELP", name: "ORD76", sig: "w", f: one },
    Impl { module: "TOOLHELP", name: "ORD77", sig: "ww", f: terminate_app },
    Impl { module: "TOOLHELP", name: "ORD56", sig: "pw", f: local_info },
    Impl { module: "TOOLHELP", name: "ORD61", sig: "pp", f: module_find_name },
    Impl { module: "TOOLHELP", name: "ORD78", sig: "wlpl", f: memory_read },
    Impl { module: "TOOLHELP", name: "ORD79", sig: "wlpl", f: memory_write },
    Impl { module: "TOOLHELP", name: "ORD80", sig: "p", f: timer_count },
    Impl { module: "SHELL", name: "ORD9", sig: "ww", f: zero }, // DragAcceptFiles
    Impl { module: "USER", name: "DRAGOBJECT", sig: "wwwwww", f: zero },
    Impl { module: "USER", name: "SWITCHTOTHISWINDOW", sig: "ww", f: zero },
    Impl { module: "USER", name: "ENUMCLIPBOARDFORMATS", sig: "w", f: zero },
    Impl { module: "GDI", name: "GDISEEGDIDO", sig: "wwww", f: zero },
    Impl { module: "GDI", name: "SETTEXTJUSTIFICATION", sig: "www", f: one }, // the text keeps its own spaces
    Impl { module: "SHELL", name: "ORD22", sig: "wppw", f: zero },            // ShellAbout
    Impl { module: "USER", name: "GETWINDOWPLACEMENT", sig: "wp", f: get_window_placement },
    Impl { module: "USER", name: "SETWINDOWPLACEMENT", sig: "wp", f: set_window_placement },
    Impl { module: "USER", name: "MAPDIALOGRECT", sig: "wp", f: map_dialog_rect },
    Impl { module: "USER", name: "SETPARENT", sig: "ww", f: set_parent },
    Impl { module: "USER", name: "ISCHARUPPER", sig: "w", f: is_char_upper },
    Impl { module: "USER", name: "ISCHARLOWER", sig: "w", f: is_char_lower },
    Impl { module: "USER", name: "SHOWOWNEDPOPUPS", sig: "ww", f: zero },
    Impl { module: "USER", name: "ENABLESCROLLBAR", sig: "www", f: one },
    Impl { module: "USER", name: "CALLMSGFILTER", sig: "pw", f: zero },
    Impl { module: "USER", name: "COPYICON", sig: "ww", f: copy_icon },
    Impl { module: "USER", name: "LOADMENUINDIRECT", sig: "p", f: load_menu_indirect },
    // the text cursor is not drawn
    Impl { module: "USER", name: "HIDECARET", sig: "w", f: zero },
    Impl { module: "USER", name: "SHOWCARET", sig: "w", f: zero },
    Impl { module: "USER", name: "DESTROYCARET", sig: "", f: zero },
    Impl { module: "USER", name: "EXCLUDEUPDATERGN", sig: "ww", f: one },
    Impl { module: "USER", name: "BUILDCOMMDCB", sig: "pp", f: minus_one_word },
    Impl { module: "USER", name: "UNGETCOMMCHAR", sig: "ww", f: minus_one_word },
    Impl { module: "GDI", name: "CREATEBITMAPINDIRECT", sig: "p", f: create_bitmap_indirect },
    Impl { module: "GDI", name: "CREATEDIBPATTERNBRUSH", sig: "ww", f: create_dib_pattern_brush },
    Impl { module: "GDI", name: "MOVETOEX", sig: "wwwp", f: move_to_ex },
    Impl { module: "GDI", name: "GETCURRENTPOSITIONEX", sig: "wp", f: get_current_position_ex },
    Impl { module: "GDI", name: "SETWINDOWEXTEX", sig: "wwwp", f: set_window_ext_ex },
    Impl { module: "GDI", name: "SETVIEWPORTEXTEX", sig: "wwwp", f: set_viewport_ext_ex },
    Impl { module: "GDI", name: "SETWINDOWORGEX", sig: "wwwp", f: set_window_org_ex },
    Impl { module: "GDI", name: "SETVIEWPORTORGEX", sig: "wwwp", f: set_viewport_org_ex },
    Impl { module: "GDI", name: "GETWINDOWEXTEX", sig: "wp", f: get_window_ext_ex },
    Impl { module: "GDI", name: "GETVIEWPORTEXTEX", sig: "wp", f: get_viewport_ext_ex },
    Impl { module: "GDI", name: "GETWINDOWORGEX", sig: "wp", f: get_window_org_ex },
    Impl { module: "GDI", name: "GETVIEWPORTORGEX", sig: "wp", f: get_viewport_org_ex },
    Impl { module: "GDI", name: "GETRGNBOX", sig: "wp", f: get_rgn_box },
    Impl { module: "GDI", name: "CREATEROUNDRECTRGN", sig: "wwwwww", f: create_round_rect_rgn },
    Impl { module: "MMSYSTEM", name: "MMSYSTEMGETVERSION", sig: "", f: get_version },
    Impl { module: "GDI", name: "GETTEXTCHARACTEREXTRA", sig: "w", f: zero },
    Impl { module: "MMSYSTEM", name: "TIMEGETDEVCAPS", sig: "pw", f: time_get_dev_caps },
    Impl { module: "MMSYSTEM", name: "TIMEGETSYSTEMTIME", sig: "pw", f: time_get_system_time },
    Impl { module: "MMSYSTEM", name: "WAVEOUTGETVOLUME", sig: "wp", f: get_volume },
    Impl { module: "MMSYSTEM", name: "WAVEOUTPAUSE", sig: "w", f: zero },
    Impl { module: "MMSYSTEM", name: "WAVEOUTRESTART", sig: "w", f: zero },
    Impl { module: "MMSYSTEM", name: "WAVEOUTBREAKLOOP", sig: "w", f: zero },
    Impl { module: "MMSYSTEM", name: "WAVEINGETNUMDEVS", sig: "", f: zero },
    Impl { module: "MMSYSTEM", name: "WAVEINGETDEVCAPS", sig: "wpw", f: no_device },
    Impl { module: "MMSYSTEM", name: "WAVEINGETERRORTEXT", sig: "wpw", f: get_error_text },
    Impl { module: "MMSYSTEM", name: "WAVEINOPEN", sig: "pwplll", f: no_device },
    Impl { module: "MMSYSTEM", name: "WAVEINCLOSE", sig: "w", f: no_device },
    Impl { module: "MMSYSTEM", name: "WAVEINSTART", sig: "w", f: no_device },
    Impl { module: "MMSYSTEM", name: "WAVEINSTOP", sig: "w", f: no_device },
    Impl { module: "MMSYSTEM", name: "WAVEINRESET", sig: "w", f: no_device },
    Impl { module: "MMSYSTEM", name: "WAVEINPREPAREHEADER", sig: "wpw", f: no_device },
    Impl { module: "MMSYSTEM", name: "WAVEINUNPREPAREHEADER", sig: "wpw", f: no_device },
    Impl { module: "MMSYSTEM", name: "WAVEINADDBUFFER", sig: "wpw", f: no_device },
    Impl { module: "MMSYSTEM", name: "WAVEINGETPOSITION", sig: "wpw", f: no_device },
    Impl { module: "MMSYSTEM", name: "MIDIINGETNUMDEVS", sig: "", f: zero },
    Impl { module: "MMSYSTEM", name: "MIDIINGETDEVCAPS", sig: "wpw", f: no_device },
    Impl { module: "MMSYSTEM", name: "MIDIINGETERRORTEXT", sig: "wpw", f: get_error_text },
    Impl { module: "MMSYSTEM", name: "MIDIINOPEN", sig: "pwlll", f: no_device },
    Impl { module: "MMSYSTEM", name: "MIDIINCLOSE", sig: "w", f: no_device },
    Impl { module: "MMSYSTEM", name: "MIDIINSTART", sig: "w", f: no_device },
    Impl { module: "MMSYSTEM", name: "MIDIINSTOP", sig: "w", f: no_device },
    Impl { module: "MMSYSTEM", name: "MIDIINRESET", sig: "w", f: no_device },
    Impl { module: "MMSYSTEM", name: "MIDIOUTGETERRORTEXT", sig: "wpw", f: get_error_text },
    Impl { module: "MMSYSTEM", name: "WAVEOUTGETERRORTEXT", sig: "wpw", f: get_error_text },
    Impl { module: "MMSYSTEM", name: "AUXGETNUMDEVS", sig: "", f: zero },
    Impl { module: "MMSYSTEM", name: "AUXGETDEVCAPS", sig: "wpw", f: no_device },
    Impl { module: "MMSYSTEM", name: "AUXGETVOLUME", sig: "wp", f: no_device },
    Impl { module: "MMSYSTEM", name: "AUXSETVOLUME", sig: "wl", f: no_device },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_is_copied_only_up_to_the_end_of_the_segment() {
        let s = ldt::Seg { base: 0x5000, limit: 0xFF, kind: ldt::Kind::Data16 };
        assert_eq!(reach(s, 0, 0xFF), Some((0x5000, 0xFF)));
        assert_eq!(reach(s, 0xF0, 0xFF), Some((0x50F0, 0x10)));
        assert_eq!((reach(s, 0x100, 1), reach(s, u32::MAX, 1)), (None, None));
    }
}
