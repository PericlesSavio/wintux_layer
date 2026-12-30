//! The box over the game where its settings are changed, a page for each subject. Nothing is used before it is saved: it
//! only has the values, draws them, and says what a click or a key did.

use crate::controller::Controls;
use crate::font::{LETTER_HEIGHT, LETTER_WIDTH};
use crate::input::{self, Button, Key, Modifiers};
use crate::keys::{self, Combo, Keys, Name};
use crate::menu::{BACKGROUND, CHOSEN, FAINT, LETTERS, Place, Shape, Texts, paint, shorten, text_width};
use crate::pad::{self, COUNT, Mode, MouseSpeed, Press};
use crate::pad_picture;
use crate::pixels::Picture;

/// What can be changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Values {
    /// In percent.
    pub volume: u8,
    pub is_full: bool,
    pub hide_pointer: bool,
    pub show_performance: bool,
    pub disc_in_registry: bool,
    /// The games of Windows 3.x are inside the window, which is the same for all of them.
    pub win16_inside: bool,
    pub controls: Controls,
    /// Of the shortcuts, which are the same in all the games.
    pub keys: Keys,
}

impl Default for Values {
    fn default() -> Self {
        Self {
            volume: 100,
            is_full: false,
            hide_pointer: false,
            show_performance: false,
            disc_in_registry: false,
            win16_inside: true,
            controls: Controls::default(),
            keys: Keys::default(),
        }
    }
}

/// What the user did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    Nothing,
    /// The box must be drawn again.
    Changed,
    Save,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    General,
    Controller,
    Fixes,
    Shortcuts,
}

/// What the user can press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Page(Page),
    Quieter,
    Louder,
    VolumeBar,
    FullScreen,
    Pointer,
    Performance,
    DiscInRegistry,
    Win16Inside,
    Mode(Mode),
    /// A button of the joystick or, for the keyboard, one of the controller, from zero.
    Button(u8),
    /// The second stick has keys, and not the mouse.
    RightKeys(bool),
    Slower,
    Faster,
    Shortcut(Name),
    Defaults,
    Save,
    Cancel,
}

/// A place of the box, with a text at its left and another one at its right.
struct Cell {
    place: Place,
    /// `None` for what is only told.
    part: Option<Part>,
    label: String,
    value: String,
    is_lit: bool,
    /// A way after the label, as in `WAYS`.
    arrow: Option<usize>,
}

pub struct SettingsBox {
    texts: &'static Texts,
    /// The game that this is of. `None` is for the ones without settings.
    game: Option<String>,
    disc: Option<String>,
    /// The game is a 16-bit one, for which there are no fixes.
    is_win16: bool,
    before: Values,
    pub values: Values,
    page: Page,
    hovered: Option<Part>,
    /// What waits for a key or a button: `Part::Button` or `Part::Shortcut`.
    waiting: Option<Part>,
    /// The first key of the two that a button of the controller may press, while it is held.
    first: Option<&'static str>,
    /// The mouse holds the bar of the volume.
    is_holding: bool,
}

const WIDTH: u32 = 632;
const HEIGHT: u32 = FOOT + ROW + SPACE;
const ROW: u32 = LETTER_HEIGHT + 2 * LINE;
const LINE: u32 = 4;
const SPACE: u32 = 8;
/// Where the pages start, after the title and their names.
const TOP: u32 = 2 * ROW + SPACE;
const ROWS: u32 = 14;
const FOOT: u32 = TOP + ROWS * ROW + SPACE;
const BAR: Place = Place { x: 176, y: TOP, width: 200, height: ROW };
const STEP: u8 = 5;

/// The ways of the cross and of the stick.
const WAYS: usize = 4;
/// At each side of the picture of the controller, what its buttons do: as near them as there is room for.
const COLUMN: u32 = 190;
const LEFT: [usize; 12] = [10, 4, 16, 17, 18, 19, 8, 12, 13, 14, 15, 6];
const RIGHT: [usize; 12] = [11, 5, 3, 2, 1, 0, 7, 9, 20, 21, 22, 23];
const PAD: Place = Place {
    x: (WIDTH - pad_picture::WIDTH) / 2,
    y: TOP + 2 * ROW + 2 * SPACE,
    width: pad_picture::WIDTH,
    height: pad_picture::HEIGHT,
};
/// What waits for a key, in the picture.
const WAITING: u32 = 0xFD_971F;

/// A key as it is shown. The buttons of the mouse have names that are not the ones of the arrows.
fn shown_key(name: &str) -> &str {
    match name {
        "up" => "Up",
        "down" => "Down",
        "left-arrow" => "Left",
        "right-arrow" => "Right",
        "left" => "Mouse 1",
        "right" => "Mouse 2",
        "middle" => "Mouse 3",
        key => key,
    }
}

impl SettingsBox {
    #[must_use]
    pub fn new(texts: &'static Texts, game: Option<String>, disc: Option<String>, values: Values) -> Self {
        Self {
            texts,
            game,
            disc,
            is_win16: false,
            before: values,
            values,
            page: Page::General,
            hovered: None,
            waiting: None,
            first: None,
            is_holding: false,
        }
    }

