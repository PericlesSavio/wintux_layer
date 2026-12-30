//! The windows that the system draws itself: buttons, edit boxes, texts and dialog boxes.

use super::*;

/// The messages of the icon of a text, with their numbers of Win32: from WM_USER on in Win16.
pub const STM_SETICON: u32 = 0x170;
pub const STM_GETICON: u32 = 0x171;
const SS_NOPREFIX: u32 = 0x80;

/// Native classes (dialog, button, static, edit...) without a program WndProc.
pub(super) fn builtin_proc(hwnd: u32, msg: u32, w: u32, l: u32) -> u32 {
    let (class, style, id, parent, cw, ch, title, state, focused) = {
        let s = STATE.lock().unwrap();
        match s.windows.get(&hwnd) {
            Some(win) => (
                if win.kind.is_empty() { win.class.to_ascii_lowercase() } else { win.kind.to_string() },
                win.style,
                win.id,
                win.parent,
                win.cw,
                win.ch,
                win.title.clone(),
                win.state,
                s.focus == hwnd,
            ),
            None => return 0,
        }
    };
    if class == "mdiclient"
        && let Some(r) = mdi::message(hwnd, msg, w, l)
    {
        return r;
    }
    if class == "combobox"
        && let Some(r) = combo::message(hwnd, msg, w, l)
    {
        return r;
    }
    if class == "listbox" {
        if let Some(r) = listbox::message(hwnd, style, cw, ch, msg, w, l) {
            set_state_bit(hwnd, 0, false); // only requests a repaint
            return r;
        }
        if msg == WM_LBUTTONDOWN || msg == WM_LBUTTONDBLCLK {
            let (x, y) = ((l & 0xFFFF) as i16 as i32, (l >> 16) as i16 as i32);
            if let Some(changed) = listbox::click(hwnd, style, cw, ch, x, y) {
                set_state_bit(hwnd, 0, false);
                if style & listbox::LBS_NOTIFY != 0 {
                    let code = if msg == WM_LBUTTONDBLCLK {
                        2
                    } else if changed {
                        1
                    } else {
                        0
                    };
                    if code != 0 {
                        send(parent, WM_COMMAND, (code << 16) | id, hwnd);
                    }
                }
            }
            return 0;
        }
    }
    // Messages that are not painting.
    match (class.as_str(), msg) {
        ("button", WM_LBUTTONDOWN) | ("button", WM_LBUTTONDBLCLK) => {
            button_down(hwnd);
            return 0;
        }
        ("button", WM_LBUTTONUP) => {
            button_up(hwnd, l);
            return 0;
        }
        ("static", STM_SETICON) => {
            set_static_icon(hwnd, w);
            return state;
        }
        ("static", STM_GETICON) => return state,
        ("static" | "button" | "edit" | "listbox" | "combobox", WM_SETFONT) => {
            set_font(hwnd, w);
            return 0;
        }
        ("static" | "button" | "edit" | "listbox" | "combobox", WM_GETFONT) => {
            return STATE.lock().unwrap().windows.get(&hwnd).and_then(|w| w.own_font).map_or(0, |f| f.0);
        }
        ("button", 0xF0) => return state & 1, // BM_GETCHECK
        ("button", 0xF1) => {
            set_state_bit(hwnd, 1, w != 0); // BM_SETCHECK
            return 0;
        }
        ("button", 0xF2) => {
            // BM_GETSTATE: checked (1), pressed (4) and with the keyboard (8)
            let focused = STATE.lock().unwrap().focus == hwnd;
            return state & 1 | (state & 2) << 1 | (focused as u32) << 3;
        }
        ("button", 0xF3) => {
            set_state_bit(hwnd, 2, w != 0); // BM_SETSTATE
            return 0;
        }
        ("edit", WM_LBUTTONDOWN) => {
            set_state_bit(hwnd, EDIT_ALL_SELECTED, false);
            return 0;
        }
        ("edit", 0xB1) => {
            // EM_SETSEL(start, end): only "everything" (0, -1) and "nothing" are kept
            let all = w == 0 && (l as i32 == -1 || l as usize >= title.chars().count());
            set_state_bit(hwnd, EDIT_ALL_SELECTED, all);
            edit::select(hwnd, w, l);
            return 0;
        }
        ("edit", edit::EM_GETSEL) => return edit::selection(hwnd),
        ("edit", edit::EM_REPLACESEL) => {
            // SAFETY: a text of the program, or none.
            let new = if l == 0 { String::new() } else { unsafe { cstr(l) } };
            edit::replace(hwnd, &new);
            return 1;
        }
        ("edit", WM_CHAR) => {
            if !edit::is_read_only(style) {
                edit_char(hwnd, w);
            }
            if edit::has_lines(style) {
                edit::follow(hwnd);
            }
            return 0;
        }
        ("edit", _) if edit::has_lines(style) => {
            if let Some(answer) = edit::message(hwnd, msg, w, l) {
                return answer;
            }
        }
        (DIALOG_CLASS, 0x10) => {
            send(hwnd, WM_COMMAND, 2, 0); // WM_CLOSE on a dialog = IDCANCEL
            return 0;
        }
        _ => {}
    }
    if msg == WM_ERASEBKGND && class == DIALOG_CLASS {
        fill_dialog(hwnd);
        return 1;
    }
    if msg != WM_PAINT
        || !["#32770", "button", "static", "edit", "listbox", "combobox", "scrollbar"].contains(&class.as_str())
    {
        return DefWindowProcA(hwnd, msg, w, l);
    }
    if let Some(win) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        win.need_paint = false;
    }
    let has_prefix = class != "static" || style & SS_NOPREFIX == 0;
    let label = if has_prefix { text::strip_mnemonic(&title) } else { text::to_ansi(&title) };
    let marked = if has_prefix { surface::mnemonic_pos(&title) } else { None };
    let face = face_of(hwnd);
    let text_y = (ch - face.label_h()) / 2;
    let (checked, pressed) = (state & 1 != 0, state & 2 != 0);
    match class.as_str() {
        DIALOG_CLASS => {
            // 16-bit window: the background was already erased in ShowWindow and the game may have drawn over it.
            let is16 = STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.is16);
            if !is16 {
                with_buf(hwnd, |px, _, _| px.fill(draw::GRAY));
            }
        }
        "button" => {
            let kind = style & 0xF;
            if kind == 0xB {
                // BS_OWNERDRAW: the parent draws via WM_DRAWITEM (DRAWITEMSTRUCT).
                let hdc = gdi32::dc_for_window(hwnd);
                if STATE.lock().unwrap().windows.get(&parent).is_some_and(|w| w.is16) {
                    // the colors that the program answers here are the ones of the texts it draws next
                    send(parent, WM_CTLCOLOR, hdc, CTLCOLOR_BTN << 16 | hwnd);
                }
                let item_state = (pressed as u32) | if focused { 0x10 } else { 0 }; // ODS_SELECTED | ODS_FOCUS
                let dis: [u32; 12] = [4, id, 0, 1, item_state, hwnd, hdc, 0, 0, cw as u32, ch as u32, 0];
                send(parent, WM_DRAWITEM, id, dis.as_ptr() as u32);
                gdi32::release_dc(hdc);
                return 0;
            }
            // controls of a Win16 program (the control itself is a built-in class, so ask its parent)
            let is16 = {
                let st = STATE.lock().unwrap();
                st.windows.get(&hwnd).is_some_and(|w| w.is16 || st.windows.get(&w.parent).is_some_and(|p| p.is16))
            };
            let ink = if is16 || IsWindowEnabled(hwnd) != 0 { draw::BLACK } else { draw::DARK };
            let is_group = kind == GROUP_BOX;
            // only the line and the name of a group: what is inside shows through
            let is_push = matches!(kind, 0 | 1);
            // the others have the colors of the program: Outpost writes in green on black
            let (back, name_ink) =
                if is_push { (draw::GRAY, draw::BLACK) } else { ctl_color(parent, hwnd, CTLCOLOR_BTN) };
            with_buf(hwnd, |px, w, h| {
                let mut b = Buf { px, w, h };
                b.fill(0, 0, w, h, if is_group { TRANSPARENT } else { back });
                let ty = text_y.max(0);
                match kind {
                    0 | 1 => {
                        if is16 {
                            b.button_31(w, h, pressed, kind == 1);
                        } else {
                            if pressed {
                                b.sunken(0, 0, w, h)
                            } else {
                                b.raised(0, 0, w, h)
                            }
                            if kind == 1 && !pressed {
                                b.frame(0, 0, w, h, draw::BLACK, draw::BLACK)
                            } // default button
                        }
                        let tw = face.width(&label);
                        let o = pressed as i32;
                        let (x, y) = ((w - tw) / 2 + o, text_y + o);
                        write_label(&mut b, face, x, y, &label, marked, ink);
                        if is16 && focused {
                            b.dotted(x - 2, y - 1, x + tw + 2, y + face.line_h());
                        }
                    }
                    2 | 3 | 5 | 6 => {
                        if is16 {
                            b.checkbox_31(0, ty, checked);
                        } else {
                            b.sunken(0, ty, 13, ty + 13);
                            b.fill(2, ty + 2, 11, ty + 11, draw::WHITE);
                            if checked {
                                for i in 0..3 {
                                    b.fill(3 + i, ty + 6 + i, 4 + i, ty + 9 + i, draw::BLACK);
                                }
                                for i in 0..5 {
                                    b.fill(6 + i, ty + 8 - i, 7 + i, ty + 11 - i, draw::BLACK);
                                }
                            }
                        }
                        write_label(&mut b, face, 19, text_y, &label, marked, name_ink);
                    }
                    4 | 9 => {
                        if is16 {
                            b.radio_31(0, ty, checked)
                        } else {
                            b.radio_95(0, ty, checked)
                        }
                        write_label(&mut b, face, 19, text_y, &label, marked, name_ink);
                    }
                    GROUP_BOX => {
                        b.frame(0, 6, w, h, draw::DARK, draw::WHITE);
                        b.frame(1, 7, w - 1, h - 1, draw::WHITE, draw::DARK);
                        let tw = face.width(&label);
                        if tw > 0 {
                            b.fill(6, 0, 10 + tw, face.label_h(), back);
                        }
                        write_label(&mut b, face, 8, 0, &label, marked, name_ink);
                    }
                    _ => {}
                }
            });
        }
        "static" => {
            let (back, ink) = ctl_color(GetParent(hwnd), hwnd, CTLCOLOR_STATIC);
            with_buf(hwnd, |px, w, h| {
                let mut b = Buf { px, w, h };
                b.fill(0, 0, w, h, back);
                if style & 0x1F == 3 {
                    // SS_ICON: the one of `set_static_icon` or the program's
                    match cursor::icon_of(state) {
                        Some(icon) => icon.paint(&mut b, 0, 0),
                        None => cursor::icon().iter().for_each(|icon| b.icon(icon)),
                    }
                }
                if style & 0x1F <= 2 {
                    let lines = text::wrap(&label, w, |s| face.width(s));
                    let marked = marked.filter(|_| lines.len() == 1);
                    for (i, line) in lines.iter().enumerate() {
                        let tw = face.width(line);
                        let x = match style & 0x1F {
                            1 => (w - tw) / 2,
                            2 => w - tw,
                            _ => 0,
                        };
                        write_label(&mut b, face, x, i as i32 * face.line_h(), line, marked, ink);
                    }
                }
            });
        }
        "listbox" => {
            let colors = listbox_colors(hwnd);
            with_buf(hwnd, |px, w, h| {
                let mut b = Buf { px, w, h };
                listbox::paint(hwnd, style, &mut b, focused, colors);
            });
        }
        "combobox" => combo::paint(hwnd, &label, state & EDIT_ALL_SELECTED != 0, focused),
        "edit" if edit::has_lines(style) => {
            let colors = if STATE.lock().unwrap().windows.get(&parent).is_some_and(|w| w.is16) {
                ctl_color(parent, hwnd, CTLCOLOR_EDIT)
            } else {
                (draw::WHITE, draw::BLACK)
            };
            edit::paint(hwnd, state & EDIT_ALL_SELECTED != 0, focused, colors);
        }
        "edit" => {
            with_buf(hwnd, |px, w, h| {
                let mut b = Buf { px, w, h };
                b.fill(0, 0, w, h, draw::WHITE);
                b.sunken(0, 0, w, h);
                let all = state & EDIT_ALL_SELECTED != 0 && !label.is_empty();
                if all {
                    let tw = face.width(&label);
                    b.fill(3, 3, 5 + tw, h - 3, 0xFF00_0080); // selection: navy, white text
                }
                let tw = b.text_in(face, 4, text_y.max(2), &label, if all { draw::WHITE } else { draw::BLACK });
                if focused && !all {
                    b.fill(4 + tw, 3, 5 + tw, h - 3, draw::BLACK); // text cursor
                }
            });
        }
        _ => {
            with_buf(hwnd, |px, _, _| px.fill(draw::GRAY));
        }
    }
    0
}

