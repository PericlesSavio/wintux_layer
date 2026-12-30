//! What a window and its class keep: the title, the procedure, the parent and the numbers of the program.

use super::*;

pub fn set_text(hwnd: u32, text: String) {
    touch();
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        w.title = text;
        w.selection = None;
        w.need_paint |= shows_text_inside(w.kind, w.style);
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

#[allow(non_snake_case)]
pub extern "stdcall" fn GetMenu(hwnd: u32) -> u32 {
    STATE.lock().unwrap().windows.get(&hwnd).map_or(0, |w| w.menu)
}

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
    windows::front_to_back(&STATE.lock().unwrap())
}

/// WNDCLASS of a class registered by the program.
pub fn class_info(name: &str) -> Option<[u32; 10]> {
    STATE.lock().unwrap().classes.get(name).map(|c| c.raw)
}

/// Window procedure of a window (0 = the system's own), and whether it is a dialog box with a dialog procedure.
pub fn wndproc(hwnd: u32) -> (u32, bool) {
    STATE.lock().unwrap().windows.get(&hwnd).map_or((0, false), |w| (w.proc_, w.dlgproc != 0))
}

/// Class name of a window ("" if it does not exist).
pub fn class_of(hwnd: u32) -> String {
    STATE.lock().unwrap().windows.get(&hwnd).map(|w| w.class.clone()).unwrap_or_default()
}
