//! The boxes with a message, of the game and of ours.

use std::sync::{Mutex, PoisonError};
use wintux_core::menu::Texts;
use wintux_core::question::{Part, Question};
use wintux_core::text::decode;

use super::dialogs;
use crate::api::error::TRUE;
use crate::api::{Export, advapi32, export};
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
