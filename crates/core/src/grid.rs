//! The games of the user as a grid of icons with their names, shown when no game runs. It becomes a picture, which
//! someone else shows.

use crate::font::{Font, LETTER_HEIGHT, LETTER_WIDTH};
use crate::icon::Icon;
use crate::input;
use crate::keys::{ENTER, ESCAPE};
use crate::line::{Line, Way};
use crate::pixels::Picture;
use crate::text;

#[derive(Clone, Debug, Default)]
pub struct Game {
    pub name: String,
    pub icon: Option<Icon>,
    /// Its file is not there now, as when its disk is not connected.
    pub is_missing: bool,
}

#[derive(Default)]
pub struct Grid {
    pub games: Vec<Game>,
    chosen: Option<usize>,
    /// How many dots of the top are out of sight.
    hidden: u32,
    /// Where the thumb of the scroll bar is held, from its top.
    held: Option<i32>,
    /// What is told of the game that is chosen, over the grid: names and values.
    pub details: Option<Vec<(String, String)>>,
    /// Something that is asked or told over the grid, with the icon of what it is about, and names and values.
    pub message: Option<(Game, Vec<(String, String)>)>,
    /// The name that the user is writing for it.
    pub naming: Option<Naming>,
}

/// A name while it is written.
pub struct Naming {
    question: String,
    /// The keys that end it.
    hint: String,
    line: Line,
    /// Waits for its letter.
    accent: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Named {
    NotYet,
    GaveUp,
    Done(String),
}

impl Naming {
    /// Starts with the name that there is, to be changed.
    #[must_use]
    pub fn new(question: &str, hint: &str, name: &str) -> Self {
        let (question, hint) = (question.to_owned(), hint.to_owned());
        Self { question, hint, line: Line::new(text::encode_known(name).0), accent: None }
    }

    /// Uses a key that moves in the text or deletes some of it, by its code in Windows. Returns whether it is one.
    pub fn edit(&mut self, code: u8, has_shift: bool, has_control: bool) -> bool {
        let line = &mut self.line;
        match (code, has_control) {
            (0x25, false) => line.go(Way::Back, has_shift),
            (0x25, true) => line.go(Way::WordBack, has_shift),
            (0x27, false) => line.go(Way::Forward, has_shift),
            (0x27, true) => line.go(Way::WordForward, has_shift),
            (0x24, _) => line.go(Way::Start, has_shift),
            (0x23, _) => line.go(Way::End, has_shift),
            (0x2E, false) => line.delete(Way::Forward),
            (0x2E, true) => line.delete(Way::WordForward),
            (0x08, false) => line.delete(Way::Back),
            (0x08, true) => line.delete(Way::WordBack),
            (b'A', true) => line.select_all(),
            _ => return false,
        }
        self.accent = None;
        true
    }

    /// Uses what a key wrote, which may be an accent.
    pub fn write(&mut self, character: u8) -> Named {
        match character {
            ENTER => return Named::Done(text::decode(&self.line.text).trim().to_owned()),
            ESCAPE => return Named::GaveUp,
            accent if input::is_accent(accent) => self.accent = Some(accent),
            character => {
                let accent = self.accent.take();
                self.line.write(accent.map_or(character, |accent| input::with_accent(accent, character)));
            }
        }
        Named::NotYet
    }
}

/// The thumb of the scroll bar: where it starts, its height, and how far it and the games can go.
struct Thumb {
    top: u32,
    height: u32,
    way: u32,
    most: u32,
}

/// Where the user goes with the arrows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Left,
    Right,
    Up,
    Down,
}

/// The place of a game: its width at least, which grows to fill the window, and its height.
const CELL: (u32, u32) = (160, 148);
const ICON: u32 = 64;
/// The width of the scroll bar.
const BAR: u32 = 14;
const SPACE: u32 = 8;
/// The lines of a name.
const LINES: usize = 3;
/// The line below the grid, about the game that is chosen.
const FOOT: u32 = LETTER_HEIGHT + 2 * 4;

pub(crate) const BACKGROUND: u32 = 0x1E_1E1E;
const FOOT_BACKGROUND: u32 = 0x2D_2D2D;
const CHOSEN: u32 = 0x40_4040;
const NO_ICON: u32 = 0x3A_3A3A;
/// Behind the icons that are almost black.
const BEHIND_DARK: u32 = 0x8A_8A8A;
pub(crate) const LETTERS: u32 = 0xE0_E0E0;
pub(crate) const THUMB: u32 = 0x5A_5A5A;
const HELD_THUMB: u32 = 0x7A_7A7A;
const FAINT: u32 = 0x7A_7A7A;
/// Of the boxes over the grid, which must stand out from it.
pub(crate) const BOX: u32 = 0x3E_3E3E;
pub(crate) const BOX_BORDER: u32 = 0xA8_A8A8;
pub(crate) const BOX_NAMES: u32 = 0xB4_B4B4;

