//! The controllers of the user, read from Linux, and what the user chose of them for this game.

#![deny(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use wintux_core::pad::{Button, Buttons, Control, Joystick, Keys, Layout, Mode, MouseSpeed, Pad};

use crate::linux;
use crate::state;

struct Controller {
    /// The number in the name of its file.
    number: u32,
    file: File,
    layout: Layout,
    pad: Pad,
}

#[derive(Default)]
struct Pads {
    mode: Mode,
    buttons: Buttons,
    keys: Keys,
    mouse_speed: MouseSpeed,
    controllers: Vec<Controller>,
    /// When new ones were last looked for.
    looked: Option<Instant>,
    /// The one of the script of a capture, which has no other.
    scripted: Option<Pad>,
    /// While the user chooses a button: how each controller was. The game does not see what is pressed for that.
    choosing: Option<Vec<Pad>>,
    /// The button that was chosen is still down.
    is_held: bool,
}

/// Holds no other lock while it has this one, except for the ones of `state` that it asks and gives back at once.
fn pads() -> MutexGuard<'static, Pads> {
    static PADS: LazyLock<Mutex<Pads>> = LazyLock::new(Mutex::default);
    PADS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How many joysticks a game may ask for.
pub const MOST: u32 = 16;

impl Controller {
    fn open(number: u32) -> io::Result<Self> {
        const NON_BLOCKING: i32 = 0x800;
        let file = OpenOptions::new().read(true).custom_flags(NON_BLOCKING).open(format!("/dev/input/js{number}"))?;
        let (axes, buttons) = linux::joystick_codes(&file)?;
        let maker = std::fs::read_to_string(format!("/sys/class/input/js{number}/device/id/vendor"));
        let maker = maker.ok().and_then(|text| u16::from_str_radix(text.trim(), 16).ok()).unwrap_or(0);
        let layout = Layout::new(&axes, &buttons, maker).ok_or(io::ErrorKind::Unsupported)?;
        Ok(Self { number, file, layout, pad: Pad::default() })
    }

    /// Reads what happened since the last time. `false` when it is not connected any more.
    fn read(&mut self) -> bool {
        const EVENTS: usize = 64;
        let mut events = [0; 8 * EVENTS];
        loop {
            match self.file.read(&mut events) {
                Ok(0) => return false,
                Ok(size) => {
                    let (events, _) = events[..size].as_chunks::<8>();
                    events.iter().for_each(|&event| self.layout.receive(event, &mut self.pad));
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return error.kind() == io::ErrorKind::WouldBlock,
            }
        }
    }
}

impl Pads {
    fn refresh(&mut self) {
        /// One that is connected during the game does not take long to be found.
        const LOOK_EVERY: Duration = Duration::from_secs(2);
        // A capture is always the same, whatever is connected.
        if state::try_get().is_some_and(|state| state.capture.is_some()) {
            return;
        }
        self.controllers.retain_mut(Controller::read);
        if self.looked.is_none_or(|looked| looked.elapsed() >= LOOK_EVERY) {
            self.looked = Some(Instant::now());
            for number in 0..MOST {
                if self.controllers.iter().any(|controller| controller.number == number) {
                    continue;
                }
                if let Ok(mut controller) = Controller::open(number)
                    && controller.read()
                {
                    self.controllers.push(controller);
                }
            }
            self.controllers.sort_by_key(|controller| controller.number);
        }
    }

    fn all(&self) -> Vec<Pad> {
        self.scripted.into_iter().chain(self.controllers.iter().map(|controller| controller.pad)).collect()
    }
}

/// What the controllers are for the game.
pub fn mode() -> Mode {
    pads().mode
}

pub fn set_mode(mode: Mode) {
    pads().mode = mode;
}

/// The key that each button presses, in this game.
pub fn keys() -> Keys {
    pads().keys
}

pub fn set_keys(keys: Keys) {
    pads().keys = keys;
}

/// How fast the second stick takes the mouse, in this game.
pub fn mouse_speed() -> MouseSpeed {
    pads().mouse_speed
}

pub fn set_mouse_speed(speed: MouseSpeed) {
    pads().mouse_speed = speed;
}

/// The keys that the controllers press now, and how fast they take the mouse on each axis. Nothing when
/// they are not a keyboard.
pub fn pressed_keys() -> (Vec<&'static str>, [f32; 2]) {
    let mut pads = pads();
    let (mut pressed, mut mouse) = (Vec::new(), [0.0_f32; 2]);
    if pads.mode == Mode::Keyboard {
        pads.refresh();
        for pad in pads.all() {
            let new: Vec<_> =
                pads.keys.pressed(&pad, pads.mouse_speed).into_iter().filter(|key| !pressed.contains(key)).collect();
            pressed.extend(new);
            let more = pad.mouse(pads.mouse_speed);
            // The fastest of them.
            mouse =
                std::array::from_fn(|axis| if more[axis].abs() > mouse[axis].abs() { more[axis] } else { mouse[axis] });
        }
    }
    (pressed, mouse)
}

/// Which button of the controller is each one of the joystick, in this game.
pub fn buttons() -> Buttons {
    pads().buttons
}

pub fn set_buttons(buttons: Buttons) {
    pads().buttons = buttons;
}

/// The joystick with this number, from zero, as the game sees it. `None` when there is none.
pub fn joystick(number: u32, asks_cross: bool) -> Option<Joystick> {
    let mut pads = pads();
    if pads.mode != Mode::Joystick {
        return None;
    }
    pads.refresh();
    let all = pads.all();
    let pad = *all.get(number as usize)?;
    pads.is_held &= all.iter().any(Pad::has_button_down);
    let seen = if pads.choosing.is_some() || pads.is_held { Pad::default() } else { pad };
    Some(seen.joystick(&pads.buttons, asks_cross))
}

/// Does what the script of a capture asks.
pub fn press(control: Control, is_down: bool) {
    pads().scripted.get_or_insert_default().press(control, is_down);
}

/// The capture has a controller, still at rest, since its start.
pub fn connect_scripted() {
    pads().scripted.get_or_insert_default();
}

/// The next button that the user presses is a choice, and not for the game.
pub fn start_choosing() {
    let mut pads = pads();
    pads.refresh();
    pads.choosing = Some(pads.all());
}

/// The button that the user chose, if there is one already.
pub fn chosen() -> Option<Button> {
    let mut pads = pads();
    pads.choosing.as_ref()?;
    pads.refresh();
    let all = pads.all();
    let before = pads.choosing.replace(all.clone())?;
    // One that was connected only now may have a button down: that is a choice too.
    let rest = Pad::default();
    let button = all.iter().enumerate().find_map(|(at, pad)| pad.new_button(before.get(at).unwrap_or(&rest)))?;
    pads.choosing = None;
    pads.is_held = true;
    Some(button)
}

pub fn stop_choosing() {
    pads().choosing = None;
}
