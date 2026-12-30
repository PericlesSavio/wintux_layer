//! Text with fonts and colors, in the Rich Text Format, as the `RICHEDIT` box of Windows shows it. What is not letters,
//! such as pictures and tables, is left out.

/// How letters are drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Style {
    pub font: Vec<u8>,
    /// The size of the letters, in halves of a point.
    pub size: i32,
    pub is_bold: bool,
    /// `0x00BBGGRR`. `None` is the usual color.
    pub color: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// The distances are in twentieths of a point.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Paragraph {
    pub align: Align,
    pub left: i32,
    pub right: i32,
    /// How much more the first line is moved than the others.
    pub first: i32,
    pub before: i32,
    pub after: i32,
    /// The letters, each part with one of the styles of the text.
    pub parts: Vec<(usize, Vec<u8>)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RichText {
    pub styles: Vec<Style>,
    pub paragraphs: Vec<Paragraph>,
}

/// Letters of one style in a place, from the corner of the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub x: i32,
    pub y: i32,
    pub style: usize,
    pub text: Vec<u8>,
}

const TAB: u8 = b'\t';
const NEW_LINE: u8 = b'\n';

/// What a `{` keeps, and its `}` gives back.
#[derive(Clone)]
struct Group {
    kind: Kind,
    font: i32,
    size: i32,
    is_bold: bool,
    color: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Fonts,
    Colors,
    /// What is not shown.
    Skipped,
}

const USUAL_SIZE: i32 = 24;

struct Reader {
    group: Group,
    outer: Vec<Group>,
    fonts: Vec<(i32, Vec<u8>)>,
    colors: Vec<Option<u32>>,
    color: Option<u32>,
    paragraph: Paragraph,
    text: RichText,
}

impl Reader {
    fn style(&mut self) -> usize {
        let name = self.fonts.iter().find(|(number, _)| *number == self.group.font);
        let style = Style {
            font: name.map(|(_, name)| name.clone()).unwrap_or_default(),
            size: self.group.size,
            is_bold: self.group.is_bold,
            color: self.colors.get(self.group.color).copied().flatten(),
        };
        self.text.styles.iter().position(|known| *known == style).unwrap_or_else(|| {
            self.text.styles.push(style);
            self.text.styles.len() - 1
        })
    }

    fn letter(&mut self, letter: u8) {
        match self.group.kind {
            Kind::Text => {
                let style = self.style();
                match self.paragraph.parts.last_mut() {
                    Some((last, text)) if *last == style => text.push(letter),
                    _ => self.paragraph.parts.push((style, vec![letter])),
                }
            }
            Kind::Fonts if letter == b';' => {}
            Kind::Fonts => {
                let number = self.group.font;
                match self.fonts.last_mut() {
                    Some((last, name)) if *last == number => name.push(letter),
                    _ => self.fonts.push((number, vec![letter])),
                }
            }
            Kind::Colors if letter == b';' => self.colors.push(self.color.take()),
            Kind::Colors | Kind::Skipped => {}
        }
    }

    fn end_paragraph(&mut self) {
        // An empty line is as tall as its letters would be.
        if self.paragraph.parts.is_empty() {
            let style = self.style();
            self.paragraph.parts.push((style, Vec::new()));
        }
        let parts = std::mem::take(&mut self.paragraph.parts);
        self.text.paragraphs.push(Paragraph { parts, ..self.paragraph.clone() });
    }

