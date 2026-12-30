//! Less common functions of USER.EXE about windows: relations, properties, menus, the clipboard, hooks, lists of files.

use crate::api::{Call, Impl, far, far_to_linear, one, pack, resolve_import, zero};
use crate::gui::text::to_ansi;
use crate::gui::{cursor, gdi, menu, user as user32};
use crate::host::files;
use crate::kernel::{self, put_text, text_at};
use crate::user::user_ext::{menu_item, optional_rect, place_window};
use crate::user::{class_name, create_dialog16, put_rect16, rdu16, rect16, trans_call, window_proc, wr16};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

fn hwnd(c: &Call) -> u32 {
    c.w(0) as u32
}

// ---- classes --------------------------------------------------------------------------------

/// The controls of the system, with the name that the procedure of each has here.
const CONTROLS: [(&str, &str); 6] = [
    ("button", "BUTTONPROC"),
    ("edit", "EDITPROC"),
    ("listbox", "LISTBOXPROC"),
    ("combobox", "COMBOBOXPROC"),
    ("scrollbar", "SCROLLBARPROC"),
    ("static", "STATICPROC"),
];

/// Bytes that the system keeps in each edit control: programs that make a class from it put their
/// own after these, and some have the place of theirs fixed (Civilization II).
const EDIT_EXTRA: u32 = 6;

/// The name here of the procedure of a control: a class that a program makes from it says what it is.
pub(crate) fn procedure_of(kind: &str) -> &'static str {
    CONTROLS.iter().find(|c| c.0 == kind).map_or("CONTROLPROC", |c| c.1)
}

/// WNDCLASS of a control of the system, as registered classes have it.
pub(crate) fn system_class(kind: &str) -> Option<[u32; 10]> {
    const CS_DBLCLKS: u32 = 8;
    let (_, procedure) = CONTROLS.iter().find(|c| c.0 == kind)?;
    let (sel, off) = resolve_import(&mut crate::rt().thunks, "USER", 0, Some(procedure));
    let mut raw = [0; 10];
    (raw[0], raw[1]) = (CS_DBLCLKS, far(sel, off));
    if kind == "edit" {
        raw[3] = EDIT_EXTRA;
    }
    raw[6] = cursor::system(32512); // IDC_ARROW
    Some(raw)
}

pub(crate) fn dialog_class() -> [u32; 10] {
    const DLGWINDOWEXTRA: u32 = 30;
    let (sel, off) = resolve_import(&mut crate::rt().thunks, "USER", 0, Some("DEFDLGPROC"));
    let mut raw = [0; 10];
    (raw[1], raw[3], raw[6]) = (far(sel, off), DLGWINDOWEXTRA, cursor::system(32512));
    raw
}

/// The procedure of a control, called for a window whose class the program made from it.
fn control(c: &mut Call, kind: &'static str) -> u32 {
    user32::becomes(hwnd(c), kind);
    let (m, w, l) = crate::user::message::to32(hwnd(c), c.w(1) as u32, c.w(2), c.l(3));
    user32::control_proc(hwnd(c), m, w, l)
}

fn button_proc(c: &mut Call) -> u32 {
    control(c, "button")
}

fn edit_proc(c: &mut Call) -> u32 {
    control(c, "edit")
}

fn listbox_proc(c: &mut Call) -> u32 {
    control(c, "listbox")
}

fn combobox_proc(c: &mut Call) -> u32 {
    control(c, "combobox")
}

fn scrollbar_proc(c: &mut Call) -> u32 {
    control(c, "scrollbar")
}

fn static_proc(c: &mut Call) -> u32 {
    control(c, "static")
}

fn get_class_name(c: &mut Call) -> u32 {
    put_text(c.ptr(1), c.w(2) as usize, &to_ansi(&user32::class_of(hwnd(c))))
}

fn get_class_long(c: &mut Call) -> u32 {
    let class = user32::class_of_window(hwnd(c));
    match c.s(1) {
        -24 => class.map_or_else(|| window_proc(hwnd(c)), |r| r[1]), // GCL_WNDPROC
        -8 => class.map_or(0, |r| r[8]),                             // GCL_MENUNAME
        _ => 0,
    }
}

/// SetClassLong: the windows made from now on get the new procedure. The controls keep their own.
fn set_class_long(c: &mut Call) -> u32 {
    match c.s(1) {
        -24 => user32::set_class_proc(hwnd(c), c.l(2)).unwrap_or_else(|| get_class_long(c)),
        _ => 0,
    }
}

fn unregister_class(c: &mut Call) -> u32 {
    user32::unregister_class(&class_name(c.l(0))) as u32
}

// ---- relations and order --------------------------------------------------------------------

/// GetWindow and GetNextWindow
fn get_window(c: &mut Call) -> u32 {
    user32::related(hwnd(c), c.w(1) as u32)
}

fn is_window_visible(c: &mut Call) -> u32 {
    user32::is_shown(hwnd(c)) as u32
}

fn get_last_active_popup(c: &mut Call) -> u32 {
    user32::last_popup(hwnd(c))
}

fn bring_window_to_top(c: &mut Call) -> u32 {
    user32::bring_to_top(hwnd(c)) as u32
}

fn window_from_point(c: &mut Call) -> u32 {
    let point = c.l(0);
    user32::window_at(point as i16 as i32, (point >> 16) as i16 as i32)
}

fn child_window_from_point(c: &mut Call) -> u32 {
    let point = c.l(1);
    user32::child_at(hwnd(c), point as i16 as i32, (point >> 16) as i16 as i32)
}

fn get_window_task(c: &mut Call) -> u32 {
    if user32::is_window(hwnd(c)) { kernel::with_process(|p| p.psp_sel as u32) } else { 0 }
}

/// Calls a procedure of the program for each window until it answers 0.
pub(crate) fn enumerate(windows: Vec<u32>, proc16: u32, data: u32) -> u32 {
    windows
        .into_iter()
        .filter(|h| user32::is_window(*h))
        .all(|h| trans_call(proc16, &[h as u16, (data >> 16) as u16, data as u16]) as u16 != 0) as u32
}

/// EnumWindows: only the ones of the program.
fn enum_windows(c: &mut Call) -> u32 {
    enumerate(user32::top_windows(), c.l(0), c.l(1))
}

fn enum_child_windows(c: &mut Call) -> u32 {
    enumerate(user32::descendants(hwnd(c)), c.l(1), c.l(2))
}

/// MapWindowPoints(from, to, points, count): window 0 is the screen.
fn map_window_points(c: &mut Call) -> u32 {
    let origin = |h: u16| if user32::is_window(h as u32) { user32::client_position(h as u32) } else { (0, 0) };
    let ((x0, y0), (x1, y1), p) = (origin(c.w(0)), origin(c.w(1)), c.ptr(2));
    if p != 0 {
        for at in (0..c.s(3).max(0) as u32).map(|i| p + i * 4) {
            unsafe {
                wr16(at, rdu16(at).wrapping_add((x0 - x1) as u16));
                wr16(at + 2, rdu16(at + 2).wrapping_add((y0 - y1) as u16));
            }
        }
    }
    0
}

