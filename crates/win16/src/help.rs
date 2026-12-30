//! Help files of Windows (`.HLP`), of Windows 3.0 and 3.1: their topics, links, keywords and pictures.
//!
//! What the formats have in common was learned from Mullion (<https://github.com/MullionOS/mullion>), whose reader of the
//! 3.1 files this one is adapted from; its license is in `help-LICENSE.txt`. The 3.0 files, those of the games
//! of Microsoft and of Civilization, and the pictures were worked out from the files of the games.

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Text(Vec<u8>),
    /// Index in `Help::fonts`.
    Font(usize),
    /// A new line in the same paragraph.
    Break,
    /// The end of a paragraph; another with the same `Shape` may follow.
    Paragraph,
    Tab,
    Link(Link),
    LinkEnd,
    /// Contents of a picture file, and which side of the text it goes to.
    Picture(Vec<u8>, Side),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Inline,
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub target: Target,
    /// Opens over the topic, instead of in its place.
    pub popup: bool,
    /// Does not show that it is a link.
    pub plain: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Number of the topic (3.0) or hash of its name (3.1), and the file where it is, if another.
    Topic(u32, String),
    Macro(String),
}

/// How a paragraph is placed; measures in half points.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shape {
    pub above: i32,
    pub below: i32,
    /// Height of the lines: at least this or, if negative, exactly this.
    pub line: i32,
    pub left: i32,
    pub right: i32,
    pub first: i32,
    pub tabs: Vec<i32>,
    pub align: Align,
    /// Lines only break where the text says.
    pub no_wrap: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Right,
    Center,
}

#[derive(Debug, Clone, Default)]
pub struct Paragraph {
    pub shape: Shape,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Font {
    pub points: u8,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// Characters of the Symbol font, whose bullet is the only one help files use.
    pub symbol: bool,
    /// `None` is the color of the text of windows.
    pub color: Option<u32>,
}

struct Record {
    /// Where it is in `Help::stream`.
    at: usize,
    /// The number other places of the file give it.
    offset: u32,
    kind: u8,
}

pub struct Help {
    data: Vec<u8>,
    files: BTreeMap<String, (usize, usize)>,
    /// Made by the compiler of Windows 3.0.
    old: bool,
    pub title: String,
    /// The buttons to the topics before and after are wanted.
    pub browse: bool,
    contents: u32,
    pub fonts: Vec<Font>,
    phrases: Vec<Vec<u8>>,
    stream: Vec<u8>,
    records: Vec<Record>,
    /// Records that start topics.
    topics: Vec<usize>,
}

const TOPIC: u8 = 2;
const HEADER: usize = 21;
/// Each block of the topics starts with links to its records.
const BLOCK_HEADER: usize = 12;

/// Bytes read in order; past the end they are zero.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> &'a [u8] {
        let (head, tail) = self.0.split_at(n.min(self.0.len()));
        self.0 = tail;
        head
    }
    fn number(&mut self, n: usize) -> u32 {
        self.bytes(n).iter().rev().fold(0, |v, &b| v << 8 | b as u32)
    }
    fn u8(&mut self) -> u8 {
        self.number(1) as u8
    }
    fn u16(&mut self) -> u32 {
        self.number(2)
    }
    fn u32(&mut self) -> u32 {
        self.number(4)
    }
    fn i16(&mut self) -> i32 {
        self.u16() as i16 as i32
    }
    fn string(&mut self) -> &'a [u8] {
        let n = self.0.iter().position(|&b| b == 0).unwrap_or(self.0.len());
        let s = self.bytes(n);
        self.bytes(1);
        s
    }
    fn is_odd(&self) -> bool {
        self.0.first().is_some_and(|b| b & 1 != 0)
    }
    /// Compressed numbers: the lowest bit tells whether they take the short or the long form.
    fn short(&mut self) -> i32 {
        if self.is_odd() { (self.u16() >> 1) as i32 - 0x4000 } else { (self.u8() >> 1) as i32 - 0x40 }
    }
    fn unsigned_short(&mut self) -> u32 {
        if self.is_odd() { self.u16() >> 1 } else { self.u8() as u32 >> 1 }
    }
    fn long(&mut self) -> i32 {
        if self.is_odd() { (self.u32() >> 1) as i32 - 0x4000_0000 } else { (self.u16() >> 1) as i32 - 0x4000 }
    }
    fn unsigned_long(&mut self) -> u32 {
        if self.is_odd() { self.u32() >> 1 } else { self.u16() >> 1 }
    }
}

