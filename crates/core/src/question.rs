//! A box of the game with lists, which is shown in our window: its texts, the lists to choose from, and its buttons.
//! It becomes a picture, which someone else shows.

use crate::font::{LETTER_HEIGHT, LETTER_WIDTH};
use crate::grid::{BACKGROUND, BOX, BOX_BORDER, BOX_NAMES, LETTERS, THUMB, cut, fill, lines_of_words, width_of, write};
use crate::keys::{ENTER, ESCAPE, TAB};
use crate::pixels::Picture;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Text(String),
    /// The entries, and which one is chosen.
    List(Vec<String>, Option<usize>),
}

/// The order in which the items of a box are shown, one below the other, from their places: from the top and from the
/// left. A list has its title at its left or, as the lists that are side by side, above it: then each one takes the
/// nearest title along.
#[must_use]
pub fn order(items: &[(bool, (i16, i16))]) -> Vec<usize> {
    let mut waiting: Vec<usize> = (0..items.len()).collect();
    waiting.sort_by_key(|&item| items[item].1);
    let beside = titles_beside(items, &waiting);
    waiting.retain(|item| !beside.values().any(|title| title == item));
    let mut ordered = Vec::new();
    while let Some(at) = waiting.iter().position(|&item| items[item].0) {
        let left = |item: usize| items[item].1.1;
        let list = waiting.remove(at);
        let own = beside.get(&list).copied();
        // Of two that are as near, the last one.
        let above = (0..at).rev().min_by_key(|&text| left(waiting[text]).abs_diff(left(list)));
        let title = own.or_else(|| above.map(|title| waiting.remove(title)));
        // The other ones wait for their lists, if there are as many lists as that.
        let lists = waiting.iter().filter(|&item| items[*item].0 && !beside.contains_key(item)).count();
        let before = if own.is_some() { at } else { at.saturating_sub(1) };
        ordered.extend(waiting.drain(..before.saturating_sub(lists)));
        ordered.extend(title);
        ordered.push(list);
    }
    ordered.extend(waiting);
    ordered
}

/// The title of each list that has it at its left: the nearest text there, almost at the same height.
fn titles_beside(items: &[(bool, (i16, i16))], sorted: &[usize]) -> BTreeMap<usize, usize> {
    /// Less than a line of text, in the units of the box.
    const SAME_ROW: u16 = 6;
    let mut found = BTreeMap::new();
    for &list in sorted.iter().filter(|&&item| items[item].0) {
        let (top, left) = items[list].1;
        let title = (0..items.len())
            .filter(|&item| !items[item].0 && items[item].1.1 < left && items[item].1.0.abs_diff(top) <= SAME_ROW)
            .filter(|item| !found.values().any(|title| title == item))
            .max_by_key(|&item| items[item].1.1);
        found.extend(title.map(|title| (list, title)));
    }
    found
}

/// What the user did in the box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Chose an entry of a list, both by their place. The box is still open.
    Entry {
        list: usize,
        entry: usize,
    },
    Button(usize),
    GaveUp,
}

pub struct Question {
    title: String,
    parts: Vec<Part>,
    /// The first one is the default.
    buttons: Vec<String>,
    /// The list or, after the last one, the button that the keys are for.
    focus: usize,
    /// The first entry in sight of each list.
    first: Vec<usize>,
}

struct Area {
    left: i32,
    top: i32,
    width: u32,
    height: u32,
}

impl Area {
    fn has(&self, x: i32, y: i32) -> bool {
        let is_in = |place: i32, start: i32, size: u32| (start..start.saturating_add_unsigned(size)).contains(&place);
        is_in(x, self.left, self.width) && is_in(y, self.top, self.height)
    }
}

struct Layout {
    whole: Area,
    texts: Vec<(i32, String)>,
    lists: Vec<Area>,
    buttons: Vec<Area>,
}

const MARGIN: u32 = 20;
const SPACE: u32 = 8;
/// Around the letters of an entry or of a button.
const INSIDE: u32 = 8;
const LINE: u32 = LETTER_HEIGHT + 4;
const BUTTON_HEIGHT: u32 = LETTER_HEIGHT + 2 * 6;
/// The width of what shows how far a list is.
const BAR: u32 = 6;