/// GetDCEx(window, region, flags): without the clipping.
fn get_dc_ex(c: &mut Call) -> u32 {
    user32::GetDC(hwnd(c))
}

/// RedrawWindow(window, rectangle, region, flags)
fn redraw_window(c: &mut Call) -> u32 {
    const INVALIDATE: u16 = 1;
    const ERASE: u16 = 4;
    const VALIDATE: u16 = 8;
    const ALL_CHILDREN: u16 = 0x80;
    const UPDATE_NOW: u16 = 0x100;
    let flags = c.w(3);
    let mut all = vec![hwnd(c)];
    if flags & ALL_CHILDREN != 0 {
        all.extend(user32::descendants(hwnd(c)));
    }
    for h in all {
        if flags & VALIDATE != 0 {
            user32::validate_part(h, None);
        }
        if flags & INVALIDATE != 0 {
            unsafe { user32::InvalidateRect(h, 0, (flags & ERASE) as i32) };
        }
        if flags & UPDATE_NOW != 0 {
            user32::UpdateWindow(h);
        }
    }
    1
}

fn show_scroll_bar(c: &mut Call) -> u32 {
    user32::scroll::show(hwnd(c), c.w(1) as usize, c.w(2) != 0);
    0
}

/// DefFrameProc(window, MDI client, message, wParam, lParam)
fn def_frame_proc(c: &mut Call) -> u32 {
    let (m, w, l) = crate::user::message::to32(hwnd(c), c.w(2) as u32, c.w(3), c.l(4));
    user32::mdi::def_frame(hwnd(c), c.w(1) as u32, m, w, l)
}

/// SetSysColors(count, numbers, colors): only for this program.
fn set_sys_colors(c: &mut Call) -> u32 {
    let (numbers, colors) = (c.ptr(1), c.ptr(2));
    if numbers != 0 && colors != 0 {
        for i in 0..c.s(0).max(0) as u32 {
            unsafe { gdi::set_sys_color(rdu16(numbers + i * 2) as u32, crate::user::rd32(colors + i * 4)) };
        }
        user32::touch();
    }
    1
}

/// SystemParametersInfo(action, number, data, notify): questions about yes or no are answered no, and nothing changes.
fn system_parameters_info(c: &mut Call) -> u32 {
    const GET_BEEP: u16 = 1;
    const GET_SCREEN_SAVE_ACTIVE: u16 = 16;
    if matches!(c.w(0), GET_BEEP | GET_SCREEN_SAVE_ACTIVE) && c.ptr(2) != 0 {
        unsafe { wr16(c.ptr(2), 0) };
    }
    1
}

fn get_double_click_time(_c: &mut Call) -> u32 {
    500
}

fn get_desktop_hwnd(_c: &mut Call) -> u32 {
    1
}

fn get_window_text_length(c: &mut Call) -> u32 {
    let mut text = vec![0u8; 0x8000];
    unsafe { user32::copy_title(hwnd(c), text.as_mut_ptr(), text.len() as i32) as u32 }
}

fn adjust_window_rect(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    if p != 0 {
        unsafe { put_rect16(p, user32::outside_of(rect16(p), c.l(1), c.w(2) != 0)) };
    }
    0
}

/// The arguments of `place_window`.
type Placement = (u32, i32, [i32; 4], u16);

/// Windows to be moved together, by the number that BeginDeferWindowPos gave. A window that moves at once may arrange
/// those inside it while the program is still working on the list.
static DEFERRED: Mutex<BTreeMap<u16, Vec<Placement>>> = Mutex::new(BTreeMap::new());

fn begin_defer_window_pos(_: &mut Call) -> u32 {
    let mut all = DEFERRED.lock().unwrap();
    let free = (1..=u16::MAX).find(|n| !all.contains_key(n)).unwrap_or(0);
    all.insert(free, Vec::new());
    free as u32
}

fn defer_window_pos(c: &mut Call) -> u32 {
    let placement = (c.w(1) as u32, c.s(2) as i32, [3, 4, 5, 6].map(|i| c.s(i) as i32), c.w(7));
    let mut all = DEFERRED.lock().unwrap();
    let Some(list) = all.get_mut(&c.w(0)) else { return 0 };
    list.push(placement);
    c.w(0) as u32
}

fn end_defer_window_pos(c: &mut Call) -> u32 {
    let Some(list) = DEFERRED.lock().unwrap().remove(&c.w(0)) else { return 0 };
    list.into_iter().for_each(|(window, after, area, flags)| {
        place_window(window, after, area, flags);
    });
    1
}

fn get_update_rect(c: &mut Call) -> u32 {
    let area = user32::update_rect(hwnd(c));
    if c.ptr(1) != 0 {
        unsafe { put_rect16(c.ptr(1), area.unwrap_or([0; 4])) };
    }
    area.is_some() as u32
}

fn scroll_window(c: &mut Call) -> u32 {
    let (area, clip) = (optional_rect(c.ptr(3)), optional_rect(c.ptr(4)));
    user32::scroll_window(hwnd(c), c.s(1) as i32, c.s(2) as i32, area, clip);
    0
}

// ---- properties -----------------------------------------------------------------------------

fn property_name(raw: u32) -> String {
    class_name(raw).to_uppercase()
}

fn set_prop(c: &mut Call) -> u32 {
    user32::set_property(hwnd(c), property_name(c.l(1)), c.w(2) as u32) as u32
}

fn get_prop(c: &mut Call) -> u32 {
    user32::property(hwnd(c), property_name(c.l(1)))
}

fn remove_prop(c: &mut Call) -> u32 {
    user32::remove_property(hwnd(c), property_name(c.l(1)))
}

// ---- dialog boxes ---------------------------------------------------------------------------

const BM_GETCHECK: u32 = 0xF0;
const BM_SETCHECK: u32 = 0xF1;

fn check(dlg: u32, id: u32, on: u32) {
    let control = user32::GetDlgItem(dlg, id);
    if control != 0 {
        user32::send(control, BM_SETCHECK, on, 0);
    }
}

fn check_dlg_button(c: &mut Call) -> u32 {
    check(hwnd(c), c.w(1) as u32, c.w(2) as u32);
    0
}

/// CheckRadioButton(dialog, first, last, checked)
fn check_radio_button(c: &mut Call) -> u32 {
    (c.w(1)..=c.w(2)).for_each(|id| check(hwnd(c), id as u32, (id == c.w(3)) as u32));
    0
}