fn u32_at(d: &[u8], at: usize) -> u32 {
    Reader(d.get(at..).unwrap_or_default()).u32()
}

/// Bytes of a table that is a tree of pages: the entries of its leaves, one leaf after another.
fn leaves(tree: &[u8]) -> Vec<(usize, &[u8])> {
    let mut header = Reader(tree);
    header.bytes(4);
    let size = header.u16() as usize;
    header.bytes(20);
    let (root, _, _, levels) = (header.u16(), header.u16(), header.u16(), header.u16());
    let page = |n: u32| tree.get(38 + n as usize * size..).map(|p| &p[..size.min(p.len())]);
    let mut n = root;
    for _ in 1..levels {
        let Some(p) = page(n) else { return Vec::new() };
        n = Reader(p.get(4..).unwrap_or_default()).u16();
    }
    let mut out = Vec::new();
    while let Some(p) = page(n).filter(|p| p.len() > 8 && out.len() < tree.len() / 8) {
        let mut r = Reader(p);
        r.u16();
        let entries = r.u16() as usize;
        r.u16();
        n = r.u16();
        out.push((entries, r.0));
    }
    out
}

/// The compression of Windows: flags of eight pieces, each a byte or a copy of what came up to 4 KB before.
fn unpack(packed: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(packed.len() * 2);
    let mut r = Reader(packed);
    while !r.0.is_empty() {
        let flags = r.u8();
        for bit in 0..8 {
            if r.0.is_empty() {
                break;
            }
            if flags >> bit & 1 == 0 {
                out.push(r.u8());
                continue;
            }
            let copy = r.u16() as usize;
            let from = out.len().wrapping_sub((copy & 0xFFF) + 1);
            for i in 0..(copy >> 12) + 3 {
                let b = out.get(from.wrapping_add(i)).copied().unwrap_or(0);
                out.push(b);
            }
        }
    }
    out
}

/// Runs of equal bytes, and stretches of different ones.
fn unpack_runs(packed: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut r = Reader(packed);
    while !r.0.is_empty() {
        let n = r.u8();
        if n & 0x80 != 0 {
            out.extend(r.bytes((n & 0x7F) as usize));
        } else {
            let b = r.u8();
            out.extend(std::iter::repeat_n(b, n as usize));
        }
    }
    out
}

fn ansi(s: &[u8]) -> String {
    crate::gui::text::from_ansi(s)
}

/// The number of a topic given by its name, in 3.1 files.
pub fn hash(name: &str) -> u32 {
    let value = |c: char| match c {
        '!' => 11,
        '.' => 12,
        '_' => 13,
        '0' => 10,
        '1'..='Z' => c as u32 - 0x30,
        _ => (c as u32).wrapping_sub(0x50),
    };
    let n = name.chars().fold(0u32, |n, c| n.wrapping_mul(43).wrapping_add(value(c)));
    if n == 0 { 1 } else { n }
}

/// The name and the arguments of a macro: `JI("FILE.HLP", "name")`.
pub fn parse_macro(text: &str) -> (String, Vec<String>) {
    let (name, rest) = text.split_once('(').unwrap_or((text, ""));
    let end = [')', ';'].iter().filter_map(|&c| rest.rfind(c)).min().unwrap_or(rest.len());
    let trim = |a: &str| a.trim().trim_matches(['"', '`', '\'', '"']).to_string();
    let args = if rest.is_empty() { Vec::new() } else { rest[..end].split(',').map(trim).collect() };
    (name.trim().to_lowercase(), args)
}

impl Help {
    pub fn open(data: Vec<u8>) -> Option<Help> {
        if u32_at(&data, 0) != 0x0003_5F3F {
            return None;
        }
        let mut h = Help {
            data,
            files: BTreeMap::new(),
            old: false,
            title: String::new(),
            browse: false,
            contents: u32::MAX,
            fonts: Vec::new(),
            phrases: Vec::new(),
            stream: Vec::new(),
            records: Vec::new(),
            topics: Vec::new(),
        };
        let directory = h.internal(u32_at(&h.data, 4) as usize)?;
        let mut files = BTreeMap::new();
        for (n, leaf) in leaves(&h.data[directory.0..directory.1]) {
            let mut r = Reader(leaf);
            for _ in 0..n {
                let name = ansi(r.string());
                if let Some(place) = h.internal(r.u32() as usize) {
                    files.insert(name, place);
                }
            }
        }
        h.files = files;
        let packed = h.read_system()?;
        h.read_fonts();
        h.read_phrases();
        h.read_topics(packed);
        (!h.topics.is_empty()).then_some(h)
    }