    #[must_use]
    pub fn of_win16(self, is_win16: bool) -> Self {
        Self { is_win16, ..self }
    }

    /// Games of 32 bits are always inside the window. A new one may be of 16 bits.
    fn has_win16(&self) -> bool {
        self.is_win16 || self.game.is_none()
    }

    /// What it started with.
    #[must_use]
    pub fn before(&self) -> &Values {
        &self.before
    }

    /// In the middle of a part of the window that starts at `top`.
    #[must_use]
    pub fn place(&self, top: u32, (width, height): (u32, u32)) -> Place {
        let (x, y) = (width.saturating_sub(WIDTH) / 2, top + height.saturating_sub(HEIGHT) / 2);
        Place { x, y, width: WIDTH, height: HEIGHT }
    }

    /// Whether it waits for a button of the controller.
    #[must_use]
    pub fn waits_for_controller(&self) -> bool {
        self.values.controls.mode == Mode::Joystick && matches!(self.waiting, Some(Part::Button(_)))
    }

    /// The controller has this button for the one of the joystick that waits.
    pub fn choose_button(&mut self, button: pad::Button) {
        if let (true, Some(Part::Button(place))) = (self.waits_for_controller(), self.waiting) {
            self.values.controls.buttons.change(place.into(), button);
            self.waiting = None;
        }
    }

    /// A key or a button of the mouse went down for a button of the controller. A second one goes with it, when it comes
    /// before the first one is released.
    fn hold(&mut self, place: u8, key: &'static str) -> Told {
        match self.first {
            None => self.first = Some(key),
            // It repeats.
            Some(first) if first == key => return Told::Nothing,
            Some(first) => self.finish(place, Press(first, Some(key))),
        }
        Told::Changed
    }

    /// Something was released. Alone, what was held is the choice.
    fn let_go(&mut self) -> Told {
        let (Some(Part::Button(place)), Some(first)) = (self.waiting, self.first) else { return Told::Nothing };
        self.finish(place, Press(first, None));
        Told::Changed
    }

    fn finish(&mut self, place: u8, press: Press) {
        self.values.controls.keys.change(place.into(), press);
        self.stop_waiting();
    }

    fn stop_waiting(&mut self) {
        (self.waiting, self.first) = (None, None);
    }

    /// The pages. Fixes are only for a game that is known, of 32 bits.
    fn pages(&self) -> impl Iterator<Item = (Page, &'static str)> {
        let fixes = (self.game.is_some() && !self.is_win16).then_some((Page::Fixes, self.texts.fixes));
        let first = [(Page::General, self.texts.general), (Page::Controller, self.texts.controller)];
        first.into_iter().chain(fixes).chain([(Page::Shortcuts, self.texts.shortcuts)])
    }

    /// The name of a button of the controller or, after them, of a way of its cross or of its stick.
    fn control_name(&self, place: usize) -> String {
        let texts = self.texts;
        let ways: [_; WAYS] = [texts.way_up, texts.way_down, texts.way_left, texts.way_right];
        let way = || format!("{}: {}", self.group_name(place), ways[place.saturating_sub(COUNT) % WAYS]);
        pad::Button::ALL.get(place).map_or_else(way, |button| button.name().to_owned())
    }

