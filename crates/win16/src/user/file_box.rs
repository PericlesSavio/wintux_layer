//! The boxes to open and save files (`COMMDLG`) that a program changes: its own template and a procedure of its own,
//! which sees the messages first. This does what the ones of Windows do for the controls that the template has. When the
//! program changes nothing, the box is the one of `gui`.

use crate::api::far_to_linear;
use crate::gui::text::to_ansi;
use crate::gui::user as user32;
use crate::gui::wm::{WM_COMMAND, WM_DRAWITEM};
use crate::host::files;
use crate::kernel;
use crate::kernel::kernel_ext;
use crate::program::ne::ResKey;
use crate::user::window;
use crate::user::{create_dialog16, rd32, rdu16, wr32};
use std::sync::Mutex;

const ENABLE_HOOK: u32 = 0x20;
const ENABLE_TEMPLATE: u32 = 0x40;

// the controls, as in DLGS.H
const FILE_NAME: u32 = 1152;
const FILES: u32 = 1120;
const FOLDERS: u32 = 1121;
const FILTERS: u32 = 1136;
const DRIVES: u32 = 1137;
const PATH: u32 = 1088;

struct FileBox {
    dlg: u32,
    /// Its OPENFILENAME.
    data: u32,
    /// What the list of files shows, such as `*.SAV;*.TXT`.
    pattern: String,
}

/// The boxes that are open, the front one last. The dialog box of a new one is still 0.
static OPEN: Mutex<Vec<FileBox>> = Mutex::new(Vec::new());

/// The box for an OPENFILENAME (`far`), or `None` if the program did not change it. Its answer is whether a file was
/// chosen, already written there.
pub fn show(far: u32) -> Option<bool> {
    let data = far_to_linear(far);
    let (instance, flags, hook, template) =
        unsafe { (rdu16(data + 6), rd32(data + 48), rd32(data + 64), rd32(data + 68)) };
    if flags & ENABLE_TEMPLATE == 0 {
        return None;
    }
    let template = kernel_ext::resource_bytes(instance, &ResKey::Id(5), &kernel_ext::key_of_far(template))?;
    let block = kernel::global_alloc(template.len() as u32)?;
    let (base, _) = kernel::global_info(block)?;
    let pattern = filters(data).get(selected_filter(data)).map_or("*.*".into(), |f| f.1.clone());
    OPEN.lock().unwrap().push(FileBox { dlg: 0, data, pattern });
    let dlg = unsafe {
        std::ptr::copy_nonoverlapping(template.as_ptr(), base as usize as *mut u8, template.len());
        let owner = match rdu16(data + 4) as u32 {
            0 => user32::active_window(),
            owner => owner,
        };
        create_dialog16(base, owner, if flags & ENABLE_HOOK != 0 { hook } else { 0 }, far)
    };
    kernel::global_free(block);
    user32::erase_dialog(dlg);
    let answer = dlg != 0 && user32::run_modal(dlg) == 1;
    OPEN.lock().unwrap().pop();
    Some(answer)
}

fn text(p: u32) -> String {
    if p == 0 { String::new() } else { unsafe { user32::cstr(p) } }
}

/// The pairs of name and pattern of an OPENFILENAME.
const CB_GETCURSEL: u32 = 0x147;

fn filters(data: u32) -> Vec<(String, String)> {
    let mut p = far_to_linear(unsafe { rd32(data + 8) });
    let mut next = || {
        let found = text(p);
        p += to_ansi(&found).len() as u32 + 1;
        found
    };
    let mut all = Vec::new();
    while unsafe { rd32(data + 8) } != 0 {
        let name = next();
        if name.is_empty() {
            break;
        }
        all.push((name, next()));
    }
    all
}

fn selected_filter(data: u32) -> usize {
    unsafe { rd32(data + 20) }.max(1) as usize - 1
}

/// The names of files of the chosen filter; nothing without filters.
pub(crate) fn selected_pattern(data: u32) -> String {
    filters(data).into_iter().nth(selected_filter(data)).map(|(_, pattern)| pattern).unwrap_or_default()
}