/// Fills it with the brush of its procedure, which is white when it gives none.
pub(super) fn fill_dialog(hwnd: u32) {
    let is_dialog16 = STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.is_dialog16);
    // a message box that the program took over, as CTL3D does, is of the color that it gives to the text
    let text = if is_dialog16 { None } else { find_child(hwnd, 0xFFFF) };
    if text.is_none() && is_dialog16 && dialog_brush(hwnd).is_some_and(gdi32::is_no_brush) {
        show_what_is_below(hwnd);
        return;
    }
    let (back, _) = text.map_or_else(|| ctl_color(hwnd, hwnd, CTLCOLOR_DLG), |t| ctl_color(hwnd, t, CTLCOLOR_STATIC));
    with_buf(hwnd, |px, _, _| px.fill(back));
}

/// The brush that a dialog box chooses for itself.
pub(super) fn dialog_brush(dlg: u32) -> Option<u32> {
    let hdc = GetDC(dlg);
    let brush = send(dlg, WM_CTLCOLOR, hdc, CTLCOLOR_DLG << 16 | dlg) & 0xFFFF;
    ReleaseDC(dlg, hdc);
    (brush != 0).then_some(brush)
}

/// A window with an empty brush keeps what was on the screen, as the balloons of Indiana Jones and his Desktop
/// Adventures. Each window here has its own pixels, so they are copied from the one that owns it.
pub(super) fn show_what_is_below(hwnd: u32) {
    let (owner, (x, y)) = {
        let s = STATE.lock().unwrap();
        let Some(w) = s.windows.get(&hwnd) else { return };
        (order::top_of(&s, w.parent), client_origin(&s, hwnd))
    };
    let below = surfaces().into_iter().find(|f| f.id == owner).map(|f| (f.x, f.y));
    let picture = render(owner);
    with_buf(hwnd, |px, w, _| {
        let (Some((left, top)), Some((pw, ph, picture))) = (below, picture) else { return px.fill(draw::WHITE) };
        for (i, to) in px.iter_mut().enumerate() {
            let (px, py) = (i as i32 % w + x - left, i as i32 / w + y - top);
            let inside = (0..pw).contains(&px) && (0..ph).contains(&py);
            *to = if inside { picture[(py * pw + px) as usize] } else { draw::WHITE };
        }
    });
}