    /// The same, without the way.
    fn group_name(&self, place: usize) -> &'static str {
        let texts = self.texts;
        let groups = [texts.cross, texts.stick, texts.right_ways];
        let group = || groups.get(place.saturating_sub(COUNT) / WAYS).copied().unwrap_or("");
        pad::Button::ALL.get(place).map_or_else(group, |button| button.name())
    }

    fn keys_of(&self, place: usize) -> String {
        let press = self.values.controls.keys.all().get(place).copied();
        press.map_or_else(String::new, |press| press.keys().map(shown_key).collect::<Vec<_>>().join("+"))
    }

    /// The part of a control of the picture. In a joystick, it is the button of the game that the control is.
    fn part_of(&self, control: usize) -> Option<Part> {
        let place = match self.values.controls.mode {
            Mode::Off => None,
            // The second stick has the mouse.
            Mode::Keyboard if control >= COUNT + 2 * WAYS && !self.values.controls.mouse_speed.has_keys() => None,
            Mode::Keyboard => Some(control),
            Mode::Joystick => {
                let button = pad::Button::ALL.get(control)?;
                self.values.controls.buttons.all().iter().position(|other| other == button)
            }
        };
        Some(Part::Button(u8::try_from(place?).ok()?))
    }

    /// The control that has a color of its own in the picture.
    fn lit_control(&self) -> Option<(usize, u32)> {
        let is_shown =
            |part: Option<Part>| (0..pad::KEY_COUNT).find(|&control| part.is_some() && self.part_of(control) == part);
        let waiting = is_shown(self.waiting).map(|control| (control, WAITING));
        waiting.or_else(|| is_shown(self.hovered).map(|control| (control, LETTERS)))
    }

    /// What the second stick is, below the picture.
    fn right_stick(&self) -> Vec<Cell> {
        let texts = self.texts;
        let (speed, first) = (self.values.controls.mouse_speed, PAD.x + 2 * SPACE);
        let cell = |x, row: u32, width, part, label: String| Cell {
            place: Place { x, y: TOP + (row + 2) * ROW, width, height: ROW },
            part,
            label,
            value: String::new(),
            is_lit: false,
            arrow: None,
        };
        let mut cells = vec![cell(first, 9, PAD.width - 2 * SPACE, None, texts.right_stick.to_owned())];
        let mut x = first;
        for (has_keys, name) in [(false, texts.as_mouse), (true, texts.as_keys)] {
            let label = format!("{} {name}", if speed.has_keys() == has_keys { "(o)" } else { "( )" });
            let width = text_width(&label) + 2 * SPACE;
            cells.push(cell(x, 10, width, Some(Part::RightKeys(has_keys)), label));
            x += width;
        }
        if !speed.has_keys() {
            let name = text_width(texts.speed) + 2 * SPACE;
            cells.push(cell(first, 11, name, None, texts.speed.to_owned()));
            cells.push(cell(first + name, 11, 3 * SPACE, Some(Part::Slower), "-".to_owned()));
            cells.push(cell(first + name + 3 * SPACE, 11, 6 * SPACE, None, format!("{:3}%", speed.percent())));
            cells.push(cell(first + name + 9 * SPACE, 11, 3 * SPACE, Some(Part::Faster), "+".to_owned()));
        }
        cells
    }

    /// What is beside the picture of the controller.
    fn controls(&self) -> Vec<Cell> {
        let columns = [(SPACE, &LEFT[..]), (WIDTH - SPACE - COLUMN, &RIGHT[..])];
        let place = |x, row: u32| Place { x, y: TOP + (row + 2) * ROW, width: COLUMN, height: ROW };
        let mut cells = Vec::new();
        for (x, row, &control) in
            columns.iter().flat_map(|(x, column)| (0..).zip(*column).map(|(row, one)| (*x, row, one)))
        {
            let Some(part) = self.part_of(control) else { continue };
            let Part::Button(number) = part else { continue };
            let label = self.group_name(control).to_owned();
            let arrow = control.checked_sub(COUNT).map(|way| way % WAYS);
            let is_waiting = self.waiting == Some(part);
            let value = match self.first {
                Some(first) if is_waiting => format!("{}+...", shown_key(first)),
                None if is_waiting => "...".to_owned(),
                _ if self.values.controls.mode == Mode::Joystick => {
                    format!("{} {}", self.texts.game_button, number + 1)
                }
                _ => self.keys_of(control),
            };
            let taken = 3 * SPACE + text_width(&label) + if arrow.is_some() { 2 * SPACE } else { 0 };
            let most = (COLUMN.saturating_sub(taken) / LETTER_WIDTH) as usize;
            let value = if value.chars().count() > most { value.chars().take(most).collect() } else { value };
            cells.push(Cell { place: place(x, row), part: Some(part), label, value, is_lit: is_waiting, arrow });
        }
        if self.values.controls.mode == Mode::Keyboard {
            cells.extend(self.right_stick());
        }
        cells
    }

    /// Whose settings the page has.
    fn owner(&self) -> &'static str {
        match (self.page, &self.game) {
            (Page::Shortcuts, _) => self.texts.for_all_games,
            (_, Some(_)) => self.texts.for_this_game,
            (_, None) => self.texts.for_new_games,
        }
    }

    /// What to do to change a button or a shortcut, or what is waited for.
    fn hint(&self) -> String {
        let texts = self.texts;
        match self.waiting {
            Some(Part::Shortcut(name)) => {
                format!("{} {} ({})", texts.press_keys, texts.shortcut_name(name), texts.esc_cancels)
            }
            Some(Part::Button(place)) if self.values.controls.mode == Mode::Joystick => {
                format!("{} {} ({})", texts.press_button, place + 1, texts.esc_cancels)
            }
            Some(Part::Button(place)) => {
                let place = usize::from(place);
                format!("{} {}", texts.press_key, self.control_name(place))
            }
            // There may be no room for all of it beside the picture.
            None if let (Page::Controller, Mode::Keyboard, Some(Part::Button(place))) =
                (self.page, self.values.controls.mode, self.hovered) =>
            {
                let place = usize::from(place);
                format!("{}: {}", self.control_name(place), self.keys_of(place))
            }
            _ if self.page == Page::Shortcuts => texts.click_to_change.to_owned(),
            _ => texts.click_to_change_button.to_owned(),
        }
    }

    /// Everything that is written or can be pressed now.
    fn cells(&self) -> Vec<Cell> {
        let texts = self.texts;
        let mut cells = Vec::new();
        let mut add = |place, part, label: String, value: String, is_lit| {
            cells.push(Cell { place, part, label, value, is_lit, arrow: None });
        };
        let button_width = |label: &str| text_width(label) + 2 * SPACE;
        let title = match &self.game {
            Some(game) => format!("{} - {}", texts.settings_of, shorten(game)),
            None => format!("{} - {}", texts.settings_of, texts.new_games),
        };
        add(Place { x: 0, y: 0, width: WIDTH, height: ROW }, None, title, self.owner().to_owned(), true);
        let mut x = SPACE;
        for (page, name) in self.pages() {
            let place = Place { x, y: ROW + SPACE / 2, width: button_width(name), height: ROW };
            x += place.width;
            add(place, Some(Part::Page(page)), name.to_owned(), String::new(), page == self.page);
        }
        let row = |row: u32| Place { x: SPACE, y: TOP + row * ROW, width: WIDTH - 2 * SPACE, height: ROW };
        let marked = |is_on: bool, label: &str| format!("{} {label}", if is_on { "[x]" } else { "[ ]" });
        let values = &self.values;
        match self.page {
            Page::General => {
                add(Place { width: 100, ..row(0) }, None, texts.volume.to_owned(), String::new(), false);
                let beside = |x| Place { x, y: TOP, width: 3 * SPACE, height: ROW };
                add(beside(BAR.x - 4 * SPACE), Some(Part::Quieter), "-".to_owned(), String::new(), false);
                add(beside(BAR.x + BAR.width + SPACE), Some(Part::Louder), "+".to_owned(), String::new(), false);
                let percent = Place { x: BAR.x + BAR.width + 5 * SPACE, width: 6 * SPACE, ..BAR };
                add(percent, None, format!("{}%", values.volume), String::new(), false);
                let marks = [
                    (Part::FullScreen, values.is_full, texts.full_screen),
                    (Part::Pointer, values.hide_pointer, texts.hide_pointer),
                    (Part::Performance, values.show_performance, texts.show_performance),
                ];
                for (at, (part, is_on, label)) in (1..).zip(marks) {
                    add(row(at), Some(part), marked(is_on, label), String::new(), false);
                }
                let disc = self.disc.as_deref().map(shorten);
                let disc = disc.map_or_else(|| texts.no_cd.to_owned(), |disc| format!("{}: {disc}", texts.cd));
                add(row(5), None, disc, String::new(), false);
                if self.has_win16() {
                    let label = marked(values.win16_inside, texts.win16_inside);
                    let owner = texts.for_all_games.to_owned();
                    add(row(6), Some(Part::Win16Inside), label, owner, false);
                }
            }
            Page::Controller => {
                let mut x = SPACE;
                for mode in [Mode::Joystick, Mode::Keyboard, Mode::Off] {
                    let is_it = mode == values.controls.mode;
                    let label = format!("{} {}", if is_it { "(o)" } else { "( )" }, texts.mode_name(mode));
                    let place = Place { x, width: button_width(&label), ..row(0) };
                    x += place.width + SPACE;
                    add(place, Some(Part::Mode(mode)), label, String::new(), false);
                }
                if values.controls.mode != Mode::Off {
                    add(row(1), None, self.hint(), String::new(), self.waiting.is_some());
                    cells.extend(self.controls());
                }
            }
            Page::Fixes => {
                let label = marked(values.disc_in_registry, texts.disc_in_registry);
                add(row(0), Some(Part::DiscInRegistry), label, String::new(), false);
            }
            Page::Shortcuts => {
                add(row(0), None, self.hint(), String::new(), self.waiting.is_some());
                for (at, name) in (1..).zip(Name::ALL) {
                    let is_waiting = self.waiting == Some(Part::Shortcut(name));
                    let now = if is_waiting { "...".to_owned() } else { values.keys.of(name).to_string() };
                    add(row(at), Some(Part::Shortcut(name)), texts.shortcut_name(name), now, is_waiting);
                }
            }
        }
        cells
    }

    /// The buttons at the foot, which are in all the pages.
    fn foot(&self) -> [Cell; 3] {
        let width = |label| text_width(label) + 4 * SPACE;
        let texts = self.texts;
        let cancel = WIDTH - SPACE - width(texts.cancel);
        let save = cancel - SPACE - width(texts.save_settings);
        [
            (SPACE, texts.defaults, Part::Defaults),
            (save, texts.save_settings, Part::Save),
            (cancel, texts.cancel, Part::Cancel),
        ]
        .map(|(x, label, part)| Cell {
            place: Place { x, y: FOOT, width: width(label), height: ROW },
            part: Some(part),
            label: label.to_owned(),
            value: String::new(),
            is_lit: false,
            arrow: None,
        })
    }

    fn part_at(&self, x: u32, y: u32) -> Option<Part> {
        if self.page == Page::General && BAR.has(x, y) {
            return Some(Part::VolumeBar);
        }
        if self.page == Page::Controller && PAD.has(x, y) {
            return pad_picture::control_at(x - PAD.x, y - PAD.y).and_then(|control| self.part_of(control));
        }
        self.cells().into_iter().chain(self.foot()).find(|cell| cell.place.has(x, y)).and_then(|cell| cell.part)
    }

    fn set_volume(&mut self, x: u32) {
        let step = (x.saturating_sub(BAR.x).min(BAR.width) * 100 / BAR.width + 2) / u32::from(STEP);
        self.values.volume = u8::try_from(step).unwrap_or(0) * STEP;
    }

    /// The mouse is at a position of the box. Returns whether something changed.
    pub fn hover(&mut self, x: u32, y: u32) -> bool {
        let before = (self.hovered, self.values.volume);
        self.hovered = self.part_at(x, y);
        if self.is_holding {
            self.set_volume(x);
        }
        before != (self.hovered, self.values.volume)
    }

    /// A button of the mouse was released, wherever it is.
    pub fn release(&mut self) -> Told {
        self.is_holding = false;
        self.let_go()
    }

    /// A button of the mouse was pressed at a position of the box, or outside of it.
    pub fn press(&mut self, button: Button, at: Option<(u32, u32)>) -> Told {
        let part = at.and_then(|(x, y)| self.part_at(x, y));
        let leaves = matches!(
            part,
            Some(
                Part::Page(_)
                    | Part::Mode(_)
                    | Part::RightKeys(_)
                    | Part::Slower
                    | Part::Faster
                    | Part::Defaults
                    | Part::Save
                    | Part::Cancel
            )
        );
        if let (Some(Part::Button(place)), Mode::Keyboard, false) = (self.waiting, self.values.controls.mode, leaves) {
            return self.hold(place, input::name_of_button(button));
        }
        let (Button::Left, Some(part)) = (button, part) else { return Told::Nothing };
        self.stop_waiting();
        let values = &mut self.values;
        match part {
            Part::Page(page) => self.page = page,
            Part::Quieter => values.volume = values.volume.saturating_sub(STEP),
            Part::Louder => values.volume = values.volume.saturating_add(STEP).min(100),
            Part::VolumeBar => {
                self.is_holding = true;
                self.set_volume(at.map_or(0, |at| at.0));
            }
            Part::FullScreen => values.is_full ^= true,
            Part::Pointer => values.hide_pointer ^= true,
            Part::Performance => values.show_performance ^= true,
            Part::DiscInRegistry => values.disc_in_registry ^= true,
            Part::Win16Inside => values.win16_inside ^= true,
            Part::Mode(mode) => values.controls.mode = mode,
            Part::RightKeys(has_keys) if has_keys == values.controls.mouse_speed.has_keys() => {}
            Part::RightKeys(true) => values.controls.mouse_speed = MouseSpeed::KEYS,
            Part::RightKeys(false) => values.controls.mouse_speed = MouseSpeed::default(),
            Part::Slower => values.controls.mouse_speed = values.controls.mouse_speed.slower(),
            Part::Faster => values.controls.mouse_speed = values.controls.mouse_speed.faster(),
            Part::Button(_) | Part::Shortcut(_) => self.waiting = Some(part),
            Part::Defaults => self.return_to_defaults(),
            Part::Save => return Told::Save,
            Part::Cancel => return Told::Cancel,
        }
        Told::Changed
    }

    /// Only of the page that is shown.
    fn return_to_defaults(&mut self) {
        let first = Values::default();
        let now = self.values;
        self.values = match self.page {
            Page::General => Values {
                volume: first.volume,
                is_full: first.is_full,
                hide_pointer: first.hide_pointer,
                show_performance: first.show_performance,
                win16_inside: if self.has_win16() { first.win16_inside } else { now.win16_inside },
                ..now
            },
            Page::Controller if now.controls.mode == Mode::Keyboard => {
                let Controls { keys, mouse_speed, .. } = first.controls;
                Values { controls: Controls { keys, mouse_speed, ..now.controls }, ..now }
            }
            Page::Controller => {
                Values { controls: Controls { buttons: first.controls.buttons, ..now.controls }, ..now }
            }
            Page::Fixes => Values { disc_in_registry: first.disc_in_registry, ..now },
            Page::Shortcuts => Values { keys: first.keys, ..now },
        };
    }

    /// A key was pressed or released.
    pub fn key(&mut self, key: &Key, is_down: bool, modifiers: Modifiers) -> Told {
        if !is_down {
            return self.let_go();
        }
        match self.waiting {
            // Esc too, which many games use. Another one can be chosen after a mistake.
            Some(Part::Button(place)) if self.values.controls.mode == Mode::Keyboard => {
                return input::name_of_key(key).map_or(Told::Nothing, |name| self.hold(place, name));
            }
            Some(_) if key.code == keys::ESCAPE => {
                self.waiting = None;
                return Told::Changed;
            }
            Some(Part::Shortcut(_)) if keys::is_modifier(key.code) => return Told::Nothing,
            Some(Part::Shortcut(name)) => {
                let combo = Combo { control: modifiers.control, alt: modifiers.alt, code: key.code };
                self.values.keys.change(name, combo);
                self.waiting = None;
                return Told::Changed;
            }
            Some(_) => return Told::Nothing,
            None => {}
        }
        match key.code {
            keys::ESCAPE => Told::Cancel,
            keys::ENTER if !modifiers.alt => Told::Save,
            keys::TAB if !modifiers.alt => {
                let pages: Vec<Page> = self.pages().map(|page| page.0).collect();
                let next = pages.iter().skip_while(|&&page| page != self.page).nth(1);
                self.page = *next.unwrap_or(&Page::General);
                Told::Changed
            }
            _ => Told::Nothing,
        }
    }

    #[must_use]
    pub fn draw(&self) -> Picture {
        paint(&self.shapes(), WIDTH, HEIGHT)
    }

    fn shapes(&self) -> Vec<Shape> {
        let fill = |place: Place, color| Shape::Fill {
            x: place.x,
            y: place.y,
            width: place.width,
            height: place.height,
            color,
        };
        let mut shapes = Vec::new();
        for (cell, is_button) in
            self.cells().into_iter().map(|cell| (cell, false)).chain(self.foot().map(|cell| (cell, true)))
        {
            let place = cell.place;
            let is_hovered = cell.part.is_some() && cell.part == self.hovered;
            let color = match (is_hovered || cell.is_lit, is_button) {
                (true, _) => CHOSEN,
                (false, true) => BUTTON,
                (false, false) => BACKGROUND,
            };
            shapes.push(fill(place, color));
            let letters = if cell.part.is_some() || cell.is_lit { LETTERS } else { FAINT };
            let left = if is_button { (place.width - text_width(&cell.label)) / 2 } else { SPACE };
            let y = place.y + LINE;
            if let Some(way) = cell.arrow {
                shapes.extend(arrow(place.x + left + text_width(&cell.label) + SPACE, y + LINE, way, letters));
            }
            shapes.push(Shape::Text { x: place.x + left, y, text: cell.label, color: letters });
            if !cell.value.is_empty() {
                let x = place.x + place.width - SPACE - text_width(&cell.value);
                shapes.push(Shape::Text { x, y, text: cell.value, color: FAINT });
            }
        }
        if self.page == Page::General {
            const THICK: u32 = 6;
            let bar = Place { y: BAR.y + (ROW - THICK) / 2, height: THICK, ..BAR };
            shapes.push(fill(bar, CHOSEN));
            shapes
                .push(fill(Place { width: BAR.width * u32::from(self.values.volume.min(100)) / 100, ..bar }, LETTERS));
        }
        if self.page == Page::Controller {
            let picture = pad_picture::draw(self.lit_control());
            shapes.push(Shape::Picture { x: PAD.x, y: PAD.y, picture });
            let lit = self.lit_control().map(|lit| lit.0);
            for (control, (letter, x, y, color)) in (0..).zip(pad_picture::LETTERS) {
                let color = if lit == Some(control) { BACKGROUND } else { color };
                let (x, y) = (PAD.x + x - LETTER_WIDTH / 2, PAD.y + y - LETTER_HEIGHT / 2);
                shapes.push(Shape::Text { x, y, text: letter.to_owned(), color });
            }
        }
        // Its edges, which tell it from a dark game.
        let whole = Place { x: 0, y: 0, width: WIDTH, height: HEIGHT };
        let edges = [
            Place { height: 1, ..whole },
            Place { y: HEIGHT - 1, height: 1, ..whole },
            Place { width: 1, ..whole },
            Place { x: WIDTH - 1, width: 1, ..whole },
        ];
        shapes.extend(edges.map(|edge| fill(edge, FAINT)));
        shapes
    }
}