fn is_dlg_button_checked(c: &mut Call) -> u32 {
    let control = user32::GetDlgItem(hwnd(c), c.w(1) as u32);
    if control == 0 { 0 } else { user32::send(control, BM_GETCHECK, 0, 0) }
}

fn get_next_dlg_tab_item(c: &mut Call) -> u32 {
    user32::next_tab_item(hwnd(c), c.w(1) as u32, c.w(2) != 0)
}

fn get_next_dlg_group_item(c: &mut Call) -> u32 {
    user32::next_group_item(hwnd(c), c.w(1) as u32, c.w(2) != 0)
}

/// CreateDialogIndirectParam(instance, template, owner, procedure, data)
fn create_dialog_indirect_param(c: &mut Call) -> u32 {
    if c.ptr(1) == 0 { 0 } else { unsafe { create_dialog16(c.ptr(1), c.w(2) as u32, c.l(3), c.l(4)) } }
}

/// Whether a file name fits a pattern with `*` and `?`, as MS-DOS did: `*.*` is everything.
pub(crate) fn matches_pattern(name: &str, pattern: &str) -> bool {
    fn part(n: &[u8], p: &[u8]) -> bool {
        match (n, p) {
            (_, []) => n.is_empty(),
            (_, [b'*', ..]) => true,
            ([_, n @ ..], [b'?', p @ ..]) => part(n, p),
            ([], [b'?', p @ ..]) => part(n, p),
            ([a, n @ ..], [b, p @ ..]) => a.eq_ignore_ascii_case(b) && part(n, p),
            _ => false,
        }
    }
    let split = |s: &str| s.rsplit_once('.').map_or((s.to_string(), String::new()), |(a, b)| (a.into(), b.into()));
    let ((name, ext), (wanted, wanted_ext)) = (split(name), split(pattern));
    part(name.as_bytes(), wanted.as_bytes()) && part(ext.as_bytes(), wanted_ext.as_bytes())
}

/// What a list shows for a folder: files, then `[folders]`, `[-c-]` and, with a disc, `[-d-]`.
pub(crate) fn file_list(dir: &std::path::Path, pattern: &str, attributes: u16) -> Vec<String> {
    const DIRECTORIES: u16 = 0x10;
    const DRIVES: u16 = 0x4000;
    const EXCLUSIVE: u16 = 0x8000;
    let (mut found, mut folders) = (Vec::new(), Vec::new());
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        if entry.path().is_dir() {
            folders.push(format!("[{}]", name.to_lowercase()));
        } else if matches_pattern(&name, pattern) {
            found.push(name.to_lowercase());
        }
    }
    // who asks for the drives and nothing else gets no files
    if attributes & EXCLUSIVE != 0 || attributes == DRIVES {
        found.clear();
    }
    found.sort();
    if attributes & DIRECTORIES != 0 {
        if !files::current().is_empty() {
            folders.push("[..]".into());
        }
        folders.sort();
        found.append(&mut folders);
    }
    if attributes & DRIVES != 0 {
        found.push("[-c-]".into());
        if files::has_cd() {
            found.push("[-d-]".into());
        }
    }
    found
}

/// DlgDirList(dialog, path, list, text, attributes): goes to the folder of the path and fills the list with its files.
fn dlg_dir_list(c: &mut Call) -> u32 {
    let (dlg, path) = (hwnd(c), text_at(c.ptr(1)));
    let is_folder = !path.contains(['*', '?']) && files::host_path(&path).is_dir();
    let cut = if is_folder { path.len() } else { path.rfind(['\\', '/', ':']).map_or(0, |i| i + 1) };
    let (folder, pattern) = (&path[..cut], &path[cut..]);
    if !folder.is_empty() && !files::set_current(folder) {
        crate::cpu::journal::warn(&format!("no folder {folder}"));
        return 0;
    }
    let pattern = if pattern.is_empty() { "*.*" } else { pattern };
    if !path.is_empty() {
        put_text(c.ptr(1), pattern.len() + 1, &to_ansi(pattern));
    }
    let list = user32::GetDlgItem(dlg, c.w(2) as u32);
    if c.w(2) != 0 && list != 0 {
        // LB_ADDSTRING and LB_RESETCONTENT, or the ones of a combo box
        let (add, reset) = if user32::kind_of(list) == "combobox" { (0x143, 0x14B) } else { (0x180, 0x184) };
        user32::send(list, reset, 0, 0);
        for name in file_list(&files::host_path("."), pattern, c.w(4)) {
            let text = std::ffi::CString::new(to_ansi(&name)).unwrap_or_default();
            user32::send(list, add, 0, text.as_ptr() as usize as u32);
        }
    }
    let label = user32::GetDlgItem(dlg, c.w(3) as u32);
    if c.w(3) != 0 && label != 0 {
        user32::set_text(label, files::full_path("."));
    }
    1
}

/// The name a list shows as the start of a path, and whether it is of a folder or drive.
fn chosen(name: &str) -> (String, bool) {
    match name.strip_prefix('[').and_then(|n| n.strip_suffix(']')) {
        Some(drive) if drive.len() == 3 && drive.starts_with('-') => (format!("{}:", &drive[1..2]), true),
        Some(folder) => (format!("{folder}\\"), true),
        None if name.contains('.') => (name.into(), false),
        None => (format!("{name}."), false),
    }
}

/// DlgDirSelect(dialog, buffer, list)
fn dlg_dir_select(c: &mut Call) -> u32 {
    selected(c, 128, 2)
}

/// DlgDirSelectEx(dialog, buffer, size, list)
fn dlg_dir_select_ex(c: &mut Call) -> u32 {
    selected(c, c.w(2) as usize, 3)
}

/// The name selected in the list of argument `k`.
fn selected(c: &Call, size: usize, k: usize) -> u32 {
    let list = user32::GetDlgItem(hwnd(c), c.w(k) as u32);
    // LB_GETCURSEL and LB_GETTEXT, or the ones of a combo box
    let (selection, get_text) = if user32::kind_of(list) == "combobox" { (0x147, 0x148) } else { (0x188, 0x189) };
    let item = if list == 0 { u32::MAX } else { user32::send(list, selection, 0, 0) };
    if item as i16 == -1 {
        return 0;
    }
    let mut text = vec![0u8; 1024];
    let p = text.as_mut_ptr() as usize as u32;
    user32::send(list, get_text, item, p);
    let (path, other) = chosen(&text_at(p));
    put_text(c.ptr(1), size, &to_ansi(&path));
    other as u32
}

// ---- menus ----------------------------------------------------------------------------------

fn create_menu(_c: &mut Call) -> u32 {
    menu::add(Vec::new())
}

fn destroy_menu(c: &mut Call) -> u32 {
    let exists = menu::exists(c.w(0) as u32);
    menu::remove(c.w(0) as u32);
    exists as u32
}

