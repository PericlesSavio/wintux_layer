//! The life of a window: its class, how it is made, shown and destroyed, and who is active after it.

use super::*;

/// Registers a window class of a Win16 program.
/// `extra`: bytes that the program wants in the class and in each window.
pub fn register_class16(
    name: String,
    proc16: u32,
    (style, extra): (u32, [u32; 2]),
    cursor: u32,
    bg: u32,
    menu_name: u32,
) {
    let mut raw = [0u32; 10];
    raw[0] = style;
    raw[2..4].copy_from_slice(&extra);
    raw[1] = proc16;
    raw[6] = cursor;
    raw[7] = bg;
    raw[8] = menu_name;
    STATE.lock().unwrap().classes.insert(name, Class { proc_: proc16, bg, menu: menu_name, raw, is16: true });
}

/// `dlgproc != 0` creates a dialog window (WM_INITDIALOG comes later; WM_CREATE only for who replaced its procedure).
#[allow(clippy::too_many_arguments)]
pub unsafe fn create_window(
    class: String,
    title: String,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    parent: u32,
    menu: u32,
    inst: u32,
    param: u32,
    dlgproc: u32,
) -> u32 {
    // The owner of a window is always a top-level one: given a child, it is the window where the child is. The owner is
    // what a dialog box disables, and what gets the keyboard back when the box closes.
    let parent = if style & WS_CHILD == 0 { order::top_of(&STATE.lock().unwrap(), parent) } else { parent };
    // the bar of a combo box is only in its list
    let style = match control_kind(&class) {
        "combobox" => style & !scroll::WS_VSCROLL,
        // Windows shows them only while a window inside is beyond the edges, and here they would do nothing
        "mdiclient" => style & !(scroll::WS_VSCROLL | scroll::WS_HSCROLL),
        _ => style,
    };
    let (style, x, y, w, h) = if is_saver() { in_window(style, x, y, w, h) } else { (style, x, y, w, h) };
    if trace() {
        eprintln!("[user32] CreateWindowEx class={class:?} title={title:?} style={style:#x} {x},{y} {w}x{h}")
    }
    // Top-level windows: `menu` is an HMENU; without it the class menu applies.
    let hmenu = if style & WS_CHILD != 0 || dlgproc != 0 {
        0
    } else if menu != 0 && menu::exists(menu) {
        menu
    } else {
        let (cm, c16) = STATE.lock().unwrap().classes.get(&class).map_or((0, false), |c| (c.menu, c.is16));
        if cm == 0 {
            0
        } else if c16 {
            let h = HOOK16.lock().unwrap().menu;
            h.map_or(0, |f| f(cm))
        } else {
            0
        }
    };
    let (hwnd, cs);
    {
        let mut s = STATE.lock().unwrap();
        let proc_ = s.classes.get(&class).map_or(0, |c| c.proc_);
        let is16 = s.classes.get(&class).is_some_and(|c| c.is16)
            || (dlgproc != 0 && DLG16.load(std::sync::atomic::Ordering::Relaxed));
        let n = s.windows.len() as i32;
        let (x, y) = if x == CW_USEDEFAULT { (100 + 30 * n, 80 + 30 * n) } else { (x, y) };
        let (w, h) = if w == CW_USEDEFAULT { (400, 300) } else { (w, h) };
        let framed = style_of_frame(control_kind(&class), proc_, style);
        let (mut cw, mut ch) = client_size(framed, hmenu != 0, w, h);
        let line = 2 * child_frame(control_kind(&class), proc_, style);
        (cw, ch) = ((cw - line).max(0), (ch - line).max(0));
        if proc_ != 0 {
            cw = (cw - if style & scroll::WS_VSCROLL != 0 { scroll::SIZE } else { 0 }).max(0);
            ch = (ch - if style & scroll::WS_HSCROLL != 0 { scroll::SIZE } else { 0 }).max(0);
        }
        let st = &mut *s;
        hwnd = crate::gui::next_handle(&mut st.next_hwnd, 0x0100, |h| st.windows.contains_key(&h));
        if hwnd == 0 {
            return 0;
        }
        s.z_next += 1;
        let z = s.z_next;
        s.windows.insert(
            hwnd,
            Window {
                kind: control_kind(&class),
                class,
                proc_,
                grip: 0,
                style,
                x,
                y,
                w,
                h,
                cw,
                ch,
                parent,
                id: menu,
                is16,
                is_dialog16: DLG16.load(std::sync::atomic::Ordering::Relaxed),
                size_untold: false,
                own_dc: 0,
                z,
                state: 0,
                enabled: true,
                menu: hmenu,
                system_menu: 0,
                longs: BTreeMap::new(),
                dlgproc,
                ended: None,
                title,
                face: text::Face::System,
                own_font: None,
                visible: style & WS_VISIBLE != 0,
                need_paint: style & WS_VISIBLE != 0,
                is_painting: false,
                need_erase: true,
                restore: None,
                minimized: false,
                selection: None,
                scroll: [scroll::Range::NEW, scroll::Range::NEW, scroll::Range { max: 0, ..scroll::Range::NEW }],
                buf: vec![
                    if style & WS_CHILD != 0 && framed & WS_CAPTION != WS_CAPTION {
                        TRANSPARENT
                    } else {
                        0xFFFF_FFFF
                    };
                    (cw * ch) as usize
                ],
            },
        );
        if style & WS_CHILD == 0 {
            // a hidden one only becomes active once it is shown: Outpost makes one for its sound, and a program that is
            // told that it is not the active one goes away
            if style & WS_VISIBLE != 0 || !s.windows.get(&s.active).is_some_and(|w| w.visible) {
                s.active = hwnd;
            }
            if s.focus == 0 || !s.windows.contains_key(&s.focus) {
                s.focus = hwnd;
            }
        }
        touch();
        // CREATESTRUCT
        // CREATESTRUCT; the name and class strings stay alive with it
        let text = |t: &str| {
            Box::leak(std::ffi::CString::new(text::to_ansi(&t.replace('\0', ""))).unwrap().into_boxed_c_str()).as_ptr()
                as u32
        };
        let (name_p, class_p) = {
            let w = s.windows.get(&hwnd).unwrap();
            (text(&w.title), text(&w.class))
        };
        cs = Box::leak(Box::new([
            param, inst, menu, parent, h as u32, w as u32, y as u32, x as u32, style, name_p, class_p, 0u32,
        ]));
    }
    let csp = cs.as_ptr() as u32;
    let creating = HOOK16.lock().unwrap().creating;
    if creating.is_some_and(|f| !help::is_ours(hwnd) && !f(hwnd, csp)) {
        destroy(hwnd);
        return 0;
    }
    if dlgproc != 0 && proc_of(hwnd) == 0 {
        // libraries of classes take over the window at the first message that they see
        let sending = HOOK16.lock().unwrap().sending;
        if let Some(f) = sending {
            f(hwnd, WM_NCCREATE, 0, csp);
        }
        // and then expect the ones that follow
        if proc_of(hwnd) != 0
            && (send(hwnd, WM_NCCREATE, 0, csp) == 0 || send(hwnd, WM_CREATE, 0, csp) as u16 == u16::MAX)
        {
            destroy(hwnd);
            return 0;
        }
        return hwnd;
    }
    if style & (WS_CHILD | WS_POPUP) == 0 && STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.is16) {
        limits(hwnd); // the first message of a main window; some programs prepare themselves there
    }
    if send(hwnd, WM_NCCREATE, 0, csp) == 0 && proc_of(hwnd) != 0 {
        destroy(hwnd);
        return 0;
    }
    if send(hwnd, WM_CREATE, 0, csp) == u32::MAX {
        destroy(hwnd);
        return 0;
    }
    let late = style & (WS_CHILD | WS_POPUP | WS_VISIBLE) == 0;
    if late && let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd).filter(|w| w.is16) {
        w.size_untold = true;
        return hwnd;
    }
    tell_size(hwnd);
    hwnd
}