/// Where the games go.
struct Layout {
    columns: usize,
    /// The width of each column.
    column: u32,
    /// How far the first one is from the left: the few dots that cannot be divided.
    left: u32,
    /// The height of all the games.
    whole: u32,
}

impl Layout {
    /// As many columns as fit, which divide the whole width.
    fn new(width: u32, games: usize) -> Self {
        let columns = (width / CELL.0).max(1);
        let column = (width / columns).max(CELL.0);
        let left = width.saturating_sub(columns * column) / 2;
        let columns = columns as usize;
        Self { columns, column, left, whole: small(games.div_ceil(columns)) * CELL.1 }
    }
}

/// The space for the games, above the last line.
fn space(height: u32) -> u32 {
    height.saturating_sub(FOOT)
}

fn small(number: usize) -> u32 {
    u32::try_from(number).unwrap_or(u32::MAX)
}

impl Grid {
    #[must_use]
    pub fn new(games: Vec<Game>) -> Self {
        Self { games, ..Self::default() }
    }

    #[must_use]
    pub fn chosen(&self) -> Option<usize> {
        self.chosen
    }

    fn layout(&self, (width, height): (u32, u32)) -> Layout {
        let whole = Layout::new(width, self.games.len());
        // The scroll bar needs its place.
        if whole.whole > space(height) { Layout::new(width.saturating_sub(BAR), self.games.len()) } else { whole }
    }

    /// The scroll bar, when there is more than what fits.
    fn thumb(&self, size: (u32, u32)) -> Option<Thumb> {
        const SMALLEST: u32 = 32;
        let (whole, track) = (self.layout(size).whole, space(size.1));
        let most = whole.checked_sub(track).filter(|&most| most > 0 && track > 0)?;
        let height = (track * track / whole).max(SMALLEST).min(track);
        let way = track - height;
        Some(Thumb { top: self.hidden.min(most) * way / most, height, way, most })
    }

    /// Holds the scroll bar, if it is at this position. Outside of its thumb, the thumb goes there first.
    pub fn hold(&mut self, size: (u32, u32), x: i32, y: i32) -> bool {
        let Some(thumb) = self.thumb(size) else { return false };
        let is_inside = x >= size.0.saturating_sub(BAR).cast_signed() && (0..space(size.1).cast_signed()).contains(&y);
        if is_inside {
            let from_top = y - thumb.top.cast_signed();
            let is_on_thumb = (0..thumb.height.cast_signed()).contains(&from_top);
            self.held = Some(if is_on_thumb { from_top } else { (thumb.height / 2).cast_signed() });
            self.drag(size, y);
        }
        is_inside
    }

    /// Moves the scroll bar that is held. Returns whether it is.
    pub fn drag(&mut self, size: (u32, u32), y: i32) -> bool {
        let (Some(held), Some(thumb)) = (self.held, self.thumb(size)) else { return false };
        let top = u32::try_from(y - held).unwrap_or(0).min(thumb.way);
        self.hidden = (top * thumb.most).checked_div(thumb.way).unwrap_or(0);
        true
    }

    /// Lets the scroll bar go. Returns whether it was held.
    pub fn let_go(&mut self) -> bool {
        self.held.take().is_some()
    }

    /// The game at a position.
    #[must_use]
    pub fn at(&self, size: (u32, u32), x: i32, y: i32) -> Option<usize> {
        let Layout { columns: count, column: width, left, .. } = self.layout(size);
        let (x, y) = (u32::try_from(x).ok()?.checked_sub(left)?, u32::try_from(y).ok()?);
        if y >= space(size.1) {
            return None;
        }
        let (column, row) = ((x / width) as usize, ((y + self.hidden) / CELL.1) as usize);
        (column < count).then_some(row * count + column).filter(|&index| index < self.games.len())
    }

    /// Puts the caret of the name that is being written where the user clicked, if that was in its field.
    pub fn click_name(&mut self, size: (u32, u32), x: i32, y: i32, selects: bool) {
        let Some(naming) = &mut self.naming else { return };
        let place = NamingPlace::new(size, &naming.line);
        if (place.field..place.field + NAMING_LINE.cast_signed()).contains(&y)
            && (place.left..place.left + place.width.cast_signed()).contains(&x)
        {
            // The nearest space between two letters.
            let dots = (x - place.start()).max(0).cast_unsigned() + LETTER_WIDTH / 2;
            naming.line.place(place.first + (dots / LETTER_WIDTH) as usize, selects);
        }
    }

