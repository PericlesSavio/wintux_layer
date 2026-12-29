//! The translator of controllers: what Linux tells of any of them becomes one controller, always the same, and that one
//! becomes the joystick that games of the time know, or keys and a mouse for the ones that know no joystick.
//!
//! The numbers of the axes and of the buttons are the ones of Linux (`input-event-codes.h`), and the events the ones of
//! its joysticks (`joystick.h`).

use std::fmt;

use crate::input::{self, Input};

/// A button of the controller, with the names of the ones of the Xbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    A,
    B,
    X,
    Y,
    LeftShoulder,
    RightShoulder,
    Back,
    Start,
    LeftStick,
    RightStick,
    LeftTrigger,
    RightTrigger,
}

impl Button {
    /// In the order of the buttons of the joystick, until the user chooses another one.
    pub const ALL: [Self; COUNT] = [
        Self::A,
        Self::B,
        Self::X,
        Self::Y,
        Self::LeftShoulder,
        Self::RightShoulder,
        Self::Back,
        Self::Start,
        Self::LeftStick,
        Self::RightStick,
        Self::LeftTrigger,
        Self::RightTrigger,
    ];

    /// As it is written in the settings and in the menu.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::X => "X",
            Self::Y => "Y",
            Self::LeftShoulder => "LB",
            Self::RightShoulder => "RB",
            Self::Back => "Back",
            Self::Start => "Start",
            Self::LeftStick => "L3",
            Self::RightStick => "R3",
            Self::LeftTrigger => "LT",
            Self::RightTrigger => "RT",
        }
    }

    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|button| button.name().eq_ignore_ascii_case(name))
    }

    fn bit(self) -> u32 {
        1 << self as u32
    }
}

/// How many buttons the joystick has.
pub const COUNT: usize = 12;

/// Which button of the controller is each one of the joystick, from the first. Each one is there once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Buttons([Button; COUNT]);

impl Default for Buttons {
    fn default() -> Self {
        Self(Button::ALL)
    }
}

impl Buttons {
    #[must_use]
    pub fn all(&self) -> [Button; COUNT] {
        self.0
    }

    /// Reads all of them, with a space between each two. `None` when one is missing, unknown or there twice.
    #[must_use]
    pub fn read(text: &str) -> Option<Self> {
        let buttons: Vec<Button> = text.split_whitespace().map(Button::named).collect::<Option<_>>()?;
        let buttons: [Button; COUNT] = buttons.try_into().ok()?;
        Button::ALL.iter().all(|button| buttons.contains(button)).then_some(Self(buttons))
    }

    /// The button at this place, from zero, becomes this one, and the place where it was gets the one that was here.
    pub fn change(&mut self, place: usize, button: Button) {
        if let (true, Some(old)) = (place < COUNT, self.0.iter().position(|&other| other == button)) {
            self.0.swap(place, old);
        }
    }
}

impl fmt::Display for Buttons {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.map(Button::name).join(" "))
    }
}

/// What the controller is for a game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Joystick,
    /// It presses keys and moves the mouse.
    Keyboard,
    Off,
}

impl Mode {
    const ALL: [Self; 3] = [Self::Joystick, Self::Keyboard, Self::Off];

    /// As it is written in the settings.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Joystick => "joystick",
            Self::Keyboard => "keyboard",
            Self::Off => "no",
        }
    }

    #[must_use]
    pub fn read(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.name() == text)
    }
}

/// The buttons, then the four ways of the cross, and then the ones of each stick.
pub const KEY_COUNT: usize = COUNT + 3 * WAYS.len();
/// Up, down, left and right.
const WAYS: [(i8, i8); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];

/// What a button presses: a key or a button of the mouse, or two of them together. They have the names of the scripts of
/// the captures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press(pub &'static str, pub Option<&'static str>);

impl Press {
    fn read(text: &str) -> Option<Self> {
        // A key of the number pad has a `+` in its name.
        let two = || {
            let pairs = text.match_indices('+').map(|(at, _)| (&text[..at], &text[at + 1..]));
            pairs
                .into_iter()
                .find_map(|(one, other)| Some(Self(input::known_name(one)?, Some(input::known_name(other)?))))
        };
        input::known_name(text).map(|key| Self(key, None)).or_else(two)
    }