/// White in the boxes of this layer.
pub(super) fn listbox_colors(hwnd: u32) -> (u32, u32) {
    let parent = GetParent(hwnd);
    if STATE.lock().unwrap().windows.get(&parent).is_some_and(|w| w.is16) {
        ctl_color(parent, hwnd, CTLCOLOR_LISTBOX)
    } else {
        (draw::WHITE, draw::BLACK)
    }
}

/// The kind of button that is only a line around others.
pub(super) const GROUP_BOX: u32 = 7;

pub(super) const CTLCOLOR_EDIT: u32 = 1;
pub(super) const CTLCOLOR_LISTBOX: u32 = 2;
pub(super) const CTLCOLOR_BTN: u32 = 3;
pub(super) const CTLCOLOR_DLG: u32 = 4;
pub(super) const CTLCOLOR_STATIC: u32 = 6;

/// Background and text colors of a dialog box or of a text in it. A 16-bit program chooses them by
/// answering WM_CTLCOLOR with a brush; otherwise they are black on white, as in Windows 3.1.
/// The dialog boxes this layer shows by itself are gray.
pub(super) fn ctl_color(dlg: u32, control: u32, kind: u32) -> (u32, u32) {
    if !STATE.lock().unwrap().windows.get(&dlg).is_some_and(|w| w.is16) {
        return (draw::GRAY, draw::BLACK);
    }
    // what the program chooses stays in the DC of a window that has its own: Civilization's texts count on it
    let hdc = GetDC(control);
    let brush = send(dlg, WM_CTLCOLOR, hdc, kind << 16 | control) & 0xFFFF;
    let ink = gdi32::text_color_of(hdc);
    ReleaseDC(control, hdc);
    match gdi32::brush_color(brush) {
        Some(back) => (gdi32::colorref_to_px(back), gdi32::colorref_to_px(ink)),
        None => (draw::WHITE, draw::BLACK),
    }
}