    fn word(&mut self, word: &[u8], number: Option<i32>) {
        let value = number.unwrap_or(0);
        let is_on = number != Some(0);
        match word {
            b"fonttbl" => self.group.kind = Kind::Fonts,
            b"colortbl" => self.group.kind = Kind::Colors,
            b"stylesheet" | b"info" | b"pict" | b"object" | b"header" | b"headerl" | b"headerr" | b"headerf"
            | b"footer" | b"footerl" | b"footerr" | b"footerf" | b"footnote" | b"private" => {
                self.group.kind = Kind::Skipped;
            }
            b"red" | b"green" | b"blue" => {
                let place = [&b"red"[..], b"green", b"blue"].iter().position(|name| *name == word).unwrap_or(0) * 8;
                let part = u32::try_from(value.clamp(0, 255)).unwrap_or(0) << place;
                self.color = Some(self.color.unwrap_or(0) & !(0xFF << place) | part);
            }
            b"f" => self.group.font = value,
            _ if self.group.kind != Kind::Text => {}
            b"par" | b"sect" | b"row" => self.end_paragraph(),
            b"line" => self.letter(NEW_LINE),
            b"tab" | b"cell" => self.letter(TAB),
            b"pard" => {
                let parts = std::mem::take(&mut self.paragraph.parts);
                self.paragraph = Paragraph { parts, ..Paragraph::default() };
            }
            b"plain" => {
                self.group.is_bold = false;
                self.group.size = USUAL_SIZE;
                self.group.color = 0;
            }
            b"b" => self.group.is_bold = is_on,
            b"fs" => self.group.size = number.unwrap_or(USUAL_SIZE).clamp(2, 400),
            b"cf" => self.group.color = usize::try_from(value).unwrap_or(0),
            b"ql" | b"qj" => self.paragraph.align = Align::Left,
            b"qc" => self.paragraph.align = Align::Center,
            b"qr" => self.paragraph.align = Align::Right,
            b"li" => self.paragraph.left = value,
            b"ri" => self.paragraph.right = value,
            b"fi" => self.paragraph.first = value,
            b"sb" => self.paragraph.before = value,
            b"sa" => self.paragraph.after = value,
            b"lquote" => self.letter(0x91),
            b"rquote" => self.letter(0x92),
            b"ldblquote" => self.letter(0x93),
            b"rdblquote" => self.letter(0x94),
            b"bullet" => self.letter(0x95),
            b"endash" => self.letter(0x96),
            b"emdash" => self.letter(0x97),
            _ => {}
        }
    }
}

/// Reads a text. One that is not in this format is shown as it is.
#[must_use]
pub fn read(data: &[u8]) -> RichText {
    let mut reader = Reader {
        group: Group { kind: Kind::Text, font: 0, size: USUAL_SIZE, is_bold: false, color: 0 },
        outer: Vec::new(),
        fonts: Vec::new(),
        colors: Vec::new(),
        color: None,
        paragraph: Paragraph::default(),
        text: RichText::default(),
    };
    if data.trim_ascii_start().starts_with(b"{\\rtf") {
        read_marked(&mut reader, data);
    } else {
        reader.group.size = 16;
        for line in data.split(|&byte| byte == b'\n') {
            line.iter().filter(|&&byte| byte != b'\r').for_each(|&byte| reader.letter(byte));
            reader.end_paragraph();
        }
    }
    if !reader.paragraph.parts.is_empty() {
        reader.end_paragraph();
    }
    reader.text
}

fn read_marked(reader: &mut Reader, data: &[u8]) {
    const DEEPEST: usize = 1000;
    let mut at = 0;
    while let Some(&byte) = data.get(at) {
        at += 1;
        match byte {
            b'{' if reader.outer.len() < DEEPEST => reader.outer.push(reader.group.clone()),
            b'}' => match reader.outer.pop() {
                Some(outer) => reader.group = outer,
                None => return,
            },
            b'{' | b'\r' | b'\n' | 0 => {}
            b'\\' => at = read_mark(reader, data, at),
            letter => reader.letter(letter),
        }
        // The end of the first group is the end of the text.
        if reader.outer.is_empty() {
            return;
        }
    }
}

/// Reads what follows a `\`, and tells where it ends.
fn read_mark(reader: &mut Reader, data: &[u8], at: usize) -> usize {
    let rest = data.get(at..).unwrap_or_default();
    let Some(&first) = rest.first() else { return at };
    if !first.is_ascii_alphabetic() {
        match first {
            b'\'' => {
                let digits = rest.get(1..3).and_then(|digits| std::str::from_utf8(digits).ok());
                let Some(letter) = digits.and_then(|digits| u8::from_str_radix(digits, 16).ok()) else { return at + 1 };
                reader.letter(letter);
                return at + 3;
            }
            b'*' => reader.group.kind = Kind::Skipped,
            b'~' => reader.letter(0xA0),
            b'_' => reader.letter(b'-'),
            b'\r' | b'\n' if reader.group.kind == Kind::Text => reader.end_paragraph(),
            b'\\' | b'{' | b'}' => reader.letter(first),
            _ => {}
        }
        return at + 1;
    }
    let length = rest.iter().take_while(|byte| byte.is_ascii_alphabetic()).count();
    let (word, rest) = rest.split_at(length);
    let sign = usize::from(rest.first() == Some(&b'-'));
    let digits = rest[sign..].iter().take_while(|byte| byte.is_ascii_digit()).count();
    let number = if digits == 0 { None } else { std::str::from_utf8(&rest[..sign + digits]).ok() };
    let used = if digits == 0 { 0 } else { sign + digits };
    let number = number.map(|number| number.parse().unwrap_or(0));
    let space = usize::from(rest.get(used) == Some(&b' '));
    let end = at + length + used + space;
    if word == b"bin" {
        return end.saturating_add(usize::try_from(number.unwrap_or(0)).unwrap_or(0));
    }
    reader.word(word, number);
    end
}

