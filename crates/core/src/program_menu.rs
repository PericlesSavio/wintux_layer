//! The menu of a Windows program, in a bar below the one of WinTux: where everything is, what a click or a key means
//! there, and how it looks, which is as in Windows 98. The program says what is in it.

use crate::font::Font;
use crate::grid::fill;
use crate::input::Key;
use crate::keys::{ENTER, ESCAPE};
use crate::menu::Place;
use crate::pixels::Picture;
use crate::text;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub text: String,
    /// The place in the text of the letter that chooses it, which has a line below.
    pub letter: Option<usize>,
    /// The keys that do the same, only to be read.
    pub shortcut: String,
    pub is_checked: bool,
    pub is_enabled: bool,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// A line between the others.
    Separator,
    Command(u32),
    /// Another menu, with the number that the program knows it by.
    Opens(u32, Vec<Entry>),
}

/// What a click of the mouse did.
#[derive(Debug, PartialEq, Eq)]
pub enum Click {
    /// It was not for this menu, which had nothing open.
    Outside,
    /// It opened, closed or chose something in the menu, or did nothing.
    Inside,
    /// It chose a command, and closed everything.
    Command(u32),
}

pub struct ProgramMenu {
    entries: Vec<Entry>,
    /// Where the bar starts.
    top: u32,
    /// The size of the window, which the menus stay inside of.
    window: (u32, u32),
    /// Which entry is open in the bar, which one in the menu that it opens, and so on.
    path: Vec<usize>,
    /// The entry under the mouse or chosen with the keys, and how many menus are before its own.
    hovered: Option<(usize, usize)>,
    /// The keys are for the menu, even with only the bar in sight.
    has_keys: bool,
}

/// The bar and each entry.
const BAR_HEIGHT: u32 = 19;
const HEIGHT: u32 = 17;
const SEPARATOR_HEIGHT: u32 = 9;
/// At each side of a name in the bar.
const SPACE: u32 = 7;
/// The edges of a menu.
const EDGE: u32 = 3;
/// For the mark of what is turned on, at the left, and the arrow of what opens a menu, at the right.
const MARK: u32 = 18;
/// Between the texts and the shortcuts.
const BETWEEN: u32 = 16;

/// The colors of Windows 98.
const FACE: u32 = 0xC0_C0C0;
const LIGHT: u32 = 0xFF_FFFF;
const SHADOW: u32 = 0x80_8080;
const DARK: u32 = 0;
const CHOSEN: u32 = 0x00_0080;

const LEFT: u8 = 0x25;
const UP: u8 = 0x26;
const RIGHT: u8 = 0x27;
const DOWN: u8 = 0x28;

impl Entry {
    fn height(&self) -> u32 {
        if self.action == Action::Separator { SEPARATOR_HEIGHT } else { HEIGHT }
    }

    fn opens(&self) -> Option<(u32, &[Self])> {
        match &self.action {
            Action::Opens(number, entries) if self.is_enabled => Some((*number, entries)),
            _ => None,
        }
    }
}

impl ProgramMenu {
    #[must_use]
    pub fn new(entries: Vec<Entry>, top: u32, window: (u32, u32)) -> Self {
        Self { entries, top, window, path: Vec::new(), hovered: None, has_keys: false }
    }

    #[must_use]
    pub fn height(&self) -> u32 {
        BAR_HEIGHT
    }

    /// The program or the user changed something. What is open stays open, when it still exists. Returns whether
    /// anything is different.
    pub fn update(&mut self, entries: Vec<Entry>, window: (u32, u32)) -> bool {
        if self.entries == entries && self.window == window {
            return false;
        }
        (self.entries, self.window) = (entries, window);
        let exists = |level: usize| self.path.get(level).is_some_and(|_| self.list(level + 1).is_some());
        let depth = (0..self.path.len()).take_while(|&level| exists(level)).count();
        if depth < self.path.len() {
            self.path.truncate(depth);
            self.hovered = None;
        }
        self.has_keys &= !self.entries.is_empty();
        true
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.has_keys || !self.path.is_empty()
    }