    pub fn keys(self) -> impl Iterator<Item = &'static str> {
        [Some(self.0), self.1].into_iter().flatten()
    }
}

/// How fast the second stick takes the mouse, in percent of the usual. At zero it does not: it has keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseSpeed(u16);

impl Default for MouseSpeed {
    fn default() -> Self {
        Self(100)
    }
}

impl MouseSpeed {
    pub const KEYS: Self = Self(0);
    const STEP: u16 = 25;
    const MOST: u16 = 400;

    #[must_use]
    pub fn percent(self) -> u16 {
        self.0
    }

    #[must_use]
    pub fn has_keys(self) -> bool {
        self == Self::KEYS
    }

    #[must_use]
    pub fn slower(self) -> Self {
        Self(self.0.saturating_sub(Self::STEP).max(Self::STEP))
    }

    #[must_use]
    pub fn faster(self) -> Self {
        Self((self.0 + Self::STEP).min(Self::MOST))
    }

    /// As it is written in the settings: a percent, or `no`.
    #[must_use]
    pub fn read(text: &str) -> Option<Self> {
        if text == "no" {
            return Some(Self::KEYS);
        }
        text.parse().ok().filter(|percent| (1..=Self::MOST).contains(percent)).map(Self)
    }
}

impl fmt::Display for MouseSpeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.has_keys() { f.write_str("no") } else { write!(f, "{}", self.0) }
    }
}

/// What each button of the controller presses, and then each way of the cross, of the first stick and of the second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keys([Press; KEY_COUNT]);

impl Default for Keys {
    fn default() -> Self {
        let buttons = ["enter", "esc", "space", "ctrl", "shift", "tab", "i", "f1", "m", "middle", "right", "left"];
        let ways = ["up", "down", "left-arrow", "right-arrow"];
        let mut keys = buttons.into_iter().chain(ways).chain(ways).chain(ways);
        Self(std::array::from_fn(|_| Press(keys.next().unwrap_or("enter"), None)))
    }
}

impl Keys {
    #[must_use]
    pub fn all(&self) -> [Press; KEY_COUNT] {
        self.0
    }

    /// Reads all of them, with a space between each two. `None` when one is missing or unknown. Without the ones of a
    /// stick, it has the ones of the cross.
    #[must_use]
    pub fn read(text: &str) -> Option<Self> {
        let mut keys: Vec<Press> = text.split_whitespace().map(Press::read).collect::<Option<_>>()?;
        while [1, 2].map(|groups| COUNT + groups * WAYS.len()).contains(&keys.len()) {
            keys.extend_from_within(COUNT..COUNT + WAYS.len());
        }
        Some(Self(keys.try_into().ok()?))
    }

    pub fn change(&mut self, place: usize, press: Press) {
        if let Some(old) = self.0.get_mut(place) {
            *old = press;
        }
    }

    /// The ones that are down. A key that two buttons press is there once. The second stick may have the mouse instead.
    #[must_use]
    pub fn pressed(&self, pad: &Pad, mouse: MouseSpeed) -> Vec<&'static str> {
        /// Half of the way.
        const TILTED: i16 = 0x4000;
        let buttons = Button::ALL.map(|button| pad.pressed() & button.bit() != 0);
        let [first, second] =
            pad.sticks.map(|stick| stick.map(|tilt| i8::from(tilt > TILTED) - i8::from(tilt < -TILTED)));
        let second = if mouse.has_keys() { second } else { [0; 2] };
        let ways = [pad.cross, first, second]
            .into_iter()
            .flat_map(|[across, down]| WAYS.map(|(x, y)| (x != 0 && x == across) || (y != 0 && y == down)));
        let mut pressed = Vec::new();
        for (press, _) in self.0.iter().zip(buttons.into_iter().chain(ways)).filter(|(_, is_down)| *is_down) {
            for key in press.keys() {
                if !pressed.contains(&key) {
                    pressed.push(key);
                }
            }
        }
        pressed
    }
}

impl fmt::Display for Press {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)?;
        self.1.map_or(Ok(()), |other| write!(f, "+{other}"))
    }
}