/// Breaks the text in lines of this width, in pixels, and tells how tall all of it is. `measure` gives the width and
/// the height of letters of a style.
pub fn place(
    text: &RichText,
    width: i32,
    dots_per_inch: i32,
    mut measure: impl FnMut(usize, &[u8]) -> [i32; 2],
) -> (Vec<Piece>, i32) {
    const TWIPS: i32 = 1440;
    const TAB_WIDTH: i32 = 720;
    let pixels = |twips: i32| twips.saturating_mul(dots_per_inch) / TWIPS;
    let mut pieces = Vec::new();
    let mut y = 0;
    for paragraph in &text.paragraphs {
        y += pixels(paragraph.before);
        let (left, right) = (pixels(paragraph.left).max(0), width - pixels(paragraph.right).max(0));
        let tab = pixels(TAB_WIDTH).max(1);
        let mut line = Line::default();
        line.start(left + pixels(paragraph.first));
        for word in words(paragraph) {
            let sizes: Vec<[i32; 2]> = word.iter().map(|(style, letters)| measure(*style, letters)).collect();
            // The space at the end of a word may be out of the line.
            let seen = word.iter().zip(&sizes).enumerate().map(|(part, ((style, letters), size))| {
                let is_last = part + 1 == word.len();
                if is_last { measure(*style, letters.trim_ascii_end())[0] } else { size[0] }
            });
            let seen: i32 = seen.sum();
            if line.x + seen > right && !line.pieces.is_empty() {
                y = line.end(&mut pieces, y, paragraph.align, right);
                line.start(left);
            }
            for ((style, letters), [wide, tall]) in word.into_iter().zip(sizes) {
                line.height = line.height.max(tall);
                match letters.as_slice() {
                    [TAB] => line.x = (line.x / tab + 1) * tab,
                    [NEW_LINE] => {
                        y = line.end(&mut pieces, y, paragraph.align, right);
                        line.start(left);
                    }
                    _ => {
                        line.pieces.push((tall, Piece { x: line.x, y: 0, style, text: letters }));
                        line.x += wide;
                    }
                }
            }
        }
        y = line.end(&mut pieces, y, paragraph.align, right) + pixels(paragraph.after);
    }
    (pieces, y)
}

#[derive(Default)]
struct Line {
    x: i32,
    height: i32,
    pieces: Vec<(i32, Piece)>,
}

impl Line {
    fn start(&mut self, x: i32) {
        *self = Self { x: x.max(0), ..Self::default() };
    }

    /// The letters stand on the same floor. Tells where the next line starts.
    fn end(&mut self, pieces: &mut Vec<Piece>, y: i32, align: Align, right: i32) -> i32 {
        let free = (right - self.x).max(0);
        let moved = match align {
            Align::Left => 0,
            Align::Center => free / 2,
            Align::Right => free,
        };
        let placed = self.pieces.drain(..).filter(|(_, piece)| !piece.text.is_empty());
        pieces.extend(placed.map(|(tall, piece)| Piece { x: piece.x + moved, y: y + self.height - tall, ..piece }));
        y + self.height
    }
}