    /// Chooses a game, or none.
    pub fn choose(&mut self, game: Option<usize>) {
        self.chosen = game.filter(|&game| game < self.games.len());
    }

    /// Chooses the next game in a direction. It is always in sight then.
    pub fn step(&mut self, step: Step, size: (u32, u32)) {
        let Some(last) = self.games.len().checked_sub(1) else { return };
        let count = self.layout(size).columns;
        let next = self.chosen.map_or(0, |chosen| match step {
            Step::Left => chosen.saturating_sub(1),
            Step::Right => (chosen + 1).min(last),
            Step::Up => chosen.checked_sub(count).unwrap_or(chosen),
            // From the row before the last one, to its end when it is shorter.
            Step::Down if chosen / count < last / count => (chosen + count).min(last),
            Step::Down => chosen,
        });
        self.chosen = Some(next);
        let top = small(next / count) * CELL.1;
        let lowest = (top + CELL.1).saturating_sub(space(size.1));
        self.hidden = self.hidden.clamp(lowest.min(top), top);
    }

    /// Moves the grid, up when `dots` is negative. Returns whether it moved.
    pub fn scroll(&mut self, dots: i32, size: (u32, u32)) -> bool {
        let before = self.hidden;
        let most = self.layout(size).whole.saturating_sub(space(size.1));
        self.hidden = self.hidden.saturating_add_signed(dots).min(most);
        before != self.hidden
    }

    /// Takes a game out.
    pub fn remove(&mut self, game: usize) {
        if game < self.games.len() {
            self.games.remove(game);
        }
        self.chosen = match self.chosen {
            Some(chosen) if chosen == game => None,
            Some(chosen) if chosen > game => Some(chosen - 1),
            chosen => chosen,
        };
    }

    /// The whole grid. `foot` is what is said of the game that is chosen, and `empty` is shown when there are no games.
    pub fn draw(&mut self, (width, height): (u32, u32), foot: &str, empty: &str) -> Picture {
        // The window may be larger than before, or have fewer games.
        self.scroll(0, (width, height));
        let mut picture = Picture { width, height, colors: vec![BACKGROUND; (width * height) as usize] };
        let Layout { columns: count, column: cell, left, .. } = self.layout((width, height));
        for (index, game) in self.games.iter().enumerate() {
            let x = (left + small(index % count) * cell).cast_signed();
            let y = (small(index / count) * CELL.1).cast_signed() - self.hidden.cast_signed();
            if y + CELL.1.cast_signed() > 0 && y < height.cast_signed() {
                draw_game(&mut picture, game, self.chosen == Some(index), (x, y), cell);
            }
        }
        if self.games.is_empty() {
            let (x, y) = (width.saturating_sub(width_of(empty)) / 2, space(height) / 2);
            write(&mut picture, empty, (x.cast_signed(), y.cast_signed()), FAINT);
        }
        if let Some(thumb) = self.thumb((width, height)) {
            let left = width.saturating_sub(BAR).cast_signed();
            fill(&mut picture, (left, 0), (BAR, space(height)), FOOT_BACKGROUND);
            let color = if self.held.is_some() { HELD_THUMB } else { THUMB };
            fill(&mut picture, (left + 2, thumb.top.cast_signed()), (BAR - 4, thumb.height), color);
        }
        let top = space(height).cast_signed();
        fill(&mut picture, (0, top), (width, FOOT), FOOT_BACKGROUND);
        let most = (width.saturating_sub(2 * SPACE) / LETTER_WIDTH) as usize;
        write(&mut picture, &cut(foot, most), (SPACE.cast_signed(), top + 4), LETTERS);
        if let (Some(details), Some(game)) = (&self.details, self.chosen.and_then(|chosen| self.games.get(chosen))) {
            draw_details(&mut picture, game, details);
        }
        if let Some((game, lines)) = &self.message {
            draw_details(&mut picture, game, lines);
        }
        if let Some(naming) = &self.naming {
            draw_naming(&mut picture, naming);
        }
        picture
    }
}

/// All of a sentence, in lines of up to `most` letters. A word that is longer is cut.
pub(crate) fn lines_of_words(sentence: &str, most: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for (index, word) in sentence.split(' ').enumerate() {
        if index > 0 && line.chars().count() + 1 + word.chars().count() <= most {
            line.push(' ');
            line += word;
        } else {
            if index > 0 {
                lines.push(std::mem::take(&mut line));
            }
            line = cut(word, most);
        }
    }
    lines.push(line);
    lines
}