    /// Returns whether it was open.
    pub fn close(&mut self) -> bool {
        let was_open = self.is_open();
        self.hovered = None;
        self.has_keys = false;
        self.path.clear();
        was_open
    }

    /// The menus that are open, each with its number and its place in the one before.
    #[must_use]
    pub fn opened(&self) -> Vec<(u32, usize)> {
        let number = |(level, &index): (usize, &usize)| Some((self.list(level)?.get(index)?.opens()?.0, index));
        self.path.iter().enumerate().filter_map(number).collect()
    }

    /// The entries of the bar, for zero, or the ones of an open menu.
    fn list(&self, level: usize) -> Option<&[Entry]> {
        self.path.get(..level)?.iter().try_fold(&self.entries[..], |list, &index| Some(list.get(index)?.opens()?.1))
    }

    /// The entries of the bar, with where they are.
    fn names(&self) -> impl Iterator<Item = (&Entry, Place)> {
        let mut x = 0;
        self.entries.iter().map(move |entry| {
            let place = Place { x, y: self.top, width: width_of(&entry.text) + 2 * SPACE, height: BAR_HEIGHT };
            x += place.width;
            (entry, place)
        })
    }

    /// Where each menu that is open is, from the bar on.
    #[must_use]
    pub fn popups(&self) -> Vec<Place> {
        let mut popups: Vec<Place> = Vec::new();
        for (level, &index) in self.path.iter().enumerate() {
            let Some(list) = self.list(level + 1) else { break };
            let widest = |text: fn(&Entry) -> &str| list.iter().map(|entry| width_of(text(entry))).max().unwrap_or(0);
            let shortcut = widest(|entry| &entry.shortcut);
            let between = if shortcut == 0 { 0 } else { BETWEEN };
            let width = 2 * (EDGE + MARK) + widest(|entry| &entry.text) + between + shortcut;
            let height = 2 * EDGE + list.iter().map(Entry::height).sum::<u32>();
            let (x, y) = match popups.last() {
                // Beside its entry, on the side that has room.
                Some(before) => {
                    let above: u32 =
                        self.list(level).into_iter().flat_map(|list| &list[..index]).map(Entry::height).sum();
                    // The edges of both are one over the other.
                    let right = before.x + before.width - EDGE;
                    let has_room = right + width <= self.window.0;
                    (if has_room { right } else { (before.x + EDGE).saturating_sub(width) }, before.y + above)
                }
                None => (self.names().nth(index).map_or(0, |(_, place)| place.x), self.top + BAR_HEIGHT),
            };
            let (x, y) = (x.min(self.window.0.saturating_sub(width)), y.min(self.window.1.saturating_sub(height)));
            popups.push(Place { x, y, width, height });
        }
        popups
    }

    /// The entry at a position of the window: how many menus are before its own, and its place there. The menus that
    /// were opened last are in front.
    fn entry_at(&self, x: u32, y: u32) -> Option<(usize, usize)> {
        let popups = self.popups();
        if let Some((level, place)) = popups.iter().enumerate().rfind(|(_, place)| place.has(x, y)) {
            let mut bottom = place.y + EDGE;
            if y < bottom {
                return None;
            }
            let index = self.list(level + 1)?.iter().position(|entry| {
                bottom += entry.height();
                y < bottom
            })?;
            return Some((level + 1, index));
        }
        self.names().position(|(_, place)| place.has(x, y)).map(|index| (0, index))
    }

    /// Whether the position is in the bar or in a menu that is open.
    #[must_use]
    pub fn has(&self, x: u32, y: u32) -> bool {
        (self.top..self.top + BAR_HEIGHT).contains(&y) || self.popups().iter().any(|place| place.has(x, y))
    }

    /// Opens what an entry opens, and closes what was open from its menu.
    fn open(&mut self, (level, index): (usize, usize)) {
        self.path.truncate(level);
        self.path.push(index);
        if self.list(level + 1).is_none() {
            self.path.pop();
        }
    }