fn add(control: u32, line: &str) {
    let line = std::ffi::CString::new(to_ansi(line)).unwrap_or_default();
    // inserted at the end: in the order given here, also in lists that sort what is added
    let message = if user32::kind_of(control) == "combobox" { 0x14A } else { 0x181 };
    user32::send(control, message, u32::MAX, line.as_ptr() as u32);
}

fn clear(control: u32) {
    user32::send(control, if user32::kind_of(control) == "combobox" { 0x14B } else { 0x184 }, 0, 0);
}

fn choose(control: u32, item: usize) {
    user32::send(control, if user32::kind_of(control) == "combobox" { 0x14E } else { 0x186 }, item as u32, 0);
}

/// Goes to a folder, and to its drive.
fn enter(folder: &str) -> bool {
    if !files::host_path(folder).is_dir() {
        return false;
    }
    let folder = files::full_path(folder);
    files::set_current_drive(!folder.starts_with("C:"));
    files::set_current(&folder)
}

/// Fills a new box, before the procedure of the program knows about it.
pub fn prepare(dlg: u32) {
    let data = {
        let mut open = OPEN.lock().unwrap();
        let Some(new) = open.last_mut().filter(|b| b.dlg == 0) else { return };
        new.dlg = dlg;
        new.data
    };
    let start = text(far_to_linear(unsafe { rd32(data + 40) }));
    if !start.is_empty() {
        enter(&start);
    }
    let title = text(far_to_linear(unsafe { rd32(data + 44) }));
    if !title.is_empty() {
        user32::set_text(dlg, title);
    }
    let list = user32::GetDlgItem(dlg, FILTERS);
    filters(data).iter().for_each(|(name, _)| add(list, name));
    choose(list, selected_filter(data));
    let drives = user32::GetDlgItem(dlg, DRIVES);
    add(drives, "c:");
    if files::has_cd() {
        add(drives, "d:");
    }
    user32::set_text(user32::GetDlgItem(dlg, FILE_NAME), text(far_to_linear(unsafe { rd32(data + 24) })));
    fill(dlg);
}

/// The lists of the current folder.
fn fill(dlg: u32) {
    let pattern = OPEN.lock().unwrap().iter().find(|b| b.dlg == dlg).map_or(String::new(), |b| b.pattern.clone());
    let here = files::host_path(".");
    let (names, folders) = (user32::GetDlgItem(dlg, FILES), user32::GetDlgItem(dlg, FOLDERS));
    clear(names);
    for one in pattern.split(';') {
        window::file_list(&here, one.trim(), 0).iter().for_each(|name| add(names, name));
    }
    clear(folders);
    let path = files::full_path(".").to_lowercase();
    let above = levels(&path);
    above.iter().enumerate().for_each(|(i, name)| add(folders, &format!("{}{name}", "  ".repeat(i))));
    for name in inside(&here) {
        add(folders, &format!("{}{name}", "  ".repeat(above.len())));
    }
    choose(folders, above.len() - 1);
    choose(user32::GetDlgItem(dlg, DRIVES), files::in_cd() as usize);
    user32::set_text(user32::GetDlgItem(dlg, PATH), path);
}

/// The folders of a path, from the drive on: `c:\`, `games`...
fn levels(path: &str) -> Vec<&str> {
    let (drive, rest) = path.split_at(path.len().min(3));
    std::iter::once(drive).chain(rest.split('\\').filter(|name| !name.is_empty())).collect()
}

fn inside(folder: &std::path::Path) -> Vec<String> {
    const ONLY_FOLDERS: u16 = 0x8010;
    let all = window::file_list(folder, "*.*", ONLY_FOLDERS);
    all.iter().map(|name| name.trim_matches(['[', ']']).to_string()).filter(|name| name != "..").collect()
}

