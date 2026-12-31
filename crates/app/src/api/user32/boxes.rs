//! Dialog boxes made of windows, for `frames`: each control is one, and the program may draw them and change them.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::dialog::{self, ClassName as Wanted, Whole};
use wintux_core::resources::Name;
use wintux_core::text::encode_known;

use super::queue::{read_message, send, write_message};
use super::windows::create;
use super::{controls, frames};
use crate::api::error::{Error, FALSE, TRUE};
use crate::api::gdi32;
use crate::api::kernel32::{find_resource, read_name, resource_data};
use crate::api::{Export, export};
use crate::call::call_game;
use crate::guest::Address;
use crate::messages::{
    Class, ClassName, Message, WM_ACTIVATE, WM_CLOSE, WM_COMMAND, WM_ERASEBKGND, WM_GETDLGCODE, WM_INITDIALOG,
    WM_KEYDOWN, WM_KEYUP, WM_SETFOCUS, WM_SETFONT, WS_CHILD, WS_DISABLED, WS_VISIBLE,
};
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![export("DefDlgProcA", 16, default_box_procedure as extern "stdcall" fn(_, _, _, _) -> _)]
}

const WM_CTLCOLORDLG: u32 = 0x136;
const WM_NEXTDLGCTL: u32 = 0x28;
const DM_GETDEFID: u32 = 0x400;
const DM_SETDEFID: u32 = 0x401;
pub const BM_CLICK: u32 = 0xF5;
pub const BM_SETSTYLE: u32 = 0xF4;
const WS_TABSTOP: u32 = 0x1_0000;
const WS_GROUP: u32 = 0x2_0000;
/// Where a box keeps the answer of its procedure, and the procedure.
const ANSWER: usize = 0;
const PROCEDURE: usize = 4;
const CLASS: &str = "#32770";

/// What is known of each box, by its window.
#[derive(Clone, Default)]
struct Box {
    default: u32,
    result: Option<i32>,
    font: u32,
    /// The control with the keyboard when another window took it.
    last_focus: u32,
}

static BOXES: Mutex<BTreeMap<u32, Box>> = Mutex::new(BTreeMap::new());

fn boxes() -> MutexGuard<'static, BTreeMap<u32, Box>> {
    BOXES.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn is_box(handle: u32) -> bool {
    boxes().contains_key(&handle)
}

pub fn forget(handle: u32) {
    let old = boxes().remove(&handle);
    if let Some(font) = old.map(|old| old.font).filter(|&font| font != 0) {
        gdi32::delete(font);
    }
    controls::forget(handle);
}

/// The classes that `register_classes` added.
static ADDED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Takes out the classes that `register_classes` added.
pub fn forget_classes() {
    let names = std::mem::take(&mut *ADDED.lock().unwrap_or_else(PoisonError::into_inner));
    let mut windows = state::get().windows();
    for name in names {
        windows.unregister(&ClassName::Text(name));
    }
}

/// The classes that Windows has for every program.
pub fn register_classes() {
    let mut classes = controls::classes();
    classes.push((CLASS, default_box_procedure as *const () as u32, 30));
    for (name, procedure, window_bytes) in classes {
        let atom = state::get().windows().register(Class {
            name: name.to_owned(),
            procedure,
            cursor: 32_512,
            background: 0,
            window_bytes,
            has_double_clicks: true,
        });
        if atom.is_some() {
            ADDED.lock().unwrap_or_else(PoisonError::into_inner).push(name.to_owned());
        }
    }
}

/// The font of the titles of boxes and windows.
pub fn title_font() -> u32 {
    static FONT: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *FONT.get_or_init(|| gdi32::add_font(b"MS Sans Serif", -11, 0, 700))
}

fn read_template(module: u32, name: &Name) -> Result<(u32, Whole), Error> {
    const LARGEST: u32 = 0x1_0000;
    let found = find_resource(module, &Name::Number(dialog::KIND), name)?;
    let (place, size) = resource_data(module, found)?;
    let mut data = vec![0; size.min(LARGEST) as usize];
    place.read(&mut data)?;
    Ok((place.0, dialog::read_whole(&data).map_err(|_| Error::RESOURCE_NAME_NOT_FOUND)?))
}

