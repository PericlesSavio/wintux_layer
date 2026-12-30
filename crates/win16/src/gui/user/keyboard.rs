//! The keyboard: its keys, the window that has it, and what the keys do in a dialog box.

use super::*;
use std::sync::atomic::Ordering;

pub(super) const VK_SHIFT: u32 = 16;

pub(super) const VK_CONTROL: u32 = 17;

const VK_MENU: u32 = 18;

const VK_TAB: u32 = 9;

pub(super) const VK_RETURN: u32 = 13;

pub(super) const VK_ESCAPE: u32 = 27;

/// Whether Ctrl+Break was pressed while the program is stopped in a function that waits. The other keys stay for later.
/// The script of a picture goes on here only with waits and pictures.
pub fn is_break_pressed() -> bool {
    const VK_CANCEL: u32 = 3;
    crate::host::crash::report_if_requested();
    if shot_mode() {
        if take_wait() {
            return false;
        }
        let mut events = EVENTS.lock().unwrap();
        let next = match events.front() {
            Some(Ev::Wait(_) | Ev::Shot(_) | Ev::KeyDown(VK_CANCEL, _)) => events.pop_front(),
            _ => None,
        };
        drop(events);
        let is_break = matches!(next, Some(Ev::KeyDown(..)));
        if let Some(event) = next.filter(|_| !is_break) {
            handle(event);
        }
        return is_break;
    }
    let mut events = EVENTS.lock().unwrap();
    let place = events.iter().position(|event| matches!(event, Ev::KeyDown(VK_CANCEL, _)));
    place.and_then(|place| events.remove(place)).is_some()
}

/// Keypad digit of a navigation key (the keypad layout: 7 8 9 / 4 5 6 / 1 2 3).
fn keypad_digit(vk: u32) -> Option<u32> {
    Some(match vk {
        0x24 => b'7', // Home
        0x26 => b'8', // Up
        0x21 => b'9', // Page Up
        0x25 => b'4', // Left
        0x0C => b'5', // Clear (keypad 5 without NumLock)
        0x27 => b'6', // Right
        0x23 => b'1', // End
        0x28 => b'2', // Down
        0x22 => b'3', // Page Down
        _ => return None,
    } as u32)
}

fn vk_index(vk: u32) -> usize {
    (vk & 0xFF) as usize
}

/// Scan code (PC/AT set 1) and extended key flag of a virtual key, for when
/// the key sender did not provide it (test scripts, browser). Programs like Civilization use
/// this to tell the numeric keypad arrows apart.
pub fn default_scan(vk: u32) -> (u32, u32) {
    const ROW_Q: &[u8] = b"QWERTYUIOP";
    const ROW_A: &[u8] = b"ASDFGHJKL";
    const ROW_Z: &[u8] = b"ZXCVBNM";
    let c = vk as u8;
    if let Some(i) = ROW_Q.iter().position(|&k| k as u32 == vk) {
        return (0x10 + i as u32, 0);
    }
    if let Some(i) = ROW_A.iter().position(|&k| k as u32 == vk) {
        return (0x1E + i as u32, 0);
    }
    if let Some(i) = ROW_Z.iter().position(|&k| k as u32 == vk) {
        return (0x2C + i as u32, 0);
    }
    match vk {
        0x31..=0x39 => (0x02 + (c - 0x31) as u32, 0),
        0x30 => (0x0B, 0),
        0x70..=0x79 => (0x3B + (vk - 0x70), 0),
        0x7A => (0x57, 0),
        0x7B => (0x58, 0),
        0x60 => (0x52, 0),
        0x61 => (0x4F, 0),
        0x62 => (0x50, 0),
        0x63 => (0x51, 0),
        0x64 => (0x4B, 0),
        0x65 => (0x4C, 0),
        0x66 => (0x4D, 0),
        0x67 => (0x47, 0),
        0x68 => (0x48, 0),
        0x69 => (0x49, 0),
        0x6A => (0x37, 0),
        0x6B => (0x4E, 0),
        0x6D => (0x4A, 0),
        0x6E => (0x53, 0),
        0x6F => (0x35, 1),
        0x25 => (0x4B, 1),
        0x26 => (0x48, 1),
        0x27 => (0x4D, 1),
        0x28 => (0x50, 1),
        0x24 => (0x47, 1),
        0x23 => (0x4F, 1),
        0x21 => (0x49, 1),
        0x22 => (0x51, 1),
        0x2D => (0x52, 1),
        0x2E => (0x53, 1),
        0x0D => (0x1C, 0),
        0x1B => (0x01, 0),
        0x20 => (0x39, 0),
        0x09 => (0x0F, 0),
        0x08 => (0x0E, 0),
        0x10 => (0x2A, 0),
        0x11 => (0x1D, 0),
        0x12 => (0x38, 0),
        _ => (0, 0),
    }
}