impl fmt::Display for Keys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.map(|press| press.to_string()).join(" "))
    }
}

/// The keys that the controller has down in the game.
#[derive(Debug, Default)]
pub struct Held {
    keys: Vec<&'static str>,
    /// The last one that went down, and when it repeats, as those of a keyboard do.
    repeating: Option<(&'static str, u32)>,
}

impl Held {
    /// What the game receives when these are the keys that are down, at this time in milliseconds.
    pub fn change(&mut self, keys: Vec<&'static str>, time: u32) -> Vec<Input> {
        const FIRST: u32 = 500;
        const BETWEEN: u32 = 33;
        let released = self.keys.iter().filter(|key| !keys.contains(key)).filter_map(|key| input::press(key, false));
        let mut told: Vec<Input> = released.collect();
        self.repeating = self.repeating.filter(|(key, _)| keys.contains(key));
        for key in keys.iter().filter(|key| !self.keys.contains(key)) {
            self.repeating = Some((key, time.wrapping_add(FIRST)));
            told.extend(input::press(key, true));
        }
        if let Some((key, next)) = &mut self.repeating
            && time.wrapping_sub(*next).cast_signed() >= 0
        {
            *next = time.wrapping_add(BETWEEN);
            // The buttons of the mouse do not repeat.
            told.extend(input::press(key, true).filter(|input| matches!(input, Input::Key { .. })));
        }
        self.keys = keys;
        told
    }
}

/// Takes the mouse a little further. `aim` has where it was going, with what is less than a dot, and where that left it:
/// anything else may have moved it since then. `edges` are the first and the last position on each axis.
pub fn moved(
    aim: &mut ([f32; 2], (i32, i32)),
    mouse: (i32, i32),
    step: [f32; 2],
    edges: [(i32, i32); 2],
) -> (i32, i32) {
    #[expect(clippy::cast_precision_loss, reason = "screens are small")]
    let exact = |value: i32| value as f32;
    if aim.1 != mouse {
        aim.0 = [exact(mouse.0), exact(mouse.1)];
    }
    for ((place, step), (first, last)) in aim.0.iter_mut().zip(step).zip(edges) {
        *place = (*place + step).min(exact(last)).max(exact(first));
    }
    #[expect(clippy::cast_possible_truncation, reason = "inside the edges")]
    let [x, y] = aim.0.map(|place| place.round() as i32);
    aim.1 = (x, y);
    aim.1
}

/// Something of the controller that is pressed, for the scripts of the captures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Button(Button),
    /// The cross, as how far it goes on each axis.
    Cross(i8, i8),
}

impl Control {
    /// `pad-a`, `pad-start`, `pad-left`...
    #[must_use]
    pub fn read(text: &str) -> Option<Self> {
        Some(match text.strip_prefix("pad-")? {
            "left" => Self::Cross(-1, 0),
            "right" => Self::Cross(1, 0),
            "up" => Self::Cross(0, -1),
            "down" => Self::Cross(0, 1),
            name => Self::Button(Button::named(name)?),
        })
    }
}

/// How the controller is now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pad {
    /// The left one and the right one, across and down.
    sticks: [[i16; 2]; 2],
    cross: [i8; 2],
    buttons: u32,
    /// The triggers, of the controllers that tell how far they are pressed.
    triggers: u32,
}

impl Pad {
    fn pressed(&self) -> u32 {
        self.buttons | self.triggers
    }

    /// A button that is down here and was not before.
    #[must_use]
    pub fn new_button(&self, before: &Self) -> Option<Button> {
        let new = self.pressed() & !before.pressed();
        Button::ALL.into_iter().find(|button| new & button.bit() != 0)
    }

    #[must_use]
    pub fn has_button_down(&self) -> bool {
        self.pressed() != 0
    }

    /// How fast the second stick takes the mouse on each axis, where the usual is up to 1. A small tilt is much slower,
    /// to aim.
    #[must_use]
    pub fn mouse(&self, speed: MouseSpeed) -> [f32; 2] {
        let speed = f32::from(speed.percent()) / 100.0;
        self.sticks[1].map(|value| {
            #[expect(clippy::cast_precision_loss, reason = "16 bits fit")]
            let tilt = (position(value) as f32 - CENTER as f32) / CENTER as f32;
            (tilt * tilt.abs()).clamp(-1.0, 1.0) * speed
        })
    }