/// A box in the middle, with the icon of the game beside what is told of it.
fn draw_details(picture: &mut Picture, game: &Game, details: &[(String, String)]) {
    const MARGIN: u32 = 20;
    const LINE: u32 = LETTER_HEIGHT + 4;
    /// The letters of a value in a line, at most.
    const MOST: usize = 56;
    let names = details.iter().map(|(name, _)| name.chars().count()).max().unwrap_or(0) + 2;
    let around = 3 * MARGIN + ICON + small(names) * LETTER_WIDTH;
    let most = (picture.width.saturating_sub(around + 2 * SPACE) / LETTER_WIDTH).max(8) as usize;
    let mut lines: Vec<(&str, String)> = Vec::new();
    for (name, value) in details {
        // A sentence is broken between words, and a path anywhere.
        let pieces: Vec<String> = if name.is_empty() {
            lines_of_words(value, most.min(MOST))
        } else {
            let letters: Vec<char> = value.chars().collect();
            letters.chunks(most.min(MOST)).map(|piece| piece.iter().collect()).collect()
        };
        let mut pieces = pieces.into_iter();
        lines.push((name, pieces.next().unwrap_or_default()));
        lines.extend(pieces.map(|piece| ("", piece)));
    }
    let longest = lines.iter().map(|(_, value)| width_of(value)).max().unwrap_or(0);
    let (width, height) = (around + longest, 2 * MARGIN + (small(lines.len()) * LINE).max(ICON));
    let left = (picture.width.saturating_sub(width) / 2).cast_signed();
    let top = (space(picture.height).saturating_sub(height) / 2).cast_signed();
    fill(picture, (left - 1, top - 1), (width + 2, height + 2), BOX_BORDER);
    fill(picture, (left, top), (width, height), BOX);
    let inside = |dots: u32| left + dots.cast_signed();
    draw_icon_of(picture, game, (inside(MARGIN), top + MARGIN.cast_signed()));
    let start = 2 * MARGIN + ICON;
    for ((name, value), y) in lines.iter().zip((top + MARGIN.cast_signed()..).step_by(LINE as usize)) {
        write(picture, name, (inside(start), y), BOX_NAMES);
        write(picture, value, (inside(start + small(names) * LETTER_WIDTH), y), LETTERS);
    }
}

fn draw_game(picture: &mut Picture, game: &Game, is_chosen: bool, (x, y): (i32, i32), width: u32) {
    let inside = 4;
    if is_chosen {
        fill(picture, (x + inside, y + inside), (width - 8, CELL.1 - 8), CHOSEN);
    }
    let icon = (x + ((width - ICON) / 2).cast_signed(), y + 12);
    draw_icon_of(picture, game, icon);
    let letters = if game.is_missing { FAINT } else { LETTERS };
    let most = ((width - 2 * SPACE) / LETTER_WIDTH) as usize;
    let mut top = icon.1 + ICON.cast_signed() + 8;
    for line in lines(&game.name, most) {
        let start = x + (width.saturating_sub(width_of(&line)) / 2).cast_signed();
        write(picture, &line, (start, top), letters);
        top += LETTER_HEIGHT.cast_signed();
    }
}

/// Where the box is that asks for a name, and what is in it.
struct NamingPlace {
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    /// The top of the field.
    field: i32,
    /// How many letters the field shows, and the first one: of a long name, the ones around the caret.
    letters: usize,
    first: usize,
}

const NAMING_MARGIN: u32 = 20;
/// Between the sides of the field and the name.
const NAMING_INSIDE: u32 = 6;
const NAMING_LINE: u32 = LETTER_HEIGHT + 2 * NAMING_INSIDE;

impl NamingPlace {
    fn new((width, height): (u32, u32), line: &Line) -> Self {
        const MOST: u32 = 60;
        let letters = (width.saturating_sub(2 * (NAMING_MARGIN + NAMING_INSIDE + SPACE)) / LETTER_WIDTH).clamp(1, MOST);
        let size = (
            letters * LETTER_WIDTH + 2 * (NAMING_INSIDE + NAMING_MARGIN),
            2 * NAMING_MARGIN + 2 * LETTER_HEIGHT + NAMING_LINE + 2 * SPACE,
        );
        let left = (width.saturating_sub(size.0) / 2).cast_signed();
        let top = (space(height).saturating_sub(size.1) / 2).cast_signed();
        let field = top + (NAMING_MARGIN + LETTER_HEIGHT + SPACE).cast_signed();
        let letters = letters as usize;
        let first = line.caret.saturating_sub(letters / 2).min(line.text.len().saturating_sub(letters));
        Self { left, top, width: size.0, height: size.1, field, letters, first }
    }

    /// Where the first letter starts.
    fn start(&self) -> i32 {
        self.left + (NAMING_MARGIN + NAMING_INSIDE).cast_signed()
    }
}

