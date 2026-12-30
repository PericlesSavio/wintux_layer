//! Functions that only programs with a library of all of Windows ask for, such as those of the 32-bit compiler of Watcom.
//! They may never call them.

use crate::api::{Call, Impl, minus_one, one, pack, zero};
use crate::cpu::ldt;
use crate::gui::gdi as gdi32;
use crate::gui::user as user32;
use crate::kernel::{global_alloc, global_free};
use crate::user::user_ext::optional_rect;
use crate::user::{put_rect16, trans_call, wr16, wr32};
use std::sync::OnceLock;

// ---- KERNEL -------------------------------------------------------------------------------

/// GetCodeInfo(address, SEGINFO): the segment where the address is.
fn get_code_info(c: &mut Call) -> u32 {
    let (sel, p) = ((c.l(0) >> 16) as u16, c.ptr(1));
    let Some(segment) = ldt::lookup(sel).filter(|_| p != 0) else { return 0 };
    let size = segment.size().min(0xFFFF) as u16;
    // place in the file (not kept), size, flags, memory taken, handle, alignment and two reserved
    let fields = [0, size, 0, size, sel, 0, 0, 0];
    fields.iter().zip(0..).for_each(|(v, i)| unsafe { wr16(p + i * 2, *v) });
    1
}

/// SetSwapAreaSize(paragraphs): the size in use and the largest one. Nothing is swapped, so any size will do.
fn set_swap_area_size(c: &mut Call) -> u32 {
    pack(c.w(0), c.w(0))
}

// ---- USER ---------------------------------------------------------------------------------

/// The time between two ticks of the clock, in microseconds.
fn get_timer_resolution(_c: &mut Call) -> u32 {
    1000
}

fn any_popup(_c: &mut Call) -> u32 {
    user32::any_popup() as u32
}

/// EnumProps(window, function): the function gets the window, the name and the value. -1 when there are none.
fn enum_props(c: &mut Call) -> u32 {
    let mut answer = u32::MAX;
    for (name, value) in user32::properties(c.w(0) as u32) {
        let Some(sel) = global_alloc(name.len() as u32 + 1) else { break };
        let at = ldt::linear(sel, 0).unwrap_or(0) as usize as *mut u8;
        // SAFETY: the block, all zeros, has one byte more than the name.
        unsafe { std::ptr::copy_nonoverlapping(name.as_ptr(), at, name.len()) };
        answer = trans_call(c.l(1), &[c.w(0), sel, 0, value as u16]) & 0xFFFF;
        global_free(sel);
        if answer == 0 {
            break;
        }
    }
    answer
}

/// ScrollWindowEx(window, dx, dy, area, clip, region left to be painted, rectangle around it, flags)
fn scroll_window_ex(c: &mut Call) -> u32 {
    const SW_SCROLLCHILDREN: u16 = 1;
    const SW_INVALIDATE: u16 = 2;
    let (areas, flags) = ((optional_rect(c.ptr(3)), optional_rect(c.ptr(4))), c.w(7));
    let (dx, dy) = (c.s(1) as i32, c.s(2) as i32);
    let (children, repaint) = (flags & SW_SCROLLCHILDREN != 0, flags & SW_INVALIDATE != 0);
    let left = user32::scroll_window_ex(c.w(0) as u32, dx, dy, areas, children, repaint);
    if c.w(5) != 0 {
        gdi32::set_region(c.w(5) as u32, vec![left]);
    }
    if c.ptr(6) != 0 {
        unsafe { put_rect16(c.ptr(6), left) };
    }
    // an empty region or a rectangle
    if left[0] < left[2] && left[1] < left[3] { 2 } else { 1 }
}

// ---- GDI ----------------------------------------------------------------------------------

/// Where the pattern of the brushes starts, counted from the corner of the screen as in SetBrushOrg.
fn brush_org(c: &Call) -> (i32, i32) {
    let hdc = c.w(0) as u32;
    let ((left, top), (x, y)) = (user32::dc_origin(hdc), gdi32::brush_org(hdc));
    (x + left, y + top)
}

fn get_brush_org(c: &mut Call) -> u32 {
    let (x, y) = brush_org(c);
    pack(x as u16, y as u16)
}

fn get_brush_org_ex(c: &mut Call) -> u32 {
    let ((x, y), p) = (brush_org(c), c.ptr(1));
    if p != 0 {
        unsafe { wr32(p, pack(x as u16, y as u16)) };
    }
    (p != 0) as u32
}

/// No filter: fonts of any proportion are accepted.
fn get_aspect_ratio_filter_ex(c: &mut Call) -> u32 {
    if c.ptr(1) != 0 {
        unsafe { wr32(c.ptr(1), 0) };
    }
    (c.ptr(1) != 0) as u32
}