fn small(number: usize) -> u32 {
    u32::try_from(number).unwrap_or(u32::MAX)
}

/// How many entries of a list this height shows.
fn rows(area: &Area) -> usize {
    (area.height / LINE).max(1) as usize
}

impl Question {
    #[must_use]
    pub fn new(title: &str, parts: Vec<Part>, buttons: Vec<String>) -> Self {
        let first = vec![0; parts.iter().filter(|part| matches!(part, Part::List(..))).count()];
        Self { title: title.to_owned(), parts, buttons, focus: 0, first }
    }

    /// The same box after something changed in it: the user goes on where they were.
    pub fn go_on_from(&mut self, before: &Self) {
        if self.first.len() == before.first.len() {
            self.focus = before.focus;
            self.first.clone_from(&before.first);
        }
    }

    fn lists(&self) -> impl Iterator<Item = (&[String], Option<usize>)> {
        self.parts.iter().filter_map(|part| match part {
            Part::List(entries, chosen) => Some((&entries[..], *chosen)),
            Part::Text(_) => None,
        })
    }

    fn layout(&self, (width, height): (u32, u32)) -> Layout {
        /// Of a line of text, in letters.
        const WIDEST: u32 = 70;
        const LEAST: u32 = 200;
        const MOST_ROWS: usize = 10;
        let widest = width.saturating_sub(2 * (MARGIN + SPACE)).max(LETTER_WIDTH);
        let letters = (widest / LETTER_WIDTH).clamp(1, WIDEST) as usize;
        let lines =
            |text: &str| -> Vec<String> { text.lines().flat_map(|line| lines_of_words(line, letters)).collect() };
        let of_button = |label: &String| width_of(label) + 2 * INSIDE;
        let of_buttons = self.buttons.iter().map(|label| of_button(label) + SPACE).sum::<u32>().saturating_sub(SPACE);
        // The height of everything but the entries, and the width of the widest.
        let (mut around, mut inside) = (2 * MARGIN + LINE + SPACE + BUTTON_HEIGHT, of_buttons.max(LEAST));
        for line in lines(&self.title) {
            inside = inside.max(width_of(&line));
        }
        for part in &self.parts {
            match part {
                Part::Text(text) => {
                    let lines = lines(text);
                    around += small(lines.len()) * LINE;
                    inside = lines.iter().map(|line| width_of(line)).fold(inside, u32::max);
                }
                Part::List(entries, _) => {
                    around += 2 * SPACE;
                    let widest = entries.iter().map(|entry| width_of(entry)).max().unwrap_or(0);
                    inside = inside.max(widest + 2 * INSIDE + BAR);
                }
            }
        }
        let inside = inside.min(widest);
        // As many entries of each list as fit in the window with the ones of the others.
        let shown = |entries: &[String], most: usize| small(entries.len().clamp(1, most));
        let room = height.saturating_sub(around) / LINE;
        let fits = |most: &usize| self.lists().map(|(entries, _)| shown(entries, *most)).sum::<u32>() <= room;
        let most = (1..=MOST_ROWS).rev().find(fits).unwrap_or(1);
        let rows = |entries: &[String]| shown(entries, most) * LINE;
        let tall = around + self.lists().map(|(entries, _)| rows(entries)).sum::<u32>();
        let whole = Area {
            left: (width.saturating_sub(inside + 2 * MARGIN) / 2).cast_signed(),
            top: (height.saturating_sub(tall) / 2).cast_signed(),
            width: inside + 2 * MARGIN,
            height: tall,
        };
        let left = whole.left + MARGIN.cast_signed();
        let mut y = whole.top + (MARGIN + LINE + SPACE).cast_signed();
        let (mut texts, mut lists) = (Vec::new(), Vec::new());
        for part in &self.parts {
            match part {
                Part::Text(text) => {
                    for line in lines(text) {
                        texts.push((y, line));
                        y += LINE.cast_signed();
                    }
                }
                Part::List(entries, _) => {
                    let height = rows(entries);
                    lists.push(Area { left, top: y, width: inside, height });
                    y += (height + 2 * SPACE).cast_signed();
                }
            }
        }
        // At the right, as the desktop does.
        let mut x = left + inside.saturating_sub(of_buttons).cast_signed();
        let buttons = (self.buttons.iter())
            .map(|label| {
                let width = of_button(label);
                let area = Area { left: x, top: y, width, height: BUTTON_HEIGHT };
                x += (width + SPACE).cast_signed();
                area
            })
            .collect();
        Layout { whole, texts, lists, buttons }
    }