/// A key that the program itself presses (see `play_journal`), as if it came from the keyboard.
pub fn play_key(vk: u32, down: bool) {
    on_key(vk, down, 0);
}

pub(super) fn on_key(vk: u32, down: bool, explicit: u32) {
    if down && combo::takes_key(vk) {
        return;
    }
    let mut dialog_action: Option<(u32, u32)> = None; // (dialog, command id)
    {
        let mut s = STATE.lock().unwrap();
        let was = s.keys[vk_index(vk)];
        s.keys[vk_index(vk)] = down;
        let target = if s.focus != 0 && s.windows.contains_key(&s.focus) { s.focus } else { s.active };
        if target == 0 {
            return;
        }
        if down {
            MENU_KEY.store(s.popup.is_some(), Ordering::Relaxed);
        }
        if s.popup.is_some() {
            let pending = if down { popup_key(&mut s, vk) } else { None };
            drop(s);
            if let Some((h, bar, sub, i)) = pending {
                init_menu_msgs(h, bar, sub, i);
            }
            return;
        }
        // Alt+letter opens a menu of the active window; Alt+F4 closes it
        if down && s.keys[VK_MENU as usize] && vk != VK_MENU {
            let top = top_of(&s, s.active);
            let Some(w) = s.windows.get(&top).filter(|w| w.enabled) else { return };
            let item = menu::items(w.menu).iter().position(|it| surface::mnemonic(&it.text).map(u32::from) == Some(vk));
            if let Some(i) = item {
                let pending = open_bar(&mut s, top, i);
                hover_first(&mut s);
                drop(s);
                if let Some((h, bar, sub, i)) = pending {
                    init_menu_msgs(h, bar, sub, i);
                }
                return;
            }
            if vk == 0x73 {
                post(&mut s, top, WM_SYSCOMMAND, SC_CLOSE, 0);
                return;
            }
        }
        // Dialog keys: Enter/Esc/Tab, handled before delivering the key.
        if down {
            let top = top_of(&s, target);
            let is_dialog = s.windows.get(&top).is_some_and(|w| w.class == DIALOG_CLASS);
            if is_dialog {
                match dialog_key(&mut s, top, vk) {
                    DialogKey::Command(id) => dialog_action = Some((top, id)),
                    DialogKey::Moved => return,
                    DialogKey::Other => {}
                }
            }
        }
        if dialog_action.is_none() {
            let (scan, ext) =
                if explicit & 0x8000_0000 != 0 { (explicit & 0xFF, (explicit >> 8) & 1) } else { default_scan(vk) };
            let base = 1 | (scan << 16) | (ext << 24);
            let (m, lp) = if down {
                (WM_KEYDOWN, base | if was { 1 << 30 } else { 0 })
            } else {
                (WM_KEYUP, base | (1 << 30) | (1 << 31))
            };
            post(&mut s, target, m, vk, lp);
            // Win16 games (Civilization) move with the keypad digits, which arrive as WM_CHAR with
            // NumLock on. The arrows and the keypad without NumLock also type the digit there, as
            // long as the focus is the program's own window (in a text box they stay arrows). Not in Visual Basic,
            // whose programs get the arrows by themselves: in Mordor the digits are other commands.
            if down && let Some(digit) = keypad_digit(vk) {
                let is_basic = |w: &Window| w.class.get(..7).is_some_and(|c| c.eq_ignore_ascii_case("thunder"));
                let own = s
                    .windows
                    .get(&target)
                    .is_some_and(|w| w.is16 && w.kind.is_empty() && w.class != DIALOG_CLASS && !is_basic(w));
                if own {
                    post(&mut s, target, WM_CHAR, digit, base);
                }
            }
        }
    }
    if let Some((dlg, id)) = dialog_action {
        dialog_command(dlg, id);
    }
}

/// What a key does in a dialog box.
enum DialogKey {
    /// Enter and Esc: the command of a button.
    Command(u32),
    /// Tab: the keyboard went to another control.
    Moved,
    Other,
}

fn dialog_key(s: &mut State, dlg: u32, vk: u32) -> DialogKey {
    match vk {
        VK_RETURN => {
            // the button with the keyboard, before the default one
            let own = s.windows.get(&s.focus).filter(|w| w.parent == dlg && w.kind == "button" && w.style & 0xF <= 1);
            let def = own
                .or_else(|| s.windows.values().find(|w| w.parent == dlg && w.kind == "button" && w.style & 0xF == 1));
            DialogKey::Command(def.map_or(1, |w| w.id))
        }
        VK_ESCAPE => DialogKey::Command(2),
        VK_TAB => {
            let mut tabs: Vec<u32> = s
                .windows
                .iter()
                .filter(|(_, w)| w.parent == dlg && w.style & WS_TABSTOP != 0 && w.enabled && w.visible)
                .map(|(&h, _)| h)
                .collect();
            tabs.sort();
            if let Some(pos) = tabs.iter().position(|&h| h == s.focus) {
                let step = if s.keys[VK_SHIFT as usize] { tabs.len() - 1 } else { 1 };
                let next = tabs[(pos + step) % tabs.len()];
                super::tab_focus(s, next);
            } else if let Some(&f) = tabs.first() {
                super::tab_focus(s, f);
            }
            DialogKey::Moved
        }
        _ => DialogKey::Other,
    }
}