/// The parts of a paragraph that stay together in a line, each with its spaces at the end. Tabs and ends of lines are
/// alone.
fn words(paragraph: &Paragraph) -> Vec<Vec<(usize, Vec<u8>)>> {
    let mut words: Vec<Vec<(usize, Vec<u8>)>> = vec![Vec::new()];
    for (style, letters) in &paragraph.parts {
        let mut old = None;
        if letters.is_empty() {
            words.push(vec![(*style, Vec::new())]);
        }
        for &letter in letters {
            let is_mark = |letter| matches!(letter, Some(TAB | NEW_LINE));
            let last = old.or_else(|| words.last()?.last()?.1.last().copied());
            if is_mark(Some(letter)) || is_mark(last) || last == Some(b' ') && letter != b' ' {
                words.push(Vec::new());
            }
            old = Some(letter);
            let Some(word) = words.last_mut() else { continue };
            match word.last_mut() {
                Some((known, text)) if known == style => text.push(letter),
                _ => word.push((*style, vec![letter])),
            }
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &[u8] = br"{\rtf1\ansi\deff0{\fonttbl{\f0\froman Times New Roman;}{\f5\fswiss Arial;}}
{\colortbl;\red0\green255\blue0;}
{\stylesheet{\s15 Body Text;}}{\info{\author Someone}}\pard\plain \qc\f0\fs20
{\b\f5\cf1 {\*\bkmkstart a}One{\*\bkmkend a}
\par }\pard\li1440 {\cf1 it\rquote s \{here\}\tab end\'2e}\par}ignored";

    #[test]
    fn reads_the_letters_and_how_they_are() {
        let text = read(TEXT);
        assert_eq!(text.paragraphs.len(), 2);
        let title = &text.paragraphs[0];
        assert_eq!((title.align, title.parts.len()), (Align::Center, 1));
        let (style, letters) = &title.parts[0];
        assert_eq!(letters, b"One");
        let wanted = Style { font: b"Arial".to_vec(), size: 20, is_bold: true, color: Some(0xFF00) };
        assert_eq!(text.styles[*style], wanted);
        let next = &text.paragraphs[1];
        assert_eq!((next.align, next.left), (Align::Left, 1440));
        assert_eq!(next.parts[0].1, b"it\x92s {here}\tend.");
        assert_eq!(text.styles[next.parts[0].0].font, b"Times New Roman");
    }

    #[test]
    fn reads_a_text_without_marks() {
        let text = read(b"one\r\n\r\ntwo");
        let lines: Vec<&[u8]> = text.paragraphs.iter().map(|paragraph| paragraph.parts[0].1.as_slice()).collect();
        assert_eq!(lines, [&b"one"[..], b"", b"two"]);
    }

    #[test]
    fn does_not_fail_with_broken_texts() {
        for end in 0..TEXT.len() {
            let _ = read(&TEXT[..end]);
        }
        for text in
            [&b"{\\rtf1 }}}}"[..], b"{\\rtf1\\", b"{\\rtf1\\bin9999999999 a}", b"{\\rtf1\\'zz}", b"{\\rtf1\\fs-}"]
        {
            let _ = place(&read(text), 10, 96, |_, letters| [i32::try_from(letters.len()).unwrap_or(0), 1]);
        }
    }

    /// Each letter with 10 x 10 pixels.
    fn placed(text: &[u8], width: i32) -> (Vec<(i32, i32, String)>, i32) {
        let measure = |_, letters: &[u8]| [i32::try_from(letters.len()).unwrap_or(0) * 10, 10];
        let (pieces, height) = place(&read(text), width, 96, measure);
        let told = |piece: Piece| (piece.x, piece.y, String::from_utf8_lossy(&piece.text).into_owned());
        (pieces.into_iter().map(told).collect(), height)
    }

    #[test]
    fn breaks_lines_between_words() {
        let (pieces, height) = placed(b"{\\rtf1 aaa bbb cc\\par\\par d}", 70);
        let wanted = [(0, 0, "aaa "), (40, 0, "bbb "), (0, 10, "cc"), (0, 30, "d")];
        assert_eq!(pieces, wanted.map(|(x, y, text)| (x, y, text.to_owned())));
        assert_eq!(height, 40);
    }

    #[test]
    fn keeps_a_word_of_two_styles_together() {
        let (pieces, _) = placed(b"{\\rtf1 aa {\\b bb}cc}", 60);
        let wanted = [(0, 0, "aa "), (0, 10, "bb"), (20, 10, "cc")];
        assert_eq!(pieces, wanted.map(|(x, y, text)| (x, y, text.to_owned())));
    }

    #[test]
    fn places_the_middle_the_right_and_the_tabs() {
        assert_eq!(placed(b"{\\rtf1\\qc ab}", 100).0, [(40, 0, "ab".to_owned())]);
        assert_eq!(placed(b"{\\rtf1\\qr ab}", 100).0, [(80, 0, "ab".to_owned())]);
        // Half an inch.
        assert_eq!(placed(b"{\\rtf1 a\\tab b}", 200).0, [(0, 0, "a".to_owned()), (48, 0, "b".to_owned())]);
    }
}