/// WM_SIZE with the size that the window already has.
fn tell_size(hwnd: u32) {
    let (cw, ch) = with_buf(hwnd, |_, w, h| (w, h)).unwrap_or((0, 0));
    send(hwnd, WM_SIZE, 0, (cw as u32 & 0xFFFF) | ((ch as u32) << 16));
}

/// The window that becomes active when the active one goes away: its owner or, if it has none, the front one.
fn next_active(s: &State, owner: u32) -> u32 {
    if let Some(w) = s.windows.get(&owner).filter(|w| w.visible) {
        return if w.style & WS_CHILD == 0 { owner } else { next_active(s, w.parent) };
    }
    s.windows
        .iter()
        .filter(|(_, w)| w.style & WS_CHILD == 0 && w.visible)
        .max_by_key(|(_, w)| w.z)
        .map_or(0, |(&h, _)| h)
}

/// The active window again, after a hidden one was made.
pub fn keep_active(hwnd: u32) {
    let mut s = STATE.lock().unwrap();
    if s.windows.contains_key(&hwnd) {
        s.active = hwnd;
    }
}

/// The active top-level window.
pub fn active_window() -> u32 {
    STATE.lock().unwrap().active
}

pub fn destroy(hwnd: u32) {
    leave_focus(hwnd);
    tell_destroyed(hwnd);
    remove(hwnd);
}