    /// The mouse is at a position of the window. Returns whether something changed.
    pub fn hover(&mut self, x: u32, y: u32) -> bool {
        let before = (self.path.clone(), self.hovered);
        // What the keys chose stays while the mouse is out of the menu.
        self.hovered = self.entry_at(x, y).or(self.hovered.filter(|_| self.has_keys));
        // With one menu open, the mouse opens the others.
        if let Some(entry) = self.hovered.filter(|_| !self.path.is_empty())
            && self.path.get(entry.0) != Some(&entry.1)
        {
            self.open(entry);
        }
        before != (self.path.clone(), self.hovered)
    }

    /// A button of the mouse was pressed.
    pub fn press(&mut self, x: u32, y: u32) -> Click {
        let Some((level, index)) = self.entry_at(x, y) else {
            // The edges of a menu.
            if self.popups().iter().any(|place| place.has(x, y)) {
                return Click::Inside;
            }
            // The click that closes a menu does nothing else.
            return if self.close() || self.has(x, y) { Click::Inside } else { Click::Outside };
        };
        let entry = self.list(level).and_then(|list| list.get(index)).filter(|entry| entry.is_enabled);
        match entry.map(|entry| &entry.action) {
            Some(&Action::Command(command)) => {
                self.close();
                return Click::Command(command);
            }
            Some(Action::Opens(..)) if level == 0 && self.path.first() == Some(&index) => {
                self.close();
            }
            Some(Action::Opens(..)) => self.open((level, index)),
            _ => {}
        }
        Click::Inside
    }

    /// The user pressed Alt or F10, alone or with a letter. Returns whether the menu took it.
    pub fn start(&mut self, letter: Option<char>) -> bool {
        self.close();
        let Some(letter) = letter else {
            self.has_keys = !self.entries.is_empty();
            self.hovered = self.has_keys.then_some((0, 0));
            return self.has_keys;
        };
        let Some(index) = self.with_letter(0, letter) else { return false };
        self.has_keys = true;
        self.open_with_keys((0, index));
        true
    }

    /// The entry of a menu that a letter chooses.
    fn with_letter(&self, level: usize, letter: char) -> Option<usize> {
        let is_same = |other: char| other.to_lowercase().eq(letter.to_lowercase());
        let own = |entry: &Entry| entry.letter.and_then(|place| entry.text.chars().nth(place)).is_some_and(is_same);
        self.list(level)?.iter().position(own)
    }

    /// Opens what an entry opens, with the first one there chosen. Without a menu inside, it is only chosen.
    fn open_with_keys(&mut self, (level, index): (usize, usize)) {
        self.open((level, index));
        self.hovered = Some((level, index));
        if self.path.len() > level {
            self.hovered = None;
            self.step(1);
        }
    }

    /// Chooses the next entry of the last menu, or the one before, without the lines. After the last one comes the first.
    fn step(&mut self, by: isize) {
        let level = self.path.len();
        let Some(list) = self.list(level) else { return };
        let size = list.len().cast_signed();
        let from = match self.hovered {
            Some((of, index)) if of == level => index.cast_signed(),
            _ if by > 0 => -1,
            _ => size,
        };
        let mut others = (1..=size).map(|times| (from + by * times).rem_euclid(size).cast_unsigned());
        let found = others.find(|&index| list[index].action != Action::Separator);
        self.hovered = found.map(|index| (level, index));
    }

    /// Goes to the next name of the bar, or to the one before. Its menu opens if another one was open.
    fn step_in_bar(&mut self, by: isize) {
        let was_open = !self.path.is_empty();
        let from = self.path.first().copied().or(self.hovered.map(|(_, index)| index));
        self.path.clear();
        self.hovered = from.map(|index| (0, index));
        self.step(by);
        if let Some(entry) = self.hovered.filter(|_| was_open) {
            self.open_with_keys(entry);
        }
    }