    /// Where the contents of an internal file are, given where its header is.
    fn internal(&self, at: usize) -> Option<(usize, usize)> {
        let start = at.checked_add(9)?;
        let end = start.checked_add(u32_at(&self.data, at + 4) as usize)?;
        (end <= self.data.len()).then_some((start, end))
    }

    fn file(&self, name: &str) -> &[u8] {
        self.files.get(name).map_or(&[], |&(start, end)| &self.data[start..end])
    }

    /// Title, first topic and macros. Returns whether the topics are compressed, and `None` for a file of another kind.
    fn read_system(&mut self) -> Option<bool> {
        let system = self.file("|SYSTEM").to_vec();
        let mut r = Reader(&system);
        let (magic, minor) = (r.u16(), r.u16());
        if magic != 0x036C {
            return None;
        }
        r.bytes(6);
        let flags = r.u16();
        self.old = minor <= 16;
        if self.old {
            self.title = ansi(r.string());
            self.browse = true;
            self.contents = self.numbered(0);
            return Some(false);
        }
        while r.0.len() >= 4 {
            let (kind, size) = (r.u16(), r.u16() as usize);
            let mut value = Reader(r.bytes(size));
            match kind {
                1 => self.title = ansi(value.string()),
                3 => self.contents = value.u32(),
                4 => self.browse |= parse_macro(&ansi(value.string())).0 == "browsebuttons",
                _ => {}
            }
        }
        Some(flags != 0)
    }

    fn read_fonts(&mut self) {
        let file = self.file("|FONT");
        let mut r = Reader(file);
        let (faces, fonts, faces_at, fonts_at) =
            (r.u16() as usize, r.u16() as usize, r.u16() as usize, r.u16() as usize);
        let face_size = fonts_at.saturating_sub(faces_at) / faces.max(1);
        let face = |n: usize| {
            let name = file.get(faces_at + n * face_size..).unwrap_or_default();
            Reader(&name[..face_size.min(name.len())]).string().to_ascii_lowercase()
        };
        let list = (0..fonts).map(|i| {
            let mut r = Reader(file.get(fonts_at + 11 * i..).unwrap_or_default());
            let (style, half, _) = (r.u8(), r.u8(), r.u8());
            let name = face(r.u16() as usize);
            let color = r.number(3);
            Font {
                points: half.div_ceil(2),
                bold: style & 1 != 0,
                italic: style & 2 != 0,
                underline: style & 4 != 0,
                symbol: name.starts_with(b"symbol"),
                color: (color != 0x0001_0101 && color != 0x0000_0101).then_some(color),
            }
        });
        self.fonts = list.collect();
        if self.fonts.is_empty() {
            self.fonts.push(Font { points: 10, ..Font::default() });
        }
    }

    /// Pieces of text that the topics mention by number.
    fn read_phrases(&mut self) {
        let file = self.file("|Phrases");
        if file.len() < 8 {
            return;
        }
        let n = Reader(file).u16() as usize;
        // since 3.1 they are compressed, after their size
        let table = if self.old { 4 } else { 8 };
        let mut r = Reader(&file[table..]);
        let places: Vec<usize> = (0..=n).map(|_| r.u16() as usize).collect();
        let first = places[0];
        let rest = file.get(table + first..).unwrap_or_default();
        let text = if self.old { rest.to_vec() } else { unpack(rest) };
        let phrase = |w: &[usize]| text.get(w[0].wrapping_sub(first)..w[1].wrapping_sub(first)).unwrap_or(&[]).to_vec();
        self.phrases = places.windows(2).map(phrase).collect();
    }

    fn expand(&self, s: &[u8]) -> Vec<u8> {
        if self.phrases.is_empty() {
            return s.to_vec();
        }
        let mut out = Vec::with_capacity(s.len() * 2);
        let mut r = Reader(s);
        while !r.0.is_empty() {
            let c = r.u8();
            if !(1..16).contains(&c) {
                out.push(c);
                continue;
            }
            let n = (c as usize - 1) * 256 + r.u8() as usize;
            out.extend(self.phrases.get(n / 2).into_iter().flatten());
            if n & 1 != 0 {
                out.push(b' ');
            }
        }
        out
    }