const DCB_RESET: u32 = 1;
const DCB_DISABLE: u32 = 8;

/// The area drawn is not followed: it is always told as empty.
fn get_bounds_rect(c: &mut Call) -> u32 {
    if c.ptr(1) != 0 {
        unsafe { put_rect16(c.ptr(1), [0; 4]) };
    }
    DCB_RESET
}

fn set_bounds_rect(_c: &mut Call) -> u32 {
    DCB_RESET | DCB_DISABLE
}

/// EnumObjects(hdc, kind, function, data): the pens (1) or the brushes (2), in the 16 colors that every screen has.
fn enum_objects(c: &mut Call) -> u32 {
    const COLORS: [u32; 16] = [
        0x000000, 0xFFFFFF, 0x0000FF, 0x00FF00, 0xFF0000, 0x00FFFF, 0xFF00FF, 0xFFFF00, 0x000080, 0x008000, 0x800000,
        0x008080, 0x800080, 0x808000, 0x808080, 0xC0C0C0,
    ];
    const BS_HATCHED: u16 = 2;
    let (pens, styles) = match c.w(1) {
        1 => (true, 5),  // solid, dashed, dotted and the two mixed
        2 => (false, 7), // solid and the six hatches
        _ => return 0,
    };
    let Some(sel) = global_alloc(16) else { return 0 };
    let (p, data) = (ldt::linear(sel, 0).unwrap_or(0), c.l(3));
    let mut answer = 0;
    for (style, color) in (0..styles).flat_map(|s| COLORS.map(|color| (s, color))) {
        // SAFETY: LOGPEN has 10 bytes and LOGBRUSH 8.
        unsafe {
            if pens {
                [style, 1, 0].iter().zip(0..).for_each(|(v, i)| wr16(p + i * 2, *v));
                wr32(p + 6, color);
            } else {
                wr16(p, if style == 0 { 0 } else { BS_HATCHED });
                wr32(p + 2, color);
                wr16(p + 6, style.saturating_sub(1));
            }
        }
        answer = trans_call(c.l(2), &[sel, 0, (data >> 16) as u16, data as u16]) & 0xFFFF;
        if answer == 0 {
            break;
        }
    }
    global_free(sel);
    answer
}

// ---- SOUND --------------------------------------------------------------------------------

/// GetThresholdEvent: the address of a word that says when few notes are left. It never does.
fn get_threshold_event(_c: &mut Call) -> u32 {
    static EVENT: OnceLock<u16> = OnceLock::new();
    pack(0, *EVENT.get_or_init(|| global_alloc(2).unwrap_or(0)))
}