pub fn template_of(module: u32, name: u32) -> Result<(u32, Whole), Error> {
    read_template(module, &Name::Number(name))
}

/// A template that the program has in its memory.
fn template_at(place: Address) -> Result<Whole, Error> {
    let mut data = Vec::new();
    for part in 0..0x400 {
        let mut bytes = [0; 64];
        if place.after(part * 64).and_then(|place| place.read(&mut bytes)).is_err() {
            break;
        }
        data.extend(bytes);
        if let Ok(whole) = dialog::read_whole(&data) {
            return Ok(whole);
        }
    }
    Err(Error::INVALID_PARAMETER)
}

/// Makes the box and its controls. Its procedure learns that it starts.
fn make(module: u32, whole: &Whole, owner: u32, procedure: u32, parameter: u32) -> Option<u32> {
    const DS_MODALFRAME: u32 = 0x80;
    const DS_CENTER: u32 = 0x800;
    const DS_CONTROL: u32 = 0x400;
    const DEFAULT_BUTTON: u32 = 1;
    const NOT_SAID: i16 = i16::MIN;
    let font = whole.font.as_ref().map_or(0, |(points, weight, name)| {
        let height = -(i32::from(*points) * 96 + 36) / 72;
        gdi32::add_font(&encode_known(name).0, height, 0, i32::from(*weight))
    });
    let [across, down] = gdi32::letter_size(font);
    let to_dots = |[x, y, width, height]: [i16; 4]| {
        let turn = |value: i16, unit: i32, parts: i32| (i32::from(value) * unit + parts / 2).div_euclid(parts);
        [turn(x, across, 4), turn(y, down, 8), turn(width, across, 4), turn(height, down, 8)]
    };
    let style = whole.style & !WS_VISIBLE | 0x0400_0000;
    let is_inside = style & WS_CHILD != 0;
    let mut extended_style = whole.extended_style;
    if style & DS_MODALFRAME != 0 {
        extended_style |= 1;
    }
    let [mut x, mut y, width, height] = to_dots(whole.place);
    let frame = frames::usual_frame(style, extended_style);
    let (width, height) = (width + frame[0] + frame[2], height + frame[1] + frame[3]);
    let owner_place = state::get().windows().inner_place(owner);
    let (screen_width, screen_height) = super::places::screen_size();
    if whole.style & DS_CENTER != 0 || whole.place[0] == NOT_SAID {
        (x, y) = ((screen_width - width) / 2, (screen_height - height) / 2);
    } else if !is_inside && let Some(place) = owner_place {
        (x, y) = (x + place[0] - frame[0], y + place[1] - frame[1]);
    }
    if !is_inside {
        x = x.clamp(0, (screen_width - width).max(0));
        y = y.clamp(0, (screen_height - height).max(0));
        (x, y) = frames::inside_game([x, y, width, height]);
    }
    let class = match &whole.class {
        Wanted::Text(name) if !name.is_empty() => ClassName::Text(name.clone()),
        Wanted::Number(number) => ClassName::Atom(*number),
        Wanted::Text(_) => ClassName::Text(CLASS.to_owned()),
    };
    let numbers = |[x, y, width, height]: [i32; 4], style: u32, extended: u32, id: u32, parent: u32| {
        let [x, y, width, height] = [x, y, width, height].map(i32::cast_unsigned);
        [0, module, id, parent, height, width, y, x, style, 0, 0, extended]
    };
    let title = encode_known(&whole.title).0;
    let handle = create_named(class, title, numbers([x, y, width, height], style, extended_style, 0, owner));
    if handle == 0 {
        return None;
    }
    boxes().insert(handle, Box { font, ..Box::default() });
    set_extra(handle, PROCEDURE, procedure);
    for control in &whole.controls {
        const NAMES: [&str; 6] = ["button", "edit", "static", "listbox", "scrollbar", "combobox"];
        let class = match &control.class {
            Wanted::Number(number) => {
                let name = usize::from(*number).checked_sub(0x80).and_then(|index| NAMES.get(index));
                ClassName::Text(name.copied().unwrap_or("static").to_owned())
            }
            Wanted::Text(name) => ClassName::Text(name.clone()),
        };
        let text = match &control.text {
            Wanted::Text(text) => encode_known(text).0,
            Wanted::Number(number) => format!("#{number}").into_bytes(),
        };
        let place = to_dots(control.place);
        let details = numbers(place, control.style | WS_CHILD, control.extended_style, control.id, handle);
        let is_button = matches!(&class, ClassName::Text(name) if name.eq_ignore_ascii_case("button"));
        let made = create_named(class, text, details);
        if made == 0 {
            let class = &control.class;
            state::get().report.add_not_found(format!("user32.dll: a control of the class {class:?} in a box"));
            continue;
        }
        if font != 0 {
            send(made, WM_SETFONT, font, 0);
        }
        if is_button && control.style & 0xF == DEFAULT_BUTTON {
            set_default(handle, control.id);
        }
    }
    send(handle, WM_SETFONT, font, 0);
    let first = next_control(handle, 0, false);
    let must_choose = send(handle, WM_INITDIALOG, first, parameter) != 0;
    let chosen = if must_choose {
        // Again: the procedure may have disabled it.
        (whole.style & DS_CONTROL == 0).then(|| next_control(handle, 0, false))
    } else {
        // The one that the procedure chose, if it did.
        let windows = state::get().windows();
        windows.focus.filter(|focus| windows.inside(handle).contains(focus))
    };
    if let (Some(chosen), Some(found)) = (chosen, boxes().get_mut(&handle)) {
        found.last_focus = chosen;
    }
    if whole.style & WS_VISIBLE != 0 && result(handle).is_none() && super::exists(handle).is_ok() {
        frames::show(handle, 1);
    }
    super::exists(handle).is_ok().then_some(handle)
}

