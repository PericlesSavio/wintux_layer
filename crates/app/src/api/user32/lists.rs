//! What the lists of Windows, with or without a box to open them, keep: their texts, a number of the program with
//! each one, and which one is chosen. They are not drawn. Also whether a button is marked. The lists of dialog boxes
//! are kept here too.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::{Mutex, PoisonError};

use wintux_core::text;

use crate::api::user32::dialogs;
use crate::api::wide::{narrow_part, widen};
use crate::guest::Address;
use crate::messages::WM_NCDESTROY;
use crate::state;

struct Item {
    /// In the code page.
    text: Vec<u8>,
    data: u32,
}

#[derive(Default)]
struct List {
    items: Vec<Item>,
    chosen: Option<usize>,
    /// Of a button.
    mark: u32,
}

static LISTS: Mutex<BTreeMap<u32, List>> = Mutex::new(BTreeMap::new());

const NONE: u32 = u32::MAX;
const MAX_TEXT: u32 = 0x1_0000;

/// What a message asks. The two kinds of lists have the same requests, with other numbers.
#[derive(Clone, Copy)]
enum Request {
    Add,
    Insert,
    Delete,
    Clear,
    Choose,
    /// Chooses the first one whose text starts so.
    ChooseText,
    Chosen,
    Text,
    TextLength,
    Count,
    Data,
    SetData,
    Find,
    FindWhole,
    Mark,
    SetMark,
}

/// The second value is whether it is of a list inside a box.
const fn request(number: u32) -> Option<(Request, bool)> {
    Some(match number {
        0x180 => (Request::Add, false),
        0x181 => (Request::Insert, false),
        0x182 => (Request::Delete, false),
        0x184 => (Request::Clear, false),
        0x186 => (Request::Choose, false),
        // Which one is chosen, and which one has the focus: the same, as the user has only one of them.
        0x188 | 0x19F => (Request::Chosen, false),
        0x189 => (Request::Text, false),
        0x18A => (Request::TextLength, false),
        0x18B => (Request::Count, false),
        0x18C => (Request::ChooseText, false),
        0x18F => (Request::Find, false),
        0x199 => (Request::Data, false),
        0x19A => (Request::SetData, false),
        0x1A2 => (Request::FindWhole, false),
        0x143 => (Request::Add, true),
        0x144 => (Request::Delete, true),
        0x146 => (Request::Count, true),
        0x147 => (Request::Chosen, true),
        0x148 => (Request::Text, true),
        0x149 => (Request::TextLength, true),
        0x14A => (Request::Insert, true),
        0x14B => (Request::Clear, true),
        0x14C => (Request::Find, true),
        0x14D => (Request::ChooseText, true),
        0x14E => (Request::Choose, true),
        0x150 => (Request::Data, true),
        0x151 => (Request::SetData, true),
        0x158 => (Request::FindWhole, true),
        0xF0 => (Request::Mark, false),
        0xF1 => (Request::SetMark, false),
        _ => return None,
    })
}

/// Whether the texts of the list are kept, or only numbers that the program draws by itself; and whether the list
/// keeps them in order.
fn kind(window: u32, is_in_box: bool) -> (bool, bool) {
    const DRAWN_BY_PROGRAM: u32 = 0x30;
    let (has_texts, is_sorted) = if is_in_box { (0x200, 0x100) } else { (0x40, 0x2) };
    let style = state::get().windows().get(window).map(|window| window.style);
    let style = style.or_else(|| dialogs::item_style(window)).unwrap_or(0);
    (style & DRAWN_BY_PROGRAM == 0 || style & has_texts != 0, style & is_sorted != 0)
}

/// The texts of a list and which one is chosen, when it has some that the user can read.
pub fn texts(window: u32) -> Option<(Vec<String>, Option<usize>)> {
    let lists = LISTS.lock().unwrap_or_else(PoisonError::into_inner);
    let list = lists.get(&window)?;
    let texts: Vec<String> = list.items.iter().map(|item| text::decode(&item.text)).collect();
    texts.iter().any(|text| !text.trim().is_empty()).then_some((texts, list.chosen))
}

/// The user chose one.
pub fn choose(window: u32, entry: usize) {
    if let Some(list) = LISTS.lock().unwrap_or_else(PoisonError::into_inner).get_mut(&window) {
        list.chosen = Some(entry).filter(|&entry| entry < list.items.len());
    }
}

/// The lists of these windows are gone.
pub fn forget(windows: Range<u32>) {
    LISTS.lock().unwrap_or_else(PoisonError::into_inner).retain(|window, _| !windows.contains(window));
}

