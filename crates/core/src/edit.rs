//! The box of Windows where a line of text is written (its class `edit`): what each character does to the text.

/// How a box is, besides its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edit {
    /// The most characters that it holds.
    pub limit: usize,
    /// Whether the whole text is selected, so that what is written next replaces it.
    pub is_all_selected: bool,
}

impl Default for Edit {
    /// The limit of Windows 95 for a box of one line.
    fn default() -> Self {
        Self { limit: 30_000, is_all_selected: false }
    }
}

const BACKSPACE: u8 = 8;

impl Edit {
    /// Writes a character, of Windows-1252, at the end of the text. Returns whether the text changed.
    pub fn write(&mut self, text: &mut Vec<u8>, character: u8) -> bool {
        if character != BACKSPACE && character < b' ' {
            return false;
        }
        let was_all_selected = std::mem::replace(&mut self.is_all_selected, false);
        if was_all_selected && !text.is_empty() {
            text.clear();
            if character == BACKSPACE {
                return true;
            }
        }
        if character == BACKSPACE {
            return text.pop().is_some();
        }
        if text.len() >= self.limit {
            return was_all_selected;
        }
        text.push(character);
        true
    }
}

/// Where, in a box, its text starts and its caret is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub x: i32,
    pub y: i32,
    pub caret: i32,
}

/// Places a text of `width` dots, and letters of `height`, in a box: one dot from its left side, or moved left
/// until its end and the caret after it are seen, and in the middle of its height.
#[must_use]
pub fn layout(width: i32, height: i32, [box_width, box_height]: [i32; 2]) -> Layout {
    const MARGIN: i32 = 1;
    let x = MARGIN.min(box_width - MARGIN - width - 1);
    Layout { x, y: ((box_height - height) / 2).max(0), caret: x + width }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_of_the_text_is_always_seen() {
        assert_eq!(layout(40, 16, [100, 18]), Layout { x: 1, y: 1, caret: 41 });
        assert_eq!(layout(120, 16, [100, 14]), Layout { x: -22, y: 0, caret: 98 });
    }

    #[test]
    fn characters_are_written_up_to_the_limit() {
        let mut edit = Edit { limit: 3, ..Edit::default() };
        let mut text = Vec::new();
        for character in *b"ab\x08cd\re" {
            edit.write(&mut text, character);
        }
        assert_eq!(text, b"acd");
        assert!(!edit.write(&mut text, 8 + 1));
        assert!(edit.write(&mut text, 8) && edit.write(&mut text, 8) && edit.write(&mut text, 8));
        assert!(!edit.write(&mut text, 8));
    }

    #[test]
    fn selected_text_is_replaced() {
        let mut edit = Edit { limit: 4, is_all_selected: true };
        let mut text = b"Name".to_vec();
        assert!(edit.write(&mut text, b'J') && text == b"J" && !edit.is_all_selected);
        edit.is_all_selected = true;
        assert!(edit.write(&mut text, 8) && text.is_empty());
    }
}