pub const IMPLS: &[Impl] = &[
    // what the debugging Windows checks and says
    Impl { module: "KERNEL", name: "LOGERROR", sig: "wl", f: zero },
    Impl { module: "KERNEL", name: "LOGPARAMERROR", sig: "wll", f: zero },
    Impl { module: "KERNEL", name: "VALIDATECODESEGMENTS", sig: "", f: zero },
    Impl { module: "KERNEL", name: "VALIDATEFREESPACES", sig: "", f: zero },
    Impl { module: "KERNEL", name: "SWAPRECORDING", sig: "w", f: zero },
    Impl { module: "USER", name: "GETSYSTEMDEBUGSTATE", sig: "", f: zero },
    // the memory is that of today's machines: nothing is swapped nor thrown away
    Impl { module: "KERNEL", name: "LIMITEMSPAGES", sig: "l", f: zero },
    Impl { module: "KERNEL", name: "GLOBALLRUOLDEST", sig: "w", f: zero },
    Impl { module: "KERNEL", name: "SETSWAPAREASIZE", sig: "w", f: set_swap_area_size },
    Impl { module: "KERNEL", name: "DEFINEHANDLETABLE", sig: "w", f: one }, // only for the oldest mode of Windows
    Impl { module: "KERNEL", name: "GETCODEINFO", sig: "lp", f: get_code_info },
    Impl { module: "KERNEL", name: "SETRESOURCEHANDLER", sig: "wll", f: zero }, // resources are always loaded here
    // the atoms are in this layer, not in the memory of the program
    Impl { module: "KERNEL", name: "INITATOMTABLE", sig: "w", f: one },
    Impl { module: "KERNEL", name: "GETATOMHANDLE", sig: "w", f: zero },
    Impl { module: "USER", name: "WNETGETCAPS", sig: "w", f: zero }, // no network
    // WN_NOT_SUPPORTED
    Impl { module: "USER", name: "WNETGETUSER", sig: "pp", f: one },
    Impl { module: "USER", name: "WNETGETERRORTEXT", sig: "wpp", f: one },
    Impl { module: "USER", name: "WNETCONNECTDIALOG", sig: "ww", f: one },
    Impl { module: "USER", name: "WNETCONNECTIONDIALOG", sig: "ww", f: one },
    Impl { module: "USER", name: "WNETCANCELCONNECTION", sig: "pw", f: one }, // no network
    // the calls of the program are in the crash reports, not here
    Impl { module: "TOOLHELP", name: "ORD66", sig: "pw", f: zero }, // StackTraceFirst
    Impl { module: "TOOLHELP", name: "ORD67", sig: "pwwww", f: zero }, // StackTraceCSIPFirst
    Impl { module: "TOOLHELP", name: "ORD68", sig: "p", f: zero },  // StackTraceNext
    // the lists of blocks and of window classes are empty
    Impl { module: "TOOLHELP", name: "ORD55", sig: "pww", f: zero }, // GlobalEntryModule
    Impl { module: "TOOLHELP", name: "ORD57", sig: "pw", f: zero },  // LocalFirst
    Impl { module: "TOOLHELP", name: "ORD58", sig: "p", f: zero },   // LocalNext
    Impl { module: "TOOLHELP", name: "ORD69", sig: "p", f: zero },   // ClassFirst
    Impl { module: "TOOLHELP", name: "ORD70", sig: "p", f: zero },   // ClassNext
    // there is no other task to stop or to go to
    Impl { module: "TOOLHELP", name: "ORD81", sig: "www", f: zero }, // TaskSetCSIP
    Impl { module: "TOOLHELP", name: "ORD82", sig: "w", f: zero },   // TaskGetCSIP
    Impl { module: "TOOLHELP", name: "ORD83", sig: "wl", f: zero },  // TaskSwitch
    // there are no other programs
    Impl { module: "USER", name: "QUERYSENDMESSAGE", sig: "wwwp", f: zero },
    Impl { module: "USER", name: "LOCKINPUT", sig: "www", f: one },
    Impl { module: "USER", name: "GETMESSAGEEXTRAINFO", sig: "", f: zero },
    Impl { module: "USER", name: "GETTIMERRESOLUTION", sig: "", f: get_timer_resolution },
    Impl { module: "USER", name: "ANYPOPUP", sig: "", f: any_popup },
    Impl { module: "USER", name: "ENUMPROPS", sig: "wl", f: enum_props },
    Impl { module: "USER", name: "SCROLLWINDOWEX", sig: "wwwppwpw", f: scroll_window_ex },
    // no driver is ever open
    Impl { module: "USER", name: "GETNEXTDRIVER", sig: "wl", f: zero },
    Impl { module: "USER", name: "GETDRIVERINFO", sig: "wp", f: zero },
    Impl { module: "MMSYSTEM", name: "MCISETDRIVERDATA", sig: "wl", f: zero },
    Impl { module: "MMSYSTEM", name: "MCIGETDRIVERDATA", sig: "w", f: zero },
    Impl { module: "GDI", name: "GETBRUSHORG", sig: "w", f: get_brush_org },
    Impl { module: "GDI", name: "GETBRUSHORGEX", sig: "wp", f: get_brush_org_ex },
    Impl { module: "GDI", name: "GETASPECTRATIOFILTER", sig: "w", f: zero },
    Impl { module: "GDI", name: "GETASPECTRATIOFILTEREX", sig: "wp", f: get_aspect_ratio_filter_ex },
    Impl { module: "GDI", name: "GETBOUNDSRECT", sig: "wpw", f: get_bounds_rect },
    Impl { module: "GDI", name: "SETBOUNDSRECT", sig: "wpw", f: set_bounds_rect },
    Impl { module: "GDI", name: "ENUMOBJECTS", sig: "wwll", f: enum_objects },
    // the fonts are not files of Windows
    Impl { module: "GDI", name: "GETFONTDATA", sig: "wllpl", f: minus_one },
    Impl { module: "GDI", name: "CONVERTOUTLINEFONTFILE", sig: "ppp", f: zero },
    Impl { module: "GDI", name: "ENGINEMAKEFONTDIR", sig: "wpp", f: zero },
    // there is no printer
    Impl { module: "GDI", name: "SPOOLFILE", sig: "pppp", f: minus_one },
    Impl { module: "GDI", name: "QUERYJOB", sig: "ww", f: minus_one },
    Impl { module: "SOUND", name: "ORD14", sig: "", f: get_threshold_event },
];