/// The program can read the class and the text of the window when it is created. Windows gives the class of the boxes
/// as a number, and some programs know them by it.
fn create_named(class: ClassName, text: Vec<u8>, mut details: [u32; 12]) -> u32 {
    const NUMBER: u32 = 32_770;
    let class_name = match &class {
        ClassName::Text(name) if name != CLASS => encode_known(name).0,
        _ => Vec::new(),
    };
    let place = state::get().heaps().take(u32::try_from(text.len() + class_name.len()).unwrap_or(0) + 2).unwrap_or(0);
    if Address(place).write(&[&text[..], &[0], &class_name, &[0]].concat()).is_ok() {
        let class_place = place + u32::try_from(text.len()).unwrap_or(0) + 1;
        (details[9], details[10]) = (place, if class_name.is_empty() { NUMBER } else { class_place });
    }
    let handle = create(Ok(class), text, details);
    if place != 0 {
        state::get().heaps().give_back(place);
    }
    handle
}

fn set_default(handle: u32, id: u32) {
    if let Some(found) = boxes().get_mut(&handle) {
        found.default = id;
    }
}

fn result(handle: u32) -> Option<i32> {
    boxes().get(&handle).and_then(|found| found.result)
}

fn extra(handle: u32, place: usize) -> u32 {
    let mut windows = state::get().windows();
    let bytes = windows.get(handle).and_then(|window| window.extra.get(place..)?.first_chunk::<4>().copied());
    bytes.map_or(0, u32::from_le_bytes)
}

fn set_extra(handle: u32, place: usize, value: u32) {
    let mut windows = state::get().windows();
    let bytes = windows.get(handle).and_then(|window| window.extra.get_mut(place..)?.first_chunk_mut::<4>());
    if let Some(bytes) = bytes {
        *bytes = value.to_le_bytes();
    }
}

fn read(module: u32, name: Address) -> Result<Whole, Error> {
    Ok(read_template(module, &read_name(name)?)?.1)
}