fn append(menu: u32, item: menu::Item) -> u32 {
    user32::touch();
    menu::insert(menu, u32::MAX, true, item) as u32
}

/// AppendMenu(menu, flags, id or submenu, text)
fn append_menu(c: &mut Call) -> u32 {
    append(c.w(0) as u32, menu_item(c.w(1) as u32, c.w(2) as u32, c.ptr(3)))
}

fn remove_menu(c: &mut Call) -> u32 {
    user32::touch();
    menu::take(c.w(0) as u32, c.w(1) as u32, c.w(2) as u32 & menu::MF_BYPOSITION != 0).is_some() as u32
}

/// ChangeMenu(menu, item, text, new id, flags), which the other functions replaced.
fn change_menu(c: &mut Call) -> u32 {
    const MF_CHANGE: u32 = 0x80;
    const MF_APPEND: u32 = 0x100;
    const MF_DELETE: u32 = 0x200;
    const MF_REMOVE: u32 = 0x1000;
    let (menu, at, flags) = (c.w(0) as u32, c.w(1) as u32, c.w(4) as u32);
    let by_position = flags & menu::MF_BYPOSITION != 0;
    user32::touch();
    if flags & MF_DELETE != 0 {
        return menu::delete(menu, at, by_position) as u32;
    }
    if flags & MF_REMOVE != 0 {
        return menu::take(menu, at, by_position).is_some() as u32;
    }
    let kept = flags & !(MF_CHANGE | MF_APPEND | menu::MF_BYPOSITION);
    // without a text, the new item is a line
    let kept = if c.l(2) == 0 && kept & 4 == 0 { kept | menu::MF_SEPARATOR } else { kept };
    let item = menu_item(kept, c.w(3) as u32, c.ptr(2));
    if flags & MF_APPEND != 0 {
        append(menu, item)
    } else if flags & MF_CHANGE != 0 {
        menu::with_item(menu, at, by_position, |old| *old = item).is_some() as u32
    } else {
        menu::insert(menu, at, by_position, item) as u32
    }
}

/// A number for the item of a menu: its flags and, for a submenu, how many items it has in the high byte.
fn item_state(item: &menu::Item) -> u32 {
    let flags = item.flags & 0xFF & !menu::MF_END;
    match item.sub {
        0 => flags | item.flags & menu::MF_SEPARATOR,
        sub => flags | menu::MF_POPUP | (menu::items(sub).len() as u32) << 8,
    }
}

/// An item from arguments: menu, number or position, and flags.
fn find_item(menu: u16, at: u16, flags: u16) -> Option<menu::Item> {
    menu::with_item(menu as u32, at as u32, flags as u32 & menu::MF_BYPOSITION != 0, |item| item.clone())
}

fn get_menu_state(c: &mut Call) -> u32 {
    find_item(c.w(0), c.w(1), c.w(2)).map_or(0xFFFF, |item| item_state(&item))
}

/// GetMenuString(menu, item, buffer, size, flags)
fn get_menu_string(c: &mut Call) -> u32 {
    let text = find_item(c.w(0), c.w(1), c.w(4)).map_or(String::new(), |item| item.text);
    put_text(c.ptr(2), c.w(3) as usize, &to_ansi(&text))
}

fn get_menu_item_id(c: &mut Call) -> u32 {
    let item = menu::items(c.w(0) as u32).get(c.w(1) as usize).cloned();
    item.filter(|item| item.sub == 0).map_or(0xFFFF, |item| item.id)
}

fn get_menu_check_mark_dimensions(_c: &mut Call) -> u32 {
    pack(13, 13)
}

fn end_menu(_c: &mut Call) -> u32 {
    user32::end_menu();
    0
}

fn set_menu(c: &mut Call) -> u32 {
    user32::set_menu(hwnd(c), c.w(1) as u32) as u32
}

fn get_system_menu(c: &mut Call) -> u32 {
    user32::get_system_menu(hwnd(c), c.w(1) != 0)
}

/// TrackPopupMenu(menu, flags, x, y, reserved, window, rectangle)
fn track_popup_menu(c: &mut Call) -> u32 {
    user32::track_popup(c.w(5) as u32, c.w(0) as u32, c.w(1) as u32, c.s(2) as i32, c.s(3) as i32) as u32
}

// ---- pointer, icons and keys ----------------------------------------------------------------

fn show_cursor(c: &mut Call) -> u32 {
    cursor::show(c.w(0) != 0) as u32
}

fn set_cursor_pos(c: &mut Call) -> u32 {
    user32::set_cursor_pos(c.s(0) as i32, c.s(1) as i32);
    0
}

fn get_capture(_c: &mut Call) -> u32 {
    user32::captured()
}

fn draw_icon(c: &mut Call) -> u32 {
    let hdc = c.w(0) as u32;
    let (x, y) = gdi::to_device(hdc, c.s(1) as i32, c.s(2) as i32);
    gdi::draw_icon(hdc, x, y, c.w(3) as u32)
}

/// The icon in two bitmaps with the format of the screen: a mask, with 1 where the icon is transparent, and the
/// colors, with 1 or 4 bits for each pixel, together or in planes, or with the 32 of the screen.
fn icon_from_bits(w: usize, h: usize, planes: usize, bpp: usize, mask: &[u8], colors: &[u8]) -> Option<cursor::Icon> {
    const VGA: [u32; 16] = [
        0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xC0C0C0, 0x808080, 0xFF0000, 0x00FF00,
        0xFFFF00, 0x0000FF, 0xFF00FF, 0x00FFFF, 0xFFFFFF,
    ];
    let line = |bits: usize| (w * bits).div_ceil(16) * 2;
    let bit = |data: &[u8], at: usize, x: usize| (data[at + x / 8] >> (7 - x % 8) & 1) as usize;
    if !matches!((planes, bpp), (1, 1) | (1, 4) | (4, 1) | (1, 32)) || mask.len() < line(1) * h {
        return None;
    }
    let row = line(bpp) * planes;
    if colors.len() < row * h {
        return None;
    }
    let color = |x: usize, y: usize| match (planes, bpp) {
        (1, 1) => VGA[bit(colors, y * row, x) * 15],
        (1, 32) => {
            let at = y * row + x * 4;
            u32::from_le_bytes([colors[at], colors[at + 1], colors[at + 2], 0])
        }
        (1, _) => VGA[(colors[y * row + x / 2] >> (4 * (1 - x % 2)) & 0xF) as usize],
        _ => VGA[(0..4).map(|p| bit(colors, y * row + p * line(1), x) << p).sum::<usize>()],
    };
    let at = |i: usize| (i % w, i / w);
    Some(cursor::Icon {
        w,
        h,
        px: (0..w * h).map(|i| color(at(i).0, at(i).1)).collect(),
        opaque: (0..w * h).map(|i| bit(mask, at(i).1 * line(1), at(i).0) == 0).collect(),
    })
}