    /// Presses or releases something, as a script asks.
    pub fn press(&mut self, control: Control, is_down: bool) {
        match control {
            Control::Button(button) if is_down => self.buttons |= button.bit(),
            Control::Button(button) => self.buttons &= !button.bit(),
            Control::Cross(across, down) => {
                for (place, way) in self.cross.iter_mut().zip([across, down]) {
                    if way != 0 {
                        *place = if is_down { way } else { 0 };
                    }
                }
            }
        }
    }

    /// The joystick that the game sees. A game that does not ask for the cross gets it as the stick: many know only
    /// that one.
    #[must_use]
    pub fn joystick(&self, chosen: &Buttons, asks_cross: bool) -> Joystick {
        let [mut left, right] = self.sticks.map(|stick| stick.map(position));
        if !asks_cross {
            for (place, way) in left.iter_mut().zip(self.cross) {
                match way {
                    -1 => *place = 0,
                    1 => *place = 0xFFFF,
                    _ => {}
                }
            }
        }
        let pressed = self.pressed();
        let buttons = (0..)
            .zip(chosen.0)
            .fold(0, |all, (place, button)| all | if pressed & button.bit() == 0 { 0 } else { 1 << place });
        Joystick { axes: [left[0], left[1], right[0], right[1]], buttons, cross: angle(self.cross) }
    }
}

/// A joystick of the time: two sticks, a cross and the buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Joystick {
    /// From 0 to 0xFFFF, with `CENTER` at rest: X and Y, and then the second stick, as Z and R.
    pub axes: [u32; 4],
    /// The first one is the lowest bit.
    pub buttons: u32,
    /// Hundredths of a degree, clockwise from up. `None` at rest.
    pub cross: Option<u32>,
}

/// Where the sticks are at rest.
pub const CENTER: u32 = 0x7FFF;

/// Where a stick is, for the game. No stick returns exactly to the middle, and many games take any distance from it as a
/// movement, so what is near is the middle, and the rest of the way starts there.
fn position(value: i16) -> u32 {
    const NEAR: i32 = 0x1A00;
    let value = i32::from(value).max(-0x7FFF);
    let distance = (value.abs() - NEAR).max(0) * 0x7FFF / (0x7FFF - NEAR);
    let place = 0x7FFF + distance * value.signum();
    // The last one is even further, as the middle is not in the middle.
    if place == 0xFFFE { 0xFFFF } else { place.cast_unsigned() }
}

fn angle(cross: [i8; 2]) -> Option<u32> {
    const EIGHTH: u32 = 4500;
    let eighths = match cross {
        [0, -1] => 0,
        [1, -1] => 1,
        [1, 0] => 2,
        [1, 1] => 3,
        [0, 1] => 4,
        [-1, 1] => 5,
        [-1, 0] => 6,
        [-1, -1] => 7,
        _ => return None,
    };
    Some(eighths * EIGHTH)
}

#[derive(Clone, Copy, Debug)]
enum Axis {
    Stick(usize, usize),
    Cross(usize),
    Trigger(Button),
    Other,
}

/// What each axis and each button of a controller is, by its number in the events.
#[derive(Debug)]
pub struct Layout {
    axes: Vec<Axis>,
    buttons: Vec<Option<Button>>,
}

const ABS_X: u8 = 0;
const ABS_Y: u8 = 1;
const ABS_RX: u8 = 3;
const ABS_RY: u8 = 4;
const BTN_JOYSTICK: u16 = 0x120;
const BTN_GAMEPAD: u16 = 0x130;
const BTN_DIGI: u16 = 0x140;
const SONY: u16 = 0x054C;
const NINTENDO: u16 = 0x057E;

