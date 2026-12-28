//! What the lists of Windows, with or without a box to open them, keep: their texts, a number of the program with
//! each one, and which one is chosen. They are not drawn. Also whether a button is marked.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use wintux_core::text;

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
        0x188 => (Request::Chosen, false),
        0x189 => (Request::Text, false),
        0x18A => (Request::TextLength, false),
        0x18B => (Request::Count, false),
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
    let style = state::get().windows().get(window).map_or(0, |window| window.style);
    (style & DRAWN_BY_PROGRAM == 0 || style & has_texts != 0, style & is_sorted != 0)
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
        Request::Find | Request::FindWhole => {
            let Some(wanted) = read() else { return Some(NONE) };
            let wanted = text::decode(&wanted).to_lowercase();
            let is_found = |item: &Item| {
                let text = text::decode(&item.text).to_lowercase();
                if matches!(request, Request::Find) { text.starts_with(&wanted) } else { text == wanted }
            };
            // From the one after the given place, and then from the start.
            let start = if first == NONE { 0 } else { index.saturating_add(1) };
            let count = list.items.len();
            (0..count)
                .map(|step| (start + step) % count)
                .find(|&place| list.items.get(place).is_some_and(is_found))
                .map_or(NONE, number_of)
        }
        Request::Mark => list.mark,
        Request::SetMark => {
            list.mark = first;
            0
        }
        Request::Delete => NONE,
    })
}