fn get_cursor(_c: &mut Call) -> u32 {
    cursor::chosen()
}

/// CreateCursor(instance, hot x, hot y, width, height, mask, colors): both bitmaps have 1 bit for each pixel.
fn create_cursor(c: &mut Call) -> u32 {
    let [hot_x, hot_y, w, h] = [1, 2, 3, 4].map(|i| c.w(i) as usize);
    let (mask, colors) = (c.ptr(5), c.ptr(6));
    if mask == 0 || colors == 0 || w == 0 || h == 0 || w > 256 || h > 256 {
        return 0;
    }
    let bytes = |p: u32| unsafe { std::slice::from_raw_parts(p as usize as *const u8, w.div_ceil(16) * 2 * h) };
    let Some(image) = icon_from_bits(w, h, 1, 1, bytes(mask), bytes(colors)) else { return 0 };
    cursor::add(cursor::shape_of(image, (hot_x, hot_y)))
}

/// CreateIcon(instance, width, height, planes, bits per pixel, mask, colors)
fn create_icon(c: &mut Call) -> u32 {
    let [w, h, planes, bpp] = [1, 2, 3, 4].map(|i| c.w(i) as usize);
    let (planes, bpp) = (planes & 0xFF, bpp & 0xFF);
    let (mask, colors) = (c.ptr(5), c.ptr(6));
    if mask == 0 || colors == 0 || w == 0 || h == 0 || w > 256 || h > 256 || planes * bpp > 32 {
        return 0;
    }
    let bytes = |p: u32, bits: usize, planes: usize| unsafe {
        std::slice::from_raw_parts(p as usize as *const u8, (w * bits).div_ceil(16) * 2 * planes * h)
    };
    icon_from_bits(w, h, planes, bpp, bytes(mask, 1, 1), bytes(colors, bpp, planes)).map_or(0, cursor::add_icon)
}

fn get_keyboard_state(c: &mut Call) -> u32 {
    if c.ptr(0) != 0 {
        unsafe { *(c.ptr(0) as usize as *mut [u8; 256]) = user32::keyboard_state() };
    }
    0
}

fn set_keyboard_state(c: &mut Call) -> u32 {
    if c.ptr(0) != 0 {
        user32::set_keyboard_state(unsafe { &*(c.ptr(0) as usize as *const [u8; 256]) });
    }
    0
}

/// The text cursor is not drawn; programs only get back where they put it.
static CARET: Mutex<(u16, u16)> = Mutex::new((0, 0));

fn set_caret_pos(c: &mut Call) -> u32 {
    *CARET.lock().unwrap() = (c.w(0), c.w(1));
    0
}

fn get_caret_pos(c: &mut Call) -> u32 {
    let (x, y) = *CARET.lock().unwrap();
    if c.ptr(0) != 0 {
        unsafe {
            wr16(c.ptr(0), x);
            wr16(c.ptr(0) + 2, y);
        }
    }
    0
}

// ---- messages and hooks ---------------------------------------------------------------------

/// Where the pointer was in the last message that the program got.
static POSITION: Mutex<u32> = Mutex::new(0);

/// When that message came.
static TIME: Mutex<u32> = Mutex::new(0);

pub(crate) fn remember_position(time: u32, x: u32, y: u32) {
    *TIME.lock().unwrap() = time;
    *POSITION.lock().unwrap() = pack(x as u16, y as u16);
}

fn get_message_pos(_c: &mut Call) -> u32 {
    *POSITION.lock().unwrap()
}

fn get_message_time(_c: &mut Call) -> u32 {
    *TIME.lock().unwrap()
}

/// PostAppMessage(task, message, wParam, lParam): the only task is the program.
fn post_app_message(c: &mut Call) -> u32 {
    user32::post_message(0, c.w(1) as u32, c.w(2) as u32, c.l(3)) as u32
}

fn get_input_state(_c: &mut Call) -> u32 {
    user32::input_waiting() as u32
}

fn wait_message(_c: &mut Call) -> u32 {
    if hook(WH_JOURNALPLAYBACK).is_some() {
        return 0; // there is one to play
    }
    user32::wait_message();
    0
}

const WH_JOURNALPLAYBACK: i16 = 1;
const WH_KEYBOARD: i16 = 2;
const WH_GETMESSAGE: i16 = 3;

const WH_CALLWNDPROC: i16 = 4;
const WH_CBT: i16 = 5;

/// Shows a message to the hook of type WH_CALLWNDPROC, but not the ones that the hook itself sends.
fn sending(hwnd: u32, msg: u32, w: u32, l: u32) {
    static INSIDE: AtomicBool = AtomicBool::new(false);
    let Some(proc16) = hook(WH_CALLWNDPROC) else { return };
    if !INSIDE.swap(true, Ordering::Relaxed) {
        crate::user::message::show_sent(proc16, hwnd, msg, w, l);
        INSIDE.store(false, Ordering::Relaxed);
    }
}

/// The hooks installed, the last ones at the end: number, type and procedure.
static HOOKS: Mutex<Vec<(u32, i16, u32)>> = Mutex::new(Vec::new());

/// Installs a hook; returns its number and the procedure of the same type that was there.
fn add_hook(kind: i16, procedure: u32) -> (u32, u32) {
    static NEXT: AtomicU32 = AtomicU32::new(0x5A00_0001);
    let mut all = HOOKS.lock().unwrap();
    let before = all.iter().rfind(|h| h.1 == kind).map_or(0, |h| h.2);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    all.push((number, kind, procedure));
    if kind == WH_CALLWNDPROC {
        user32::set_sending_hook(Some(sending));
    }
    (number, before)
}

/// Returns the procedure that was there, which the new one passes to DefHookProc. Types other than the keyboard, its
/// playback, the messages (also the ones sent) and the creation of windows are kept but never called.
fn set_windows_hook(c: &mut Call) -> u32 {
    add_hook(c.s(0), c.l(1)).1
}

/// SetWindowsHookEx(type, procedure, instance, task): returns the number of the hook.
fn set_windows_hook_ex(c: &mut Call) -> u32 {
    add_hook(c.s(0), c.l(1)).0
}

fn remove_hook(which: impl Fn(&(u32, i16, u32)) -> bool) -> u32 {
    let mut all = HOOKS.lock().unwrap();
    let found = all.iter().rposition(which);
    let found = found.map(|i| all.remove(i)).is_some() as u32;
    if !all.iter().any(|h| h.1 == WH_CALLWNDPROC) {
        user32::set_sending_hook(None);
    }
    found
}

fn unhook_windows_hook(c: &mut Call) -> u32 {
    remove_hook(|h| h.1 == c.s(0) && h.2 == c.l(1))
}