/// A box in the middle, with the question and the name so far.
fn draw_naming(picture: &mut Picture, naming: &Naming) {
    let place = NamingPlace::new((picture.width, picture.height), &naming.line);
    let NamingPlace { left, top, width, height, field, letters, first } = place;
    fill(picture, (left - 1, top - 1), (width + 2, height + 2), BOX_BORDER);
    fill(picture, (left, top), (width, height), BOX);
    let inside = left + NAMING_MARGIN.cast_signed();
    write(picture, &cut(&naming.question, letters), (inside, top + NAMING_MARGIN.cast_signed()), LETTERS);
    fill(picture, (inside, field), (width - 2 * NAMING_MARGIN, NAMING_LINE), BACKGROUND);
    let Line { text, caret, .. } = &naming.line;
    let line = field + NAMING_INSIDE.cast_signed();
    let last = text.len().min(first + letters);
    let x = |letter: usize| place.start() + (small(letter.clamp(first, last) - first) * LETTER_WIDTH).cast_signed();
    let selected = naming.line.selected();
    let (from, to) = (x(selected.start), x(selected.end));
    fill(picture, (from, line), ((to - from).unsigned_abs(), LETTER_HEIGHT), THUMB);
    write(picture, &text::decode(&text[first..last]), (place.start(), line), LETTERS);
    fill(picture, (x(*caret), line), (2, LETTER_HEIGHT), LETTERS);
    let hint = field + (NAMING_LINE + SPACE).cast_signed();
    write(picture, &cut(&naming.hint, letters), (inside, hint), BOX_NAMES);
}

/// The icon of a game or, without one, its first letter.
fn draw_icon_of(picture: &mut Picture, game: &Game, icon: (i32, i32)) {
    let letters = if game.is_missing { FAINT } else { LETTERS };
    match &game.icon {
        Some(found) => {
            if found.is_dark() {
                fill(picture, icon, (ICON, ICON), BEHIND_DARK);
            }
            draw_icon(picture, found, icon, game.is_missing);
        }
        None => {
            fill(picture, icon, (ICON, ICON), NO_ICON);
            let first: String = game.name.chars().next().into_iter().flat_map(char::to_uppercase).collect();
            draw_large(picture, &first, icon, letters);
        }
    }
}

/// An icon in the middle of its place: a small one is enlarged a whole number of times, to stay sharp.
fn draw_icon(picture: &mut Picture, icon: &Icon, (left, top): (i32, i32), is_faint: bool) {
    let larger = icon.width.max(icon.height).max(1);
    let shown = |size: u32| if larger > ICON { (size * ICON / larger).max(1) } else { size * (ICON / larger) };
    let (width, height) = (shown(icon.width), shown(icon.height));
    let (left, top) = (left + ((ICON - width) / 2).cast_signed(), top + ((ICON - height) / 2).cast_signed());
    for (y, down) in (0..height).zip(top..) {
        for (x, across) in (0..width).zip(left..) {
            let place = y * icon.height / height * icon.width + x * icon.width / width;
            let Some(&(color, cover)) = icon.dots.get(place as usize) else { continue };
            let cover = if is_faint { u32::from(cover) / 3 } else { cover.into() };
            if let Some(below) = dot(picture, across, down) {
                *below = mix(*below, color, cover);
            }
        }
    }
}

/// A color over another one, which it covers from 0 to 255.
fn mix(below: u32, above: u32, cover: u32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |color, shift| {
        let part = |color: u32| color >> shift & 0xFF;
        color | ((part(above) * cover + part(below) * (255 - cover)) / 255) << shift
    })
}

fn dot(picture: &mut Picture, x: i32, y: i32) -> Option<&mut u32> {
    let (x, y) = (u32::try_from(x).ok()?, u32::try_from(y).ok()?);
    (x < picture.width).then(|| picture.colors.get_mut((y * picture.width + x) as usize)).flatten()
}

pub(crate) fn fill(picture: &mut Picture, (left, top): (i32, i32), (width, height): (u32, u32), color: u32) {
    for y in (top..).take(height as usize) {
        for x in (left..).take(width as usize) {
            if let Some(dot) = dot(picture, x, y) {
                *dot = color;
            }
        }
    }
}

pub(crate) fn width_of(text: &str) -> u32 {
    small(text.chars().count()) * LETTER_WIDTH
}

pub(crate) fn write(picture: &mut Picture, text: &str, (left, top): (i32, i32), color: u32) {
    for (letter, start) in text::encode_known(text).0.into_iter().zip((left..).step_by(LETTER_WIDTH as usize)) {
        for (x, y) in Font::default().dots(letter) {
            if let Some(dot) = dot(picture, start + x.cast_signed(), top + y.cast_signed()) {
                *dot = color;
            }
        }
    }
}