/// Adds a text at the end of a list.
pub fn add(window: u32, text: &[u8]) {
    let mut lists = LISTS.lock().unwrap_or_else(PoisonError::into_inner);
    lists.entry(window).or_default().items.push(Item { text: text.to_vec(), data: 0 });
}

/// The texts of a list, the numbers of the program with them, and the one that is chosen.
pub fn contents(window: u32) -> (Vec<(Vec<u8>, u32)>, Option<usize>) {
    let lists = LISTS.lock().unwrap_or_else(PoisonError::into_inner);
    lists.get(&window).map_or((Vec::new(), None), |list| {
        (list.items.iter().map(|item| (item.text.clone(), item.data)).collect(), list.chosen)
    })
}

/// The answer to a message of a list, or nothing when it is another one.
pub fn answer(window: u32, number: u32, first: u32, second: u32, is_wide: bool) -> Option<u32> {
    if number == WM_NCDESTROY {
        LISTS.lock().unwrap_or_else(PoisonError::into_inner).remove(&window);
        return None;
    }
    let (request, is_in_box) = request(number)?;
    let (has_texts, is_sorted) = kind(window, is_in_box);
    let read = || {
        let place = Address(second);
        if is_wide { narrow_part(place, -1).ok() } else { place.read_text(MAX_TEXT).ok().flatten() }
    };
    let index = first as usize;
    let number_of = |place: usize| u32::try_from(place).unwrap_or(NONE);
    let mut lists = LISTS.lock().unwrap_or_else(PoisonError::into_inner);
    let list = lists.entry(window).or_default();
    Some(match request {
        Request::Add | Request::Insert => {
            let item = if has_texts {
                let Some(text) = read() else { return Some(NONE) };
                Item { text, data: 0 }
            } else {
                Item { text: Vec::new(), data: second }
            };
            let lower = |text: &[u8]| text::decode(text).to_lowercase();
            let place = match request {
                Request::Insert if first != NONE => index.min(list.items.len()),
                Request::Add if is_sorted && has_texts => {
                    let wanted = lower(&item.text);
                    list.items.iter().position(|other| lower(&other.text) > wanted).unwrap_or(list.items.len())
                }
                _ => list.items.len(),
            };
            list.items.insert(place, item);
            number_of(place)
        }
        Request::Delete if index < list.items.len() => {
            list.items.remove(index);
            list.chosen = match list.chosen {
                Some(chosen) if chosen == index => None,
                Some(chosen) if chosen > index => Some(chosen - 1),
                chosen => chosen,
            };
            number_of(list.items.len())
        }
        Request::Clear => {
            list.items.clear();
            list.chosen = None;
            0
        }
        Request::Choose => {
            list.chosen = Some(index).filter(|&index| index < list.items.len());
            list.chosen.map_or(NONE, number_of)
        }
        Request::Chosen => list.chosen.map_or(NONE, number_of),
        Request::Count => number_of(list.items.len()),
        Request::Text | Request::TextLength => {
            let Some(item) = list.items.get(index) else { return Some(NONE) };
            if matches!(request, Request::Text) {
                let bytes = if has_texts { [&item.text[..], &[0]].concat() } else { item.data.to_le_bytes().to_vec() };
                let bytes = if is_wide && has_texts { widen(&bytes) } else { bytes };
                if Address(second).write(&bytes).is_err() {
                    return Some(NONE);
                }
            }
            if has_texts { number_of(item.text.len()) } else { 4 }
        }
        Request::Data => list.items.get(index).map_or(NONE, |item| item.data),
        Request::SetData => list.items.get_mut(index).map_or(NONE, |item| {
            item.data = second;
            0
        }),
        Request::Find | Request::FindWhole | Request::ChooseText => {
            let Some(wanted) = read() else { return Some(NONE) };
            let wanted = text::decode(&wanted).to_lowercase();
            let is_found = |item: &Item| {
                let text = text::decode(&item.text).to_lowercase();
                if matches!(request, Request::FindWhole) { text == wanted } else { text.starts_with(&wanted) }
            };
            // From the one after the given place, and then from the start.
            let start = if first == NONE { 0 } else { index.saturating_add(1) };
            let count = list.items.len();
            let mut places = (0..count).map(|step| (start + step) % count);
            let found = places.find(|&place| list.items.get(place).is_some_and(is_found));
            if matches!(request, Request::ChooseText) && found.is_some() {
                list.chosen = found;
            }
            found.map_or(NONE, number_of)
        }
        Request::Mark => list.mark,
        Request::SetMark => {
            list.mark = first;
            0
        }
        Request::Delete => NONE,
    })
}