fn told<T>(found: Result<T, Error>) -> Option<T> {
    found.map_err(|error| state::get().report.add_not_found(format!("dialog box: {error:?}"))).ok()
}

pub fn create_box(module: u32, name: Address, owner: u32, procedure: u32, parameter: u32) -> u32 {
    let whole = told(read(module, name));
    whole.and_then(|whole| make(module, &whole, owner, procedure, parameter)).unwrap_or(0)
}

pub fn run_box(module: u32, name: Address, owner: u32, procedure: u32, parameter: u32) -> i32 {
    told(read(module, name)).map_or(-1, |whole| run(module, &whole, owner, procedure, parameter))
}

pub fn run_box_at(module: u32, place: Address, owner: u32, procedure: u32, parameter: u32) -> i32 {
    told(template_at(place)).map_or(-1, |whole| run(module, &whole, owner, procedure, parameter))
}

/// A box of ours, which only says something. Its size and the ones of its controls are in the units of the boxes.
pub fn tell(owner: u32, whole: &Whole, picture: u32) {
    run(0, whole, owner, only_ends as *const () as u32, picture);
}

/// The procedure of a box with nothing to choose. It starts with the picture that its first control shows, which is the one in front.
extern "stdcall" fn only_ends(handle: u32, number: u32, _first: u32, second: u32) -> u32 {
    const STM_SETIMAGE: u32 = 0x172;
    match number {
        WM_INITDIALOG => {
            let shown = state::get().windows().children(handle).last().copied().filter(|_| second != 0);
            shown.map(|control| send(control, STM_SETIMAGE, 0, second));
            1
        }
        WM_COMMAND => {
            end(handle, 0);
            1
        }
        _ => 0,
    }
}

/// The program waits here until the box ends, and its owner cannot be used.
fn run(module: u32, whole: &Whole, owner: u32, procedure: u32, parameter: u32) -> i32 {
    let owner = if owner == 0 { 0 } else { state::get().windows().outermost(owner) };
    let was_disabled = owner != 0 && frames::enable(owner, false) != FALSE;
    let made = make(module, whole, owner, procedure, parameter);
    if let Some(handle) = made {
        if result(handle).is_none() {
            frames::show(handle, 1);
        }
        wait(handle);
    }
    if owner != 0 && !was_disabled {
        frames::enable(owner, true);
    }
    let Some(handle) = made else { return -1 };
    let answer = result(handle).unwrap_or(0);
    // Without another one to activate, nobody has the keyboard when it is hidden: its owner could not be used yet.
    let is_active = state::get().windows().active.is_none_or(|active| active == handle);
    if super::exists(handle).is_ok() {
        frames::destroy(handle);
    }
    if owner != 0 && is_active {
        frames::activate(owner);
    }
    answer
}

fn wait(handle: u32) {
    let Ok(place) = state::get().heaps().take(28).map(Address) else { return };
    while result(handle).is_none() && super::exists(handle).is_ok() {
        if super::queue::get_message(place, 0, 0, 0) == FALSE {
            // The end of the program is for the loop outside.
            let code = read_message(place).map_or(0, |message| message.first);
            super::queue::post_quit_message(code.cast_signed());
            break;
        }
        if super::desktop::tell_hook_of_box(place) {
            continue;
        }
        if is_message(handle, place) == FALSE {
            super::queue::translate_message(place);
            super::queue::dispatch_message(place);
        }
    }
    state::get().heaps().give_back(place.0);
}

pub fn end(handle: u32, value: i32) -> i32 {
    let found = boxes().get_mut(&handle).map(|found| found.result = Some(value)).is_some();
    if found {
        frames::show(handle, 0);
        // Whoever waits for a message looks again.
        state::get().windows().changed(super::thread()).set();
        let pointer = state::get().windows().pointer;
        let empty = Message { window: 0, number: 0, first: 0, second: 0, time: 0, pointer };
        state::get().windows().post(super::thread(), empty);
    }
    found.into()
}