/// Font of a dialog box, or of the one where a control is.
pub fn face_of(hwnd: u32) -> text::Face {
    let s = STATE.lock().unwrap();
    if let Some((_, own)) = s.windows.get(&hwnd).and_then(|w| w.own_font) {
        return own;
    }
    let face = |h: u32| s.windows.get(&h).map(|w| (w.face, w.parent));
    match face(hwnd) {
        Some((text::Face::System, parent)) => face(parent).map_or(text::Face::System, |f| f.0),
        Some((own, _)) => own,
        None => text::Face::System,
    }
}

pub fn set_face(dlg: u32, face: text::Face) {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&dlg) {
        w.face = face;
    }
}

/// WM_SETFONT: 0 is the font of the system.
fn set_font(hwnd: u32, font: u32) {
    let face = gdi32::face_of_font(font);
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        w.own_font = Some((font, face));
        w.need_paint = true;
    }
    if kind_of(hwnd) == "listbox" {
        listbox::set_face(hwnd, face);
    }
    touch();
}

/// The text of a control, with the letter of its shortcut underlined.
fn write_label(b: &mut Buf, face: text::Face, x: i32, y: i32, label: &[u8], marked: Option<usize>, ink: u32) {
    b.text_in(face, x, y, label, ink);
    if let Some((before, letter)) = marked.and_then(|at| Some((label.get(..at)?, label.get(at..=at)?))) {
        let from = x + face.width(before);
        let below = y + face.ascent() + 1;
        b.fill(from, below, from + face.width(letter) - 1, below + 1, ink);
    }
}

