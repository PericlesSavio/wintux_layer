//! The games of the user as a grid of icons with their names, shown when no game runs. It becomes a picture, which
//! someone else shows.

use crate::font::{Font, LETTER_HEIGHT, LETTER_WIDTH};
use crate::icon::Icon;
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
}

/// Where the user goes with the arrows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Left,
    Right,
    Up,
    Down,
}

const CELL: (u32, u32) = (176, 148);
const ICON: u32 = 64;
const SPACE: u32 = 8;
/// The lines of a name.
const LINES: usize = 3;
/// The line below the grid, about the game that is chosen.
const FOOT: u32 = LETTER_HEIGHT + 2 * 4;

const BACKGROUND: u32 = 0x1E_1E1E;
const FOOT_BACKGROUND: u32 = 0x2D_2D2D;
const CHOSEN: u32 = 0x40_4040;
const NO_ICON: u32 = 0x3A_3A3A;
/// Behind the icons that are almost black.
const BEHIND_DARK: u32 = 0x8A_8A8A;
const LETTERS: u32 = 0xE0_E0E0;
const FAINT: u32 = 0x7A_7A7A;

/// The columns for a width, and how far the first one is from the left.
fn columns(width: u32) -> (usize, u32) {
    let count = (width / CELL.0).max(1);
    (count as usize, width.saturating_sub(count * CELL.0) / 2)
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

    fn rows(&self, width: u32) -> u32 {
        small(self.games.len().div_ceil(columns(width).0))
    }

    /// The game at a position.
    #[must_use]
    pub fn at(&self, (width, height): (u32, u32), x: i32, y: i32) -> Option<usize> {
        let (count, left) = columns(width);
        let (x, y) = (u32::try_from(x).ok()?.checked_sub(left)?, u32::try_from(y).ok()?);
        if y >= space(height) {
            return None;
        }
        let (column, row) = ((x / CELL.0) as usize, ((y + self.hidden) / CELL.1) as usize);
        (column < count).then_some(row * count + column).filter(|&index| index < self.games.len())
    }

    /// Chooses a game, or none.
    pub fn choose(&mut self, game: Option<usize>) {
        self.chosen = game.filter(|&game| game < self.games.len());
    }

    /// Chooses the next game in a direction. It is always in sight then.
    pub fn step(&mut self, step: Step, size: (u32, u32)) {
        let Some(last) = self.games.len().checked_sub(1) else { return };
        let count = columns(size.0).0;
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
    pub fn scroll(&mut self, dots: i32, (width, height): (u32, u32)) -> bool {
        let before = self.hidden;
        let most = (self.rows(width) * CELL.1).saturating_sub(space(height));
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
        let (count, left) = columns(width);
        for (index, game) in self.games.iter().enumerate() {
            let x = (left + small(index % count) * CELL.0).cast_signed();
            let y = (small(index / count) * CELL.1).cast_signed() - self.hidden.cast_signed();
            if y + CELL.1.cast_signed() > 0 && y < height.cast_signed() {
                draw_game(&mut picture, game, self.chosen == Some(index), (x, y));
            }
        }
        if self.games.is_empty() {
            let (x, y) = (width.saturating_sub(width_of(empty)) / 2, space(height) / 2);
            write(&mut picture, empty, (x.cast_signed(), y.cast_signed()), FAINT);
        }
        let top = space(height).cast_signed();
        fill(&mut picture, (0, top), (width, FOOT), FOOT_BACKGROUND);
        let most = (width.saturating_sub(2 * SPACE) / LETTER_WIDTH) as usize;
        write(&mut picture, &cut(foot, most), (SPACE.cast_signed(), top + 4), LETTERS);
        picture
    }
}

fn draw_game(picture: &mut Picture, game: &Game, is_chosen: bool, (x, y): (i32, i32)) {
    let inside = 4;
    if is_chosen {
        fill(picture, (x + inside, y + inside), (CELL.0 - 8, CELL.1 - 8), CHOSEN);
    }
    let icon = (x + ((CELL.0 - ICON) / 2).cast_signed(), y + 12);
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
    let most = ((CELL.0 - 2 * SPACE) / LETTER_WIDTH) as usize;
    let mut top = icon.1 + ICON.cast_signed() + 8;
    for line in lines(&game.name, most) {
        let start = x + (CELL.0.saturating_sub(width_of(&line)) / 2).cast_signed();
        write(picture, &line, (start, top), letters);
        top += LETTER_HEIGHT.cast_signed();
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

fn fill(picture: &mut Picture, (left, top): (i32, i32), (width, height): (u32, u32), color: u32) {
    for y in (top..).take(height as usize) {
        for x in (left..).take(width as usize) {
            if let Some(dot) = dot(picture, x, y) {
                *dot = color;
            }
        }
    }
}

fn width_of(text: &str) -> u32 {
    small(text.chars().count()) * LETTER_WIDTH
}

fn write(picture: &mut Picture, text: &str, (left, top): (i32, i32), color: u32) {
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
fn cut(text: &str, most: usize) -> String {
    const MORE: &str = "...";
    if text.chars().count() <= most {
        return text.to_owned();
    }
    text.chars().take(most.saturating_sub(MORE.len())).chain(MORE.chars()).collect()
}

/// Breaks a name between its words. What does not fit in the last line is cut.
fn lines(name: &str, most: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in name.split_whitespace() {
        let is_last = lines.len() == LINES;
        match lines.last_mut() {
            Some(line) if is_last || line.chars().count() + 1 + word.chars().count() <= most => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_owned()),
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Three columns, and space for two rows.
    const SIZE: (u32, u32) = (3 * 176 + 10, 2 * 148 + FOOT);

    fn grid(count: usize) -> Grid {
        let game = |index| Game { name: format!("Game {index}"), ..Game::default() };
        Grid::new((0..count).map(game).collect())
    }

    #[test]
    fn games_are_found_where_they_are_drawn() {
        let mut grid = grid(10);
        assert_eq!(grid.at(SIZE, 5, 0), Some(0));
        assert_eq!((grid.at(SIZE, 4, 0), grid.at(SIZE, -1, 0), grid.at(SIZE, 5 + 3 * 176, 0)), (None, None, None));
        assert_eq!(grid.at(SIZE, 5 + 176, 148), Some(4));
        // The last line is not of a game.
        assert_eq!(grid.at(SIZE, 5, 2 * 148), None);
        assert!(grid.scroll(1000, SIZE) && !grid.scroll(1, SIZE));
        assert_eq!((grid.at(SIZE, 5, 148), grid.at(SIZE, 5 + 176, 148)), (Some(9), None));
        assert!(grid.scroll(-1000, SIZE) && grid.hidden == 0);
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
    fn names_are_broken_between_words_and_cut_at_the_end() {
        assert_eq!(
            lines("Arcturus - The Curse and Loss of Divinity", 20),
            ["Arcturus - The Curse", "and Loss of Divinity"]
        );
        assert_eq!(lines("aaaa bbbb cccc dddd eeee", 6), ["aaaa", "bbbb", "ccc..."]);
        assert_eq!(lines("aaaaaaaaaa", 6), ["aaa..."]);
        assert!(lines("", 6).is_empty());
    }

    #[test]
    fn notes_of_collections_are_not_in_the_name() {
        assert_eq!(shown_name("Arcturus - The Curse (2000) (En)"), "Arcturus - The Curse");
        assert_eq!((shown_name("Nox"), shown_name("(1998)"), shown_name("A (b) c")), ("Nox", "(1998)", "A (b) c"));
    }

    #[test]
    fn colors_are_mixed_by_how_much_they_cover() {
        assert_eq!((mix(0x10_2030, 0xFF_FFFF, 0), mix(0x10_2030, 0xAB_CDEF, 255)), (0x10_2030, 0xAB_CDEF));
        assert_eq!(mix(0, 0xFF_00FF, 128), 0x80_0080);
    }
}