    /// Joins the blocks of the topics and lists their records.
    fn read_topics(&mut self, packed: bool) {
        // size of a block in the file, and of the positions of each
        let (block, unit) = if self.old { (2048, 2048) } else { (4096, 0x4000) };
        let file = self.file("|TOPIC");
        let first = u32_at(file, 4) as usize;
        let (mut stream, mut bases) = (Vec::with_capacity(file.len()), Vec::new());
        for b in file.chunks(block) {
            bases.push(stream.len());
            let body = b.get(BLOCK_HEADER..).unwrap_or_default();
            if packed { stream.extend(unpack(body)) } else { stream.extend(body) }
        }
        let place = |position: usize| {
            let inside = (position % unit).checked_sub(BLOCK_HEADER)?;
            Some(*bases.get(position / unit)? + inside)
        };
        let (mut position, mut in_block) = (if self.old { BLOCK_HEADER } else { first }, (usize::MAX, 0));
        while let Some(at) = place(position).filter(|at| at + HEADER <= stream.len()) {
            let mut r = Reader(&stream[at..]);
            let (size, _, _, next, head) = (r.u32() as usize, r.u32(), r.u32(), r.u32(), r.u32() as usize);
            let kind = r.u8();
            if head < HEADER || head > size || size > stream.len() - at || self.records.len() > stream.len() / HEADER {
                break;
            }
            let offset = if self.old {
                position as u32
            } else {
                if in_block.0 != position / unit {
                    in_block = (position / unit, 0);
                }
                let offset = in_block.0 as u32 * 0x8000 + in_block.1;
                if matches!(kind, 0x20 | 0x23) {
                    r.long();
                    in_block.1 += r.unsigned_short(); // characters before the next record
                }
                offset
            };
            if kind == TOPIC {
                self.topics.push(self.records.len());
            }
            self.records.push(Record { at, offset, kind });
            if next as i32 <= 0 {
                break;
            }
            position = if self.old { position + next as usize } else { next as usize };
            if self.old && position % unit < BLOCK_HEADER {
                position += BLOCK_HEADER - position % unit;
            }
        }
        self.stream = stream;
    }

    /// The two parts of a record: what it is made of, and its text.
    fn parts(&self, record: usize) -> (&[u8], &[u8]) {
        let at = self.records[record].at;
        let (size, head) = (u32_at(&self.stream, at) as usize, u32_at(&self.stream, at + 16) as usize);
        (&self.stream[at + HEADER..at + head], &self.stream[at + head..at + size])
    }

    #[cfg(test)]
    fn topic_count(&self) -> usize {
        self.topics.len()
    }

    pub fn topic_title(&self, topic: usize) -> String {
        self.topics.get(topic).map_or(String::new(), |&r| {
            let text = self.expand(self.parts(r).1);
            ansi(Reader(&text).string())
        })
    }

    /// The topic at a place given in other parts of the file.
    fn topic_at(&self, offset: u32) -> Option<usize> {
        if offset == u32::MAX {
            return None;
        }
        let record = self.records.partition_point(|r| r.offset <= offset).checked_sub(1)?;
        self.topics.partition_point(|&t| t <= record).checked_sub(1)
    }

    /// In 3.0 files topics have numbers.
    fn numbered(&self, n: u32) -> u32 {
        let map = self.file("|TOMAP");
        map.get(n as usize * 4..).filter(|m| m.len() >= 4).map_or(u32::MAX, |m| u32_at(m, 0))
    }

    /// The topic that a link names.
    pub fn topic_of(&self, name: u32) -> Option<usize> {
        if self.old {
            return self.topic_at(self.numbered(name).checked_sub(1)? + 1);
        }
        for (n, leaf) in leaves(self.file("|CONTEXT")) {
            let mut r = Reader(leaf);
            for _ in 0..n {
                let (hash, offset) = (r.u32(), r.u32());
                if hash == name {
                    return self.topic_at(offset);
                }
            }
        }
        None
    }

    /// The topic that the program asks for by a number of its own.
    pub fn topic_for_program(&self, id: u32) -> Option<usize> {
        let mut r = Reader(self.file("|CTXOMAP"));
        let n = r.u16();
        (0..n).map(|_| (r.u32(), r.u32())).find(|e| e.0 == id).and_then(|e| self.topic_at(e.1))
    }

    pub fn contents(&self) -> usize {
        self.topic_at(self.contents).unwrap_or(0)
    }

    /// The topics before and after this one in the order of its author.
    pub fn neighbors(&self, topic: usize) -> [Option<usize>; 2] {
        let Some(&record) = self.topics.get(topic) else { return [None; 2] };
        let mut r = Reader(self.parts(record).0);
        r.u32();
        if self.old {
            return [r.u32(), r.u32()].map(|n| if n == 0xFFFF { None } else { self.topic_of(n) });
        }
        [r.u32(), r.u32()].map(|offset| self.topic_at(offset))
    }

