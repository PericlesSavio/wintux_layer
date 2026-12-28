//! Simple dialog boxes that the program carries: their texts and buttons, shown by the desktop (`kdialog` or `zenity`).
//! The procedure of the box is told what it would be told in Windows: that it starts, and which button was pressed.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::dialog::{self, Kind, Template};
use wintux_core::menu::Texts;
use wintux_core::resources::Name;
use wintux_core::text::{decode, encode_known};

use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::kernel32::{find_resource, read_name, resource_data};
use crate::api::{Export, advapi32, export};
use crate::call::call_game;
use crate::guest::Address;
use crate::messages::WM_COMMAND;
use crate::state;
use crate::window;

const WM_INITDIALOG: u32 = 0x110;
/// Unlike the handles of windows, which start at `0x1_0000` and grow slowly.
const FIRST_HANDLE: u32 = 0x7FFF_0000;
/// The items of the first box: the number of each one is added. The next box has the next 65536.
const FIRST_ITEM: u32 = 0x7F00_0000;
/// What `DialogBoxParamA` returns when there is no box.
const FAILED: i32 = -1;

pub fn exports() -> Vec<Export> {
    vec![
        export("CheckRadioButton", 16, check_radio_button as extern "stdcall" fn(_, _, _, _) -> _),
        export("CheckDlgButton", 12, check_button as extern "stdcall" fn(_, _, _) -> _),
        export("CreateDialogParamA", 20, create_dialog as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("DialogBoxIndirectParamA", 20, dialog_box_in_memory as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("DialogBoxParamA", 20, dialog_box as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("EnableWindow", 8, enable_window as extern "stdcall" fn(_, _) -> _),
        export("EndDialog", 8, end_dialog as extern "stdcall" fn(_, _) -> _),
        export("GetDlgItemInt", 16, get_item_number as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetDlgItemTextA", 16, get_item_text as extern "stdcall" fn(_, _, _, _) -> _),
        export("IsDialogMessageA", 8, is_dialog_message as extern "stdcall" fn(_, _) -> _),
        export("IsDlgButtonChecked", 8, is_button_checked as extern "stdcall" fn(_, _) -> _),
        export("SendDlgItemMessageA", 20, send_item_message as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("SetDlgItemInt", 16, set_item_number as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetDlgItem", 8, get_item as extern "stdcall" fn(_, _) -> _),
        // The windows of the game have no frame, and start at the corner of the screen: both are the same.
        export("GetClientRect", 8, get_window_rect as extern "stdcall" fn(_, _) -> _),
        export("GetWindowRect", 8, get_window_rect as extern "stdcall" fn(_, _) -> _),
        export("SetDlgItemTextA", 12, set_item_text as extern "stdcall" fn(_, _, _) -> _),
        export("SetWindowPos", 28, set_window_pos as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
    ]
}

/// The boxes that are open, the last one above the others.
struct Open {
    handle: u32,
    template: Template,
    result: Option<i32>,
    /// The numbers of its items that are marked.
    checked: Vec<u32>,
    /// Whether the program goes on while it is open, and closes it with `DestroyWindow`.
    is_beside: bool,
}

static OPEN: Mutex<Vec<Open>> = Mutex::new(Vec::new());
/// The boxes already answered without a screen, by where they are in memory.
static ANSWERED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Set when the disc changed while a box was open: it is answered with its default button, which tries again.
static TRY_AGAIN: AtomicBool = AtomicBool::new(false);

/// The disc changed: the box that the user sees closes, as if its default button were pressed.
pub fn try_again() {
    TRY_AGAIN.store(true, Ordering::Relaxed);
    window::stop_asking();
}

/// How many boxes the user sees now.
static WAITING: AtomicU32 = AtomicU32::new(0);

/// Whether the game waits for the user to answer a box: then a new disc goes in the drive without starting it again.
pub fn is_waiting() -> bool {
    WAITING.load(Ordering::Relaxed) > 0
}

fn open() -> MutexGuard<'static, Vec<Open>> {
    OPEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Opens a box and tells its procedure that it starts. Returns its handle and where it is in memory.
fn start(
    template: Result<(u32, Template), Error>,
    procedure: u32,
    parameter: u32,
    is_beside: bool,
) -> Option<(u32, u32)> {
    let (place, template) = match template {
        Ok(found) => found,
        Err(error) => {
            state::get().report.add_not_found(format!("dialog box: {error:?}"));
            return None;
        }
    };
    let handle = {
        let mut open = open();
        let handle = open.last().map_or(FIRST_HANDLE, |last| last.handle + 4);
        open.push(Open { handle, template, result: None, checked: Vec::new(), is_beside });
        handle
    };
    call_game(procedure, [handle, WM_INITDIALOG, 0, parameter]);
    Some((handle, place))
}

/// Runs the box until its procedure ends it, and returns what it ended with.
fn run(template: Result<(u32, Template), Error>, procedure: u32, parameter: u32) -> i32 {
    let Some((handle, place)) = start(template, procedure, parameter, false) else { return FAILED };
    if result(handle).is_none() {
        let button = choose(handle, place);
        call_game(procedure, [handle, WM_COMMAND, u32::from(button), 0]);
        // A procedure that does not end its box would wait for another button, which never comes here.
        if result(handle).is_none() {
            end(handle, i32::from(button));
        }
    }
    let mut open = open();
    let position = open.iter().rposition(|box_| box_.handle == handle);
    position.and_then(|position| open.remove(position).result).unwrap_or(FAILED)
}

extern "stdcall" fn dialog_box(module: u32, name: Address, _owner: u32, procedure: u32, parameter: u32) -> i32 {
    run(read_template(module, name), procedure, parameter)
}

/// The same, for a box that the program has in its memory.
extern "stdcall" fn dialog_box_in_memory(
    _module: u32,
    place: Address,
    _owner: u32,
    procedure: u32,
    parameter: u32,
) -> i32 {
    run(template_at(place), procedure, parameter)
}

/// Its size is not told: it is read until its end, or until the end of the memory.
fn template_at(place: Address) -> Result<(u32, Template), Error> {
    const PART: u32 = 64;
    const MOST_PARTS: u32 = 0x400;
    let mut data = Vec::new();
    for part in 0..MOST_PARTS {
        let mut bytes = [0; PART as usize];
        if place.after(part * PART).and_then(|place| place.read(&mut bytes)).is_err() {
            break;
        }
        data.extend(bytes);
        if let Ok(template) = dialog::read(&data) {
            return Ok((place.0, template));
        }
    }
    Err(Error::INVALID_PARAMETER)
}

/// A box that stays open while the program goes on. One with buttons is answered at once, before the program goes on,
/// and one without them is only told in the report.
extern "stdcall" fn create_dialog(module: u32, name: Address, _owner: u32, procedure: u32, parameter: u32) -> u32 {
    let Some((handle, place)) = start(read_template(module, name), procedure, parameter, true) else {
        return value_or(0, Err(Error::RESOURCE_NAME_NOT_FOUND));
    };
    let has_buttons = open()
        .iter()
        .filter(|box_| box_.handle == handle && box_.result.is_none())
        .any(|box_| box_.template.items.iter().any(|item| matches!(item.kind, Kind::Button { .. })));
    if has_buttons {
        let button = choose(handle, place);
        call_game(procedure, [handle, WM_COMMAND, u32::from(button), 0]);
    }
    handle
}

/// Closes a box, as `DestroyWindow` does. `false` when the handle is of something else.
pub fn close(handle: u32) -> bool {
    let mut open = open();
    let Some(position) = open.iter().position(|box_| box_.handle == handle) else { return false };
    if open[position].is_beside {
        open.remove(position);
    } else {
        // The function that opened it removes it.
        open[position].result.get_or_insert(0);
    }
    true
}

fn read_template(module: u32, name: Address) -> Result<(u32, Template), Error> {
    const LARGEST: u32 = 0x1_0000;
    let found = find_resource(module, &Name::Number(dialog::KIND), &read_name(name)?)?;
    let (place, size) = resource_data(module, found)?;
    let mut data = vec![0; size.min(LARGEST) as usize];
    place.read(&mut data)?;
    Ok((place.0, dialog::read(&data).map_err(|_| Error::RESOURCE_NAME_NOT_FOUND)?))
}

fn result(handle: u32) -> Option<i32> {
    open().iter().find(|box_| box_.handle == handle).and_then(|box_| box_.result)
}

fn end(handle: u32, result: i32) -> bool {
    open().iter_mut().find(|box_| box_.handle == handle).map(|box_| box_.result = Some(result)).is_some()
}

/// Asks the user. Without a screen, the default button is pressed and, if the same box comes again, the one that
/// cancels: the default one often only asks again, as "OK" when a disc is missing.
fn choose(handle: u32, place: u32) -> u16 {
    let (title, text, buttons, field) = {
        let open = open();
        let Some(box_) = open.iter().find(|box_| box_.handle == handle) else { return dialog::CANCEL };
        let items = &box_.template.items;
        let texts: Vec<&str> =
            items.iter().filter(|item| item.kind == Kind::Text).map(|item| item.text.trim()).collect();
        let mut buttons: Vec<(u16, String, bool)> = (items.iter())
            .filter_map(|item| match item.kind {
                Kind::Button { is_default } => Some((item.id, dialog::label(&item.text), is_default)),
                _ => None,
            })
            .collect();
        // The first one is the default in the boxes of the desktop.
        buttons.sort_by_key(|(_, _, is_default)| !is_default);
        let field = items.iter().find(|item| item.kind == Kind::Field).map(|item| (item.id, item.text.clone()));
        (box_.template.title.clone(), texts.join("\n\n"), buttons, field)
    };
    state::get().report.add_message(&format!("{title}: {text}"));
    let Some(&(first, ..)) = buttons.first() else { return dialog::OK };
    if advapi32::fix_missing_disc() {
        return first;
    }
    let cancel = buttons.iter().any(|&(id, ..)| id == dialog::CANCEL).then_some(dialog::CANCEL);
    if !window::is_shown() {
        let mut answered = ANSWERED.lock().unwrap_or_else(PoisonError::into_inner);
        if answered.contains(&place) {
            return cancel.unwrap_or(first);
        }
        answered.push(place);
        return first;
    }
    // The desktop asks for one text, with a button that takes it and another one that does not.
    let Some((id, start)) = field else { return ask_user(&title, &text, &buttons) };
    let Some(written) = window::ask_text(&title, &text, &start) else { return cancel.unwrap_or(first) };
    change_item(handle, id.into(), written);
    first
}

fn change_item(handle: u32, id: u32, text: String) -> bool {
    let mut open = open();
    let box_ = open.iter_mut().find(|box_| box_.handle == handle);
    let item = box_.and_then(|box_| box_.template.items.iter_mut().find(|item| u32::from(item.id) == id & 0xFFFF));
    item.map(|item| item.text = text).is_some()
}

/// Shows a box to the user, with its buttons by their number, the default one first, and returns the one chosen.
pub fn ask_user(title: &str, text: &str, buttons: &[(u16, String, bool)]) -> u16 {
    let Some(&(first, ..)) = buttons.first() else { return dialog::OK };
    let cancel = buttons.iter().any(|&(id, ..)| id == dialog::CANCEL).then_some(dialog::CANCEL);
    // Its menu changes the disc while the user reads, even if the game showed nothing yet.
    window::open();
    let mut labels: Vec<String> = buttons.iter().map(|(_, label, _)| label.clone()).collect();
    // One more button changes the disc. It goes second, so that `Esc` still gives the last one, which cancels.
    let can_change_disc = state::get().program.is_game() && buttons.len() < 3 && speaks_of_disc(title, text);
    if can_change_disc {
        labels.insert(1, Texts::of(&window::language()).change_disc.to_owned());
    }
    WAITING.fetch_add(1, Ordering::Relaxed);
    let answer = loop {
        TRY_AGAIN.store(false, Ordering::Relaxed);
        let chosen = window::ask_buttons(title, text, &labels);
        if TRY_AGAIN.swap(false, Ordering::Relaxed) {
            break first;
        }
        let chosen = match chosen {
            Some(1) if can_change_disc => {
                // With a disc, the game tries again. Without one, the box comes back.
                if window::choose_disc_for_box() {
                    break first;
                }
                continue;
            }
            Some(chosen) if can_change_disc => Some(chosen.saturating_sub(1)),
            chosen => chosen,
        };
        // Closed without a choice: as `Esc` in Windows, the button that cancels, if there is one.
        break chosen.and_then(|chosen| buttons.get(chosen)).map(|&(id, ..)| id).or(cancel).unwrap_or(first);
    };
    WAITING.fetch_sub(1, Ordering::Relaxed);
    answer
}

/// Whether a box is about the disc, in the languages of the games of the time. The key of the game, or "CD-Key", is not.
fn speaks_of_disc(title: &str, text: &str) -> bool {
    const WORDS: [&str; 6] = ["disc", "disk", "disco", "disque", "cd-rom", "cdrom"];
    let all = format!("{title} {text}");
    let lower = all.to_lowercase();
    let of_keys = ["cd-key", "cd key", "cdkey"].iter().map(|key| lower.matches(key).count()).sum::<usize>();
    all.matches("CD").count() > of_keys || WORDS.iter().any(|word| lower.contains(word))
}

/// The box is not drawn by us, so where it is does not matter: programs ask only to put it in the middle.
const BOX_SIZE: [u32; 2] = [400, 200];

pub fn is_box(handle: u32) -> bool {
    open().iter().any(|box_| box_.handle == handle)
}

/// The item of a box, or the window with this number inside of another one.
extern "stdcall" fn get_item(handle: u32, id: u32) -> u32 {
    if !is_box(handle) {
        let mut windows = state::get().windows();
        let children = windows.children(handle);
        let found = children.into_iter().find(|&child| windows.get(child).is_some_and(|window| window.id == id));
        return value_or(0, found.ok_or(Error::CONTROL_ID_NOT_FOUND));
    }
    let item = FIRST_ITEM + (handle - FIRST_HANDLE) / 4 * 0x1_0000 + (id & 0xFFFF);
    value_or(0, self::item(item).map(|_| item).ok_or(Error::CONTROL_ID_NOT_FOUND))
}

/// The box and the number of an item, by its handle.
fn item(handle: u32) -> Option<(u32, u32)> {
    let place = handle.checked_sub(FIRST_ITEM)?;
    let (box_, id) = (FIRST_HANDLE + (place >> 16) * 4, place & 0xFFFF);
    let open = open();
    let items = &open.iter().find(|open| open.handle == box_)?.template.items;
    items.iter().any(|item| u32::from(item.id) == id).then_some((box_, id))
}

const WM_SETTEXT: u32 = 0x0C;
const WM_GETTEXT: u32 = 0x0D;
const WM_GETTEXTLENGTH: u32 = 0x0E;
const BM_GETCHECK: u32 = 0xF0;
const BM_SETCHECK: u32 = 0xF1;

/// What an item of a box does with a message. `None` when the handle is of something else.
pub fn send_to_item(handle: u32, number: u32, first: u32, second: u32) -> Option<u32> {
    const WM_SETFONT: u32 = 0x30;
    const WM_GETFONT: u32 = 0x31;
    const EM_LIMITTEXT: u32 = 0xC5;
    let (box_, id) = item(handle)?;
    let text = || {
        let open = open();
        let items = open.iter().find(|open| open.handle == box_).map(|open| &open.template.items);
        let item = items.into_iter().flatten().find(|item| u32::from(item.id) == id);
        item.map(|item| encode_known(&item.text).0).unwrap_or_default()
    };
    let answer = match number {
        WM_SETTEXT => set_item_text(box_, id, Address(second)).cast_unsigned(),
        WM_GETTEXT => {
            let mut text = text();
            let Some(room) = (first as usize).checked_sub(1) else { return Some(0) };
            text.truncate(room);
            let length = u32::try_from(text.len()).unwrap_or(0);
            text.push(0);
            if Address(second).write(&text).is_ok() { length } else { 0 }
        }
        WM_GETTEXTLENGTH => u32::try_from(text().len()).unwrap_or(0),
        BM_GETCHECK => open().iter().any(|open| open.handle == box_ && open.checked.contains(&id)).into(),
        BM_SETCHECK => {
            if let Some(open) = open().iter_mut().find(|open| open.handle == box_) {
                open.checked.retain(|&checked| checked != id);
                if first != 0 {
                    open.checked.push(id);
                }
            }
            0
        }
        // The desktop chooses the letters, and does not limit how many are written.
        WM_SETFONT | WM_GETFONT | EM_LIMITTEXT => 0,
        _ => {
            state::get().report.add_not_found(format!("message {number:#x} to an item of a dialog box"));
            0
        }
    };
    Some(answer)
}

extern "stdcall" fn send_item_message(handle: u32, id: u32, number: u32, first: u32, second: u32) -> u32 {
    match get_item(handle, id) {
        0 => 0,
        item => super::send_message(item, number, first, second),
    }
}

extern "stdcall" fn get_item_text(handle: u32, id: u32, to: Address, size: u32) -> u32 {
    send_item_message(handle, id, WM_GETTEXT, size, to.0)
}

/// The number written in an item. The program is told whether there was one.
extern "stdcall" fn get_item_number(handle: u32, id: u32, is_right: Address, is_signed: i32) -> u32 {
    const LONGEST: u32 = 64;
    let read = || {
        let place = Address(state::get().heaps().take(LONGEST)?);
        let length = get_item_text(handle, id, place, LONGEST);
        let text = place.read_text(LONGEST);
        state::get().heaps().give_back(place.0);
        if length == 0 {
            return Err(Error::INVALID_PARAMETER);
        }
        let text = decode(&text?.unwrap_or_default());
        let text = text.trim();
        let number = if is_signed == 0 { text.parse().ok() } else { text.parse().ok().map(i32::cast_unsigned) };
        number.ok_or(Error::INVALID_PARAMETER)
    };
    let number = read();
    if is_right != Address(0) {
        let _ = is_right.write_u32(number.is_ok().into());
    }
    number.unwrap_or(0)
}

extern "stdcall" fn set_item_number(handle: u32, id: u32, number: u32, is_signed: i32) -> i32 {
    let text = if is_signed == 0 { number.to_string() } else { number.cast_signed().to_string() };
    write_item(handle, id, text)
}

extern "stdcall" fn check_button(handle: u32, id: u32, state: u32) -> i32 {
    success(if get_item(handle, id) == 0 {
        Err(Error::CONTROL_ID_NOT_FOUND)
    } else {
        send_item_message(handle, id, BM_SETCHECK, state, 0);
        Ok(())
    })
}

extern "stdcall" fn is_button_checked(handle: u32, id: u32) -> u32 {
    send_item_message(handle, id, BM_GETCHECK, 0, 0)
}

/// The messages of a box go to the desktop, which shows it, and not to the program.
pub extern "stdcall" fn is_dialog_message(_handle: u32, _message: Address) -> i32 {
    FALSE
}

/// Changes the text of an item of a box. `None` when the handle is of something else.
pub fn set_text(handle: u32, text: Address) -> Option<i32> {
    item(handle).map(|(box_, id)| set_item_text(box_, id, text))
}

/// The user cannot choose in a box which has more than buttons, so what the game allows there does not matter. Returns
/// whether it was disabled before.
extern "stdcall" fn enable_window(handle: u32, _is_enabled: u32) -> i32 {
    if item(handle).is_none() {
        state::get().report.add_not_found("EnableWindow for something that is not in a dialog box".to_owned());
    }
    FALSE
}

/// Marks one item of a group, and no other of it. The user does not see them: the game goes on with the one that it
/// marks at the start.
extern "stdcall" fn check_radio_button(handle: u32, first: u32, last: u32, marked: u32) -> i32 {
    let mut open = open();
    let box_ = open.iter_mut().find(|box_| box_.handle == handle);
    success(box_.ok_or(Error::INVALID_WINDOW_HANDLE).map(|box_| {
        box_.checked.retain(|id| !(first..=last).contains(id));
        box_.checked.push(marked);
    }))
}

/// The windows of the game have no frame, and fill the screen from its corner. The desktop is the whole screen.
extern "stdcall" fn get_window_rect(handle: u32, to: Address) -> i32 {
    let size = if is_box(handle) {
        Some(BOX_SIZE)
    } else if handle == super::desktop::DESKTOP {
        let mode = state::get().display().mode;
        Some([mode.width, mode.height])
    } else {
        state::get().windows().get(handle).map(|window| [window.width, window.height].map(i32::cast_unsigned))
    };
    success(
        size.ok_or(Error::INVALID_WINDOW_HANDLE)
            .and_then(|[width, height]| Ok(to.write_numbers(&[0, 0, width, height])?)),
    )
}

/// Only boxes are moved: the windows of the game are where the screen is.
extern "stdcall" fn set_window_pos(
    handle: u32,
    _after: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    flags: u32,
) -> i32 {
    if is_box(handle) { TRUE } else { super::change_place(handle, [x, y, width, height], flags) }
}

extern "stdcall" fn end_dialog(handle: u32, result: i32) -> i32 {
    if end(handle, result) { TRUE } else { FALSE }
}

extern "stdcall" fn set_item_text(handle: u32, id: u32, text: Address) -> i32 {
    const LONGEST: u32 = 4096;
    let Ok(Some(text)) = text.read_text(LONGEST) else { return FALSE };
    write_item(handle, id, decode(&text))
}

/// Changes the text of an item, or of a window inside of another one.
fn write_item(handle: u32, id: u32, text: String) -> i32 {
    if is_box(handle) {
        return change_item(handle, id, text).into();
    }
    let child = get_item(handle, id);
    if child == 0 {
        return FALSE;
    }
    let mut bytes = encode_known(&text).0;
    bytes.push(0);
    let Ok(place) = state::get().heaps().take(u32::try_from(bytes.len()).unwrap_or(u32::MAX)) else { return FALSE };
    let is_written = Address(place).write(&bytes).is_ok() && super::set_window_text(child, Address(place)) != 0;
    state::get().heaps().give_back(place);
    is_written.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_not_discs() {
        assert!(speaks_of_disc("", "Please insert the CD") && speaks_of_disc("Error", "Insira o disco 2"));
        assert!(!speaks_of_disc("", "Invalid CD-Key.") && !speaks_of_disc("Wrong CD Key", ""));
        assert!(speaks_of_disc("CD-Key", "Insert the CD first"));
    }
}