impl Layout {
    /// From the codes of the axes and of the buttons, in the order of the events, and who made it. `None` for what is
    /// not a controller, such as a keyboard with a wheel.
    #[must_use]
    pub fn new(axes: &[u8], buttons: &[u16], maker: u16) -> Option<Self> {
        let is_button = |code: &&u16| (BTN_JOYSTICK..BTN_DIGI).contains(*code);
        if ![ABS_X, ABS_Y].iter().all(|code| axes.contains(code)) || !buttons.iter().any(|code| is_button(&code)) {
            return None;
        }
        // With an axis for each trigger, or else with the second stick where those would be.
        let has_right = [ABS_RX, ABS_RY].iter().all(|code| axes.contains(code));
        let axis = |code: &u8| match (*code, has_right) {
            (ABS_X, _) => Axis::Stick(0, 0),
            (ABS_Y, _) => Axis::Stick(0, 1),
            (ABS_RX, true) | (2, false) => Axis::Stick(1, 0),
            (ABS_RY, true) | (5, false) => Axis::Stick(1, 1),
            // `ABS_Z` and `ABS_BRAKE`, `ABS_RZ` and `ABS_GAS`.
            (2, true) | (10, _) => Axis::Trigger(Button::LeftTrigger),
            (5, true) | (9, _) => Axis::Trigger(Button::RightTrigger),
            (16, _) => Axis::Cross(0),
            (17, _) => Axis::Cross(1),
            _ => Axis::Other,
        };
        let is_named = buttons.iter().any(|code| (BTN_GAMEPAD..BTN_DIGI).contains(code));
        let mut numbered = Button::ALL.into_iter();
        let button = |code: &u16| {
            if is_named {
                named(*code, maker)
            } else if is_button(&code) {
                numbered.next()
            } else {
                None
            }
        };
        Some(Self { axes: axes.iter().map(axis).collect(), buttons: buttons.iter().map(button).collect() })
    }

    /// Changes the controller as one event of Linux tells: when, how much, of which kind and the number.
    pub fn receive(&self, event: [u8; 8], pad: &mut Pad) {
        const BUTTON: u8 = 1;
        const AXIS: u8 = 2;
        /// How it was when it was opened, and not a change.
        const FIRST: u8 = 0x80;
        /// Triggers rest at the lowest value.
        const PRESSED: i16 = -0x4000;
        let value = i16::from_le_bytes([event[4], event[5]]);
        let number = usize::from(event[7]);
        match event[6] & !FIRST {
            BUTTON => {
                if let Some(Some(button)) = self.buttons.get(number) {
                    pad.press(Control::Button(*button), value != 0);
                }
            }
            AXIS => match self.axes.get(number) {
                Some(&Axis::Stick(stick, way)) => pad.sticks[stick][way] = value,
                Some(&Axis::Cross(way)) => pad.cross[way] = i8::try_from(value.signum()).unwrap_or(0),
                Some(&Axis::Trigger(button)) if value > PRESSED => pad.triggers |= button.bit(),
                Some(&Axis::Trigger(button)) => pad.triggers &= !button.bit(),
                Some(Axis::Other) | None => {}
            },
            _ => {}
        }
    }
}

