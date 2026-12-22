//! How `DrawText` of Windows places a text in a rectangle.

/// Where each line goes, and the height of all of them.
#[derive(Debug, PartialEq, Eq)]
pub struct Placed {
    pub lines: Vec<(i32, i32, Vec<u8>)>,
    /// The rectangle that the text takes, which `DT_CALCRECT` gives back.
    pub taken: [i32; 4],
}

const CENTER: u32 = 0x1;
const RIGHT: u32 = 0x2;
const VERTICAL_CENTER: u32 = 0x4;
const BOTTOM: u32 = 0x8;
const WORD_BREAK: u32 = 0x10;
const SINGLE_LINE: u32 = 0x20;
const NO_PREFIX: u32 = 0x800;

/// Places a text in `[left, top, right, bottom]` with the flags of `DrawText`. A `&` marks the next letter, and is
/// left out, unless `DT_NOPREFIX`; two of them are one. `width` measures a line.
#[must_use]
pub fn place(
    text: &[u8],
    flags: u32,
    [left, top, right, bottom]: [i32; 4],
    width: impl Fn(&[u8]) -> i32,
    height: i32,
) -> Placed {
    let text = if flags & NO_PREFIX == 0 { without_marks(text) } else { text.to_vec() };
    let mut lines: Vec<Vec<u8>> = Vec::new();
    if flags & SINGLE_LINE != 0 {
        lines.push(text.iter().map(|&byte| if byte == b'\r' || byte == b'\n' { b' ' } else { byte }).collect());
    } else {
        for line in text.split(|&byte| byte == b'\n') {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if flags & WORD_BREAK == 0 {
                lines.push(line.to_vec());
            } else {
                lines.extend(broken(line, |part| width(part) <= right - left));
            }
        }
    }
    let total = height.saturating_mul(i32::try_from(lines.len()).unwrap_or(i32::MAX));
    let first = match flags & (VERTICAL_CENTER | BOTTOM) {
        _ if flags & SINGLE_LINE == 0 => top,
        VERTICAL_CENTER => top + (bottom - top - height) / 2,
        BOTTOM => bottom - height,
        _ => top,
    };
    let widest = lines.iter().map(|line| width(line)).max().unwrap_or(0);
    let x_of = |line_width: i32| match flags & (CENTER | RIGHT) {
        CENTER => left + (right - left - line_width) / 2,
        RIGHT => right - line_width,
        _ => left,
    };
    let taken_left = if flags & (CENTER | RIGHT) == 0 { left } else { x_of(widest) };
    let taken = [taken_left, first, taken_left + widest, first + total];
    let lines = lines
        .into_iter()
        .zip((0..).map(|row: i32| first + row * height))
        .map(|(line, y)| (x_of(width(&line)), y, line));
    Placed { lines: lines.collect(), taken }
}

fn without_marks(text: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(text.len());
    let mut bytes = text.iter();
    while let Some(&byte) = bytes.next() {
        match byte {
            b'&' => result.extend(bytes.next()),
            _ => result.push(byte),
        }
    }
    result
}

/// Breaks a line between words, so that each part fits. A word that does not fit alone stays whole.
fn broken(line: &[u8], fits: impl Fn(&[u8]) -> bool) -> Vec<Vec<u8>> {
    let mut parts: Vec<Vec<u8>> = Vec::new();
    let mut current: Vec<u8> = Vec::new();
    for word in line.split(|&byte| byte == b' ').filter(|word| !word.is_empty()) {
        let joined = if current.is_empty() { word.to_vec() } else { [current.as_slice(), b" ", word].concat() };
        if fits(&joined) || current.is_empty() {
            current = joined;
        } else {
            parts.push(std::mem::replace(&mut current, word.to_vec()));
        }
    }
    parts.push(current);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Letters of 8 dots.
    fn same(line: &[u8]) -> i32 {
        8 * i32::try_from(line.len()).expect("short")
    }

    #[test]
    fn one_line_is_aligned_in_the_rectangle() {
        let placed = place(b"&Ok", CENTER | VERTICAL_CENTER | SINGLE_LINE, [0, 0, 100, 40], same, 16);
        assert_eq!(placed.lines, [(42, 12, b"Ok".to_vec())]);
        assert_eq!(placed.taken, [42, 12, 58, 28]);
        let placed = place(b"a&&b", RIGHT | BOTTOM | SINGLE_LINE | NO_PREFIX, [0, 0, 100, 40], same, 16);
        assert_eq!(placed.lines, [(68, 24, b"a&&b".to_vec())]);
        assert_eq!(place(b"a&&b", SINGLE_LINE, [0, 0, 100, 40], same, 16).lines[0].2, b"a&b");
    }

    #[test]
    fn words_are_broken_to_fit() {
        let placed = place(b"one two three\r\nfour", WORD_BREAK, [10, 5, 70, 100], same, 16);
        let expected = [(10, 5, b"one two".to_vec()), (10, 21, b"three".to_vec()), (10, 37, b"four".to_vec())];
        assert_eq!(placed.lines, expected);
        assert_eq!(placed.taken, [10, 5, 66, 53]);
        assert_eq!(place(b"averyverylongword x", WORD_BREAK, [0, 0, 40, 9], same, 16).lines.len(), 2);
    }
}