pub(super) fn children(hwnd: u32) -> Vec<u32> {
    STATE.lock().unwrap().windows.iter().filter(|(_, w)| w.parent == hwnd).map(|(&h, _)| h).collect()
}

/// The keyboard goes from a child window that is about to disappear to its parent.
fn leave_focus(hwnd: u32) {
    let parent = {
        let s = STATE.lock().unwrap();
        let Some(w) = s.windows.get(&hwnd).filter(|w| w.style & WS_CHILD != 0) else { return };
        if s.focus != hwnd && !is_descendant(&s, s.focus, hwnd) {
            return;
        }
        w.parent
    };
    keyboard::SetFocus(parent);
}

fn tell_destroyed(hwnd: u32) {
    send(hwnd, WM_DESTROY, 0, 0);
    for c in children(hwnd) {
        tell_destroyed(c);
    }
}

/// The last message of each window, the children first, and its end.
pub(super) fn remove(hwnd: u32) {
    for c in children(hwnd) {
        remove(c);
    }
    send(hwnd, WM_NCDESTROY, 0, 0);
    let mut s = STATE.lock().unwrap();
    let parent = s.windows.get(&hwnd).map_or(0, |w| w.parent);
    let exposed = expose_below(&mut s, hwnd);
    uncover_behind_child(&mut s, hwnd);
    if let Some(w) = s.windows.remove(&hwnd) {
        gdi32::release_dc(w.own_dc);
        menu::remove(w.menu); // a window takes its menus with it
        menu::remove(w.system_menu);
    }
    // its number may soon belong to another window, which is not to get what was for this one: WAVMIX of F-18 No Fly Zone
    if hwnd != 0 {
        s.queue.retain(|m| m.hwnd != hwnd);
        s.timers.retain(|t| t.hwnd != hwnd);
        s.timer_msgs.retain(|m| m.hwnd != hwnd);
    }
    windows::forget(hwnd);
    listbox::remove(hwnd);
    combo::remove(hwnd);
    if s.focus == hwnd {
        s.focus = if s.windows.contains_key(&parent) { parent } else { 0 }
    }
    if s.active == hwnd {
        s.active = next_active(&s, parent)
    }
    if s.capture == hwnd {
        s.capture = 0
    }
    if s.popup.as_ref().is_some_and(|p| p.owner == hwnd) {
        s.popup = None
    }
    if s.drag.is_some_and(|d| d.0 == hwnd) {
        s.drag = None
    }
    s.scrolling = s.scrolling.filter(|h| h.hwnd != hwnd);
    if s.resize.is_some_and(|r| r.hwnd == hwnd) {
        s.resize = None
    }
    drop(s);
    erase_exposed(exposed);
    touch();
}