/// The list of folders is drawn by the box itself, not by the program. Some procedures wait for that message to know
/// that the folder is another.
pub fn tell_folder(dlg: u32) {
    let list = user32::GetDlgItem(dlg, FOLDERS);
    if list == 0 || !OPEN.lock().unwrap().iter().any(|b| b.dlg == dlg) {
        return;
    }
    const LISTBOX: u32 = 2;
    const ENTIRE: u32 = 1;
    let hdc = user32::GetDC(list);
    let item = [LISTBOX, FOLDERS, 0, ENTIRE, 0, list, hdc, 0, 0, 0, 0, 0];
    user32::send(dlg, WM_DRAWITEM, FOLDERS, item.as_ptr() as u32);
    user32::ReleaseDC(list, hdc);
}

fn go(dlg: u32, folder: &str) {
    if enter(folder) {
        fill(dlg);
        tell_folder(dlg);
    }
}

/// What the program left for the box to do. Whether there was something.
pub fn message(dlg: u32, msg: u32, w: u32) -> bool {
    const CHANGED: u32 = 1; // in the lists and in the combo boxes
    const DOUBLE_CLICK: u32 = 2;
    let found = OPEN.lock().unwrap().iter().find(|b| b.dlg == dlg).map(|b| b.data);
    let Some(data) = found.filter(|_| msg == WM_COMMAND) else { return false };
    let control = |id: u32| user32::GetDlgItem(dlg, id);
    let selection = |id: u32| {
        let message = if user32::kind_of(control(id)) == "combobox" { CB_GETCURSEL } else { 0x188 };
        user32::send(control(id), message, 0, 0) as usize
    };
    match (w & 0xFFFF, w >> 16) {
        (1, _) => accept(dlg, data),
        (2, _) => drop(user32::EndDialog(dlg, 0)),
        (FILES, code @ (CHANGED | DOUBLE_CLICK)) => {
            let mut name = [0u8; 260];
            if user32::send(control(FILES), 0x189, selection(FILES) as u32, name.as_mut_ptr() as u32) != u32::MAX {
                user32::set_text(control(FILE_NAME), text(name.as_ptr() as u32));
                if code == DOUBLE_CLICK {
                    accept(dlg, data);
                }
            }
        }
        (FOLDERS, DOUBLE_CLICK) => {
            let path = files::full_path(".");
            let (above, item) = (levels(&path), selection(FOLDERS));
            if item < above.len() {
                go(dlg, &format!("{}{}", above[0], above[1..=item].join("\\")));
            } else if let Some(name) = inside(&files::host_path(".")).get(item - above.len()) {
                go(dlg, name);
            }
        }
        (DRIVES, CHANGED) => go(dlg, if selection(DRIVES) == 0 { "C:\\" } else { "D:\\" }),
        (FILTERS, CHANGED) => {
            if let Some((_, pattern)) = filters(data).get(selection(FILTERS)) {
                look_for(dlg, pattern.clone());
            }
        }
        _ => return false,
    }
    true
}

fn look_for(dlg: u32, pattern: String) {
    if let Some(b) = OPEN.lock().unwrap().iter_mut().find(|b| b.dlg == dlg) {
        b.pattern = pattern;
    }
    fill(dlg);
}

/// OK: the name may also be a folder to enter or a pattern to look for.
fn accept(dlg: u32, data: u32) {
    let mut name = vec![0u8; 260];
    unsafe { user32::copy_title(user32::GetDlgItem(dlg, FILE_NAME), name.as_mut_ptr(), 260) };
    let name = text(name.as_ptr() as u32).trim().to_string();
    if name.contains(['*', '?']) {
        look_for(dlg, name);
    } else if !name.is_empty() && files::host_path(&name).is_dir() {
        go(dlg, &name);
    } else if !name.is_empty() {
        // nFilterIndex: programs choose the format of the file by it
        let filter = user32::send(user32::GetDlgItem(dlg, FILTERS), CB_GETCURSEL, 0, 0);
        if (filter as usize) < filters(data).len() {
            unsafe { wr32(data + 20, filter + 1) };
        }
        unsafe { kernel_ext::give_file_name(data, &name, files::full_path) };
        user32::EndDialog(dlg, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_split_in_folders() {
        assert_eq!(levels("c:\\"), ["c:\\"]);
        assert_eq!(levels("c:\\games\\n3w"), ["c:\\", "games", "n3w"]);
    }
}