/// A letter twice as large, in the middle of the place of an icon.
fn draw_large(picture: &mut Picture, letter: &str, (left, top): (i32, i32), color: u32) {
    const TIMES: u32 = 2;
    let Some(&letter) = text::encode_known(letter).0.first() else { return };
    let left = left + ((ICON - LETTER_WIDTH * TIMES) / 2).cast_signed();
    let top = top + ((ICON - LETTER_HEIGHT * TIMES) / 2).cast_signed();
    for (x, y) in Font::default().dots(letter) {
        let place = (left + (x * TIMES).cast_signed(), top + (y * TIMES).cast_signed());
        fill(picture, place, (TIMES, TIMES), color);
    }
}

/// A text with at most this many letters.
pub(crate) fn cut(text: &str, most: usize) -> String {
    const MORE: &str = "...";
    if text.chars().count() <= most {
        return text.to_owned();
    }
    text.chars().take(most.saturating_sub(MORE.len())).chain(MORE.chars()).collect()
}

/// Breaks a name between its words, and the words that are longer than a line. What does not fit in the last line is
/// cut.
fn lines(name: &str, most: usize) -> Vec<String> {
    let most = most.max(1);
    let mut lines: Vec<String> = Vec::new();
    for word in name.split_whitespace() {
        let letters: Vec<char> = word.chars().collect();
        for (index, piece) in letters.chunks(most).enumerate() {
            let is_last = lines.len() == LINES;
            match lines.last_mut() {
                Some(line) if is_last || index == 0 && line.chars().count() + 1 + piece.len() <= most => {
                    if index == 0 {
                        line.push(' ');
                    }
                    line.extend(piece);
                }
                _ => lines.push(piece.iter().collect()),
            }
        }
    }
    lines.iter().map(|line| cut(line, most)).collect()
}

/// The name of a game from the one of its folder, without the notes that collections put at its end, such as
/// `(1998) (En)`.
#[must_use]
pub fn shown_name(folder: &str) -> &str {
    let mut name = folder.trim();
    while let Some((start, _)) = name.strip_suffix(')').and_then(|rest| rest.rsplit_once('(')) {
        match start.trim_end() {
            "" => break,
            start => name = start,
        }
    }
    name
}