    /// Words of the index and the topics of each.
    pub fn keywords(&self) -> Vec<(String, Vec<usize>)> {
        let places = self.file("|KWDATA");
        let mut out = Vec::new();
        for (n, leaf) in leaves(self.file("|KWBTREE")) {
            let mut r = Reader(leaf);
            for _ in 0..n {
                let word = ansi(r.string());
                let (count, at) = (r.u16() as usize, r.u32() as usize);
                let list = places.get(at..).unwrap_or_default().as_chunks::<4>().0.iter().take(count);
                let topics = list.filter_map(|p| self.topic_at(u32_at(p, 0))).collect();
                out.push((word, topics));
            }
        }
        out
    }

    /// The paragraphs of a topic: those that stay still at the top of the window, and the others.
    pub fn paragraphs(&self, topic: usize) -> (Vec<Paragraph>, Vec<Paragraph>) {
        let Some(&start) = self.topics.get(topic) else { return Default::default() };
        let end = self.topics.get(topic + 1).copied().unwrap_or(self.records.len());
        let mut still = 0;
        if !self.old {
            // positions of the two parts; the first is -1 when everything moves
            let mut r = Reader(self.parts(start).0.get(16..).unwrap_or_default());
            let (top, rest) = (r.u32(), r.u32());
            let rest = rest as usize;
            if top != u32::MAX {
                still = end - start - 1;
                // the records do not tell their positions, but the ones before them do
                let link = |r: &usize| u32_at(&self.stream, self.records[*r].at + 12) as usize == rest;
                if let Some(last) = (start..end).find(link) {
                    still = last - start;
                }
            }
        }
        let all: Vec<Paragraph> = (start + 1..end).map(|r| self.paragraph(r)).collect();
        let (top, rest) = all.split_at(still.min(all.len()));
        (top.to_vec(), rest.to_vec())
    }

    fn paragraph(&self, record: usize) -> Paragraph {
        let (head, text) = self.parts(record);
        let text = self.expand(text);
        let (mut r, mut text) = (Reader(head), Reader(&text));
        let mut out = Paragraph::default();
        r.long();
        match self.records[record].kind {
            1 => {}
            0x20 => drop(r.unsigned_short()),
            0x23 => {
                r.unsigned_short();
                self.table(&mut r, &mut text, &mut out);
                return out;
            }
            _ => return out,
        }
        r.bytes(4);
        out.shape = shape(&mut r);
        self.items(&mut r, &mut text, &mut out.items);
        out
    }

    /// A table, as lines of text with tabs between the columns.
    fn table(&self, r: &mut Reader, text: &mut Reader, out: &mut Paragraph) {
        let (columns, kind) = (r.u8(), r.u8());
        if matches!(kind, 0 | 2) {
            r.i16();
        }
        let mut x = 0;
        for i in 0..columns {
            let (gap, width) = (r.i16(), r.i16());
            if i > 0 {
                out.shape.tabs.push(x + gap);
            }
            x += gap + width;
        }
        // the widths are parts of the window when the table changes with it: about 400 points
        if matches!(kind, 0 | 2) && x > 0 {
            out.shape.tabs.iter_mut().for_each(|t| *t = *t * 800 / x);
        }
        let mut last = 0;
        loop {
            let column = r.i16();
            if column < 0 || r.0.is_empty() {
                break;
            }
            if column <= last && !out.items.is_empty() {
                out.items.push(Item::Paragraph);
                last = 0;
            }
            (last..column).for_each(|_| out.items.push(Item::Tab));
            last = column;
            r.bytes(7);
            shape(r);
            let from = out.items.len();
            self.items(r, text, &mut out.items);
            while out.items.len() > from && out.items.last() == Some(&Item::Paragraph) {
                out.items.pop();
            }
        }
        out.items.push(Item::Paragraph);
    }

