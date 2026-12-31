//! The boxes with a message, of the game and of ours.

use std::sync::{Mutex, PoisonError};
use wintux_core::dialog::{self, ClassName};
use wintux_core::menu::Texts;
use wintux_core::question::{Part, Question};
use wintux_core::text::decode;

use super::{boxes, dialogs, frames};
use crate::api::error::TRUE;
use crate::api::{Export, advapi32, export, gdi32};
use crate::guest::Address;
use crate::{fixes, state, thread, window};

pub fn exports() -> Vec<Export> {
    vec![
        export("MessageBeep", 4, message_beep as extern "stdcall" fn(_) -> _),
        export("MessageBoxA", 16, message_box as extern "stdcall" fn(_, _, _, _) -> _),
    ]
}

/// Every key as `GetKeyState` tells it: 0x80 when it is down, 1 when it is turned on.
/// The sounds of the system are not played.
extern "stdcall" fn message_beep(_sound: u32) -> i32 {
    TRUE
}

/// Tells the user something of ours, in the window, while the game waits.
pub fn tell_user(title: &str, message: &str) {
    state::get().report.add_message(&format!("{title}: {message}"));
    if window::is_shown() {
        let label = Texts::of(&window::language()).ok.to_owned();
        let question = Question::new(title, vec![Part::Text(message.to_owned())], vec![label]);
        // The thread of the sound may stop this one meanwhile. There is only one answer.
        thread::waiting(|| window::ask_question(question, false));
        window::close_question();
    }
}

/// Tells what a program is: in a box as the one of Windows, with its icon, when there can be one.
pub fn tell_about(owner: u32, title: &str, message: &str) {
    const TITLE_AND_FONT: u32 = 0x80C8_08C0;
    const SEEN: u32 = 0x5000_0000;
    const BITMAP: u32 = 0xE;
    const DEFAULT: u32 = 0x1_0001;
    const BUTTON: u16 = 0x80;
    const STATIC: u16 = 0x82;
    let Some(_over) = frames::over_game() else { return tell_user(title, message) };
    state::get().report.add_message(&format!("{title}: {message}"));
    let control = |class: u16, style: u32, id: u16, place: [i16; 4], text: &str| dialog::Control {
        style: SEEN | style,
        extended_style: 0,
        id: id.into(),
        place,
        class: ClassName::Number(class),
        text: ClassName::Text(text.to_owned()),
    };
    let texts = Texts::of(&window::language());
    // About how many letters are in a line of the text.
    const LINE: usize = 44;
    let lines: usize = message.lines().map(|line| line.chars().count() / LINE + 1).sum();
    let tall = i16::try_from(lines * 9).unwrap_or(i16::MAX).clamp(18, 120);
    let whole = dialog::Whole {
        style: TITLE_AND_FONT,
        extended_style: 0,
        place: [0, 0, 220, 56 + tall],
        class: ClassName::Text(String::new()),
        title: format!("{} {title}", texts.about),
        font: Some((8, 400, "MS Sans Serif".to_owned())),
        controls: vec![
            control(STATIC, BITMAP, 0, [9, 9, 21, 20], ""),
            control(STATIC, 0, 0, [40, 9, 173, 18], title),
            control(STATIC, 0, 0, [40, 29, 173, tall], message),
            control(BUTTON, DEFAULT, dialog::OK, [163, 36 + tall, 50, 14], texts.ok),
        ],
    };
    let picture = icon_on_gray().unwrap_or(0);
    boxes::tell(owner, &whole, picture);
    if picture != 0 {
        gdi32::delete(picture);
    }
}