    /// Uses a click of the mouse.
    pub fn press(&mut self, size: (u32, u32), x: i32, y: i32) -> Option<Answer> {
        let layout = self.layout(size);
        if let Some(button) = layout.buttons.iter().position(|area| area.has(x, y)) {
            return Some(Answer::Button(button));
        }
        let list = layout.lists.iter().position(|area| area.has(x, y))?;
        self.focus = list;
        let row = (y - layout.lists[list].top).cast_unsigned() / LINE;
        self.choose(list, self.first[list] + row as usize)
    }

    /// The answer when an entry is chosen, if it is there and was not chosen yet.
    fn choose(&self, list: usize, entry: usize) -> Option<Answer> {
        let (entries, chosen) = self.lists().nth(list)?;
        (entry < entries.len() && chosen != Some(entry)).then_some(Answer::Entry { list, entry })
    }

    /// Uses a key, by its code in Windows. Returns whether it is one of the box, and what it does.
    pub fn key(&mut self, size: (u32, u32), code: u8, has_shift: bool) -> (bool, Option<Answer>) {
        const SPACE_BAR: u8 = 0x20;
        let lists = self.first.len();
        let places = (lists + self.buttons.len()).max(1);
        let step = |by: usize| (self.focus + by) % places;
        let answer = match code {
            TAB => {
                self.focus = step(if has_shift { places - 1 } else { 1 });
                None
            }
            ENTER | SPACE_BAR => Some(Answer::Button(self.focus.saturating_sub(lists))),
            ESCAPE => Some(Answer::GaveUp),
            // In a list, up and down; between the buttons, all of them.
            0x26 | 0x28 if self.focus < lists => {
                let list = self.focus;
                let chosen = self.lists().nth(list).and_then(|(_, chosen)| chosen);
                let next = chosen.map_or(0, |chosen| if code == 0x26 { chosen.saturating_sub(1) } else { chosen + 1 });
                let answer = self.choose(list, next);
                if answer.is_some() {
                    self.show_entry(size, list, next);
                }
                answer
            }
            0x25..=0x28 if self.focus >= lists => {
                let is_back = code < 0x27;
                self.focus =
                    if is_back { self.focus.saturating_sub(1).max(lists) } else { (self.focus + 1).min(places - 1) };
                None
            }
            0x25 | 0x27 => None,
            _ => return (false, None),
        };
        (true, answer)
    }

    /// Moves a list until an entry is in sight.
    fn show_entry(&mut self, size: (u32, u32), list: usize, entry: usize) {
        if let Some(rows) = self.layout(size).lists.get(list).map(rows) {
            self.first[list] = self.first[list].clamp((entry + 1).saturating_sub(rows), entry);
        }
    }

    /// Moves the list that the keys are for, or the only one, by the wheel of the mouse: up when `dots` is negative.
    pub fn scroll(&mut self, size: (u32, u32), dots: i32) {
        let list = if self.focus < self.first.len() { self.focus } else { 0 };
        let Some(rows) = self.layout(size).lists.get(list).map(rows) else { return };
        let count = self.lists().nth(list).map_or(0, |(entries, _)| entries.len());
        let entries = (dots.unsigned_abs() / LINE).max(1) as usize;
        let first = self.first[list];
        let moved = if dots < 0 { first.saturating_sub(entries) } else { first.saturating_add(entries) };
        self.first[list] = moved.min(count.saturating_sub(rows));
    }