/// The icon that a static control shows, whose size becomes the one of the icon.
pub fn set_static_icon(hwnd: u32, icon: u32) {
    let size = cursor::icon_of(icon).map(|i| (i.w as i32, i.h as i32));
    let at = {
        let mut s = STATE.lock().unwrap();
        let Some(w) = s.windows.get_mut(&hwnd) else { return };
        w.state = icon;
        w.need_paint = true;
        (w.x, w.y)
    };
    if let Some((w, h)) = size {
        MoveWindow(hwnd, at.0, at.1, w, h, 1);
    }
    touch();
}

pub(super) fn set_state_bit(hwnd: u32, bit: u32, on: bool) {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        w.state = if on { w.state | bit } else { w.state & !bit };
        w.need_paint = true;
    }
    touch();
}

pub(super) fn button_down(hwnd: u32) {
    {
        let mut s = STATE.lock().unwrap();
        let Some(w) = s.windows.get_mut(&hwnd) else { return };
        if !w.enabled {
            return;
        }
        w.state |= 2;
        w.need_paint = true;
        s.capture = hwnd;
    }
    touch();
}

/// Button release: if inside the control, toggles checks and notifies the parent (BN_CLICKED).
pub(super) fn button_up(hwnd: u32, lparam: u32) {
    let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
    let mut notify = None;
    {
        let mut s = STATE.lock().unwrap();
        if s.capture == hwnd {
            s.capture = 0;
        }
        let Some(w) = s.windows.get_mut(&hwnd) else { return };
        let was_pressed = w.state & 2 != 0;
        w.state &= !2;
        w.need_paint = true;
        if was_pressed && x >= 0 && y >= 0 && x < w.cw && y < w.ch {
            let (kind, id, parent) = (w.style & 0xF, w.id, w.parent);
            match kind {
                3 | 6 => w.state ^= 1, // automatic: check box and the one with three states, of which two exist here
                9 => w.state |= 1,     // auto radio
                _ => {}
            }
            notify = Some((parent, id, kind));
        }
        if let Some((parent, _, 9)) = notify {
            for h in windows::group_of(&s, parent, hwnd) {
                if let Some(o) = s.windows.get_mut(&h).filter(|o| o.kind == "button" && matches!(o.style & 0xF, 4 | 9))
                {
                    o.state = o.state & !1 | (h == hwnd) as u32;
                    o.need_paint = true;
                }
            }
        }
    }
    touch();
    if let Some((parent, id, _)) = notify {
        send(parent, WM_COMMAND, id & 0xFFFF, hwnd); // BN_CLICKED = 0
    }
}