/// A small triangle that points up, down, left or right, inside of 8 dots.
fn arrow(x: u32, y: u32, way: usize, color: u32) -> impl Iterator<Item = Shape> {
    (0..4).map(move |step| {
        let (start, length) = (3 - step, 2 * step + 1);
        let (x, y, width, height) = match way {
            0 => (x + start, y + step + 2, length, 1),
            1 => (x + start, y + 5 - step, length, 1),
            2 => (x + step + 1, y + start, 1, length),
            _ => (x + 5 - step, y + start, 1, length),
        };
        Shape::Fill { x, y, width, height, color }
    })
}

/// Between the background and what is chosen.
const BUTTON: u32 = 0x3E_3E3E;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text;

    const NONE: Modifiers = Modifiers { control: false, alt: false };

    fn settings(language: &str) -> SettingsBox {
        SettingsBox::new(Texts::of(language), Some("The Game".to_owned()), None, Values::default())
    }

    fn press(settings: &mut SettingsBox, part: Part) -> Told {
        let cell = settings.cells().into_iter().chain(settings.foot()).find(|cell| cell.part == Some(part)).unwrap();
        settings.press(Button::Left, Some((cell.place.x + 1, cell.place.y + 1)))
    }

    fn key(name: &str) -> Key {
        match input::press(name, true) {
            Some(input::Input::Key { key, .. }) => key,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn values_change_and_remember_what_they_were() {
        let mut settings = settings("en");
        for part in [Part::FullScreen, Part::Pointer, Part::Performance, Part::Quieter, Part::Quieter, Part::Louder] {
            assert_eq!(press(&mut settings, part), Told::Changed);
        }
        let expected =
            Values { is_full: true, hide_pointer: true, show_performance: true, volume: 95, ..Values::default() };
        assert_eq!((settings.values, *settings.before()), (expected, Values::default()));
        press(&mut settings, Part::Page(Page::Fixes));
        press(&mut settings, Part::DiscInRegistry);
        assert!(settings.values.disc_in_registry);
        // Only this page returns to the first values.
        press(&mut settings, Part::Defaults);
        assert_eq!(settings.values, expected);
        assert_eq!((press(&mut settings, Part::Save), press(&mut settings, Part::Cancel)), (Told::Save, Told::Cancel));
        assert_eq!(settings.press(Button::Left, None), Told::Nothing);
        assert_eq!(settings.press(Button::Right, Some((20, FOOT + 1))), Told::Nothing);
    }

    #[test]
    fn games_of_windows_3_are_inside_the_window_or_not() {
        let has_choice = |settings: &SettingsBox| settings.cells().iter().any(|c| c.part == Some(Part::Win16Inside));
        let mut settings = settings("en");
        settings.values.win16_inside = false;
        assert!(!has_choice(&settings));
        press(&mut settings, Part::Defaults);
        assert!(!settings.values.win16_inside); // what is not shown does not change
        settings.game = None;
        assert!(has_choice(&settings));
        settings = SettingsBox { game: Some("JezzBall".to_owned()), ..settings }.of_win16(true);
        assert!(has_choice(&settings));
        press(&mut settings, Part::Win16Inside);
        assert!(settings.values.win16_inside);
        press(&mut settings, Part::Win16Inside);
        press(&mut settings, Part::Defaults);
        assert!(settings.values.win16_inside);
    }

    #[test]
    fn volume_follows_the_mouse_while_it_is_held() {
        let mut settings = settings("en");
        assert_eq!(settings.press(Button::Left, Some((BAR.x + 100, BAR.y + 5))), Told::Changed);
        assert_eq!(settings.values.volume, 50);
        assert!(settings.hover(0, 300) && settings.values.volume == 0);
        assert!(settings.hover(WIDTH, 0) && settings.values.volume == 100);
        settings.release();
        settings.hover(BAR.x + 100, BAR.y);
        assert_eq!(settings.values.volume, 100);
    }

    #[test]
    fn controller_has_the_keys_and_the_buttons_that_are_chosen() {
        let mut settings = settings("en");
        press(&mut settings, Part::Page(Page::Controller));
        press(&mut settings, Part::Button(2));
        assert!(settings.waits_for_controller() && settings.hint().contains("button 3"));
        assert_eq!(settings.key(&key("a"), true, NONE), Told::Nothing);
        settings.choose_button(pad::Button::A);
        assert_eq!((settings.values.controls.buttons.all()[2], settings.waiting), (pad::Button::A, None));
        press(&mut settings, Part::Button(2));
        assert_eq!((settings.key(&key("esc"), true, NONE), settings.waiting), (Told::Changed, None));

        press(&mut settings, Part::Mode(Mode::Keyboard));
        press(&mut settings, Part::Button(0));
        assert!(!settings.waits_for_controller());
        // The click that chose it is released first.
        assert_eq!(settings.release(), Told::Nothing);
        assert_eq!(settings.key(&key("esc"), true, NONE), Told::Changed);
        assert_eq!(settings.key(&key("esc"), true, NONE), Told::Nothing, "it repeats");
        assert_eq!(settings.key(&key("esc"), false, NONE), Told::Changed);
        press(&mut settings, Part::Button(15));
        assert!(settings.hint().ends_with("D-pad: Right"));
        settings.press(Button::Middle, None);
        settings.release();
        // Two together.
        press(&mut settings, Part::Button(19));
        assert!(settings.hint().ends_with("Stick: Right"));
        settings.key(&key("ctrl"), true, NONE);
        settings.press(Button::Left, None);
        let keys = settings.values.controls.keys.all();
        let expected = [Press("esc", None), Press("middle", None), Press("ctrl", Some("left"))];
        assert_eq!(([keys[0], keys[15], keys[19]], settings.waiting), (expected, None));
        settings.key(&key("ctrl"), false, NONE);
        assert_eq!(settings.values.controls.keys.all(), keys);
        // The buttons of the box are not taken for the mouse of the game.
        press(&mut settings, Part::Button(1));
        assert_eq!((press(&mut settings, Part::Defaults), settings.waiting), (Told::Changed, None));
        assert_eq!(settings.values.controls.keys, pad::Keys::default());
        assert_eq!(settings.values.controls.buttons.all()[2], pad::Button::A, "of the joystick, which is not shown");
    }

    #[test]
    fn picture_is_pressed_too_and_shows_what_waits() {
        let mut settings = settings("en");
        press(&mut settings, Part::Page(Page::Controller));
        // Each button of the game goes with its button of the controller.
        settings.values.controls.buttons.change(0, pad::Button::Y);
        let [_, _, _, y] = pad_picture::LETTERS;
        let place = Some((PAD.x + y.1, PAD.y + y.2));
        assert_eq!(settings.press(Button::Left, place), Told::Changed);
        assert_eq!((settings.waiting, settings.lit_control()), (Some(Part::Button(0)), Some((3, WAITING))));
        settings.values.controls.mode = Mode::Keyboard;
        settings.stop_waiting();
        assert!(settings.hover(PAD.x + y.1, PAD.y + y.2));
        assert_eq!((settings.lit_control(), settings.hint().as_str()), (Some((3, LETTERS)), "Y: ctrl"));
        // The cross and the stick are only for the keys.
        let count = |settings: &SettingsBox| settings.controls().iter().filter(|cell| cell.part.is_some()).count();
        let others = |settings: &SettingsBox| settings.right_stick().iter().filter(|cell| cell.part.is_some()).count();
        assert_eq!(count(&settings) - others(&settings), pad::KEY_COUNT - WAYS);
        press(&mut settings, Part::Faster);
        assert_eq!(settings.values.controls.mouse_speed.percent(), 125);
        press(&mut settings, Part::RightKeys(true));
        assert_eq!(count(&settings) - others(&settings), pad::KEY_COUNT);
        press(&mut settings, Part::Button(23));
        assert!(settings.hint().ends_with("R stick: Right"));
        press(&mut settings, Part::RightKeys(false));
        assert_eq!((settings.values.controls.mouse_speed.percent(), settings.waiting), (100, None));
        settings.values.controls.mode = Mode::Joystick;
        assert_eq!(count(&settings), COUNT);
        settings.values.controls.mode = Mode::Off;
        assert_eq!((settings.press(Button::Left, place), count(&settings)), (Told::Nothing, 0));
    }

    #[test]
    fn shortcuts_take_a_key_with_ctrl_or_alt() {
        let mut settings = settings("en");
        press(&mut settings, Part::Page(Page::Shortcuts));
        press(&mut settings, Part::Shortcut(Name::Mute));
        assert_eq!(settings.key(&key("ctrl"), true, NONE), Told::Nothing);
        settings.key(&key("m"), true, Modifiers { control: true, alt: false });
        assert_eq!(settings.values.keys.of(Name::Mute), Combo { control: true, alt: false, code: b'M' });
        assert_ne!(settings.values.keys, settings.before().keys);
    }

    #[test]
    fn keys_go_through_the_pages_and_close_it() {
        let mut settings = settings("en");
        let mut pages = vec![settings.page];
        for _ in 0..4 {
            settings.key(&key("tab"), true, NONE);
            pages.push(settings.page);
        }
        assert_eq!(pages, [Page::General, Page::Controller, Page::Fixes, Page::Shortcuts, Page::General]);
        assert_eq!(
            (settings.key(&key("enter"), true, NONE), settings.key(&key("esc"), true, NONE)),
            (Told::Save, Told::Cancel)
        );
        // Without a game there is nothing to fix.
        settings.game = None;
        assert_eq!((settings.pages().count(), settings.owner()), (3, settings.texts.for_new_games));
    }

    #[test]
    fn it_is_in_the_middle_of_the_smallest_window() {
        let place = settings("en").place(24, (640, 456));
        assert!(place.x + place.width <= 640 && place.y >= 24 && place.y + place.height <= 480, "{place:?}");
        assert_eq!(settings("en").place(24, (100, 100)).x, 0);
    }

    #[test]
    fn nothing_is_over_anything_else_in_all_languages() {
        for language in ["en", "pt", "es"] {
            let mut settings = settings(language);
            settings.game = Some("W".repeat(90));
            settings.disc = Some("w".repeat(90));
            for place in 0..pad::KEY_COUNT {
                settings.values.controls.keys.change(place, Press("right-windows", Some("right-windows")));
            }
            for (page, mode, speed) in [
                (Page::General, Mode::Off, MouseSpeed::default()),
                (Page::Controller, Mode::Off, MouseSpeed::default()),
                (Page::Controller, Mode::Joystick, MouseSpeed::default()),
                (Page::Controller, Mode::Keyboard, MouseSpeed::default()),
                (Page::Controller, Mode::Keyboard, MouseSpeed::KEYS),
                (Page::Fixes, Mode::Off, MouseSpeed::default()),
                (Page::Shortcuts, Mode::Off, MouseSpeed::default()),
            ] {
                (settings.page, settings.values.controls.mode) = (page, mode);
                settings.values.controls.mouse_speed = speed;
                settings.is_win16 = page == Page::General;
                for waiting in [None, Some(Part::Button(11)), Some(Part::Shortcut(Name::Capture))] {
                    settings.waiting = waiting;
                    let cells: Vec<Cell> = settings.cells().into_iter().chain(settings.foot()).collect();
                    let is_apart = |a: Place, b: Place| {
                        a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y
                    };
                    for (at, cell) in cells.iter().enumerate() {
                        let (place, label) = (cell.place, &cell.label);
                        assert!(place.x + place.width <= WIDTH && place.y + place.height < HEIGHT, "{label}");
                        assert!(page != Page::Controller || is_apart(PAD, place), "{language}: {label}");
                        assert!(cells[..at].iter().all(|other| is_apart(other.place, place)), "{language}: {label}");
                        let between = if cell.value.is_empty() { 0 } else { SPACE };
                        let arrow = if cell.arrow.is_some() { 2 * SPACE } else { 0 };
                        let texts = text_width(label) + arrow + between + text_width(&cell.value);
                        assert!(texts + 2 * SPACE <= place.width, "{language}: {label} {}", cell.value);
                        assert!(text::encode(label).is_some(), "{label}");
                    }
                }
            }
        }
    }
}