fn unhook_windows_hook_ex(c: &mut Call) -> u32 {
    remove_hook(|h| h.0 == c.l(0))
}

/// CallNextHookEx(hook, code, wParam, lParam)
fn call_next_hook_ex(c: &mut Call) -> u32 {
    let next = {
        let all = HOOKS.lock().unwrap();
        let at = all.iter().position(|h| h.0 == c.l(0)).unwrap_or(0);
        all[..at].iter().rfind(|h| h.1 == all[at].1).map(|h| h.2)
    };
    next.map_or(0, |f| trans_call(f, &[c.w(1), c.w(2), (c.l(3) >> 16) as u16, c.l(3) as u16]))
}

/// The procedure to call for a type of hook.
fn hook(kind: i16) -> Option<u32> {
    HOOKS.lock().unwrap().iter().rfind(|h| h.1 == kind).map(|h| h.2)
}

/// Takes the next key from the hook of type WH_JOURNALPLAYBACK, with which SendKeys of Visual Basic presses keys, and
/// puts it among the messages. The hook removes itself after the last one. The mouse is not played, nor the waits.
pub(crate) fn play_journal() {
    const HC_GETNEXT: u16 = 1;
    const HC_SKIP: u16 = 2;
    static INSIDE: AtomicBool = AtomicBool::new(false);
    let Some(proc16) = hook(WH_JOURNALPLAYBACK) else { return };
    if INSIDE.swap(true, Ordering::Relaxed) {
        return;
    }
    // EVENTMSG: message, key, repeat count and time
    if let Some(block) = kernel::global_alloc(10) {
        trans_call(proc16, &[HC_GETNEXT, 0, block, 0]);
        let p = kernel::global_info(block).unwrap().0;
        let (msg, key) = unsafe { (rdu16(p), rdu16(p + 2) & 0xFF) };
        kernel::global_free(block);
        match msg {
            0x100 | 0x104 => user32::play_key(key as u32, true), // WM_KEYDOWN, WM_SYSKEYDOWN
            0x101 | 0x105 => user32::play_key(key as u32, false),
            _ => {}
        }
        trans_call(proc16, &[HC_SKIP, 0, 0, 0]);
    }
    INSIDE.store(false, Ordering::Relaxed);
}

/// Tells the hook of type WH_CBT, which libraries of classes use, about a new window. False: it refuses the window.
pub(crate) fn creating(window: u32, create_struct: u32) -> bool {
    const HCBT_CREATEWND: u16 = 3;
    let Some(proc16) = hook(WH_CBT) else { return true };
    let Some(block) = kernel::global_alloc(8) else { return true };
    let refused = crate::user::message::with_create_struct(create_struct, |far_struct| {
        // CBT_CREATEWND: the CREATESTRUCT and the window that this one goes after
        unsafe { crate::user::wr32(kernel::global_info(block).unwrap().0, far_struct) };
        trans_call(proc16, &[HCBT_CREATEWND, window as u16, block, 0]) as u16 != 0
    });
    kernel::global_free(block);
    !refused
}

/// DefHookProc(code, wParam, lParam, address of the next procedure)
fn def_hook_proc(c: &mut Call) -> u32 {
    let next = c.ptr(3);
    let next = if next == 0 { 0 } else { unsafe { rdu16(next) as u32 | (rdu16(next + 2) as u32) << 16 } };
    if next == 0 { 0 } else { trans_call(next, &[c.w(0), c.w(1), (c.l(2) >> 16) as u16, c.l(2) as u16]) }
}

/// Shows a message (a far pointer to it) to the hooks. False: a hook does not let the program have it.
pub(crate) fn filter_message(message: u32, removed: bool) -> bool {
    let p = far_to_linear(message);
    if p == 0 {
        return true;
    }
    if let Some(proc16) = hook(WH_GETMESSAGE) {
        trans_call(proc16, &[0, removed as u16, (message >> 16) as u16, message as u16]);
    }
    // WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP
    if let (Some(proc16), 0x100 | 0x101 | 0x104 | 0x105) = (hook(WH_KEYBOARD), unsafe { rdu16(p + 2) }) {
        let code = if removed { 0 } else { 3 }; // HC_ACTION, HC_NOREMOVE
        let (key, low, high) = unsafe { (rdu16(p + 4), rdu16(p + 6), rdu16(p + 8)) };
        return trans_call(proc16, &[code, key, high, low]) as u16 == 0;
    }
    true
}

// ---- clipboard ------------------------------------------------------------------------------

const CF_BITMAP: u16 = 2;
const CF_PALETTE: u16 = 9;

/// Of the program only: format and handle of each thing in it.
static CLIPBOARD: Mutex<BTreeMap<u16, u16>> = Mutex::new(BTreeMap::new());

fn discard(format: u16, handle: u16) {
    if matches!(format, CF_BITMAP | CF_PALETTE) {
        gdi::DeleteObject(handle as u32);
    } else {
        kernel::global_free(handle);
    }
}

fn empty_clipboard(_c: &mut Call) -> u32 {
    let all = std::mem::take(&mut *CLIPBOARD.lock().unwrap());
    all.into_iter().for_each(|(format, handle)| discard(format, handle));
    1
}

fn set_clipboard_data(c: &mut Call) -> u32 {
    let (format, handle) = (c.w(0), c.w(1));
    let before = CLIPBOARD.lock().unwrap().insert(format, handle);
    if let Some(old) = before.filter(|old| *old != handle) {
        discard(format, old);
    }
    handle as u32
}

fn get_clipboard_data(c: &mut Call) -> u32 {
    CLIPBOARD.lock().unwrap().get(&c.w(0)).copied().unwrap_or(0) as u32
}

/// GetPriorityClipboardFormat(list, count): the first format of the list that there is, -1 when there is none of them, 0
/// when there is nothing at all.
fn get_priority_clipboard_format(c: &mut Call) -> u32 {
    let (all, p) = (CLIPBOARD.lock().unwrap(), c.ptr(0));
    if p == 0 || all.is_empty() {
        return 0;
    }
    let mut asked = (0..c.s(1).max(0) as u32).map(|i| unsafe { rdu16(p + i * 2) });
    asked.find(|format| all.contains_key(format)).map_or(0xFFFF, u32::from)
}

fn is_clipboard_format_available(c: &mut Call) -> u32 {
    CLIPBOARD.lock().unwrap().contains_key(&c.w(0)) as u32
}