pub(super) fn edit_char(hwnd: u32, ch: u32) {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        if w.state & EDIT_ALL_SELECTED != 0 && (ch == 8 || ch >= 32) {
            w.title.clear();
        }
        w.state &= !EDIT_ALL_SELECTED;
        w.selection = None;
        match ch {
            8 => {
                if w.title.pop() == Some('\n') && w.title.ends_with('\r') {
                    w.title.pop();
                }
            }
            13 if edit::has_lines(w.style) => w.title.push_str("\r\n"),
            c if c >= 32 => w.title.push(char::from_u32(c).unwrap_or('?')),
            _ => {}
        }
        w.need_paint = true;
    }
    touch();
}

/// A new text only changes the inside of a window when it has no title bar for it. Atomic Chill changes its title each
/// time it paints, and would paint forever.
pub(super) fn shows_text_inside(kind: &str, style: u32) -> bool {
    !kind.is_empty() || style & WS_CAPTION != WS_CAPTION
}

/// WndProc of the native classes (button, edit...), available to the program for subclassing.
pub(super) extern "stdcall" fn builtin_wndproc(hwnd: u32, msg: u32, w: u32, l: u32) -> u32 {
    builtin_proc(hwnd, msg, w, l)
}

/// The system's own procedure of a control, for programs that replaced it.
pub fn control_proc(hwnd: u32, msg: u32, w: u32, l: u32) -> u32 {
    builtin_proc(hwnd, msg, w, l)
}

/// The control of the system with this class name ("" for the other classes).
pub fn control_kind(class: &str) -> &'static str {
    const CONTROLS: [&str; 7] = ["edit", "button", "listbox", "combobox", "scrollbar", "static", "mdiclient"];
    CONTROLS.into_iter().find(|c| class.eq_ignore_ascii_case(c)).unwrap_or("")
}

/// The control a window is.
pub fn kind_of(hwnd: u32) -> &'static str {
    STATE.lock().unwrap().windows.get(&hwnd).map_or("", |w| w.kind)
}

/// A window whose class came from a control of the system passes its messages to that control's procedure.
pub fn becomes(hwnd: u32, kind: &'static str) {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd).filter(|w| w.kind.is_empty()) {
        let frame = 2 * child_frame(w.kind, w.proc_, w.style);
        if frame != 0 {
            (w.cw, w.ch) = (w.cw + frame, w.ch + frame); // it draws the line itself
            w.buf = vec![TRANSPARENT; (w.cw * w.ch) as usize];
        }
        w.kind = kind;
        if kind == "combobox" && w.style & scroll::WS_VSCROLL != 0 {
            // as in `create_window`: the bar is only in the list
            let had = scroll::bars(w).1;
            w.style &= !scroll::WS_VSCROLL;
            if had {
                w.cw += scroll::SIZE;
                w.buf = vec![TRANSPARENT; (w.cw * w.ch) as usize];
            }
        }
    }
}

/// The buttons show which of them has the keyboard, so both are drawn again. Returns the window that had it.
pub(super) fn move_focus(s: &mut State, hwnd: u32) -> u32 {
    let old = std::mem::replace(&mut s.focus, hwnd);
    for h in [old, hwnd] {
        if let Some(w) = s.windows.get_mut(&h).filter(|w| old != hwnd && w.kind == "button") {
            w.need_paint = true;
        }
    }
    old
}

/// Gives initial focus to a dialog control (without sending messages).
pub fn set_focus_hint(hwnd: u32) {
    let mut s = STATE.lock().unwrap();
    move_focus(&mut s, hwnd);
    select_all(&mut s, hwnd);
}