/// The button with a code of the gamepads of Linux. The two at the left and at the top have each other's code in most
/// controllers, whose drivers follow the letters of the Xbox and not the places.
fn named(code: u16, maker: u16) -> Option<Button> {
    let by_place = [SONY, NINTENDO].contains(&maker);
    Some(match code {
        0x130 => Button::A,
        0x131 => Button::B,
        0x133 if by_place => Button::Y,
        0x134 if by_place => Button::X,
        0x133 => Button::X,
        0x134 => Button::Y,
        0x136 => Button::LeftShoulder,
        0x137 => Button::RightShoulder,
        0x138 => Button::LeftTrigger,
        0x139 => Button::RightTrigger,
        0x13A => Button::Back,
        0x13B => Button::Start,
        0x13D => Button::LeftStick,
        0x13E => Button::RightStick,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    const XBOX_AXES: [u8; 8] = [0, 1, 2, 3, 4, 5, 16, 17];
    const XBOX_BUTTONS: [u16; 11] = [0x130, 0x131, 0x133, 0x134, 0x136, 0x137, 0x13A, 0x13B, 0x13C, 0x13D, 0x13E];

    fn event(kind: u8, number: u8, value: i16) -> [u8; 8] {
        let [low, high] = value.to_le_bytes();
        [0, 0, 0, 0, low, high, kind, number]
    }

    fn pad(layout: &Layout, events: &[[u8; 8]]) -> Pad {
        let mut pad = Pad::default();
        events.iter().for_each(|&event| layout.receive(event, &mut pad));
        pad
    }

    #[test]
    fn controller_of_the_xbox_becomes_a_joystick() {
        let layout = Layout::new(&XBOX_AXES, &XBOX_BUTTONS, 0x2DC8).unwrap();
        let seen = |events: &[[u8; 8]]| pad(&layout, events).joystick(&Buttons::default(), true);
        let rest = Joystick { axes: [CENTER; 4], buttons: 0, cross: None };
        // The first events tell how it is: the triggers rest at the lowest value.
        assert_eq!(seen(&[event(0x82, 2, -0x7FFF), event(0x82, 5, -0x7FFF), event(0x81, 0, 0)]), rest);
        assert_eq!(seen(&[event(1, 2, 1), event(1, 7, 1)]).buttons, 0b1000_0100, "X and Start");
        assert_eq!(seen(&[event(1, 8, 1)]), rest, "the one of the maker is not for games");
        assert_eq!(seen(&[event(2, 5, 0x7FFF)]).buttons, 1 << 11);
        assert_eq!(seen(&[event(2, 5, 0x7FFF), event(2, 5, -0x7FFF)]), rest);
        let sticks = [event(2, 0, -0x8000), event(2, 1, 0x7FFF), event(2, 3, 0x7FFF), event(2, 4, 900)];
        assert_eq!(seen(&sticks).axes, [0, 0xFFFF, 0xFFFF, CENTER]);
        assert_eq!(seen(&[event(2, 6, 0x7FFF), event(2, 7, -0x7FFF)]).cross, Some(4500));
    }

    #[test]
    fn cross_is_the_stick_for_games_that_do_not_ask_for_it() {
        let mut pad = Pad::default();
        pad.press(Control::read("pad-left").unwrap(), true);
        let stick = |pad: &Pad, asks| pad.joystick(&Buttons::default(), asks).axes;
        assert_eq!((stick(&pad, false)[..2].to_vec(), stick(&pad, true)), (vec![0, CENTER], [CENTER; 4]));
        pad.press(Control::Cross(-1, 0), false);
        assert_eq!(pad, Pad::default());
    }

    #[test]
    fn other_controllers_have_other_numbers() {
        // The second stick where the Xbox has the triggers, which are buttons here, and two more buttons.
        let codes = [0x130, 0x131, 0x132, 0x133, 0x134, 0x135, 0x136, 0x137, 0x138, 0x139];
        let layout = Layout::new(&[0, 1, 2, 5, 9, 10, 16, 17], &codes, 0x2DC8).unwrap();
        let seen = pad(&layout, &[event(2, 2, 0x7FFF), event(1, 3, 1), event(1, 2, 1), event(1, 8, 1)]);
        assert_eq!(seen.joystick(&Buttons::default(), true).axes, [CENTER, CENTER, 0xFFFF, CENTER]);
        assert_eq!(seen.joystick(&Buttons::default(), true).buttons, 1 << 2 | 1 << 10);
        // The one of a PlayStation tells the place of each button.
        let square = Layout::new(&XBOX_AXES, &[0x130, 0x131, 0x133, 0x134], SONY).unwrap();
        assert_eq!(pad(&square, &[event(1, 3, 1)]).new_button(&Pad::default()), Some(Button::X));
        // An old one only has numbers.
        let old = Layout::new(&[0, 1], &[0x120, 0x121, 0x122], 0).unwrap();
        assert_eq!(pad(&old, &[event(1, 1, 1)]).new_button(&Pad::default()), Some(Button::B));
    }

    #[test]
    fn what_is_not_a_controller_is_left_out() {
        assert!(Layout::new(&[0, 1], &[], 0).is_none());
        assert!(Layout::new(&[0, 1], &[0x110], 0).is_none(), "a mouse");
        assert!(Layout::new(&[32], &[0x130], 0).is_none(), "a keyboard with a wheel");
    }

    #[test]
    fn near_the_middle_is_the_middle_and_the_rest_grows() {
        assert_eq!([0, 0x19FF, -0x1A00].map(position), [CENTER; 3]);
        let positions: Vec<u32> = (i16::MIN..=i16::MAX).map(position).collect();
        assert!(positions.is_sorted() && positions[0] == 0 && positions[0xFFFF] == 0xFFFF);
    }

    #[test]
    fn buttons_are_chosen_and_written() {
        let mut buttons = Buttons::default();
        buttons.change(0, Button::X);
        assert_eq!(buttons.to_string(), "X B A Y LB RB Back Start L3 R3 LT RT");
        assert_eq!(Buttons::read(&buttons.to_string().to_lowercase()), Some(buttons));
        buttons.change(COUNT, Button::A);
        assert_eq!(buttons.all()[2], Button::A);
        for wrong in ["", "A B", "A A X Y LB RB Back Start L3 R3 LT RT", "Z B X Y LB RB Back Start L3 R3 LT RT"] {
            assert_eq!(Buttons::read(wrong), None, "{wrong}");
        }
        let mut pad = Pad::default();
        pad.press(Control::read("pad-x").unwrap(), true);
        assert_eq!((pad.joystick(&buttons, true).buttons, pad.has_button_down()), (1, true));
        assert_eq!((Control::read("pad-z"), Control::read("a")), (None, None));
    }

    #[test]
    fn controller_presses_keys() {
        let mut keys = Keys::default();
        for (place, key) in [(16, "w"), (17, "s"), (18, "a"), (19, "d")] {
            keys.change(place, Press(key, None));
        }
        let mut pad = Pad::default();
        assert_eq!((keys.pressed(&pad, MouseSpeed::default()), pad.mouse(MouseSpeed::default())), (vec![], [0.0; 2]));
        pad.press(Control::Button(Button::A), true);
        pad.press(Control::Cross(-1, 0), true);
        assert_eq!(keys.pressed(&pad, MouseSpeed::default()), ["enter", "left-arrow"]);
        // The stick has its own keys, and more than half of the way presses them.
        pad = Pad { sticks: [[0x5000, -0x7FFF], [0x7FFF, -0x5000]], ..Pad::default() };
        assert_eq!(keys.pressed(&pad, MouseSpeed::default()), ["w", "d"]);
        let [across, down] = pad.mouse(MouseSpeed::default());
        assert!(across == 1.0 && -0.4 < down && down < -0.2, "{across} {down}");
        pad.cross = [-1, 0];
        assert_eq!(keys.pressed(&pad, MouseSpeed::default()), ["left-arrow", "w", "d"]);
        pad = Pad { sticks: [[0x3000, 0], [0; 2]], ..Pad::default() };
        assert_eq!(keys.pressed(&pad, MouseSpeed::default()), [""; 0]);
    }

    #[test]
    fn second_stick_has_the_mouse_or_keys() {
        let mut keys = Keys::default();
        keys.change(KEY_COUNT - 1, Press("d", None));
        let pad = Pad { sticks: [[0; 2], [0x7FFF, 0]], ..Pad::default() };
        let speed = |text| MouseSpeed::read(text).unwrap();
        assert_eq!((keys.pressed(&pad, speed("50")), pad.mouse(speed("50"))), (vec![], [0.5, 0.0]));
        assert_eq!((keys.pressed(&pad, speed("no")), pad.mouse(speed("no"))), (vec!["d"], [0.0; 2]));
        assert_eq!(pad.mouse(speed("200")), [2.0, 0.0]);
        assert_eq!((speed("25").slower(), speed("400").faster()), (speed("25"), speed("400")));
        assert_eq!((speed("100").slower().to_string(), MouseSpeed::KEYS.to_string()), ("75".into(), "no".into()));
        assert_eq!(["0", "401", "-1", "fast"].map(MouseSpeed::read), [None; 4]);
    }

    #[test]
    fn keys_are_chosen_and_written() {
        let mut keys = Keys::default();
        assert_eq!(Keys::read(&keys.to_string()), Some(keys));
        keys.change(0, Press("ctrl", Some("s")));
        keys.change(1, Press("ctrl", Some("pad+")));
        keys.change(2, Press("pad+", Some("left")));
        keys.change(3, Press("pad+", None));
        keys.change(KEY_COUNT, Press("a", None));
        assert!(keys.to_string().starts_with("ctrl+s ctrl+pad+ pad++left pad+ shift "));
        assert_eq!(Keys::read(&keys.to_string()), Some(keys));
        let mut pad = Pad::default();
        pad.press(Control::Button(Button::A), true);
        pad.press(Control::Button(Button::B), true);
        assert_eq!(keys.pressed(&pad, MouseSpeed::default()), ["ctrl", "s", "pad+"], "each one once");
        assert_eq!((Keys::read("a b"), Keys::read(&keys.to_string().replace("tab", "tub"))), (None, None));
        assert_eq!((Press::read("a+b+c"), Press::read("+"), Press::read("a+")), (None, None, None));
        assert_eq!((Mode::read("keyboard"), Mode::read("yes")), (Some(Mode::Keyboard), None));
    }

    #[test]
    fn stick_without_keys_of_its_own_has_the_ones_of_the_cross() {
        let old = "enter esc space left a s i f1 m middle d f up down left-arrow right-arrow";
        let keys = Keys::read(old).unwrap();
        assert_eq!(keys.to_string(), format!("{old} up down left-arrow right-arrow up down left-arrow right-arrow"));
        let keys = Keys::read(&format!("{old} w s a d")).unwrap();
        assert_eq!(keys.to_string(), format!("{old} w s a d up down left-arrow right-arrow"));
    }

    #[test]
    fn game_receives_what_changed_and_the_repetition_of_the_last_key() {
        let mut held = Held::default();
        let mut told = |keys: &[&'static str], time| -> Vec<String> {
            let name = |input: Input| match input {
                Input::Key { key, is_down } => format!("{} {is_down}", input::name_of_key(&key).unwrap()),
                Input::Button { button, is_down } => format!("{} {is_down}", input::name_of_button(button)),
                other => panic!("{other:?}"),
            };
            held.change(keys.to_vec(), time).into_iter().map(name).collect()
        };
        let start = u32::MAX - 100;
        let after = |time| start.wrapping_add(time);
        assert_eq!(told(&["a", "left"], start), ["a true", "left true"]);
        assert_eq!(told(&["left", "b"], after(10)), ["a false", "b true"]);
        assert_eq!(told(&["left", "b"], after(500)), [""; 0]);
        assert_eq!(told(&["left", "b"], after(510)), ["b true"]);
        assert_eq!(told(&["left", "b"], after(520)), [""; 0]);
        assert_eq!(told(&["left", "b"], after(543)), ["b true"]);
        assert_eq!(told(&["left"], after(600)), ["b false"]);
        assert_eq!(told(&[], after(2000)), ["left false"]);
        told(&["left"], after(3000));
        assert_eq!(told(&["left"], after(4000)), [""; 0], "buttons do not repeat");
    }

    #[test]
    fn mouse_adds_up_small_steps_and_stops_at_the_edges() {
        let edges = [(0, 99), (10, 50)];
        let mut aim = ([0.0; 2], (0, 0));
        let mut mouse = (20, 20);
        for _ in 0..10 {
            mouse = moved(&mut aim, mouse, [0.3, 0.0], edges);
        }
        assert_eq!(mouse, (23, 20));
        assert_eq!(moved(&mut aim, (60, 40), [100.0, -100.0], edges), (99, 10), "from where the user left it");
    }

    #[test]
    fn any_event_is_accepted() {
        for_each_seed(2_000, |random| {
            let codes: Vec<u16> = (0..random.below(20)).map(|_| 0x100 + u16::from(random.byte())).collect();
            let axes: Vec<u8> = (0..random.below(20)).map(|_| random.byte() % 20).collect();
            let Some(layout) = Layout::new(&axes, &codes, 0) else { return };
            let mut pad = Pad::default();
            for _ in 0..20 {
                layout.receive(std::array::from_fn(|_| random.byte()), &mut pad);
            }
            let seen = pad.joystick(&Buttons::default(), random.byte() < 128);
            assert!(seen.axes.iter().all(|&axis| axis <= 0xFFFF) && seen.buttons < 1 << COUNT);
        });
    }
}
