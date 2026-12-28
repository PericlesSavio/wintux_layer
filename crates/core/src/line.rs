//! A line of text that the user edits in the window of `wintux`: its caret, what is selected and what each key does.

use std::ops::Range;

/// In Windows-1252, where each letter is one byte.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub text: Vec<u8>,
    /// Before which letter the next one is written.
    pub caret: usize,
    /// The other end of what is selected.
    anchor: usize,
}

/// Where the caret goes, or what is deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Back,
    Forward,
    WordBack,
    WordForward,
    Start,
    End,
}

impl Line {
    /// The most letters that can be written.
    const LIMIT: usize = 100;

    /// Starts after the last letter, with nothing selected: what is there can be kept.
    #[must_use]
    pub fn new(text: Vec<u8>) -> Self {
        let end = text.len();
        Self { text, caret: end, anchor: end }
    }

    #[must_use]
    pub fn selected(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    pub fn select_all(&mut self) {
        (self.anchor, self.caret) = (0, self.text.len());
    }

    /// Puts the caret in a place. What is between it and where it was is selected if `selects`.
    pub fn place(&mut self, caret: usize, selects: bool) {
        self.caret = caret.min(self.text.len());
        if !selects {
            self.anchor = self.caret;
        }
    }

    /// Moves the caret. Without `selects`, what was selected is only left, by the side of that way.
    pub fn go(&mut self, way: Way, selects: bool) {
        let selected = self.selected();
        let caret = match way {
            Way::Back if !selects && !selected.is_empty() => selected.start,
            Way::Forward if !selects && !selected.is_empty() => selected.end,
            way => self.target(way),
        };
        self.place(caret, selects);
    }

    fn target(&self, way: Way) -> usize {
        let is_space = |&index: &usize| self.text[index] == b' ';
        match way {
            Way::Back => self.caret.saturating_sub(1),
            Way::Forward => (self.caret + 1).min(self.text.len()),
            Way::Start => 0,
            Way::End => self.text.len(),
            Way::WordBack => {
                let end = (0..self.caret).rev().find(|index| !is_space(index)).unwrap_or(0);
                (0..end).rev().find(is_space).map_or(0, |space| space + 1)
            }
            Way::WordForward => {
                let end = (self.caret..self.text.len()).find(is_space).unwrap_or(self.text.len());
                (end..self.text.len()).find(|index| !is_space(index)).unwrap_or(self.text.len())
            }
        }
    }

    /// Deletes what is selected or, without that, up to where the caret would go.
    pub fn delete(&mut self, way: Way) {
        if self.selected().is_empty() {
            self.place(self.target(way), true);
        }
        let selected = self.selected();
        self.text.drain(selected.clone());
        self.place(selected.start, false);
    }

    /// Writes a letter at the caret, in place of what is selected.
    pub fn write(&mut self, letter: u8) {
        if letter < b' ' {
            return;
        }
        let selected = self.selected();
        if self.text.len() - selected.len() < Self::LIMIT {
            self.text.splice(selected.clone(), [letter]);
            self.place(selected.start + 1, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> Line {
        Line::new(text.into())
    }

    #[test]
    fn what_is_there_is_kept_and_changed_in_the_middle() {
        let mut name = line("Caesar I");
        name.write(b'I');
        assert_eq!(name.text, b"Caesar II");
        name.go(Way::Start, false);
        name.write(b'X');
        name.delete(Way::Forward);
        assert_eq!((name.text.as_slice(), name.caret), (&b"Xaesar II"[..], 1));
        name.delete(Way::Back);
        name.delete(Way::Back);
        assert_eq!((name.text.as_slice(), name.caret), (&b"aesar II"[..], 0));
    }

    #[test]
    fn selection_is_replaced_deleted_or_left() {
        let mut name = line("one two");
        name.go(Way::WordBack, true);
        assert_eq!(name.selected(), 4..7);
        let mut other = name.clone();
        other.write(b'2');
        assert_eq!((other.text.as_slice(), other.selected()), (&b"one 2"[..], 5..5));
        other.select_all();
        other.delete(Way::Back);
        assert!(other.text.is_empty());
        name.go(Way::Back, false);
        assert_eq!((name.caret, name.selected().is_empty()), (4, true));
    }

    #[test]
    fn words_are_gone_over_with_their_spaces() {
        let mut name = line("one  two");
        name.go(Way::WordBack, false);
        assert_eq!(name.caret, 5);
        name.go(Way::WordBack, false);
        assert_eq!(name.caret, 0);
        name.go(Way::WordForward, false);
        assert_eq!(name.caret, 5);
        name.delete(Way::WordForward);
        assert_eq!(name.text, b"one  ");
        name.delete(Way::WordBack);
        assert!(name.text.is_empty());
        name.delete(Way::WordBack);
    }

    #[test]
    fn full_line_takes_no_more_letters() {
        let mut name = Line::new(vec![b'a'; Line::LIMIT]);
        name.write(b'b');
        assert_eq!(name.text, [b'a'; Line::LIMIT]);
        name.place(usize::MAX, false);
        name.go(Way::Back, true);
        name.write(b'b');
        assert_eq!(name.text.last(), Some(&b'b'));
    }
}
