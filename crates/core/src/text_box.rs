//! How `DrawText` of Windows places a text in a rectangle.

/// Where each line goes, and the height of all of them.
#[derive(Debug, PartialEq, Eq)]
pub struct Placed {
    pub lines: Vec<(i32, i32, Vec<u8>)>,
    /// The letters with a line under them: in which of the lines, and which of its letters.
    pub marks: Vec<(usize, usize)>,
    /// The rectangle that the text takes, which `DT_CALCRECT` gives back.
    pub taken: [i32; 4],
    /// How much of the text is in these lines, with the ends of the lines and the marks: a game shows the rest later.
    pub used: usize,
}

const CENTER: u32 = 0x1;
const RIGHT: u32 = 0x2;
const VERTICAL_CENTER: u32 = 0x4;
const BOTTOM: u32 = 0x8;
const WORD_BREAK: u32 = 0x10;
const SINGLE_LINE: u32 = 0x20;
const NO_CLIP: u32 = 0x100;
const CALCULATE: u32 = 0x400;
const NO_PREFIX: u32 = 0x800;
const HIDE_PREFIX: u32 = 0x10_0000;
/// As a box where one writes: no line is shown in part, and a word that does not fit alone is broken.
const EDIT_CONTROL: u32 = 0x2000;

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
    let has = |flag: u32| flags & flag != 0;
    let (letters, ends) = if has(NO_PREFIX) { (text.to_vec(), Vec::new()) } else { without_marks(text) };
    let mut starts = vec![0];
    let mut lines: Vec<Vec<u8>> = Vec::new();
    let mut used = text.len();
    if has(SINGLE_LINE) {
        lines.push(letters.iter().map(|&byte| if matches!(byte, b'\r' | b'\n') { b' ' } else { byte }).collect());
    } else {
        let is_whole = has(NO_CLIP | CALCULATE);
        // What must still fit under a line for another one to come.
        let next = if has(EDIT_CONTROL) { height.saturating_mul(2).saturating_sub(1) } else { height };
        let (mut at, mut y) = (0, top);
        loop {
            let (line, size) = next_line(&letters[at..], has(WORD_BREAK), has(EDIT_CONTROL), |part| {
                width(part) <= right.saturating_sub(left)
            });
            lines.push(line.to_vec());
            at += size;
            if at >= letters.len() {
                break;
            }
            if !is_whole && y.saturating_add(next) > bottom {
                used = if has(NO_PREFIX) { at } else { ends[at - 1] };
                break;
            }
            y = y.saturating_add(height);
            starts.push(at);
        }
    }
    let mut marks = Vec::new();
    if !has(NO_PREFIX | HIDE_PREFIX) {
        for (row, (&start, line)) in starts.iter().zip(&lines).enumerate() {
            // A marked letter ends two bytes after the one before it, and is not a `&` itself.
            let is_marked = |place: usize| {
                let before = if place == 0 { 0 } else { ends[place - 1] };
                ends[place] - before == 2 && letters[place] != b'&'
            };
            marks.extend((0..line.len()).filter(|&column| is_marked(start + column)).map(|column| (row, column)));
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
    Placed { lines: lines.collect(), marks, taken, used }
}

/// The text without its marks, and where each of its letters ends in the one with them.
fn without_marks(text: &[u8]) -> (Vec<u8>, Vec<usize>) {
    let mut bytes = (1..).zip(text);
    let mut letters = (Vec::with_capacity(text.len()), Vec::with_capacity(text.len()));
    while let Some((end, &byte)) = bytes.next() {
        let letter = if byte == b'&' { bytes.next() } else { Some((end, &text[end - 1])) };
        letters.extend(letter.map(|(end, &byte)| (byte, end)));
    }
    letters
}

/// The first line of a text, and how much of the text it takes, with what ends it.
fn next_line(text: &[u8], breaks_words: bool, breaks_letters: bool, fits: impl Fn(&[u8]) -> bool) -> (&[u8], usize) {
    let end = text.iter().position(|&byte| byte == b'\n');
    let line = &text[..end.unwrap_or(text.len())];
    let line = if end.is_some() { line.strip_suffix(b"\r").unwrap_or(line) } else { line };
    let whole = (line, end.map_or(text.len(), |end| end + 1));
    if !breaks_words || line.is_empty() || fits(line) {
        return whole;
    }
    let mut spaces = (1..line.len()).filter(|&at| line[at] == b' ');
    let first = spaces.next();
    let last = first
        .filter(|&first| fits(&line[..first]))
        .map(|first| spaces.take_while(|&space| fits(&line[..space])).last().unwrap_or(first));
    // The space where the line is broken is not shown. A word that does not fit alone stays whole, or loses letters.
    match last.or(first.filter(|_| !breaks_letters)) {
        Some(space) => (&line[..space], space + 1),
        None if breaks_letters => {
            let size = (2..line.len()).take_while(|&size| fits(&line[..size])).last().unwrap_or(1);
            (&line[..size], size)
        }
        None => whole,
    }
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
    fn marked_letters_are_told() {
        let marks = |text: &[u8], flags| place(text, flags, [0, 0, 60, 90], same, 16).marks;
        assert_eq!(marks(b"E&xit", SINGLE_LINE), [(0, 1)]);
        assert_eq!(marks(b"&one two &three", WORD_BREAK), [(0, 0), (1, 0)]);
        assert!(marks(b"a&&b", SINGLE_LINE).is_empty());
        assert!(marks(b"E&xit", SINGLE_LINE | NO_PREFIX).is_empty());
        assert!(marks(b"E&xit", SINGLE_LINE | HIDE_PREFIX).is_empty());
        assert!(marks(b"end&", SINGLE_LINE).is_empty());
    }

    #[test]
    fn words_are_broken_to_fit() {
        let placed = place(b"one two three\r\nfour", WORD_BREAK, [10, 5, 70, 100], same, 16);
        let expected = [(10, 5, b"one two".to_vec()), (10, 21, b"three".to_vec()), (10, 37, b"four".to_vec())];
        assert_eq!(placed.lines, expected);
        assert_eq!(placed.taken, [10, 5, 66, 53]);
        assert_eq!(place(b"averyverylongword x", WORD_BREAK, [0, 0, 40, 90], same, 16).lines.len(), 2);
    }

    #[test]
    fn what_does_not_fit_is_told_to_be_shown_later() {
        // The answers of Wine 11.23, by how many halves of a line fit.
        let used = |text: &[u8], letters: i32, halves: i32, flags: u32| {
            place(text, flags | WORD_BREAK, [10, 20, 10 + 8 * letters, 20 + 8 * halves], same, 16).used
        };
        let text = b"one two three four";
        let edit = EDIT_CONTROL | NO_PREFIX;
        assert_eq!([1, 2, 3, 4, 5, 6, 20].map(|halves| used(text, 7, halves, edit)), [8, 8, 8, 14, 14, 18, 18]);
        assert_eq!([1, 2, 3, 4, 5, 6, 20].map(|halves| used(text, 7, halves, NO_PREFIX)), [8, 14, 14, 18, 18, 18, 18]);
        assert_eq!([2, 4, 6].map(|halves| used(b"abcdefghij kl", 5, halves, edit)), [5, 11, 13]);
        assert_eq!(used(b"one two\r\nthree", 7, 2, edit), 9);
        assert_eq!(used(b"one\n\nthree", 7, 4, edit), 5);
        assert_eq!(used(b"one two\r\n", 7, 2, edit), 9);
        assert_eq!(used(text, 7, 2, edit | CALCULATE), 18);
        assert_eq!(used(b"&one t&&o three", 7, 2, EDIT_CONTROL), 10);
    }

    #[test]
    fn spaces_stay_and_the_last_end_of_a_line_adds_none() {
        let lines = |text: &[u8]| {
            let placed = place(text, WORD_BREAK | NO_PREFIX | CALCULATE, [0, 0, 56, 0], same, 16);
            placed.lines.into_iter().map(|(_, _, line)| String::from_utf8(line).unwrap()).collect::<Vec<_>>()
        };
        assert_eq!(lines(b"a  b"), ["a  b"]);
        assert_eq!(lines(b"one two  three"), ["one two", " three"]);
        assert_eq!(lines(b"one two\r\n"), ["one two"]);
        assert_eq!(lines(b"one\n\ntwo"), ["one", "", "two"]);
        assert_eq!(lines(b""), [""]);
    }

    #[test]
    fn random_texts_never_panic_nor_lose_letters() {
        crate::random::for_each_seed(20_000, |random| {
            let pieces = *b"a &\r\nb";
            let text: Vec<u8> = (0..random.below(20)).map(|_| pieces[random.below(6) as usize]).collect();
            let flags = random.below(0x4000);
            let side = |value: u32| i32::try_from(value).expect("small") - 20;
            let rect = [0; 4].map(|_: i32| side(random.below(120)));
            assert!(place(&text, flags, rect, same, 16).used <= text.len());
        });
    }
}