/// The icon of the program over the color of a box, as a bitmap.
fn icon_on_gray() -> Option<u32> {
    const SIDE: u32 = 32;
    const GRAY: u32 = 0xC0;
    let icon = window::icon_of(&state::get().program.file)?;
    let dots = (0..SIDE * SIDE).flat_map(|dot| {
        let (x, y) = (dot % SIDE * icon.width / SIDE, dot / SIDE * icon.height / SIDE);
        let (color, cover) = icon.dots.get((y * icon.width + x) as usize).copied().unwrap_or_default();
        let cover = u32::from(cover);
        let mixed = [0, 8, 16].map(|shift| ((color >> shift & 0xFF) * cover + GRAY * (255 - cover)) / 255);
        let [blue, green, red] = mixed.map(|part| u8::try_from(part).unwrap_or(u8::MAX));
        [blue, green, red, 0]
    });
    let dots: Vec<u8> = dots.collect();
    let place = state::get().heaps().take(SIDE * SIDE * 4).ok()?;
    let bitmap = Address(place).write(&dots).map(|()| gdi32::create_bitmap(SIDE, SIDE, 1, 32, Address(place)));
    state::get().heaps().give_back(place);
    bitmap.ok().filter(|&bitmap| bitmap != 0)
}

/// The messages answered without a screen.
static ANSWERED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Shows the message with its buttons. Without a screen, the answer that lets the game go on, or end, without asking
/// again.
pub(super) extern "stdcall" fn message_box(_window: u32, message: Address, title: Address, kind: u32) -> i32 {
    const LIMIT: u32 = 4096;
    const OK: u16 = 1;
    const CANCEL: u16 = 2;
    const ABORT: u16 = 3;
    const RETRY: u16 = 4;
    const IGNORE: u16 = 5;
    const YES: u16 = 6;
    const NO: u16 = 7;
    let read = |from: Address| from.read_text(LIMIT).ok().flatten().map(|text| decode(&text)).unwrap_or_default();
    let (title, message) = (read(title), read(message));
    state::get().report.add_message(&format!("{title}: {message}"));
    let is_key_refused = advapi32::forget_refused_key(&message);
    if fixes::is_known_message(&message) {
        return OK.into();
    }
    // The game asks for its disc, and gets it in the drive at once: the first button tries again.
    if advapi32::fix_missing_disc() {
        return i32::from(match kind & 0x0F {
            2 | 5 => RETRY,
            3 | 4 => YES,
            _ => OK,
        });
    }
    let buttons: &[u16] = match kind & 0x0F {
        1 => &[OK, CANCEL],
        2 => &[ABORT, RETRY, IGNORE],
        3 => &[YES, NO, CANCEL],
        4 => &[YES, NO],
        5 => &[RETRY, CANCEL],
        _ => &[OK],
    };
    if !window::is_shown() {
        // The same message again means that the answer did not help: then the one that gives up, as with boxes.
        let mut answered = ANSWERED.lock().unwrap_or_else(PoisonError::into_inner);
        let again = answered.contains(&message);
        if !again {
            answered.push(message);
        }
        let answer = match kind & 0x0F {
            2 => ABORT,
            3 | 4 if again => NO,
            3 | 4 => YES,
            1 | 5 if again => CANCEL,
            5 => RETRY,
            _ => OK,
        };
        return i32::from(answer);
    }
    let texts = Texts::of(&window::language());
    let label = |id| match id {
        CANCEL => texts.cancel,
        ABORT => texts.abort,
        RETRY => texts.retry,
        IGNORE => texts.ignore,
        YES => texts.yes,
        NO => texts.no,
        _ => texts.ok,
    };
    // `MB_DEFBUTTON2` and `MB_DEFBUTTON3` choose another default one.
    let default = (kind >> 8 & 0xF) as usize;
    let mut buttons: Vec<(u16, String, bool)> =
        buttons.iter().enumerate().map(|(index, &id)| (id, label(id).to_owned(), index == default)).collect();
    buttons.sort_by_key(|(_, _, is_default)| !is_default);
    let answer = dialogs::ask_user(&title, &message, &buttons);
    if is_key_refused {
        advapi32::ask_another_key();
    }
    i32::from(answer)
}