    /// Starts with what is chosen in sight.
    pub fn show_chosen(&mut self, size: (u32, u32)) {
        let chosen: Vec<Option<usize>> = self.lists().map(|(_, chosen)| chosen).collect();
        for (list, entry) in chosen.into_iter().enumerate() {
            self.show_entry(size, list, entry.unwrap_or(0));
        }
    }

    #[must_use]
    pub fn draw(&self, (width, height): (u32, u32)) -> Picture {
        const EDGE: u32 = 0x5A_5A5A;
        let mut picture = Picture { width, height, colors: vec![BACKGROUND; (width * height) as usize] };
        let Layout { whole, texts, lists, buttons } = self.layout((width, height));
        framed(&mut picture, &whole, BOX, BOX_BORDER);
        let left = whole.left + MARGIN.cast_signed();
        let letters = |width: u32| (width / LETTER_WIDTH) as usize;
        let title = cut(&self.title, letters(whole.width - 2 * MARGIN));
        write(&mut picture, &title, (left, whole.top + MARGIN.cast_signed()), BOX_NAMES);
        for (y, line) in texts {
            write(&mut picture, &line, (left, y), LETTERS);
        }
        for (index, (area, (entries, chosen))) in lists.iter().zip(self.lists()).enumerate() {
            framed(&mut picture, area, BACKGROUND, if self.focus == index { BOX_BORDER } else { EDGE });
            let (first, rows) = (self.first[index], rows(area));
            for ((entry, text), y) in
                entries.iter().enumerate().skip(first).take(rows).zip((area.top..).step_by(LINE as usize))
            {
                if chosen == Some(entry) {
                    fill(&mut picture, (area.left, y), (area.width, LINE), THUMB);
                }
                let place = (area.left + INSIDE.cast_signed(), y + 2);
                write(&mut picture, &cut(text, letters(area.width.saturating_sub(2 * INSIDE + BAR))), place, LETTERS);
            }
            if entries.len() > rows {
                let part = |entries_before: usize| area.height * small(entries_before) / small(entries.len());
                let x = area.left + area.width.saturating_sub(BAR).cast_signed();
                fill(&mut picture, (x, area.top + part(first).cast_signed()), (BAR, part(rows).max(1)), BOX_BORDER);
            }
        }
        for (index, (area, label)) in buttons.iter().zip(&self.buttons).enumerate() {
            // Without the focus in a button, `Enter` presses the first one.
            let is_focused = self.focus.saturating_sub(lists.len()) == index;
            framed(&mut picture, area, THUMB, if is_focused { LETTERS } else { EDGE });
            write(&mut picture, label, (area.left + INSIDE.cast_signed(), area.top + 6), LETTERS);
        }
        picture
    }
}