/// A number of bytes for people, with one digit after the point at most.
#[must_use]
pub fn shown_size(bytes: u64) -> String {
    let (mut tenths, mut unit) = (bytes.saturating_mul(10), "bytes");
    for larger in ["KB", "MB", "GB", "TB"] {
        if tenths < 10_240 {
            break;
        }
        (tenths, unit) = (tenths / 1024, larger);
    }
    let (whole, tenth) = (tenths / 10, tenths % 10);
    if whole < 10 && tenth > 0 { format!("{whole}.{tenth} {unit}") } else { format!("{whole} {unit}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three columns, and space for two rows.
    const SIZE: (u32, u32) = (3 * 176 + 10 + BAR, 2 * 148 + FOOT);

    fn grid(count: usize) -> Grid {
        let game = |index| Game { name: format!("Game {index}"), ..Game::default() };
        Grid::new((0..count).map(game).collect())
    }

    #[test]
    fn games_are_found_where_they_are_drawn() {
        let mut grid = grid(10);
        // The columns are wider than the least, to fill the window.
        const COLUMN: i32 = 179;
        assert_eq!((grid.at(SIZE, 0, 0), grid.at(SIZE, COLUMN - 1, 0)), (Some(0), Some(0)));
        assert_eq!((grid.at(SIZE, -1, 0), grid.at(SIZE, 3 * COLUMN - 1, 0)), (None, Some(2)));
        assert_eq!(grid.at(SIZE, 3 * COLUMN, 0), None);
        assert_eq!(grid.at(SIZE, COLUMN, 148), Some(4));
        // The last line is not of a game.
        assert_eq!(grid.at(SIZE, 5, 2 * 148), None);
        assert!(grid.scroll(1000, SIZE) && !grid.scroll(1, SIZE));
        assert_eq!((grid.at(SIZE, 5, 148), grid.at(SIZE, COLUMN, 148)), (Some(9), None));
        assert!(grid.scroll(-1000, SIZE) && grid.hidden == 0);
    }

    #[test]
    fn scroll_bar_is_dragged_from_end_to_end() {
        let (width, height) = SIZE;
        let bar = width.cast_signed() - 3;
        let bottom = space(height).cast_signed() - 1;
        // Everything fits: there is no bar.
        let mut few = grid(3);
        assert!(!few.hold(SIZE, bar, 5) && !few.drag(SIZE, 9) && !few.let_go());
        let mut grid = grid(100);
        let most = grid.thumb(SIZE).unwrap().most;
        assert!(!grid.hold(SIZE, bar - 20, 5) && !grid.hold(SIZE, bar, bottom + 1));
        // Held where it is, it does not move.
        assert!(grid.hold(SIZE, bar, 5) && grid.hidden == 0);
        assert!(grid.drag(SIZE, 5000) && grid.hidden == most);
        assert!(grid.drag(SIZE, -5000) && grid.hidden == 0);
        assert!(grid.let_go() && !grid.drag(SIZE, 50) && grid.hidden == 0);
        assert!(grid.hold(SIZE, bar, bottom) && grid.hidden == most);
        // The games never are below the bar.
        let Layout { columns, column, left, .. } = grid.layout((3 * CELL.0, height));
        assert!(left + small(columns) * column <= 3 * CELL.0 - BAR);
    }

    #[test]
    fn arrows_go_through_the_games_and_keep_them_in_sight() {
        let mut grid = grid(8);
        let mut go = |step| {
            grid.step(step, SIZE);
            (grid.chosen.unwrap(), grid.hidden)
        };
        assert_eq!(go(Step::Down), (0, 0));
        assert_eq!((go(Step::Left), go(Step::Up), go(Step::Right)), ((0, 0), (0, 0), (1, 0)));
        assert_eq!((go(Step::Right), go(Step::Down)), ((2, 0), (5, 0)));
        // The last row is shorter.
        assert_eq!((go(Step::Down), go(Step::Down), go(Step::Right)), ((7, 148), (7, 148), (7, 148)));
        assert_eq!((go(Step::Up), go(Step::Up)), ((4, 148), (1, 0)));
        let mut empty = Grid::default();
        empty.step(Step::Down, SIZE);
        assert_eq!(empty.chosen(), None);
    }

    #[test]
    fn the_same_game_stays_chosen_when_another_one_leaves() {
        let mut grid = grid(4);
        grid.choose(Some(2));
        grid.remove(0);
        assert_eq!((grid.chosen(), grid.games.len()), (Some(1), 3));
        grid.remove(1);
        assert_eq!(grid.chosen(), None);
        grid.choose(Some(9));
        assert_eq!(grid.chosen(), None);
    }

    #[test]
    fn every_size_and_number_of_games_is_drawn() {
        let icon = |width, height| Icon { width, height, dots: vec![(0xFF_0000, 255); (width * height) as usize] };
        for count in [0, 1, 100] {
            for size in [(1, 1), (90, 60), SIZE, (1920, 1080)] {
                let mut grid = grid(count);
                for (game, icon) in grid.games.iter_mut().zip([icon(32, 32), icon(48, 16), icon(200, 256), icon(1, 1)])
                {
                    game.icon = Some(icon);
                }
                grid.choose(Some(0));
                grid.scroll(30, size);
                grid.details =
                    Some(vec![("Folder".into(), "/games/of/someone".repeat(9)), ("CD".into(), String::new())]);
                grid.naming = Some(Naming::new("The name?", "Enter or Esc", &"long ".repeat(30)));
                let picture = grid.draw(size, "foot", "no games");
                assert_eq!(picture.colors.len(), (size.0 * size.1) as usize);
            }
        }
        let mut one = grid(1);
        one.games[0].icon = Some(icon(32, 32));
        let red = |picture: &Picture| picture.colors.iter().filter(|&&color| color == 0xFF_0000).count();
        assert_eq!(red(&one.draw(SIZE, "", "")), 64 * 64);
        one.games[0].icon = Some(Icon { width: 32, height: 32, dots: vec![(0x10_1010, 255); 32 * 32 / 2] });
        let behind = one.draw(SIZE, "", "").colors.iter().filter(|&&color| color == BEHIND_DARK).count();
        assert_eq!(behind, 64 * 32);
        one.games[0].icon = Some(icon(32, 32));
        one.games[0].is_missing = true;
        assert_eq!(red(&one.draw(SIZE, "", "")), 0);
    }

    #[test]
    fn details_are_over_the_grid_with_the_icon_of_the_game() {
        let mut grid = grid(1);
        grid.games[0].icon = Some(Icon { width: 32, height: 32, dots: vec![(0xFF_0000, 255); 32 * 32] });
        grid.details = Some(vec![("Name".into(), "One".into())]);
        let red = |picture: &Picture| picture.colors.iter().filter(|&&color| color == 0xFF_0000).count();
        let size = (900, 600);
        assert_eq!(red(&grid.draw(size, "", "")), 64 * 64);
        // Only of a game that is chosen.
        grid.choose(Some(0));
        assert_eq!(red(&grid.draw(size, "", "")), 2 * 64 * 64);
        // A message needs none, and brings its own icon.
        (grid.details, grid.message) = (None, Some((grid.games[0].clone(), vec![("Installing".into(), "One".into())])));
        grid.choose(None);
        assert_eq!(red(&grid.draw(size, "", "")), 2 * 64 * 64);
    }

    #[test]
    fn sentence_is_broken_between_words() {
        assert_eq!(lines_of_words("one two three", 7), ["one two", "three"]);
        assert_eq!(lines_of_words("a  longest", 5), ["a ", "lo..."]);
        assert_eq!(lines_of_words("", 7), [""]);
    }

    #[test]
    fn name_is_written_with_its_accents() {
        let write = |keys: &[u8]| {
            let mut naming = Naming::new("", "", "Old");
            keys.iter().map(|&key| naming.write(key)).last().unwrap()
        };
        let done = |name: &str| Named::Done(name.to_owned());
        let tilde = input::accent_named("dead_tilde").unwrap();
        assert_eq!(write(b"\r"), done("Old"));
        // The name that there was is not lost.
        assert_eq!(write(&[b' ', b'M', tilde, b'a', b'e', b' ', b'\r']), done("Old Mãe"));
        assert_eq!((write(b"ab"), write(b"ab\x1B")), (Named::NotYet, Named::GaveUp));
    }

    #[test]
    fn columns_fill_the_whole_width() {
        for width in [CELL.0, 640, 1280, 1366, 1920, 2560, 3840] {
            let Layout { columns, column, left, .. } = Layout::new(width, 100);
            assert!(column >= CELL.0 && width - small(columns) * column < small(columns), "{width}");
            assert!(left < small(columns), "{width}");
        }
        // In a window that is too narrow there is still one.
        assert_eq!((Layout::new(1, 3).columns, Layout::new(1, 3).left), (1, 0));
    }

    #[test]
    fn name_is_edited_by_the_keys_and_the_mouse() {
        const SIZE: (u32, u32) = (640, 480);
        let mut grid = Grid { naming: Some(Naming::new("", "", "Caesar")), ..Grid::default() };
        let place = NamingPlace::new(SIZE, &grid.naming.as_ref().unwrap().line);
        let x = place.start() + (2 * LETTER_WIDTH).cast_signed() + 1;
        grid.click_name(SIZE, x, place.field + 1, false);
        // Out of the field, nothing changes.
        grid.click_name(SIZE, x + 40, place.field - 1, false);
        let naming = grid.naming.as_mut().unwrap();
        assert_eq!(naming.line.caret, 2);
        assert!(naming.edit(0x2E, false, false) && naming.edit(0x23, false, false) && naming.edit(0x08, false, false));
        assert!(!naming.edit(b'A', false, false));
        assert_eq!(naming.write(b'\r'), Named::Done("Casa".to_owned()));
        assert!(naming.edit(b'A', false, true) && naming.edit(0x08, false, false));
        assert_eq!(naming.write(b'\r'), Named::Done(String::new()));
    }

    #[test]
    fn names_are_broken_between_words_and_cut_at_the_end() {
        assert_eq!(
            lines("Arcturus - The Curse and Loss of Divinity", 20),
            ["Arcturus - The Curse", "and Loss of Divinity"]
        );
        assert_eq!(lines("aaaa bbbb cccc dddd eeee", 6), ["aaaa", "bbbb", "ccc..."]);
        assert_eq!(lines("aaaaaaaaaa", 6), ["aaaaaa", "aaaa"]);
        assert_eq!(lines("a bbbbbbbb c", 6), ["a", "bbbbbb", "bb c"]);
        assert_eq!(lines("aaaaaabbbbbbccccccd", 6), ["aaaaaa", "bbbbbb", "ccc..."]);
        assert!(lines("", 6).is_empty());
    }

    #[test]
    fn notes_of_collections_are_not_in_the_name() {
        assert_eq!(shown_name("Arcturus - The Curse (2000) (En)"), "Arcturus - The Curse");
        assert_eq!((shown_name("Nox"), shown_name("(1998)"), shown_name("A (b) c")), ("Nox", "(1998)", "A (b) c"));
    }

    #[test]
    fn sizes_are_for_people() {
        let sizes = [0, 1023, 1024, 1536, 700 << 20, (47 << 30) / 10, u64::MAX].map(shown_size);
        assert_eq!(sizes[..6], ["0 bytes", "1023 bytes", "1 KB", "1.5 KB", "700 MB", "4.6 GB"]);
        assert!(sizes[6].ends_with(" TB"));
    }

    #[test]
    fn colors_are_mixed_by_how_much_they_cover() {
        assert_eq!((mix(0x10_2030, 0xFF_FFFF, 0), mix(0x10_2030, 0xAB_CDEF, 255)), (0x10_2030, 0xAB_CDEF));
        assert_eq!(mix(0, 0xFF_00FF, 128), 0x80_0080);
    }
}