    /// A key was pressed while the menu is open. `letter` is what it writes.
    pub fn key(&mut self, code: u8, letter: Option<char>) -> Click {
        self.has_keys = true;
        let level = self.path.len();
        let chosen = self.hovered.filter(|&(of, _)| of == level);
        let opens = chosen.filter(|&(_, index)| {
            self.list(level).and_then(|list| list.get(index)).is_some_and(|entry| entry.opens().is_some())
        });
        match (code, level) {
            (Key::ALT | Key::F10, _) | (ESCAPE, 0) => {
                self.close();
            }
            (ESCAPE, _) | (LEFT, 2..) => {
                let index = self.path.pop();
                self.hovered = index.map(|index| (level - 1, index));
            }
            (UP | DOWN, 0) => {
                if let Some(entry) = chosen {
                    self.open_with_keys(entry);
                }
            }
            (UP, _) => self.step(-1),
            (DOWN, _) => self.step(1),
            (LEFT, _) => self.step_in_bar(-1),
            (RIGHT, 1..) if opens.is_some() => opens.into_iter().for_each(|entry| self.open_with_keys(entry)),
            (RIGHT, _) => self.step_in_bar(1),
            (ENTER, _) => return self.choose_with_keys(chosen),
            _ => {
                let entry = letter.and_then(|letter| self.with_letter(level, letter)).map(|index| (level, index));
                return self.choose_with_keys(entry);
            }
        }
        Click::Inside
    }

    fn choose_with_keys(&mut self, entry: Option<(usize, usize)>) -> Click {
        let Some((level, index)) = entry else { return Click::Inside };
        let found = self.list(level).and_then(|list| list.get(index)).filter(|entry| entry.is_enabled);
        if let Some(&Action::Command(command)) = found.map(|entry| &entry.action) {
            self.close();
            return Click::Command(command);
        }
        self.open_with_keys((level, index));
        Click::Inside
    }

    /// The bar, as wide as the window.
    #[must_use]
    pub fn draw_bar(&self) -> Picture {
        let mut picture = blank(self.window.0, BAR_HEIGHT);
        for (index, (entry, place)) in self.names().enumerate() {
            let is_open = self.path.first() == Some(&index);
            if is_open {
                edge(&mut picture, (place.x, 0), (place.width, BAR_HEIGHT), [SHADOW, LIGHT]);
            } else if self.hovered == Some((0, index)) && entry.is_enabled {
                edge(&mut picture, (place.x, 0), (place.width, BAR_HEIGHT), [LIGHT, SHADOW]);
            }
            // The name goes down with its edge.
            let moved = u32::from(is_open);
            write_entry(&mut picture, (place.x + SPACE + moved, 3 + moved), entry, false);
        }
        picture
    }

    /// The menus that are open and where they go.
    #[must_use]
    pub fn draw_popups(&self) -> Vec<(Place, Picture)> {
        let popups = self.popups().into_iter().enumerate();
        popups.map(|(level, place)| (place, self.draw_popup(level + 1, place))).collect()
    }

    fn draw_popup(&self, level: usize, Place { width, height, .. }: Place) -> Picture {
        let mut picture = blank(width, height);
        edge(&mut picture, (0, 0), (width, height), [FACE, DARK]);
        edge(&mut picture, (1, 1), (width - 2, height - 2), [LIGHT, SHADOW]);
        let mut top = EDGE;
        for (index, entry) in self.list(level).into_iter().flatten().enumerate() {
            if entry.action == Action::Separator {
                for (y, color) in [(3, SHADOW), (4, LIGHT)] {
                    fill(&mut picture, at(EDGE + 1, top + y), (width - 2 * EDGE - 2, 1), color);
                }
                top += SEPARATOR_HEIGHT;
                continue;
            }
            let is_chosen = self.path.get(level) == Some(&index) || self.hovered == Some((level, index));
            if is_chosen {
                fill(&mut picture, at(EDGE, top), (width - 2 * EDGE, HEIGHT), CHOSEN);
            }
            let y = top + 2;
            write_entry(&mut picture, (EDGE + MARK, y), entry, is_chosen);
            let shortcut = width - EDGE - MARK - width_of(&entry.shortcut);
            write(&mut picture, (shortcut, y), &entry.shortcut, entry.is_enabled, is_chosen);
            let color = color(entry.is_enabled, is_chosen);
            if entry.is_checked {
                // From the row of the middle, for each column.
                for (x, row) in (EDGE + 5..).zip([2, 3, 4, 3, 2, 1, 0]) {
                    fill(&mut picture, at(x, y + 2 + row), (1, 3), color);
                }
            }
            if matches!(entry.action, Action::Opens(..)) {
                for column in 0..4 {
                    let place = at(width - EDGE - 10 + column, y + 3 + column);
                    fill(&mut picture, place, (1, 7 - 2 * column), color);
                }
            }
            top += entry.height();
        }
        picture
    }
}