fn framed(picture: &mut Picture, area: &Area, color: u32, edge: u32) {
    fill(picture, (area.left - 1, area.top - 1), (area.width + 2, area.height + 2), edge);
    fill(picture, (area.left, area.top), (area.width, area.height), color);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (640, 480);

    fn texts(list: &[&str]) -> Vec<String> {
        list.iter().map(|&text| text.to_owned()).collect()
    }

    /// As the first box of Blaze & Blade.
    fn question(sizes: usize) -> Question {
        let sizes = (0..sizes).map(|size| format!("{size}00x600")).collect();
        let parts = vec![
            Part::Text("Select Renderer".to_owned()),
            Part::List(texts(&["Card", "Software"]), Some(0)),
            Part::Text("Select Screen Resolution".to_owned()),
            Part::List(sizes, Some(1)),
        ];
        Question::new("System Startup", parts, texts(&["OK", "Cancel"]))
    }

    #[test]
    fn click_chooses_an_entry_or_a_button() {
        let mut question = question(3);
        let layout = question.layout(SIZE);
        let inside = |area: &Area, row: u32| (area.left + 5, area.top + (row * LINE + 3).cast_signed());
        let (x, y) = inside(&layout.lists[0], 1);
        assert_eq!(question.press(SIZE, x, y), Some(Answer::Entry { list: 0, entry: 1 }));
        // It is already chosen.
        let (x, y) = inside(&layout.lists[1], 1);
        assert_eq!((question.press(SIZE, x, y), question.focus), (None, 1));
        let (x, y) = inside(&layout.buttons[1], 0);
        assert_eq!(question.press(SIZE, x, y), Some(Answer::Button(1)));
        assert_eq!(question.press(SIZE, 1, 1), None);
    }

    #[test]
    fn each_title_is_above_its_list() {
        // Side by side, as in Blaze & Blade.
        let items = [(false, (5, 7)), (false, (5, 120)), (true, (15, 7)), (true, (15, 120))];
        assert_eq!(order(&items), [0, 2, 1, 3]);
        // One below the other, in any order.
        let items = [(true, (60, 7)), (false, (50, 7)), (true, (20, 7)), (false, (10, 7))];
        assert_eq!(order(&items), [3, 2, 1, 0]);
        // What is told first, a title at the left of its list, and what comes after.
        let items = [(false, (1, 7)), (false, (30, 7)), (true, (28, 50)), (false, (90, 7))];
        assert_eq!(order(&items), [0, 1, 2, 3]);
        // In two columns, each one with its titles at the left, as the keys of 3D Pinball.
        let items = [
            (true, (85, 66)),
            (true, (85, 192)),
            (true, (108, 66)),
            (true, (108, 192)),
            (false, (87, 20)),
            (false, (87, 146)),
            (false, (107, 20)),
            (false, (107, 146)),
            (false, (17, 14)),
            (false, (38, 14)),
        ];
        assert_eq!(order(&items), [8, 9, 4, 0, 5, 1, 6, 2, 7, 3]);
        assert_eq!(order(&[(false, (9, 0)), (false, (1, 0))]), [1, 0]);
    }

    #[test]
    fn keys_choose_too() {
        let mut question = question(3);
        assert_eq!(question.key(SIZE, 0x28, false), (true, Some(Answer::Entry { list: 0, entry: 1 })));
        assert_eq!(question.key(SIZE, 0x26, false), (true, None));
        // From a list, the default button.
        assert_eq!(question.key(SIZE, 0x0D, false), (true, Some(Answer::Button(0))));
        question.key(SIZE, 0x09, true);
        assert_eq!(question.key(SIZE, 0x0D, false), (true, Some(Answer::Button(1))));
        question.key(SIZE, 0x25, false);
        question.key(SIZE, 0x25, false);
        assert_eq!(question.key(SIZE, 0x0D, false), (true, Some(Answer::Button(0))));
        assert_eq!(question.key(SIZE, 0x1B, false), (true, Some(Answer::GaveUp)));
        assert_eq!(question.key(SIZE, 0x70, false), (false, None));
    }

    #[test]
    fn long_lists_fit_and_move() {
        let mut question = question(40);
        let layout = question.layout(SIZE);
        assert!(layout.whole.top >= 0 && layout.whole.height <= SIZE.1);
        assert_eq!(rows(&layout.lists[1]), 10);
        question.focus = 1;
        question.scroll(SIZE, 10_000);
        assert_eq!(question.first, [0, 30]);
        question.scroll(SIZE, -1);
        assert_eq!(question.first, [0, 29]);
        question.show_chosen(SIZE);
        assert_eq!(question.first, [0, 1]);
        let mut next = self::question(40);
        next.go_on_from(&question);
        assert_eq!((next.focus, next.first), (1, vec![0, 1]));
    }

    #[test]
    fn chosen_entry_is_drawn_and_a_tiny_window_is_enough() {
        let mut question = question(40);
        let area = &question.layout(SIZE).lists[0];
        let dot = |picture: &Picture, row: u32| {
            picture.colors[(area.top.cast_unsigned() + row * LINE) as usize * 640 + area.left.cast_unsigned() as usize]
        };
        let picture = question.draw(SIZE);
        assert_eq!([dot(&picture, 0), dot(&picture, 1)], [THUMB, BACKGROUND]);
        for size in [(1, 1), (90, 60), (300, 200)] {
            question.show_chosen(size);
            assert_eq!(question.draw(size).colors.len(), (size.0 * size.1) as usize);
            question.press(size, 0, 0);
        }
    }
}
