//! Dialog boxes: the loop of the ones that stop the program, message boxes and the box to choose a file.

use super::*;

/// DefDlgProc: the dialog's DLGPROC sees the message first; if it returns 0 (not handled), the
/// system defaults apply.
pub fn def_dlg_proc(hwnd: u32, msg: u32, w: u32, l: u32) -> u32 {
    let (dp, is16) = STATE.lock().unwrap().windows.get(&hwnd).map_or((0, false), |win| (win.dlgproc, win.is_dialog16));
    if msg == WM_INITDIALOG {
        crate::user::file_box::prepare(hwnd);
    }
    // as in Windows, the dialog procedure only takes part after the window is made
    if dp != 0 && !matches!(msg, WM_NCCREATE | WM_CREATE) {
        let mut r = call_proc(is16, dp, hwnd, msg, w, l);
        if is16 {
            r &= 0xFFFF; // DlgProc returns BOOL (AX only); DX is garbage
        }
        if msg == WM_INITDIALOG {
            crate::user::file_box::tell_folder(hwnd);
        }
        if r != 0 || msg == WM_INITDIALOG {
            return r;
        }
    }
    if crate::user::file_box::message(hwnd, msg, w) {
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

/// The keyboard goes to a dialog box that opens, unless it already chose one of its controls.
pub fn focus_dialog(dlg: u32) {
    let focus = STATE.lock().unwrap().focus;
    if focus != dlg && IsChild(dlg, focus) == 0 {
        STATE.lock().unwrap().focus = dlg;
    }
}

/// A dialog box created already visible appears once WM_INITDIALOG has run. For the others, this waits until the program
/// shows them, as it may take over the box before that, as Outpost does to have a black one.
pub fn erase_dialog(dlg: u32) {
    let pending =
        STATE.lock().unwrap().windows.get_mut(&dlg).is_some_and(|w| w.visible && std::mem::take(&mut w.need_erase));
    if pending {
        erase(dlg);
    }
}

/// Buttons of a message box, by the low 4 bits of its type (MB_OK, MB_OKCANCEL, ...): (id, text).
pub(super) fn box_buttons(kind: u32) -> &'static [(u32, &'static str)] {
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
pub(super) static ANSWER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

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
                crate::host::crash::report(
                    "none, the program showed a message",
                    "",
                    crate::cpu::trans::program_position(),
                );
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

pub(super) extern "stdcall" fn msgbox_proc(hwnd: u32, msg: u32, w: u32, _l: u32) -> u32 {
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
pub(super) fn centered(w: i32, h: i32) -> (i32, i32) {
    let s = STATE.lock().unwrap();
    let (x, y, ow, oh) = match s.windows.get(&s.active).filter(|a| a.visible && !a.minimized) {
        Some(a) => (a.x, a.y, a.w, a.h),
        None => (0, 0, desktop_w() as i32, desktop_h() as i32),
    };
    (x + (ow - w) / 2, y + (oh - h) / 2)
}

/// The modal window of MessageBox: the text, one static per line, and the buttons under it.
pub(super) fn message_dialog(parent: u32, title: &str, text: &str, buttons: &[(u32, &str)], default: u32) -> i32 {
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

/// Runs a dialog until EndDialog and destroys it; 0 when the program is quitting.
pub fn run_modal(dlg: u32) -> i32 {
    cancel_capture(dlg);
    // the owner does not take input while the dialog box is open
    let owner = GetParent(dlg);
    let was_enabled = owner != 0 && EnableWindow(owner, 0) == 0;
    let result = modal_loop(dlg);
    if was_enabled {
        EnableWindow(owner, 1);
    }
    result
}

/// A window that holds the mouse is told to let it go when a dialog box opens: Klotski opens its messages with the mouse
/// held, and no click would reach their buttons.
pub(super) fn cancel_capture(dlg: u32) {
    let held = {
        let s = STATE.lock().unwrap();
        s.capture != 0 && s.capture != dlg && !is_descendant(&s, s.capture, dlg)
    };
    if held {
        let window = STATE.lock().unwrap().capture;
        send(window, WM_CANCELMODE, 0, 0);
    }
}

pub(super) fn modal_loop(dlg: u32) -> i32 {
    loop {
        // the program may have destroyed the box instead of ending it
        let Some(ended) = STATE.lock().unwrap().windows.get(&dlg).map(|w| w.ended) else { return 0 };
        if let Some(r) = ended {
            destroy(dlg);
            return r;
        }
        match next_message(true) {
            Some(m) if m.message == WM_QUIT => {
                destroy(dlg);
                STATE.lock().unwrap().quit = Some(m.wparam); // it is for the main loop, which it ends
                return 0;
            }
            Some(m) => deliver(m),
            None => idle(),
        }
    }
}

pub(super) static FILE_PICK: Mutex<Option<String>> = Mutex::new(None);

pub(super) fn child_text(dlg: u32, id: u32) -> String {
    find_child(dlg, id).and_then(|c| STATE.lock().unwrap().windows.get(&c).map(|w| w.title.clone())).unwrap_or_default()
}

/// File dialog procedure (native): OK/Cancel, selection and double click on the list.
pub(super) extern "stdcall" fn filedlg_proc(hwnd: u32, msg: u32, w: u32, _l: u32) -> u32 {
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

pub(super) fn find_child(dlg: u32, id: u32) -> Option<u32> {
    STATE.lock().unwrap().windows.iter().find(|(_, w)| w.parent == dlg && w.id == id).map(|(&h, _)| h)
}

#[allow(non_snake_case)]
pub extern "stdcall" fn GetDlgItem(dlg: u32, id: u32) -> u32 {
    find_child(dlg, id).unwrap_or(0)
}

#[allow(non_snake_case)]
pub extern "stdcall" fn GetDlgCtrlID(hwnd: u32) -> i32 {
    STATE.lock().unwrap().windows.get(&hwnd).map_or(0, |w| w.id as i32)
}

#[allow(non_snake_case)]
pub extern "stdcall" fn GetDialogBaseUnits() -> u32 {
    let (x, y) = DLU;
    ((y as u32) << 16) | x as u32
}