    fn items(&self, r: &mut Reader, text: &mut Reader, out: &mut Vec<Item>) {
        while !r.0.is_empty() {
            let command = r.u8();
            let piece = text.string();
            if !piece.is_empty() {
                out.push(Item::Text(piece.to_vec()));
            }
            let (popup, plain) = (command & 1 == 0, command & 4 != 0);
            match command {
                0xFF => return,
                0x80 => out.push(Item::Font(r.u16() as usize)),
                0x81 => out.push(Item::Break),
                0x82 => out.push(Item::Paragraph),
                0x83 => out.push(Item::Tab),
                0x86..=0x88 => {
                    let side = [Side::Inline, Side::Left, Side::Right][command as usize - 0x86];
                    let kind = r.u8();
                    let size = r.long().max(0) as usize;
                    if kind == 0x22 {
                        r.unsigned_short();
                    }
                    let mut place = Reader(r.bytes(size));
                    if kind == 5 {
                        continue; // a window of a library
                    }
                    let data = if place.u16() == 0 {
                        let n = place.u16();
                        [format!("|bm{n}"), format!("bm{n}")].iter().map(|f| self.file(f)).find(|f| !f.is_empty())
                    } else {
                        Some(place.0)
                    };
                    out.push(Item::Picture(data.unwrap_or_default().to_vec(), side));
                }
                0x89 => out.push(Item::LinkEnd),
                0x8B => out.push(Item::Text(b"\xA0".to_vec())),
                0x8C => out.push(Item::Text(b"-".to_vec())),
                0x20 => drop(r.u32()),
                0x21 => drop(r.u16()),
                0xC8 | 0xCC => {
                    let size = r.u16() as usize;
                    let target = Target::Macro(ansi(Reader(r.bytes(size)).string()));
                    out.push(Item::Link(Link { target, popup: false, plain }));
                }
                0xE0..=0xE3 | 0xE6 | 0xE7 => {
                    let target = Target::Topic(r.u32(), String::new());
                    out.push(Item::Link(Link { target, popup, plain }));
                }
                0xEA | 0xEB | 0xEE | 0xEF => {
                    let size = r.u16() as usize;
                    let mut data = Reader(r.bytes(size));
                    let window = data.u8();
                    let name = data.u32();
                    if window == 1 {
                        data.u8();
                    }
                    let file = ansi(data.string());
                    let file = file.split('>').next().unwrap_or_default().to_string();
                    out.push(Item::Link(Link { target: Target::Topic(name, file), popup, plain }));
                }
                _ => return, // not known: what follows cannot be told apart
            }
        }
    }
}

fn shape(r: &mut Reader) -> Shape {
    let flags = r.u16();
    let mut value = |bit: u32| if flags >> bit & 1 != 0 { r.short() } else { 0 };
    if flags & 1 != 0 {
        value(0);
    }
    let [above, below, line, left, right, first] = [1, 2, 3, 4, 5, 6].map(&mut value);
    let mut out = Shape { above, below, line, left, right, first, ..Shape::default() };
    if flags & 0x100 != 0 {
        r.bytes(3); // a frame around the paragraph
    }
    if flags & 0x200 != 0 {
        for _ in 0..r.short() {
            let at = r.unsigned_short();
            if at & 0x4000 != 0 {
                r.unsigned_short(); // how the text lines up there
            }
            out.tabs.push((at & 0x3FFF) as i32);
        }
    }
    out.align = match flags & 0xC00 {
        0x400 => Align::Right,
        0x800 => Align::Center,
        _ => Align::Left,
    };
    out.no_wrap = flags & 0x1000 != 0;
    out
}

/// A picture ready to be drawn.
#[derive(Debug, Clone, Default)]
pub struct Picture {
    pub w: i32,
    pub h: i32,
    /// 0xFFRRGGBB, from the top.
    pub px: Vec<u32>,
    /// Parts of it that are links: left, top, width and height.
    pub spots: Vec<([i32; 4], Link)>,
}