/// WNetGetConnection: no drive is of the network.
fn wnet_get_connection(_c: &mut Call) -> u32 {
    const WN_NOT_CONNECTED: u32 = 0x30;
    WN_NOT_CONNECTED
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "USER", name: "SETCLASSLONG", sig: "wwl", f: set_class_long },
    Impl { module: "USER", name: "GETNEXTDLGGROUPITEM", sig: "www", f: get_next_dlg_group_item },
    Impl { module: "USER", name: "ENUMWINDOWS", sig: "ll", f: enum_windows },
    Impl { module: "USER", name: "ENUMCHILDWINDOWS", sig: "wll", f: enum_child_windows },
    Impl { module: "USER", name: "MAPWINDOWPOINTS", sig: "wwpw", f: map_window_points },
    Impl { module: "USER", name: "GETDCEX", sig: "wwl", f: get_dc_ex },
    Impl { module: "USER", name: "REDRAWWINDOW", sig: "wpww", f: redraw_window },
    Impl { module: "USER", name: "SHOWSCROLLBAR", sig: "www", f: show_scroll_bar },
    Impl { module: "USER", name: "DEFFRAMEPROC", sig: "wwwwl", f: def_frame_proc },
    Impl { module: "USER", name: "SETSYSCOLORS", sig: "wpp", f: set_sys_colors },
    Impl { module: "USER", name: "SYSTEMPARAMETERSINFO", sig: "wwpw", f: system_parameters_info },
    Impl { module: "USER", name: "GETDOUBLECLICKTIME", sig: "", f: get_double_click_time },
    Impl { module: "USER", name: "FLASHWINDOW", sig: "ww", f: zero },
    Impl { module: "USER", name: "GETMENUSTATE", sig: "www", f: get_menu_state },
    Impl { module: "USER", name: "GETMENUSTRING", sig: "wwpww", f: get_menu_string },
    Impl { module: "USER", name: "GETMENUITEMID", sig: "ww", f: get_menu_item_id },
    Impl { module: "USER", name: "GETMENUCHECKMARKDIMENSIONS", sig: "", f: get_menu_check_mark_dimensions },
    Impl { module: "USER", name: "SETMENUITEMBITMAPS", sig: "wwwww", f: one }, // check marks are always the system's
    Impl { module: "USER", name: "ENDMENU", sig: "", f: end_menu },
    Impl { module: "USER", name: "GETCURSOR", sig: "", f: get_cursor },
    Impl { module: "USER", name: "CREATECURSOR", sig: "wwwwwpp", f: create_cursor },
    Impl { module: "USER", name: "GETMESSAGETIME", sig: "", f: get_message_time },
    Impl { module: "USER", name: "POSTAPPMESSAGE", sig: "wwwl", f: post_app_message },
    Impl { module: "USER", name: "SETWINDOWSHOOKEX", sig: "wlww", f: set_windows_hook_ex },
    Impl { module: "USER", name: "UNHOOKWINDOWSHOOKEX", sig: "l", f: unhook_windows_hook_ex },
    Impl { module: "USER", name: "CALLNEXTHOOKEX", sig: "lwwl", f: call_next_hook_ex },
    Impl { module: "SHELL", name: "ORD11", sig: "wwpw", f: zero }, // DragQueryFile: nothing is ever dropped
    Impl { module: "SHELL", name: "ORD12", sig: "w", f: zero },    // DragFinish
    Impl { module: "USER", name: "BUTTONPROC", sig: "wwwl", f: button_proc },
    Impl { module: "USER", name: "EDITPROC", sig: "wwwl", f: edit_proc },
    Impl { module: "USER", name: "LISTBOXPROC", sig: "wwwl", f: listbox_proc },
    Impl { module: "USER", name: "COMBOBOXPROC", sig: "wwwl", f: combobox_proc },
    Impl { module: "USER", name: "SCROLLBARPROC", sig: "wwwl", f: scrollbar_proc },
    Impl { module: "USER", name: "STATICPROC", sig: "wwwl", f: static_proc },
    Impl { module: "USER", name: "GETCLASSNAME", sig: "wpw", f: get_class_name },
    Impl { module: "USER", name: "GETCLASSLONG", sig: "ww", f: get_class_long },
    Impl { module: "USER", name: "UNREGISTERCLASS", sig: "lw", f: unregister_class },
    Impl { module: "USER", name: "GETWINDOW", sig: "ww", f: get_window },
    Impl { module: "USER", name: "GETNEXTWINDOW", sig: "ww", f: get_window },
    Impl { module: "USER", name: "ISWINDOWVISIBLE", sig: "w", f: is_window_visible },
    Impl { module: "USER", name: "GETLASTACTIVEPOPUP", sig: "w", f: get_last_active_popup },
    Impl { module: "USER", name: "BRINGWINDOWTOTOP", sig: "w", f: bring_window_to_top },
    Impl { module: "USER", name: "WINDOWFROMPOINT", sig: "l", f: window_from_point },
    Impl { module: "USER", name: "CHILDWINDOWFROMPOINT", sig: "wl", f: child_window_from_point },
    Impl { module: "USER", name: "GETWINDOWTASK", sig: "w", f: get_window_task },
    Impl { module: "USER", name: "GETDESKTOPHWND", sig: "", f: get_desktop_hwnd },
    Impl { module: "USER", name: "GETWINDOWTEXTLENGTH", sig: "w", f: get_window_text_length },
    Impl { module: "USER", name: "ADJUSTWINDOWRECT", sig: "plw", f: adjust_window_rect },
    Impl { module: "USER", name: "BEGINDEFERWINDOWPOS", sig: "w", f: begin_defer_window_pos },
    Impl { module: "USER", name: "DEFERWINDOWPOS", sig: "wwwwwwww", f: defer_window_pos },
    Impl { module: "USER", name: "ENDDEFERWINDOWPOS", sig: "w", f: end_defer_window_pos },
    Impl { module: "USER", name: "ARRANGEICONICWINDOWS", sig: "w", f: zero }, // the desktop arranges them
    Impl { module: "USER", name: "GETUPDATERECT", sig: "wpw", f: get_update_rect },
    Impl { module: "USER", name: "SCROLLWINDOW", sig: "wwwpp", f: scroll_window },
    Impl { module: "USER", name: "SETPROP", sig: "wlw", f: set_prop },
    Impl { module: "USER", name: "GETPROP", sig: "wl", f: get_prop },
    Impl { module: "USER", name: "REMOVEPROP", sig: "wl", f: remove_prop },
    Impl { module: "USER", name: "CHECKDLGBUTTON", sig: "www", f: check_dlg_button },
    Impl { module: "USER", name: "CHECKRADIOBUTTON", sig: "wwww", f: check_radio_button },
    Impl { module: "USER", name: "ISDLGBUTTONCHECKED", sig: "ww", f: is_dlg_button_checked },
    Impl { module: "USER", name: "GETNEXTDLGTABITEM", sig: "www", f: get_next_dlg_tab_item },
    Impl { module: "USER", name: "CREATEDIALOGINDIRECTPARAM", sig: "wpwll", f: create_dialog_indirect_param },
    Impl { module: "USER", name: "DLGDIRLIST", sig: "wpwww", f: dlg_dir_list },
    Impl { module: "USER", name: "ADJUSTWINDOWRECTEX", sig: "plwl", f: adjust_window_rect },
    Impl { module: "USER", name: "DLGDIRSELECTEX", sig: "wpww", f: dlg_dir_select_ex },
    Impl { module: "USER", name: "DLGDIRSELECT", sig: "wpw", f: dlg_dir_select },
    Impl { module: "USER", name: "DLGDIRLISTCOMBOBOX", sig: "wpwww", f: dlg_dir_list },
    Impl { module: "USER", name: "DLGDIRSELECTCOMBOBOXEX", sig: "wpww", f: dlg_dir_select_ex },
    Impl { module: "USER", name: "DLGDIRSELECTCOMBOBOX", sig: "wpw", f: dlg_dir_select },
    Impl { module: "USER", name: "CREATEMENU", sig: "", f: create_menu },
    Impl { module: "USER", name: "CREATEPOPUPMENU", sig: "", f: create_menu },
    Impl { module: "USER", name: "DESTROYMENU", sig: "w", f: destroy_menu },
    Impl { module: "USER", name: "APPENDMENU", sig: "wwwp", f: append_menu },
    Impl { module: "USER", name: "REMOVEMENU", sig: "www", f: remove_menu },
    Impl { module: "USER", name: "CHANGEMENU", sig: "wwpww", f: change_menu },
    Impl { module: "USER", name: "SETMENU", sig: "ww", f: set_menu },
    Impl { module: "USER", name: "GETSYSTEMMENU", sig: "ww", f: get_system_menu },
    Impl { module: "USER", name: "TRACKPOPUPMENU", sig: "wwwwwwp", f: track_popup_menu },
    Impl { module: "USER", name: "SHOWCURSOR", sig: "w", f: show_cursor },
    Impl { module: "USER", name: "SETCURSORPOS", sig: "ww", f: set_cursor_pos },
    Impl { module: "USER", name: "GETCAPTURE", sig: "", f: get_capture },
    Impl { module: "USER", name: "DRAWICON", sig: "wwww", f: draw_icon },
    Impl { module: "USER", name: "CREATEICON", sig: "wwwwwpp", f: create_icon },
    Impl { module: "USER", name: "DESTROYICON", sig: "w", f: one }, // icons are kept: the same one can be loaded again
    Impl { module: "USER", name: "GETKEYBOARDSTATE", sig: "p", f: get_keyboard_state },
    Impl { module: "USER", name: "SETKEYBOARDSTATE", sig: "p", f: set_keyboard_state },
    Impl { module: "USER", name: "SETCARETPOS", sig: "ww", f: set_caret_pos },
    Impl { module: "USER", name: "GETCARETPOS", sig: "p", f: get_caret_pos },
    Impl { module: "USER", name: "GETMESSAGEPOS", sig: "", f: get_message_pos },
    Impl { module: "USER", name: "GETINPUTSTATE", sig: "", f: get_input_state },
    Impl { module: "USER", name: "WAITMESSAGE", sig: "", f: wait_message },
    Impl { module: "USER", name: "SETMESSAGEQUEUE", sig: "w", f: one }, // the queue has no limit
    Impl { module: "USER", name: "SETWINDOWSHOOK", sig: "wl", f: set_windows_hook },
    Impl { module: "USER", name: "UNHOOKWINDOWSHOOK", sig: "wl", f: unhook_windows_hook },
    Impl { module: "USER", name: "DEFHOOKPROC", sig: "wwlp", f: def_hook_proc },
    Impl { module: "USER", name: "OPENCLIPBOARD", sig: "w", f: one },
    Impl { module: "USER", name: "CLOSECLIPBOARD", sig: "", f: one },
    Impl { module: "USER", name: "EMPTYCLIPBOARD", sig: "", f: empty_clipboard },
    Impl { module: "USER", name: "SETCLIPBOARDDATA", sig: "ww", f: set_clipboard_data },
    Impl { module: "USER", name: "GETCLIPBOARDDATA", sig: "w", f: get_clipboard_data },
    Impl { module: "USER", name: "GETPRIORITYCLIPBOARDFORMAT", sig: "pw", f: get_priority_clipboard_format },
    Impl { module: "USER", name: "ISCLIPBOARDFORMATAVAILABLE", sig: "w", f: is_clipboard_format_available },
    Impl { module: "USER", name: "SETSYSMODALWINDOW", sig: "w", f: zero }, // other programs keep working
    Impl { module: "USER", name: "GETSYSMODALWINDOW", sig: "", f: zero },
    Impl { module: "USER", name: "EXITWINDOWS", sig: "lw", f: crate::api::more::exit_windows },
    Impl { module: "USER", name: "WNETGETCONNECTION", sig: "ppp", f: wnet_get_connection },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_match_as_in_dos() {
        assert!(
            matches_pattern("CITY.CTY", "*.cty") && matches_pattern("readme", "*.*") && matches_pattern("a1.b", "a?.b")
        );
        assert!(!matches_pattern("CITY.CTX", "*.cty") && !matches_pattern("ab1.b", "a?.b"));
    }

    #[test]
    fn a_list_of_the_drives_has_no_files() {
        let here = std::env::temp_dir().join(format!("drives-{}", std::process::id()));
        std::fs::create_dir_all(&here).unwrap();
        std::fs::write(here.join("SAVED.GAM"), "").unwrap();
        let list = |attributes| file_list(&here, "*.*", attributes);
        assert_eq!(list(0), ["saved.gam"]);
        assert_eq!(list(0x4000)[0], "[-c-]");
        assert_eq!(list(0x4001)[..2], ["saved.gam", "[-c-]"]);
        std::fs::remove_dir_all(here).unwrap();
    }

    #[test]
    fn names_of_lists_become_paths() {
        assert_eq!(chosen("[-c-]"), ("c:".into(), true));
        assert_eq!(chosen("[cities]"), ("cities\\".into(), true));
        assert_eq!((chosen("rio.cty"), chosen("readme")), (("rio.cty".into(), false), ("readme.".into(), false)));
    }

    #[test]
    fn icons_come_in_planes_or_packed() {
        // two pixels: blue (1) opaque and white (15) transparent
        let mask = [0b0100_0000, 0];
        let packed = icon_from_bits(2, 1, 1, 4, &mask, &[0x1F, 0]).unwrap();
        let planes = icon_from_bits(2, 1, 4, 1, &mask, &[0xC0, 0, 0x40, 0, 0x40, 0, 0x40, 0]).unwrap();
        assert!(packed == planes);
        assert_eq!((packed.px, packed.opaque), (vec![0x800000, 0xFFFFFF], vec![true, false]));
    }
}
