//! Simple dialog boxes that the program carries: their texts and buttons, shown by the desktop (`kdialog` or `zenity`),
//! and the ones with lists, shown in our window.
//! The procedure of the box is told what it would be told in Windows: that it starts, and which button was pressed.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::dialog::{self, Kind, Template};
use wintux_core::menu::Texts;
use wintux_core::question::{self, Answer, Part, Question};
use wintux_core::resources::Name;
use wintux_core::text::{decode, encode_known};

use super::{boxes, frames};
use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::kernel32::{find_resource, read_name, resource_data};
use crate::api::user32::{controls, desktop, lists};
use crate::api::{Export, advapi32, export};
use crate::call::call_game;
use crate::guest::Address;
use crate::messages::{
    WM_COMMAND, WM_DESTROY, WM_GETFONT, WM_GETTEXT, WM_GETTEXTLENGTH, WM_INITDIALOG, WM_NCDESTROY, WM_SETFONT,
    WM_SETTEXT, WS_VISIBLE,
};
use crate::state;
use crate::window;

/// Unlike the handles of windows, which start at `0x1_0000` and grow slowly.
const FIRST_HANDLE: u32 = 0x7FFF_0000;
/// The items of the first box: the number of each one is added. The next box has the next 65536.
const FIRST_ITEM: u32 = 0x7F00_0000;
const ITEMS: u32 = 0x1_0000;
/// What `DialogBoxParamA` returns when there is no box.
const FAILED: i32 = -1;

