//! Simple dialog boxes that the program carries: their texts and buttons, shown by the desktop (`kdialog` or `zenity`).
//! The procedure of the box is told what it would be told in Windows: that it starts, and which button was pressed.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::dialog::{self, Kind, Template};
use wintux_core::menu::Texts;
use wintux_core::resources::Name;
use wintux_core::text::decode;

use crate::api::error::{Error, FALSE, TRUE, success};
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
/// What `DialogBoxParamA` returns when there is no box.
const FAILED: i32 = -1;

pub fn exports() -> Vec<Export> {
    vec![
        export("DialogBoxParamA", 20, dialog_box as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("EndDialog", 8, end_dialog as extern "stdcall" fn(_, _) -> _),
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

/// Runs the box until its procedure ends it, and returns what it ended with.
extern "stdcall" fn dialog_box(module: u32, name: Address, _owner: u32, procedure: u32, parameter: u32) -> i32 {
    let (place, template) = match read_template(module, name) {
        Ok(found) => found,
        Err(error) => {
            state::get().report.add_not_found(format!("dialog box: {error:?}"));
            return FAILED;
        }
    };
    let handle = {
        let mut open = open();
        let handle = FIRST_HANDLE + u32::try_from(open.len()).unwrap_or(0) * 4;
        open.push(Open { handle, template, result: None });
        handle
    };
    call_game(procedure, [handle, WM_INITDIALOG, 0, parameter]);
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
    let (title, text, buttons) = {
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
        (box_.template.title.clone(), texts.join("\n\n"), buttons)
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
    ask_user(&title, &text, &buttons)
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

/// Whether a box is about the disc, in the languages of the games of the time.
fn speaks_of_disc(title: &str, text: &str) -> bool {
    const WORDS: [&str; 6] = ["disc", "disk", "disco", "disque", "cd-rom", "cdrom"];
    let all = format!("{title} {text}");
    let lower = all.to_lowercase();
    all.contains("CD") || WORDS.iter().any(|word| lower.contains(word))
}

/// The box is not drawn by us, so where it is does not matter: programs ask only to put it in the middle.
const BOX_SIZE: [u32; 2] = [400, 200];

fn is_box(handle: u32) -> bool {
    open().iter().any(|box_| box_.handle == handle)
}

/// The windows of the game have no frame, and fill the screen from its corner.
extern "stdcall" fn get_window_rect(handle: u32, to: Address) -> i32 {
    let size = if is_box(handle) {
        Some(BOX_SIZE)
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
    _x: i32,
    _y: i32,
    _width: i32,
    _height: i32,
    _flags: u32,
) -> i32 {
    if is_box(handle) {
        return TRUE;
    }
    state::get().report.add_not_found("SetWindowPos for a window that is not a dialog box".to_owned());
    FALSE
}

extern "stdcall" fn end_dialog(handle: u32, result: i32) -> i32 {
    if end(handle, result) { TRUE } else { FALSE }
}

extern "stdcall" fn set_item_text(handle: u32, id: u32, text: Address) -> i32 {
    const LONGEST: u32 = 4096;
    let Ok(Some(text)) = text.read_text(LONGEST) else { return FALSE };
    let text = decode(&text);
    let mut open = open();
    let item = (open.iter_mut())
        .find(|box_| box_.handle == handle)
        .and_then(|box_| box_.template.items.iter_mut().find(|item| u32::from(item.id) == id & 0xFFFF));
    item.map(|item| item.text = text).is_some().into()
}