/// The next control where `Tab` stops, after another one, or before it. Zero for the first.
fn next_control(handle: u32, from: u32, is_back: bool) -> u32 {
    let mut windows = state::get().windows();
    // The first one that was made is the one in front.
    let mut controls: Vec<u32> = windows.children(handle).into_iter().rev().collect();
    if is_back {
        controls.reverse();
    }
    let start = controls.iter().position(|&control| control == from).map_or(0, |place| place + 1);
    let start = start.min(controls.len());
    controls.rotate_left(start);
    let mut is_stop = |&control: &u32| {
        windows
            .get(control)
            .is_some_and(|window| window.style & (WS_VISIBLE | WS_TABSTOP | WS_DISABLED) == WS_VISIBLE | WS_TABSTOP)
    };
    controls.into_iter().find(|control| is_stop(control)).unwrap_or(0)
}

/// The next control of the same group, for the arrows.
fn next_in_group(handle: u32, from: u32, is_back: bool) -> u32 {
    let mut windows = state::get().windows();
    let controls: Vec<u32> = windows.children(handle).into_iter().rev().collect();
    let Some(at) = controls.iter().position(|&control| control == from) else { return from };
    let mut style = |place: usize| windows.get(controls[place]).map_or(0, |window| window.style);
    let start = (0..=at).rev().find(|&place| style(place) & WS_GROUP != 0).unwrap_or(0);
    let end = (at + 1..controls.len()).find(|&place| style(place) & WS_GROUP != 0).unwrap_or(controls.len());
    let count = end - start;
    (1..count)
        .map(|step| if is_back { count - step } else { step })
        .map(|step| start + (at - start + step) % count)
        .find(|&place| style(place) & (WS_VISIBLE | WS_DISABLED) == WS_VISIBLE)
        .map_or(from, |place| controls[place])
}

fn child(handle: u32, id: u32) -> u32 {
    super::dialogs::get_item(handle, id)
}

fn is_enabled(handle: u32) -> bool {
    state::get().windows().get(handle).is_some_and(|window| window.style & WS_DISABLED == 0)
}

/// `IsDialogMessage`: the keys that move between the controls, press the default button or close the box.
pub fn is_message(handle: u32, place: Address) -> i32 {
    const WM_CHAR: u32 = 0x102;
    const WANTS_ARROWS: u32 = 1;
    const WANTS_TAB: u32 = 2;
    const WANTS_ALL: u32 = 4;
    const IS_BUTTON: u32 = 0x10 | 0x20;
    const IS_CHOICE: u32 = 0x40;
    const TAB: u32 = 9;
    const ENTER: u32 = 13;
    const ESCAPE: u32 = 27;
    const SHIFT: u8 = 0x10;
    let Ok(message) = read_message(place) else { return FALSE };
    let is_ours = {
        let windows = state::get().windows();
        message.window == handle || windows.inside(handle).contains(&message.window)
    };
    if !is_ours || !is_box(handle) {
        return FALSE;
    }
    if message.number == WM_KEYDOWN {
        let wants = send(message.window, WM_GETDLGCODE, message.first, place.0);
        if wants & WANTS_ALL == 0 {
            let has_shift = state::get().windows().is_down(SHIFT);
            match message.first {
                TAB if wants & WANTS_TAB == 0 => {
                    move_to(handle, next_control(handle, message.window, has_shift));
                    return TRUE;
                }
                0x25..=0x28 if wants & WANTS_ARROWS == 0 => {
                    let next = next_in_group(handle, message.window, message.first <= 0x26);
                    move_to(handle, next);
                    if next != message.window && send(next, WM_GETDLGCODE, 0, 0) & IS_CHOICE != 0 {
                        send(next, BM_CLICK, 0, 0);
                    }
                    return TRUE;
                }
                ENTER => {
                    let id = if wants & IS_BUTTON != 0 {
                        state::get().windows().get(message.window).map_or(0, |window| window.id)
                    } else {
                        send(handle, DM_GETDEFID, 0, 0) & 0xFFFF
                    };
                    let id = if id == 0 { u32::from(dialog::OK) } else { id };
                    let button = child(handle, id);
                    if button == 0 || is_enabled(button) {
                        send(handle, WM_COMMAND, id, button);
                    }
                    return TRUE;
                }
                ESCAPE => {
                    let id = u32::from(dialog::CANCEL);
                    let button = child(handle, id);
                    if button == 0 || is_enabled(button) {
                        send(handle, WM_COMMAND, id, button);
                    }
                    return TRUE;
                }
                _ => {}
            }
        }
    }
    if write_message(place, message).is_err() {
        return FALSE;
    }
    if matches!(message.number, WM_KEYDOWN | WM_KEYUP) || message.number != WM_CHAR {
        super::queue::translate_message(place);
    }
    super::queue::dispatch_message(place);
    TRUE
}