#[allow(non_snake_case)]
pub extern "stdcall" fn ShowWindow(hwnd: u32, cmd: u32) -> i32 {
    // SW_MAXIMIZE / SW_SHOWMAXIMIZED, and SW_RESTORE of a maximized window
    let zoomed = STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.restore.is_some());
    if cmd == 3 || (cmd == 9 && zoomed) {
        let was = ShowWindow(hwnd, 1);
        set_maximized(hwnd, cmd == 3);
        return was;
    }
    let changes = |w: &Window| w.is16 && w.visible != (cmd != 0);
    if STATE.lock().unwrap().windows.get(&hwnd).is_some_and(changes) {
        // Visual Basic arranges the other windows of a form when it gets this one
        send(hwnd, WM_SHOWWINDOW, (cmd != 0) as u32, 0);
    }
    let mut s = STATE.lock().unwrap();
    let exposed = if cmd == 0 { expose_below(&mut s, hwnd) } else { Vec::new() };
    if cmd == 0 {
        uncover_behind_child(&mut s, hwnd);
    }
    let Some(w) = s.windows.get_mut(&hwnd) else { return 0 };
    let was = w.visible;
    w.visible = cmd != 0;
    match cmd {
        2 | 6 | 7 => w.minimized = !crate::screen::is_inside(), // SW_SHOWMINIMIZED, SW_MINIMIZE, SW_SHOWMINNOACTIVE
        1 | 3 | 9 => w.minimized = false,                       // SW_SHOWNORMAL, SW_SHOWMAXIMIZED, SW_RESTORE
        _ => {}
    }
    // a dialog box is visible here since it was made, before the program gave it its size and showed it
    let erase_now = w.visible && (!was || w.dlgproc != 0) && (w.is16 || w.is_dialog16) && w.need_erase;
    if w.visible {
        w.need_paint = true;
    }
    if erase_now {
        w.need_erase = false;
    }
    let owner = w.parent;
    if cmd == 0 && s.active == hwnd {
        s.active = next_active(&s, owner);
    }
    // the commands that also activate a window which appears: SW_SHOWNORMAL, SW_SHOWMAXIMIZED, SW_SHOW, SW_RESTORE
    if !was && matches!(cmd, 1 | 3 | 5 | 9) && s.windows[&hwnd].style & WS_CHILD == 0 {
        order::activate(&mut s, hwnd);
    }
    drop(s);
    erase_exposed(exposed);
    if erase_now {
        erase(hwnd);
    }
    let untold = |w: &mut Window| std::mem::take(&mut w.size_untold);
    if cmd != 0 && STATE.lock().unwrap().windows.get_mut(&hwnd).is_some_and(untold) {
        tell_size(hwnd);
    }
    if !was && cmd != 0 {
        add_grip(hwnd);
    }
    touch();
    was as i32
}

/// Whether a point of the screen is in the title bar that a window without one draws by itself.
pub(super) fn own_title_at(hwnd: u32, x: i32, y: i32) -> bool {
    const HTCAPTION: u32 = 2;
    let own = STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| {
        w.is16 && w.enabled && w.style & WS_CHILD == 0 && !surface::has_caption(w) && !w.class.starts_with('#')
    });
    own && send(hwnd, WM_NCHITTEST, 0, (x as u32 & 0xFFFF) | ((y as u32) << 16)) & 0xFFFF == HTCAPTION
}

/// Such title bars were made for 640x480 and are some 8 pixels high, too little to grab today: this layer extends them
/// upwards, to the height of the others.
pub(super) fn add_grip(hwnd: u32) {
    const GRIP: i32 = 12;
    let Some((x, y)) = ({
        let s = STATE.lock().unwrap();
        s.windows.get(&hwnd).filter(|w| w.grip == 0).map(|w| (w.x + w.w / 2, w.y + 3))
    }) else {
        return;
    };
    if !own_title_at(hwnd, x, y) {
        return;
    }
    let mut s = STATE.lock().unwrap();
    let Some(w) = s.windows.get_mut(&hwnd) else { return };
    w.grip = GRIP;
    // room for it at the top of the screen: the windows of the program keep their arrangement
    let down = GRIP - w.y;
    if (1..=GRIP).contains(&down) {
        s.windows.values_mut().filter(|w| w.style & WS_CHILD == 0).for_each(|w| w.y += down);
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn DestroyWindow(hwnd: u32) -> i32 {
    if !STATE.lock().unwrap().windows.contains_key(&hwnd) {
        return 0;
    }
    destroy(hwnd);
    1
}