pub fn exports() -> Vec<Export> {
    vec![
        export("CheckRadioButton", 16, check_radio_button as extern "stdcall" fn(_, _, _, _) -> _),
        export("CheckDlgButton", 12, check_button as extern "stdcall" fn(_, _, _) -> _),
        export("CreateDialogIndirectParamA", 20, create_dialog_in_memory as extern "stdcall" fn(_, _, _, _, _) -> _),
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
        export("GetClientRect", 8, get_client_rect as extern "stdcall" fn(_, _) -> _),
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
    /// The program is being told that it closes, and may ask for that again.
    is_closing: bool,
    /// What the program does with the messages of the box.
    program: u32,
    /// Who receives them: `box_procedure`, until the program puts its own function before it, as the library MFC does.
    procedure: u32,
    user_data: u32,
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
    let style = template.style;
    let handle = {
        let mut open = open();
        let handle = open.last().map_or(FIRST_HANDLE, |last| last.handle + 4);
        open.push(Open {
            handle,
            template,
            result: None,
            checked: Vec::new(),
            is_beside,
            is_closing: false,
            program: procedure,
            procedure: box_procedure as *const () as u32,
            user_data: 0,
        });
        handle
    };
    // The ones of a box that had this handle before.
    let first = first_item(handle);
    lists::forget(first..first + ITEMS);
    if !tell_hook(handle, style).unwrap_or(true) {
        open().retain(|box_| box_.handle != handle);
        return None;
    }
    tell(handle, WM_INITDIALOG, 0, parameter);
    Some((handle, place))
}

/// Tells the program that a box is being made, as any other window. Returns whether it may exist.
fn tell_hook(handle: u32, style: u32) -> Result<bool, Error> {
    /// The class of the boxes, by its number.
    const CLASS: u32 = 0x8002;
    let [width, height] = BOX_SIZE;
    let details = state::get().heaps().take(48)?;
    Address(details).write_numbers(&[0, 0, 0, 0, height, width, 0, 0, style, 0, CLASS, 0])?;
    let may_exist = desktop::tell_hook_of_new(handle, details);
    state::get().heaps().give_back(details);
    may_exist
}

/// Gives a message to a box. Zero when there is no such box.
pub fn tell(handle: u32, number: u32, first: u32, second: u32) -> u32 {
    let procedure = open().iter().find(|box_| box_.handle == handle).map(|box_| box_.procedure);
    procedure.map_or(0, |procedure| call_game(procedure, [handle, number, first, second]))
}

/// What a box does with a message: the program answers it, or nobody does.
extern "stdcall" fn box_procedure(handle: u32, number: u32, first: u32, second: u32) -> u32 {
    let program = open().iter().find(|box_| box_.handle == handle).map_or(0, |box_| box_.program);
    if program == 0 { 0 } else { call_game(program, [handle, number, first, second]) }
}

/// Reads one of the numbers of a box, or of an item of it, and maybe changes it. `None` when the handle is of
/// something else.
pub fn long(handle: u32, index: i32, new: Option<u32>) -> Option<Result<u32, Error>> {
    if let Some((_, id)) = item(handle) {
        return Some(match index {
            // Its messages are answered here, also when the program puts its own function before.
            -4 => Ok(controls::procedure_address()),
            -12 => Ok(id),
            -16 => Ok(item_style(handle).unwrap_or(0)),
            -20 | -21 => Ok(0),
            _ => Err(Error::INVALID_INDEX),
        });
    }
    let mut open = open();
    let box_ = open.iter_mut().find(|box_| box_.handle == handle)?;
    let field = match index {
        -4 => &mut box_.procedure,
        // `DWL_DLGPROC`.
        4 => &mut box_.program,
        -16 => &mut box_.template.style,
        -21 => &mut box_.user_data,
        // `DWL_MSGRESULT`, the module and the like: nothing reads them.
        0 | 8 | -6 | -12 | -20 => return Some(Ok(0)),
        _ => return Some(Err(Error::INVALID_INDEX)),
    };
    let old = *field;
    if let Some(new) = new {
        *field = new;
    }
    Some(Ok(old))
}

/// Runs the box until its procedure ends it, and returns what it ended with.
fn run(template: Result<(u32, Template), Error>, procedure: u32, parameter: u32) -> i32 {
    let Some((handle, place)) = start(template, procedure, parameter, false) else { return FAILED };
    if result(handle).is_none() {
        let button = choose(handle, place);
        // Another entry of a list may have ended it.
        if result(handle).is_none() {
            tell(handle, WM_COMMAND, button.into(), 0);
        }
        // A procedure that does not end its box would wait for another button, which never comes here.
        if result(handle).is_none() {
            end(handle, i32::from(button));
        }
    }
    let mut open = open();
    let position = open.iter().rposition(|box_| box_.handle == handle);
    position.and_then(|position| open.remove(position).result).unwrap_or(FAILED)
}

extern "stdcall" fn dialog_box(module: u32, name: Address, owner: u32, procedure: u32, parameter: u32) -> i32 {
    if frames::is_whole() {
        return boxes::run_box(module, name, owner, procedure, parameter);
    }
    let template = read_template(module, name);
    if let Some(_over) = over_game(&template) {
        return boxes::run_box(module, name, owner, procedure, parameter);
    }
    run(template, procedure, parameter)
}

/// Shows a box as Windows does, over the picture of the game, if it can be. One that asks for a disc is still of the
/// desktop, with one more button that changes it.
fn over_game(template: &Result<(u32, Template), Error>) -> Option<frames::OverGame> {
    let (_, Template { title, items, .. }) = template.as_ref().ok()?;
    let text = dialog::whole_text(items);
    if speaks_of_disc(title, &text) || !open().is_empty() {
        return None;
    }
    let over = frames::over_game()?;
    state::get().report.add_message(&format!("{title}: {text}"));
    Some(over)
}

/// The same, for a box that the program has in its memory.
extern "stdcall" fn dialog_box_in_memory(
    module: u32,
    place: Address,
    owner: u32,
    procedure: u32,
    parameter: u32,
) -> i32 {
    if frames::is_whole() {
        return boxes::run_box_at(module, place, owner, procedure, parameter);
    }
    let template = template_at(place);
    if let Some(_over) = over_game(&template) {
        return boxes::run_box_at(module, place, owner, procedure, parameter);
    }
    run(template, procedure, parameter)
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
extern "stdcall" fn create_dialog(module: u32, name: Address, owner: u32, procedure: u32, parameter: u32) -> u32 {
    if frames::is_whole() {
        return boxes::create_box(module, name, owner, procedure, parameter);
    }
    put_beside(read_template(module, name), procedure, parameter)
}

/// The same, for a box that the program has in its memory.
extern "stdcall" fn create_dialog_in_memory(
    _module: u32,
    place: Address,
    _owner: u32,
    procedure: u32,
    parameter: u32,
) -> u32 {
    put_beside(template_at(place), procedure, parameter)
}

fn put_beside(template: Result<(u32, Template), Error>, procedure: u32, parameter: u32) -> u32 {
    let Some((handle, place)) = start(template, procedure, parameter, true) else {
        return value_or(0, Err(Error::RESOURCE_NAME_NOT_FOUND));
    };
    let has_buttons = open()
        .iter()
        .filter(|box_| box_.handle == handle && box_.result.is_none())
        .any(|box_| box_.template.items.iter().any(|item| matches!(item.kind, Kind::Button { .. })));
    if has_buttons {
        let button = choose(handle, place);
        if result(handle).is_none() {
            tell(handle, WM_COMMAND, button.into(), 0);
        }
    }
    handle
}

/// Closes a box, as `DestroyWindow` does. `false` when the handle is of something else.
pub fn close(handle: u32) -> bool {
    let is_told = match open().iter_mut().find(|box_| box_.handle == handle) {
        Some(box_) if box_.is_closing => return true,
        Some(box_) => {
            box_.is_closing = box_.is_beside;
            box_.is_beside
        }
        None => return false,
    };
    if is_told {
        tell(handle, WM_DESTROY, 0, 0);
        tell(handle, WM_NCDESTROY, 0, 0);
    }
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

/// Whether the program ended the box, or closed it: then there is nothing more to choose, and nobody hears the answer.
fn has_ended(handle: u32) -> bool {
    !is_box(handle) || result(handle).is_some()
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
        let text = dialog::whole_text(items);
        let mut buttons: Vec<(u16, String, bool)> = (items.iter())
            .filter_map(|item| match item.kind {
                Kind::Button { is_default } => Some((item.id, dialog::label(&item.text), is_default)),
                _ => None,
            })
            .collect();
        // The first one is the default in the boxes of the desktop.
        buttons.sort_by_key(|(_, _, is_default)| !is_default);
        // The program may show only one of several.
        let field = items
            .iter()
            .find(|item| item.kind == Kind::Field && item.is_visible())
            .map(|item| (item.id, item.text.clone()));
        (box_.template.title.clone(), text, buttons, field)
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
    if field.is_none() && parts(handle).1.iter().any(Option::is_some) {
        WAITING.fetch_add(1, Ordering::Relaxed);
        let answer = choose_in_lists(handle, &title, &buttons);
        window::close_question();
        WAITING.fetch_sub(1, Ordering::Relaxed);
        TRY_AGAIN.store(false, Ordering::Relaxed);
        return answer;
    }
    // The desktop asks for one text, with a button that takes it and another one that does not.
    let Some((id, start)) = field else { return ask_user(&title, &text, &buttons) };
    let Some(written) = window::ask_text(&title, &text, &start) else { return cancel.unwrap_or(first) };
    change_item(handle, id.into(), written);
    first
}

/// The texts and the lists of a box, as people read them, and the numbers of the lists.
fn parts(handle: u32) -> (Vec<Part>, Vec<Option<u16>>) {
    let items: Vec<((i16, i16), u16, Option<String>)> = {
        let open = open();
        let Some(box_) = open.iter().find(|box_| box_.handle == handle) else { return Default::default() };
        let known = box_.template.items.iter().filter(|item| matches!(item.kind, Kind::Text | Kind::Other));
        known.map(|item| (item.place, item.id, (item.kind == Kind::Text).then(|| dialog::label(&item.text)))).collect()
    };
    let found = items.into_iter().filter_map(|(place, id, text)| match text {
        Some(text) => (!text.trim().is_empty()).then(|| (place, Part::Text(text.trim().to_owned()), None)),
        None => lists::texts(first_item(handle) + u32::from(id))
            .map(|(entries, chosen)| (place, Part::List(entries, chosen), Some(id))),
    });
    let found: Vec<_> = found.collect();
    let places: Vec<_> = found.iter().map(|(place, _, id)| (id.is_some(), *place)).collect();
    question::order(&places).into_iter().map(|item| (found[item].1.clone(), found[item].2)).unzip()
}

/// Shows a box with lists in our window until a button is pressed. The program knows of each entry that is chosen, as
/// it may change the other lists.
fn choose_in_lists(handle: u32, title: &str, buttons: &[(u16, String, bool)]) -> u16 {
    /// `LBN_SELCHANGE` and `CBN_SELCHANGE`.
    const ANOTHER_CHOSEN: u32 = 1;
    let button = |index: usize| buttons.get(index).map_or(dialog::OK, |&(id, ..)| id);
    let labels: Vec<String> = buttons.iter().map(|(_, label, _)| label.clone()).collect();
    let mut is_again = false;
    loop {
        let (parts, ids) = parts(handle);
        let answer = window::ask_question(Question::new(title, parts, labels.clone()), is_again);
        let (list, entry) = match answer {
            None => return button(0),
            Some(Answer::Button(index)) => return button(index),
            Some(Answer::GaveUp) if buttons.iter().any(|&(id, ..)| id == dialog::CANCEL) => return dialog::CANCEL,
            Some(Answer::GaveUp) => return button(0),
            Some(Answer::Entry { list, entry }) => (list, entry),
        };
        is_again = true;
        let Some(id) = ids.into_iter().flatten().nth(list) else { continue };
        let item = first_item(handle) + u32::from(id);
        lists::choose(item, entry);
        tell(handle, WM_COMMAND, ANOTHER_CHOSEN << 16 | u32::from(id), item);
        if has_ended(handle) {
            return button(0);
        }
    }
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
    // `Esc` gives the last one.
    let mut buttons = buttons.to_vec();
    buttons.sort_by_key(|&(id, ..)| Some(id) == cancel && id != first);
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
pub extern "stdcall" fn get_item(handle: u32, id: u32) -> u32 {
    if !is_box(handle) {
        let mut windows = state::get().windows();
        let children = windows.children(handle);
        let found = children.into_iter().find(|&child| windows.get(child).is_some_and(|window| window.id == id));
        return value_or(0, found.ok_or(Error::CONTROL_ID_NOT_FOUND));
    }
    let item = first_item(handle) + (id & 0xFFFF);
    value_or(0, self::item(item).map(|_| item).ok_or(Error::CONTROL_ID_NOT_FOUND))
}

/// The handle of the item zero of a box.
fn first_item(handle: u32) -> u32 {
    FIRST_ITEM + (handle - FIRST_HANDLE) / 4 * ITEMS
}

/// The style of an item of a box, by its handle.
pub fn item_style(handle: u32) -> Option<u32> {
    let (box_, id) = item(handle)?;
    let open = open();
    let items = &open.iter().find(|open| open.handle == box_)?.template.items;
    items.iter().find(|item| u32::from(item.id) == id).map(|item| item.style)
}

/// Shows or hides an item of a box, and returns whether it was visible. `None` when the handle is of something else.
pub fn show_item(handle: u32, is_visible: bool) -> Option<bool> {
    let (box_, id) = item(handle)?;
    let mut open = open();
    let items = &mut open.iter_mut().find(|open| open.handle == box_)?.template.items;
    let item = items.iter_mut().find(|item| u32::from(item.id) == id)?;
    let was_visible = item.is_visible();
    item.style = item.style & !WS_VISIBLE | if is_visible { WS_VISIBLE } else { 0 };
    Some(was_visible)
}

/// The box and the number of an item, by its handle.
fn item(handle: u32) -> Option<(u32, u32)> {
    let place = handle.checked_sub(FIRST_ITEM)?;
    let (box_, id) = (FIRST_HANDLE + (place >> 16) * 4, place & 0xFFFF);
    let open = open();
    let items = &open.iter().find(|open| open.handle == box_)?.template.items;
    items.iter().any(|item| u32::from(item.id) == id).then_some((box_, id))
}

const BM_GETCHECK: u32 = 0xF0;
const BM_SETCHECK: u32 = 0xF1;

/// What an item of a box does with a message. `None` when the handle is of something else.
pub fn send_to_item(handle: u32, number: u32, first: u32, second: u32) -> Option<u32> {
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
        _ => lists::answer(handle, number, first, second, false).unwrap_or_else(|| {
            state::get().report.add_not_found(format!("message {number:#x} to an item of a dialog box"));
            0
        }),
    };
    Some(answer)
}

extern "stdcall" fn send_item_message(handle: u32, id: u32, number: u32, first: u32, second: u32) -> u32 {
    match get_item(handle, id) {
        0 => 0,
        item => super::queue::send_message(item, number, first, second),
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
pub extern "stdcall" fn is_dialog_message(handle: u32, message: Address) -> i32 {
    if frames::is_whole() {
        return boxes::is_message(handle, message);
    }
    FALSE
}

/// Changes the text of an item of a box. `None` when the handle is of something else.
pub fn set_text(handle: u32, text: Address) -> Option<i32> {
    item(handle).map(|(box_, id)| set_item_text(box_, id, text))
}

/// The user cannot choose in a box which has more than buttons, so what the game allows there does not matter. Returns
/// whether it was disabled before.
extern "stdcall" fn enable_window(handle: u32, is_enabled: u32) -> i32 {
    if frames::is_whole() {
        return frames::enable(handle, is_enabled != 0);
    }
    if item(handle).is_none() {
        state::get().report.add_not_found("EnableWindow for something that is not in a dialog box".to_owned());
    }
    FALSE
}

/// Marks one item of a group, and no other of it. The user does not see them: the game goes on with the one that it
/// marks at the start.
extern "stdcall" fn check_radio_button(handle: u32, first: u32, last: u32, marked: u32) -> i32 {
    if frames::is_whole() {
        for id in first..=last {
            send_item_message(handle, id, BM_SETCHECK, u32::from(id == marked), 0);
        }
        return TRUE;
    }
    let mut open = open();
    let box_ = open.iter_mut().find(|box_| box_.handle == handle);
    success(box_.ok_or(Error::INVALID_WINDOW_HANDLE).map(|box_| {
        box_.checked.retain(|id| !(first..=last).contains(id));
        box_.checked.push(marked);
    }))
}

/// The windows of the game have no frame, and fill the screen from its corner. The desktop is the whole screen.
extern "stdcall" fn get_window_rect(handle: u32, to: Address) -> i32 {
    if frames::is_whole() && handle != super::desktop::DESKTOP && handle != 0 {
        let place = state::get().windows().place(handle).ok_or(Error::INVALID_WINDOW_HANDLE);
        return success(place.and_then(|place| Ok(to.write_numbers(&place.map(i32::cast_unsigned))?)));
    }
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

/// The inside of a window, which starts at zero.
extern "stdcall" fn get_client_rect(handle: u32, to: Address) -> i32 {
    let place = {
        let windows = state::get().windows();
        windows.inner_place(handle).filter(|_| windows.is_whole)
    };
    match place {
        Some([left, top, right, bottom]) => {
            success(to.write_numbers(&[0, 0, right - left, bottom - top].map(i32::cast_unsigned)).map_err(Error::from))
        }
        None => get_window_rect(handle, to),
    }
}

/// Only boxes are moved: the windows of the game are where the screen is.
pub extern "stdcall" fn set_window_pos(
    handle: u32,
    after: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    flags: u32,
) -> i32 {
    if frames::is_whole() {
        return frames::set_place(handle, after, [x, y, width, height], flags);
    }
    if is_box(handle) { TRUE } else { super::places::change_place(handle, [x, y, width, height], flags) }
}

extern "stdcall" fn end_dialog(handle: u32, result: i32) -> i32 {
    if frames::is_whole() {
        return boxes::end(handle, result);
    }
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
    let is_written =
        Address(place).write(&bytes).is_ok() && super::windows::set_window_text(child, Address(place)) != 0;
    state::get().heaps().give_back(place);
    is_written.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_that_the_program_closes_or_ends_has_nothing_to_choose() {
        /// Of no box that a program makes.
        const HANDLE: u32 = FIRST_HANDLE + 0x1000;
        assert!(has_ended(HANDLE));
        open().push(Open {
            handle: HANDLE,
            template: Template { style: 0, title: String::new(), items: Vec::new() },
            result: None,
            checked: Vec::new(),
            is_beside: true,
            is_closing: false,
            program: 0,
            procedure: 0,
            user_data: 0,
        });
        assert!(!has_ended(HANDLE));
        end(HANDLE, 3);
        assert!(has_ended(HANDLE));
        open().retain(|box_| box_.handle != HANDLE);
    }

    #[test]
    fn keys_are_not_discs() {
        assert!(speaks_of_disc("", "Please insert the CD") && speaks_of_disc("Error", "Insira o disco 2"));
        assert!(!speaks_of_disc("", "Invalid CD-Key.") && !speaks_of_disc("Wrong CD Key", ""));
        assert!(speaks_of_disc("CD-Key", "Insert the CD first"));
    }
}
