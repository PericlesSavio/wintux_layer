//! Shows a box of the game that has lists in the window, instead of the picture of the game, which waits for the answer.

use std::io;
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::input::{self, Button};
use wintux_core::menu::Place;
use wintux_core::pixels::Picture;
use wintux_core::question::{Answer, Question};

use super::{Event, Window};

struct Asked {
    question: Question,
    /// Taken by the first answer. The box stays in sight until the game shows it again or closes it.
    to: Option<Sender<Answer>>,
    must_draw: bool,
}

static ASKED: Mutex<Option<Asked>> = Mutex::new(None);

fn asked() -> MutexGuard<'static, Option<Asked>> {
    ASKED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Shows a box and waits for what the user does in it. `is_again` is whether it is the one of before, with something
/// changed. Without an answer, the box was closed by something else.
pub fn ask_question(mut question: Question, is_again: bool) -> Option<Answer> {
    super::open();
    let (to, answer) = mpsc::channel();
    {
        let mut asked = asked();
        if let (true, Some(before)) = (is_again, &*asked) {
            question.go_on_from(&before.question);
        } else {
            question.show_chosen(super::FIRST_SIZE);
        }
        *asked = Some(Asked { question, to: Some(to), must_draw: true });
    }
    answer.recv().ok()
}

/// Takes the box out of the window. Who waits for its answer has none.
pub fn close_question() {
    *asked() = None;
}

impl Window {
    /// Shows the box, if there is one. Returns whether there is.
    pub(super) fn show_question(&mut self, shown: &mut Option<Picture>) -> io::Result<bool> {
        let (width, height) = self.area();
        let place = Place { x: 0, y: self.top, width, height };
        let picture = {
            let mut asked = asked();
            let Some(asked) = asked.as_mut() else {
                drop(asked);
                // The game may take long to show something in its place.
                if std::mem::take(&mut self.has_question) {
                    let black = Picture { width, height, colors: vec![0; (width * height) as usize] };
                    self.screen.show(&black, place)?;
                    self.must_repeat = true;
                }
                return Ok(false);
            };
            let is_new = !std::mem::replace(&mut self.has_question, true);
            if !std::mem::take(&mut asked.must_draw) && !is_new && !self.must_repeat {
                return Ok(true);
            }
            asked.question.draw((width, height))
        };
        self.screen.show_cursor(true)?;
        self.must_repeat = !self.screen.show(&picture, place)?;
        *shown = None;
        Ok(true)
    }

    /// While there is a box, its keys and the clicks below the menu are for it. Returns whether this was one.
    pub(super) fn answer_question(&mut self, event: Event) -> bool {
        let (area, top) = (self.area(), self.top.cast_signed());
        if self.is_menu_open() {
            return false;
        }
        let mut asked = asked();
        let Some(asked) = asked.as_mut() else { return false };
        let answer = match event {
            Event::Key { position, written, is_down, modifiers, has_num_lock, has_shift, .. } => {
                // The shortcuts still work.
                if modifiers.control || modifiers.alt {
                    return false;
                }
                let Some(key) = input::key_at(position, written, has_num_lock) else { return false };
                if !is_down {
                    return false;
                }
                let (is_used, answer) = asked.question.key(area, key.code, has_shift);
                if !is_used {
                    return false;
                }
                answer
            }
            Event::Button { button: Button::Left, is_down: true, x, y } if y >= top => {
                asked.question.press(area, x, y - top)
            }
            Event::Button { y, .. } if y >= top => None,
            Event::Wheel(dots) => {
                asked.question.scroll(area, dots);
                None
            }
            _ => return false,
        };
        asked.must_draw = true;
        // The game may not be waiting any more.
        if let Some(to) = answer.and_then(|answer| asked.to.take().map(|to| (to, answer))) {
            _ = to.0.send(to.1);
        }
        true
    }
}