fn move_to(handle: u32, control: u32) {
    const EM_SETSEL: u32 = 0xB1;
    const HAS_TEXT: u32 = 8;
    if control == 0 {
        return;
    }
    frames::focus(control);
    let wants = send(control, WM_GETDLGCODE, 0, 0);
    if wants & HAS_TEXT != 0 {
        send(control, EM_SETSEL, 0, u32::MAX);
    }
    let _ = handle;
}

/// The procedure of the class of boxes: asks the one of the program first.
pub extern "stdcall" fn default_box_procedure(handle: u32, number: u32, first: u32, second: u32) -> u32 {
    let procedure = extra(handle, PROCEDURE);
    set_extra(handle, ANSWER, 0);
    let answer = if procedure == 0 { 0 } else { call_game(procedure, [handle, number, first, second]) };
    if answer != 0 {
        // The ones whose answer is not kept in the box.
        let is_direct = matches!(number, 0x132..=0x138 | WM_INITDIALOG | 0x37 | 0x39 | 0x2E | 0x2F);
        return if is_direct { answer } else { extra(handle, ANSWER) };
    }
    if super::exists(handle).is_err() {
        return 0;
    }
    match number {
        WM_ERASEBKGND => {
            let brush = send(handle, WM_CTLCOLORDLG, first, handle);
            let size = state::get().windows().inner_place(handle);
            if let Some([left, top, right, bottom]) = size.filter(|_| brush != 0) {
                let _ = gdi32::fill_rect(first, [0, 0, right - left, bottom - top], brush);
            }
            1
        }
        WM_ACTIVATE | WM_SETFOCUS if number == WM_SETFOCUS || first & 0xFFFF != 0 => {
            let last = boxes().get(&handle).map_or(0, |found| found.last_focus);
            let is_there = super::exists(last).is_ok();
            let next = if last != 0 && is_there && is_enabled(last) { last } else { next_control(handle, 0, false) };
            if next != 0 && state::get().windows().is_seen(next) {
                move_to(handle, next);
            }
            0
        }
        WM_ACTIVATE => {
            let focus = state::get().windows().focus.unwrap_or(0);
            if let Some(found) = boxes().get_mut(&handle).filter(|_| focus != 0) {
                found.last_focus = focus;
            }
            0
        }
        WM_CLOSE => {
            let button = child(handle, dialog::CANCEL.into());
            if button == 0 || is_enabled(button) {
                super::queue::post_message(handle, WM_COMMAND, dialog::CANCEL.into(), button);
            }
            0
        }
        WM_NEXTDLGCTL => {
            let next = if second & 0xFFFF != 0 {
                first
            } else {
                next_control(handle, state::get().windows().focus.unwrap_or(0), first != 0)
            };
            move_to(handle, next);
            0
        }
        DM_GETDEFID => {
            const HAS_ONE: u32 = 0x534B_0000;
            let default = boxes().get(&handle).map_or(0, |found| found.default);
            if default == 0 { 0 } else { HAS_ONE | default & 0xFFFF }
        }
        DM_SETDEFID => {
            set_default(handle, first);
            1
        }
        0x31 => boxes().get(&handle).map_or(0, |found| found.font),
        _ => super::queue::def_window_proc(handle, number, first, second),
    }
}