fn blank(width: u32, height: u32) -> Picture {
    Picture { width, height, colors: vec![FACE; (width * height) as usize] }
}

fn at(x: u32, y: u32) -> (i32, i32) {
    (x.cast_signed(), y.cast_signed())
}

/// Lines around a rectangle: the color at the left and at the top, and the one of the other sides.
fn edge(picture: &mut Picture, (x, y): (u32, u32), (width, height): (u32, u32), [first, last]: [u32; 2]) {
    fill(picture, at(x, y), (width, 1), first);
    fill(picture, at(x, y), (1, height), first);
    fill(picture, at(x, y + height - 1), (width, 1), last);
    fill(picture, at(x + width - 1, y), (1, height), last);
}

fn color(is_enabled: bool, is_chosen: bool) -> u32 {
    match (is_enabled, is_chosen) {
        (false, _) => SHADOW,
        (true, true) => LIGHT,
        (true, false) => DARK,
    }
}

/// Writes a text. The ones that cannot be chosen look carved.
fn write(picture: &mut Picture, (x, y): (u32, u32), text: &str, is_enabled: bool, is_chosen: bool) {
    if !is_enabled && !is_chosen {
        letters(picture, (x + 1, y + 1), text, LIGHT);
    }
    letters(picture, (x, y), text, color(is_enabled, is_chosen));
}

/// The text of an entry, with the line below its letter.
fn write_entry(picture: &mut Picture, (x, y): (u32, u32), entry: &Entry, is_chosen: bool) {
    write(picture, (x, y), &entry.text, entry.is_enabled, is_chosen);
    let Some((before, letter)) = entry.letter.and_then(|place| {
        let (start, letter) = entry.text.char_indices().nth(place)?;
        Some((&entry.text[..start], letter))
    }) else {
        return;
    };
    let width = width_of(letter.encode_utf8(&mut [0; 4]));
    fill(picture, at(x + width_of(before), y + ASCENT + 1), (width, 1), color(entry.is_enabled, is_chosen));
}

/// The rows above the line that letters stand on.
const ASCENT: u32 = 11;

/// The one of Windows for menus, of 8 points.
fn font() -> Font {
    Font::named("MS Sans Serif", -11, 0, 400)
}

fn width_of(text: &str) -> u32 {
    font().width_of(&text::encode_known(text).0)
}