/// The notification comes from the control with that id (lParam = its handle), which programs may check to tell a button
/// from a menu or an accelerator.
fn dialog_command(dlg: u32, id: u32) {
    let from = |(_, w): &(&u32, &Window)| w.parent == dlg && w.id == id && w.enabled;
    let ctl = STATE.lock().unwrap().windows.iter().find(from).map_or(0, |(&h, _)| h);
    send(dlg, WM_COMMAND, id & 0xFFFF, ctl);
}

/// IsDialogMessage: Enter, Esc and Tab for a window whose program asks for the keys of a dialog box. The boxes on top of
/// the others never come here with them, as the keyboard already did the same.
pub fn key_for_dialog(dlg: u32, hwnd: u32, vk: u32) -> bool {
    const WANTS_ALL: u32 = 4;
    const WANTS_TAB: u32 = 2;
    if !matches!(vk, VK_RETURN | VK_ESCAPE | VK_TAB) {
        return false;
    }
    let wants = send(hwnd, WM_GETDLGCODE, 0, 0);
    if wants & WANTS_ALL != 0 || vk == VK_TAB && wants & WANTS_TAB != 0 {
        return false;
    }
    let key = dialog_key(&mut STATE.lock().unwrap(), dlg, vk);
    match key {
        DialogKey::Command(id) => dialog_command(dlg, id),
        DialogKey::Moved => {}
        DialogKey::Other => return false,
    }
    true
}

fn key_down(vk: u32) -> bool {
    match vk {
        1 => BUTTONS.load(Ordering::Relaxed) & MK_LBUTTON != 0,
        2 => BUTTONS.load(Ordering::Relaxed) & MK_RBUTTON != 0,
        4 => BUTTONS.load(Ordering::Relaxed) & MK_MBUTTON != 0,
        _ => STATE.lock().unwrap().keys[vk_index(vk)],
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn SetFocus(hwnd: u32) -> u32 {
    let old = {
        let mut s = STATE.lock().unwrap();
        if !s.windows.contains_key(&hwnd) {
            return 0;
        }
        let top = top_of(&s, hwnd);
        if top != s.active && s.windows.get(&top).is_some_and(|w| w.visible) {
            activate(&mut s, top); // the focus only exists inside the active window
        }
        move_focus(&mut s, hwnd)
    };
    if old != hwnd {
        if old != 0 {
            send(old, WM_KILLFOCUS, hwnd, 0);
        }
        send(hwnd, WM_SETFOCUS, old, 0);
    }
    old
}

/// Virtual key pressed (for the Win16 layer and accelerators).
pub fn input_key_down(vk: i32) -> bool {
    key_down(vk as u32)
}

/// The same, for GetAsyncKeyState: also what has arrived and was not taken yet, for a program that waits for a key
/// without asking for messages.
pub fn input_key_down_now(vk: i32) -> bool {
    let events = EVENTS.lock().unwrap();
    let last = if WAITS.load(Ordering::Relaxed) == 0 { last_change(&events, vk as u32) } else { None };
    drop(events);
    last.unwrap_or_else(|| key_down(vk as u32))
}

/// Whether the key, or button of the mouse, ends up pressed; `None` when nothing happens to it.
fn last_change(events: &VecDeque<Ev>, vk: u32) -> Option<bool> {
    let button = |b: &u32| match b {
        0 => 1,
        2 => 2,
        _ => 4,
    };
    let soon = events.iter().take_while(|e| !matches!(e, Ev::Wait(_)));
    soon.filter_map(|e| match e {
        Ev::KeyDown(k, _) if *k == vk => Some(true),
        Ev::KeyUp(k, _) if *k == vk => Some(false),
        Ev::Down(b) if button(b) == vk => Some(true),
        Ev::Up(b) if button(b) == vk => Some(false),
        Ev::Focus(0) => Some(false),
        _ => None,
    })
    .last()
}

#[cfg(test)]
mod key_tests {
    use super::{Ev, last_change};

    #[test]
    fn keys_not_taken_yet_already_count() {
        let events = [Ev::KeyDown(0x20, 0), Ev::Down(0), Ev::KeyUp(0x20, 0), Ev::Wait(1), Ev::Down(1)].into();
        assert_eq!([0x20, 1, 2, 0x41].map(|vk| last_change(&events, vk)), [Some(false), Some(true), None, None]);
    }
}