/// Decodes the first picture in a file of them, a bitmap or a drawing.
pub fn picture(d: &[u8]) -> Option<Picture> {
    let mut r = Reader(d);
    let magic = r.u16();
    if !matches!(magic, 0x506C | 0x706C) || r.u16() == 0 {
        return None;
    }
    let start = d.get(r.u32() as usize..)?;
    let mut r = Reader(start);
    let (kind, packing) = (r.u8(), r.u8());
    if kind == 8 {
        return drawing(start, packing, r);
    }
    if !matches!(kind, 5 | 6) {
        return None;
    }
    r.unsigned_long();
    r.unsigned_long();
    r.unsigned_short();
    let bits = r.unsigned_short() as usize;
    let (w, h) = (r.unsigned_long() as usize, r.unsigned_long() as usize);
    let used = r.unsigned_long() as usize;
    r.unsigned_long();
    let (size, spots_size) = (r.unsigned_long() as usize, r.unsigned_long());
    let (data_at, spots_at) = (r.u32() as usize, r.u32() as usize);
    if !matches!(bits, 1 | 4 | 8 | 24) || w == 0 || h == 0 || w > 4096 || h > 4096 {
        return None;
    }
    let colors: Vec<u32> = if kind == 6 && bits < 24 {
        let n = if used == 0 { 1 << bits } else { used.min(1 << bits) };
        (0..n).map(|_| r.u32() | 0xFF00_0000).collect()
    } else if bits == 1 {
        vec![0xFF00_0000, 0xFFFF_FFFF]
    } else {
        crate::gui::gdi::VGA.iter().map(|c| c | 0xFF00_0000).collect()
    };
    let packed = start.get(data_at..)?;
    let packed = &packed[..size.min(packed.len())];
    let data = unpack_as(packing, packed);
    let unit = if kind == 6 { 32 } else { 16 };
    let stride = (w * bits).div_ceil(unit) * unit / 8;
    let mut px = vec![0xFFFF_FFFF; w * h];
    for (y, line) in px.chunks_exact_mut(w).enumerate() {
        let row = if kind == 6 { h - 1 - y } else { y };
        let row = data.get(row * stride..).unwrap_or_default();
        for (x, p) in line.iter_mut().enumerate() {
            *p = match bits {
                24 => u32_at(row, x * 3) | 0xFF00_0000,
                _ => {
                    let Some(&b) = row.get(x * bits / 8) else { break };
                    let n = b as usize >> (8 - bits - x * bits % 8) & ((1 << bits) - 1);
                    colors.get(n).copied().unwrap_or(0xFF00_0000)
                }
            };
        }
    }
    let spots = if spots_size == 0 { Vec::new() } else { spots(start.get(spots_at..).unwrap_or_default()) };
    Some(Picture { w: w as i32, h: h as i32, px, spots })
}

fn unpack_as(packing: u8, packed: &[u8]) -> Vec<u8> {
    match packing {
        0 => packed.to_vec(),
        1 => unpack_runs(packed),
        2 => unpack(packed),
        _ => unpack_runs(&unpack(packed)),
    }
}

/// A metafile; `r` is after its first two bytes.
fn drawing(start: &[u8], packing: u8, mut r: Reader) -> Option<Picture> {
    let mode = r.unsigned_short();
    // in hundredths of a millimeter
    let [w, h] = [r.u16(), r.u16()].map(|v| (v as i32 * 96 / 2540).clamp(1, 2048));
    r.unsigned_long();
    let (size, spots_size) = (r.unsigned_long() as usize, r.unsigned_long());
    let (data_at, spots_at) = (r.u32() as usize, r.u32() as usize);
    let packed = start.get(data_at..)?;
    let data = unpack_as(packing, &packed[..size.min(packed.len())]);
    let px = crate::gdi::metafile::pixels(&data, mode, w, h)?.iter().map(|p| p | 0xFF00_0000).collect();
    let spots = if spots_size == 0 { Vec::new() } else { spots(start.get(spots_at..).unwrap_or_default()) };
    Some(Picture { w, h, px, spots })
}