/// Edit state bit: all of the text is selected (typing replaces it).
pub(super) const EDIT_ALL_SELECTED: u32 = 0x10;

/// The dialog manager selects all of an edit's text when it gets the focus by default or with Tab.
pub(super) fn select_all(s: &mut State, hwnd: u32) {
    if let Some(w) = s.windows.get_mut(&hwnd)
        && matches!(w.kind, "edit" | "combobox")
    {
        w.state |= EDIT_ALL_SELECTED;
        w.need_paint = true;
    }
}

/// Tab moved the focus inside a dialog.
pub(super) fn tab_focus(s: &mut State, hwnd: u32) {
    move_focus(s, hwnd);
    select_all(s, hwnd);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(kind: &str, title: &str, style: u32, size: (i32, i32)) -> u32 {
        // SAFETY: a control of the system, which the test destroys.
        unsafe { create_window(kind.into(), title.into(), style, 0, 0, size.0, size.1, 0, 0, 0, 0, 0) }
    }

    /// The pixels of a control that are not of the color behind its text, in lines.
    fn painted(hwnd: u32) -> Vec<Vec<bool>> {
        send(hwnd, WM_PAINT, 0, 0);
        let s = STATE.lock().unwrap();
        let w = &s.windows[&hwnd];
        w.buf.chunks(w.cw.max(1) as usize).map(|line| line.iter().map(|&p| p == draw::BLACK).collect()).collect()
    }

    /// The first and the last lines with something in them.
    fn lines(px: &[Vec<bool>]) -> (usize, usize) {
        let has = |line: &Vec<bool>| line.contains(&true);
        (px.iter().position(has).unwrap(), px.iter().rposition(has).unwrap())
    }

    #[test]
    fn an_icon_given_later_sets_the_size_of_its_control() {
        let _alone = alone();
        const SS_ICON: u32 = 3;
        let icon = |w: usize, h: usize| {
            cursor::add_icon(cursor::Icon { w, h, px: vec![draw::BLACK; w * h], opaque: vec![true; w * h] })
        };
        let (first, second) = (icon(32, 32), icon(16, 24));
        let hwnd = control("static", "", SS_ICON, (0, 0));
        assert_eq!(send(hwnd, STM_SETICON, first, 0), 0);
        let px = painted(hwnd);
        assert_eq!((px.len(), px[0].len(), px[31][31]), (32, 32, true));
        assert_eq!((send(hwnd, STM_SETICON, second, 0), send(hwnd, STM_GETICON, 0, 0)), (first, second));
        assert_eq!((painted(hwnd).len(), painted(hwnd)[0].len()), (24, 16));
        DestroyWindow(hwnd);
    }

    #[test]
    fn a_control_writes_with_the_font_that_the_program_gives_it() {
        let _alone = alone();
        let font = gdi32::create_font(fnt::built_in("Helv", 24, false), [0; 25]);
        let hwnd = control("static", "Hall", 0, (200, 40));
        let (before, width) = (lines(&painted(hwnd)), face_of(hwnd).width(b"Hall"));
        send(hwnd, WM_SETFONT, font, 1);
        let after = lines(&painted(hwnd));
        assert_eq!(send(hwnd, WM_GETFONT, 0, 0), font);
        assert!(after.1 - after.0 > before.1 - before.0 && face_of(hwnd).width(b"Hall") != width);
        send(hwnd, WM_SETFONT, 0, 1); // the one of the system again
        assert_eq!(lines(&painted(hwnd)), before);
        DestroyWindow(hwnd);
    }

    #[test]
    fn the_letter_of_the_shortcut_is_underlined() {
        let _alone = alone();
        let bottom = |title: &str, style: u32| {
            let hwnd = control("static", title, style, (100, 30));
            let bottom = lines(&painted(hwnd)).1;
            DestroyWindow(hwnd);
            bottom
        };
        assert!(bottom("&Clear", 0) > bottom("Clear", 0));
        assert_eq!(bottom("Clear && end", 0), bottom("Clear", 0));
        assert_eq!(bottom("&Clear", SS_NOPREFIX), bottom("Clear", 0)); // the sign itself shows
    }
}