fn letters(picture: &mut Picture, (x, y): (u32, u32), text: &str, color: u32) {
    let (font, (mut x, y)) = (font(), at(x, y));
    for letter in text::encode_known(text).0 {
        let letter = font.letter(letter);
        letter.dots.iter().for_each(|dot| fill(picture, (x + dot.0, y + dot.1), (1, 1), color));
        x += letter.advance.cast_signed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(text: &str, action: Action) -> Entry {
        let is_enabled = action != Action::Separator;
        let letter = (!text.is_empty()).then_some(0);
        Entry { text: text.to_owned(), letter, shortcut: String::new(), is_checked: false, is_enabled, action }
    }

    /// As the one of 3D Pinball.
    fn menu() -> ProgramMenu {
        let players =
            (1..=4).map(|number| entry(&format!("{number} Players"), Action::Command(407 + number))).collect();
        let game = vec![
            Entry { shortcut: "F2".to_owned(), ..entry("New", Action::Command(101)) },
            entry("", Action::Separator),
            Entry { is_enabled: false, ..entry("Launch", Action::Command(401)) },
            entry("Exit", Action::Command(105)),
        ];
        let options = vec![entry("Sounds", Action::Command(201)), entry("Players", Action::Opens(30, players))];
        let entries = vec![entry("Game", Action::Opens(10, game)), entry("Options", Action::Opens(20, options))];
        ProgramMenu::new(entries, 24, (640, 480))
    }

    /// Inside of an entry of a menu, counting only the ones of the usual height before it.
    fn row(menu: &ProgramMenu, level: usize, index: u32) -> (u32, u32) {
        let place = menu.popups()[level];
        (place.x + 5, place.y + EDGE + HEIGHT * index + 1)
    }

    /// Inside of the name of `Options`.
    fn options(menu: &ProgramMenu) -> (u32, u32) {
        (menu.names().nth(1).unwrap().1.x + 1, 30)
    }

    #[test]
    fn click_opens_chooses_and_closes() {
        let mut menu = menu();
        assert_eq!((menu.press(5, 100), menu.press(5, 5)), (Click::Outside, Click::Outside));
        assert_eq!((menu.press(400, 30), menu.is_open()), (Click::Inside, false));
        assert_eq!((menu.press(5, 30), menu.opened()), (Click::Inside, vec![(10, 0)]));
        let place = menu.popups()[0];
        let width = 2 * (EDGE + MARK) + width_of("Launch") + BETWEEN + width_of("F2");
        assert_eq!(place, Place { x: 0, y: 24 + 19, width, height: 6 + 17 * 3 + 9 });
        // The line, and what cannot be chosen, do nothing.
        let line = place.y + EDGE + HEIGHT + 2;
        let results = [menu.press(5, line), menu.press(5, line + SEPARATOR_HEIGHT), menu.press(1, place.y + 1)];
        assert!(results.iter().all(|click| *click == Click::Inside) && menu.is_open());
        assert_eq!((menu.press(5, place.y + 5), menu.is_open()), (Click::Command(101), false));
        menu.press(5, 30);
        assert_eq!((menu.press(5, 30), menu.is_open()), (Click::Inside, false));
        menu.press(5, 30);
        assert_eq!((menu.press(500, 400), menu.is_open()), (Click::Inside, false));
    }

    #[test]
    fn mouse_opens_the_menus_inside_only_when_one_is_open() {
        let mut menu = menu();
        let (x, y) = options(&menu);
        assert!(menu.hover(5, 30) && !menu.is_open());
        menu.press(5, 30);
        assert!(menu.hover(x, y) && menu.opened() == [(20, 1)]);
        let (inside, second) = row(&menu, 0, 1);
        assert!(menu.hover(inside, second) && menu.opened() == [(20, 1), (30, 1)]);
        let [before, players] = menu.popups()[..] else { panic!("two menus") };
        assert_eq!((players.x, players.y), (before.x + before.width - EDGE, before.y + HEIGHT));
        assert!(menu.has(players.x + 9, players.y) && !menu.has(players.x + 9, before.y));
        let (across, down) = row(&menu, 1, 1);
        assert_eq!(menu.press(across, down), Click::Command(409));
        menu.press(x, y);
        menu.hover(inside, second);
        let (inside, first) = row(&menu, 0, 0);
        assert!(menu.hover(inside, first) && menu.opened() == [(20, 1)]);
    }

    #[test]
    fn keys_go_through_the_menus() {
        let mut menu = menu();
        assert!(menu.start(None) && menu.is_open() && menu.opened().is_empty());
        assert_eq!((menu.key(ESCAPE, None), menu.is_open()), (Click::Inside, false));
        menu.start(None);
        menu.key(DOWN, None);
        assert_eq!((menu.opened(), menu.hovered), (vec![(10, 0)], Some((1, 0))));
        // Over the line, and from the last one to the first.
        menu.key(DOWN, None);
        assert_eq!(menu.hovered, Some((1, 2)));
        assert_eq!((menu.key(ENTER, None), menu.is_open()), (Click::Inside, true));
        menu.key(DOWN, None);
        menu.key(DOWN, None);
        assert_eq!(menu.hovered, Some((1, 0)));
        menu.key(RIGHT, None);
        menu.key(UP, None);
        assert_eq!((menu.opened(), menu.hovered), (vec![(20, 1)], Some((1, 1))));
        menu.key(RIGHT, None);
        assert_eq!((menu.opened().len(), menu.hovered), (2, Some((2, 0))));
        menu.key(LEFT, None);
        assert_eq!((menu.opened().len(), menu.hovered), (1, Some((1, 1))));
        menu.key(RIGHT, None);
        menu.key(ESCAPE, None);
        menu.key(ESCAPE, None);
        assert_eq!((menu.opened().len(), menu.hovered, menu.is_open()), (0, Some((0, 1)), true));
        menu.key(LEFT, None);
        assert_eq!((menu.opened().len(), menu.hovered), (0, Some((0, 0))));
        assert_eq!((menu.key(Key::ALT, None), menu.is_open()), (Click::Inside, false));
    }

    #[test]
    fn letters_choose() {
        let mut menu = menu();
        assert!(!menu.start(Some('x')) && !menu.is_open());
        assert!(menu.start(Some('o')) && menu.opened() == [(20, 1)]);
        assert_eq!((menu.key(0x50, Some('p')), menu.opened().len()), (Click::Inside, 2));
        assert_eq!((menu.key(0x33, Some('3')), menu.is_open()), (Click::Command(410), false));
        menu.start(Some('G'));
        // What cannot be chosen, and what is not there.
        assert_eq!((menu.key(0x4C, Some('l')), menu.key(0x51, Some('q'))), (Click::Inside, Click::Inside));
        assert_eq!(menu.key(0x45, Some('e')), Click::Command(105));
    }

    #[test]
    fn menus_stay_inside_of_the_window() {
        let mut menu = menu();
        menu.update(menu.entries.clone(), (200, 100));
        let (x, y) = options(&menu);
        menu.press(x, y);
        let (inside, second) = row(&menu, 0, 1);
        menu.hover(inside, second);
        let popups = menu.popups();
        assert!(popups.len() == 2 && popups.iter().all(|place| place.x + place.width <= 200));
        assert!(popups.iter().all(|place| place.y + place.height <= 100 || place.y == 0));
    }

    #[test]
    fn what_the_program_changes_keeps_the_open_menu() {
        let mut menu = menu();
        let mut entries = menu.entries.clone();
        assert!(!menu.update(entries.clone(), (640, 480)));
        menu.start(Some('o'));
        menu.key(0x50, Some('p'));
        entries[0].text = "Play".to_owned();
        assert!(menu.update(entries.clone(), (640, 480)) && menu.opened().len() == 2);
        let Action::Opens(_, options) = &mut entries[1].action else { panic!("a menu") };
        options.truncate(1);
        assert!(menu.update(entries, (640, 480)) && menu.opened() == [(20, 1)]);
        assert!(menu.update(Vec::new(), (640, 480)) && !menu.is_open());
    }

    #[test]
    fn it_looks_as_in_windows_98() {
        let mut menu = menu();
        menu.press(5, 30);
        let bar = menu.draw_bar();
        // The open one is sunken.
        assert_eq!((bar.width, bar.height, bar.colors[0], bar.colors[639]), (640, 19, SHADOW, FACE));
        let plain = menu.draw_popups().remove(0).1;
        let dot = |x: u32, y: u32| plain.colors[(y * plain.width + x) as usize];
        assert_eq!(
            (dot(0, 0), dot(1, 1), dot(plain.width - 1, 5), dot(plain.width - 2, 5)),
            (FACE, LIGHT, DARK, SHADOW)
        );
        let mut entries = menu.entries.clone();
        let Action::Opens(_, game) = &mut entries[0].action else { panic!("a menu") };
        game[0].is_checked = true;
        menu.update(entries, (640, 480));
        assert_ne!(menu.draw_popups()[0].1, plain);
    }

    #[test]
    fn letters_have_their_own_widths_and_dots() {
        assert!(width_of("i") < width_of("M") && width_of("Game") < 40);
        let mut picture = blank(8, 13);
        letters(&mut picture, (0, 0), "I", DARK);
        let dark: Vec<usize> = (0..picture.colors.len()).filter(|&dot| picture.colors[dot] == DARK).collect();
        // One column, from the line that letters stand on to eight rows above.
        assert!(dark.len() == 8 && dark.windows(2).all(|pair| pair[1] - pair[0] == 8), "{dark:?}");
        assert_eq!(dark[7] / 8, 10);
    }
}