fn spots(d: &[u8]) -> Vec<([i32; 4], Link)> {
    let mut r = Reader(d);
    r.u8();
    let n = r.u16() as usize;
    let macros_size = r.u32() as usize;
    let list = r.bytes(n * 15);
    let macros = r.bytes(macros_size);
    let mut names = Reader(r.0);
    let mut out = Vec::new();
    for spot in list.as_chunks::<15>().0 {
        let mut r = Reader(spot);
        let kind = r.u8();
        r.u16();
        let area = [r.u16(), r.u16(), r.u16(), r.u16()].map(|v| v as i32);
        let value = r.u32();
        names.string();
        let context = ansi(names.string());
        let target = match kind {
            0xC8 | 0xCC => Target::Macro(ansi(Reader(macros.get(value as usize..).unwrap_or_default()).string())),
            0xEA | 0xEB | 0xEE | 0xEF => {
                let (name, file) = context.split_once('@').unwrap_or((&context, ""));
                let name = name.split('>').next().unwrap_or_default();
                Target::Topic(hash(name), file.split('>').next().unwrap_or_default().into())
            }
            _ => Target::Topic(value, String::new()),
        };
        out.push((area, Link { target, popup: kind & 1 == 0, plain: true }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_take_a_short_or_a_long_form() {
        let mut r = Reader(&[0x98, 0x52, 0x4A, 0x80, 0x41, 0x81, 0x22]);
        assert_eq!((r.short(), r.short(), r.long(), r.short(), r.unsigned_short()), (12, -23, 37, 160, 17));
        assert_eq!(r.u32(), 0);
    }

    #[test]
    fn packed_data_repeats_what_came_before() {
        assert_eq!(unpack(&[0b100, b'a', b'b', 0x01, 0x10]), b"ababab");
        assert_eq!(unpack_runs(&[3, b'x', 0x82, b'y', b'z']), b"xxxyz");
    }

    #[test]
    fn names_of_topics_and_macros() {
        assert_eq!(hash("a"), 0x11);
        assert_eq!(hash("A1"), 0x11 * 43 + 1);
        assert_eq!(
            parse_macro("JumpId(`game.hlp', `rules')"),
            ("jumpid".into(), vec!["game.hlp".into(), "rules".into()])
        );
        assert_eq!(parse_macro("BrowseButtons()").0, "browsebuttons");
    }

    #[test]
    fn a_paragraph_of_windows_3_0() {
        let help = Help {
            data: Vec::new(),
            files: BTreeMap::new(),
            old: true,
            title: String::new(),
            browse: true,
            contents: 0,
            fonts: Vec::new(),
            phrases: vec![b"Rules".to_vec()],
            stream: Vec::new(),
            records: Vec::new(),
            topics: Vec::new(),
        };
        let mut r = Reader(&[0x5C, 0, 0x90, 0x52, 0xC8, 0x52, 0xE1, 0x11, 0, 0, 0, 0x89, 0x82, 0xFF]);
        assert_eq!(shape(&mut r), Shape { below: 8, line: -23, left: 36, first: -23, ..Shape::default() });
        let text = help.expand(b"\0\x01\x01of\0\0");
        let mut items = Vec::new();
        help.items(&mut r, &mut Reader(&text), &mut items);
        let link = Link { target: Target::Topic(0x11, String::new()), popup: false, plain: false };
        assert_eq!(items, [Item::Link(link), Item::Text(b"Rules of".to_vec()), Item::LinkEnd, Item::Paragraph]);
    }

    #[test]
    fn a_picture_of_two_colors() {
        // one image, at 8; not packed; sizes in the short form; bits from the bottom line
        let mut d = vec![0x6C, 0x70, 1, 0, 8, 0, 0, 0, 6, 0, 0, 0, 0, 0, 2, 2, 16, 0, 4, 0, 4, 0, 0, 0, 16, 0, 0, 0];
        d.extend([36, 0, 0, 0, 0, 0, 0, 0]);
        d.extend([0, 0, 0xFF, 0, 0xFF, 0, 0, 0]);
        d.extend([0xFF, 0, 0, 0, 0x0F, 0, 0, 0]);
        let p = picture(&d).unwrap();
        assert_eq!((p.w, p.h, p.px[0], p.px[7], p.px[8]), (8, 2, 0xFFFF_0000, 0xFF00_00FF, 0xFF00_00FF));
    }

    /// Reads the files listed in the file named by HELP_LIST and tells what could not be read.
    #[test]
    #[ignore]
    fn reads_the_files_of_the_games() {
        let list = std::fs::read_to_string(std::env::var("HELP_LIST").unwrap()).unwrap();
        let mut total = [0; 8];
        for path in list.lines() {
            let Some(h) = Help::open(std::fs::read(path).unwrap()) else {
                println!("not read: {path}");
                continue;
            };
            let mut n = [0; 8];
            n[0] = 1;
            for t in 0..h.topic_count() {
                let (top, rest) = h.paragraphs(t);
                n[1] += 1;
                for item in top.iter().chain(&rest).flat_map(|p| &p.items) {
                    match item {
                        Item::Link(Link { target: Target::Topic(name, file), .. }) if file.is_empty() => {
                            n[2] += 1;
                            n[3] += h.topic_of(*name).is_none() as i32;
                        }
                        Item::Picture(d, _) => {
                            n[4] += 1;
                            n[5] += picture(d).is_none() as i32;
                        }
                        Item::Text(_) => n[7] += 1,
                        _ => {}
                    }
                }
            }
            n[6] = h.keywords().iter().filter(|k| k.1.is_empty()).count() as i32;
            if n[3] + n[5] + n[6] > 0 || n[7] == 0 {
                println!("{n:?} old={} {}", h.old, path);
            }
            (0..8).for_each(|i| total[i] += n[i]);
        }
        println!("files, topics, links, (lost), pictures, (lost), words without topic, texts: {total:?}");
    }
}
