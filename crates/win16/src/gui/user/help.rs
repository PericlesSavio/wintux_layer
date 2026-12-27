//! The window of the Windows help (WinHelp). In Windows it is another program: here it runs between the messages of the
//! game, which knows nothing of it.
//!
//! The way topics are placed on the window follows what Mullion measured in the original (see `crate::help`).

use super::*;
use crate::help::{self, Align, Help, Item, Link, Paragraph, Picture, Side, Target};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use text::Face;

/// The classes of its windows: all start with the same letters.
const PREFIX: &str = "#help";
const FRAME: &str = "#help window";
const PANE: &str = "#help topic";
const POPUP: &str = "#help popup";

const MARGIN: i32 = 8;
const BAR: i32 = 30;
const LINK_COLOR: u32 = 0xFF00_8000;
const WM_VSCROLL: u32 = 0x115;
const WM_KEYDOWN: u32 = 0x100;

const CONTENTS: u32 = 1;
const SEARCH: u32 = 2;
const BACK: u32 = 3;
const PREVIOUS: u32 = 4;
const NEXT: u32 = 5;
const BUTTONS: [(u32, &str, i32); 5] =
    [(CONTENTS, "Contents", 84), (SEARCH, "Search", 72), (BACK, "Back", 60), (PREVIOUS, "<<", 40), (NEXT, ">>", 40)];

/// Controls of the search box.
const WORDS: u32 = 10;
const TYPED: u32 = 11;
const FOUND: u32 = 12;
const SHOW: u32 = 1;
const CLOSE: u32 = 2;

// ---- the text of a topic, placed ------------------------------------------------------------

enum Content {
    Text(Vec<u8>),
    Bullet,
    Picture(Rc<Picture>),
}

struct Piece {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    face: Face,
    color: u32,
    underline: bool,
    link: Option<usize>,
    content: Content,
    /// The line may break after it.
    ends_word: bool,
}

#[derive(Default)]
struct Page {
    pieces: Vec<Piece>,
    links: Vec<Link>,
    /// Parts of pictures that are links.
    spots: Vec<([i32; 4], usize)>,
    w: i32,
    h: i32,
}

/// Half points in pixels.
fn pixels(v: i32) -> i32 {
    v * 96 / 144
}

/// The characters that Windows has and the fonts of this layer do not.
fn common(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for &c in s {
        match c {
            0x82 => out.push(b','),
            0x84 | 0x93 | 0x94 => out.push(b'"'),
            0x85 => out.extend(b"..."),
            0x91 | 0x92 => out.push(b'\''),
            0x95 => out.push(0xB7),
            0x96 | 0x97 => out.push(b'-'),
            0x99 => out.extend(b"(TM)"),
            b'\t' | b'\r' | b'\n' => out.push(b' '),
            _ => out.push(c),
        }
    }
    out
}

/// Places paragraphs one under the other.
struct Layout<'a> {
    page: Page,
    paragraph: &'a Paragraph,
    width: i32,
    x: i32,
    y: i32,
    face: Face,
    /// First piece of the line being written.
    line: usize,
    /// Pictures at the sides, which the text goes around: side, width and where they end.
    beside: Vec<(Side, i32, i32)>,
}

impl Layout<'_> {
    fn beside(&self, side: Side) -> i32 {
        self.beside.iter().filter(|b| b.0 == side && b.2 > self.y).map(|b| b.1).sum()
    }
    fn left(&self) -> i32 {
        MARGIN + pixels(self.paragraph.shape.left) + self.beside(Side::Left)
    }
    fn right(&self) -> i32 {
        let right = self.width - MARGIN - pixels(self.paragraph.shape.right) - self.beside(Side::Right);
        right.max(self.left() + 8)
    }

    fn end_line(&mut self) {
        let of = |p: &Piece| match p.content {
            Content::Picture(_) => (p.h, 0),
            _ => (p.face.ascent(), p.face.line_h() - p.face.ascent()),
        };
        let line = &self.page.pieces[self.line..];
        let (up, down) =
            line.iter().map(of).reduce(|a, b| (a.0.max(b.0), a.1.max(b.1))).unwrap_or((self.face.line_h(), 0));
        let asked = pixels(self.paragraph.shape.line);
        let has_picture = line.iter().any(|p| matches!(p.content, Content::Picture(_)));
        let height = if asked < 0 && !has_picture { -asked } else { asked.max(up + down) };
        let used = line.iter().map(|p| p.x + p.w).max().unwrap_or(0);
        let room = (self.right() - used).max(0);
        let shift = match self.paragraph.shape.align {
            Align::Left => 0,
            Align::Center => room / 2,
            Align::Right => room,
        };
        for p in &mut self.page.pieces[self.line..] {
            p.y = self.y + up - of(p).0;
            p.x += shift;
            self.page.w = self.page.w.max(p.x + p.w);
        }
        self.y += height;
        self.line = self.page.pieces.len();
        self.x = self.left();
    }

    /// Adds a piece to the line or, when it does not fit, to a new one with the rest of its word.
    fn add(&mut self, mut piece: Piece, visible: i32) {
        if self.x + visible > self.right() && !self.paragraph.shape.no_wrap && self.page.pieces.len() > self.line {
            if visible == 0 {
                return; // spaces at the end of a line
            }
            let line = &self.page.pieces[self.line..];
            let kept = line.iter().rposition(|p| p.ends_word).map_or(line.len(), |i| i + 1);
            let word = self.page.pieces.split_off(self.line + kept);
            self.end_line();
            for mut p in word {
                p.x = self.x;
                self.x += p.w;
                self.page.pieces.push(p);
            }
        }
        piece.x = self.x;
        self.x += piece.w;
        self.page.pieces.push(piece);
    }

    /// Goes under the pictures at the sides: they are only for their paragraph.
    fn pass_pictures(&mut self) {
        self.y = self.beside.drain(..).map(|b| b.2).fold(self.y, i32::max);
    }

    fn tab(&mut self) {
        let step = pixels(72);
        let mut stops = self.paragraph.shape.tabs.iter().map(|t| MARGIN + pixels(*t));
        let next = MARGIN + ((self.x - MARGIN) / step + 1) * step;
        // the indent of the paragraph is a stop for its first line
        let indent = self.left();
        let stop = stops.find(|s| *s > self.x).unwrap_or(next);
        self.x = if indent > self.x { stop.min(indent) } else { stop };
    }
}

fn lay_out(fonts: &[help::Font], paragraphs: &[Paragraph], width: i32) -> Page {
    let empty = Paragraph::default();
    let mut l = Layout {
        page: Page::default(),
        paragraph: &empty,
        width,
        x: 0,
        y: 0,
        face: Face::System,
        line: 0,
        beside: Vec::new(),
    };
    let mut font = fonts.first().copied().unwrap_or_default();
    for paragraph in paragraphs {
        l.paragraph = paragraph;
        let (mut link, mut starts) = (None, true);
        for item in &paragraph.items {
            if std::mem::take(&mut starts) {
                l.y += pixels(paragraph.shape.above);
                l.x = l.left() + pixels(paragraph.shape.first);
            }
            let is_plain = link.is_none_or(|i: usize| l.page.links[i].plain);
            let color = font.color.map_or(draw::BLACK, gdi32::colorref_to_px);
            let piece = |content, w, h, face| Piece {
                x: 0,
                y: 0,
                w,
                h,
                face,
                color: if is_plain { color } else { LINK_COLOR },
                underline: font.underline,
                link,
                content,
                ends_word: true,
            };
            match item {
                Item::Font(n) => {
                    font = fonts.get(*n).copied().unwrap_or(font);
                    l.face = Face::Sized { points: font.points, bold: font.bold, italic: font.italic };
                }
                Item::Text(s) if font.symbol && s.iter().all(|c| matches!(c, 0xB7 | b' ')) => {
                    l.add(piece(Content::Bullet, 8, l.face.line_h(), l.face), 8);
                }
                Item::Text(s) => {
                    for word in common(s).split_inclusive(|c| *c == b' ') {
                        let visible = l.face.width(word.trim_ascii_end());
                        let mut p = piece(Content::Text(word.into()), l.face.width(word), l.face.line_h(), l.face);
                        p.ends_word = word.ends_with(b" ");
                        l.add(p, visible);
                    }
                }
                Item::Break => l.end_line(),
                Item::Paragraph => {
                    l.end_line();
                    l.pass_pictures();
                    l.y += pixels(paragraph.shape.below);
                    starts = true;
                }
                Item::Tab => l.tab(),
                Item::Link(target) => {
                    link = Some(l.page.links.len());
                    l.page.links.push(target.clone());
                }
                Item::LinkEnd => link = None,
                Item::Picture(data, side) => {
                    let Some(picture) = help::picture(data) else { continue };
                    let (w, h) = (picture.w, picture.h);
                    let content = Content::Picture(Rc::new(picture));
                    if *side == Side::Inline {
                        l.add(piece(content, w, h, l.face), w);
                        continue;
                    }
                    let x = if *side == Side::Left { l.left() } else { l.right() - w };
                    // before the line, so that it does not count as one of its pieces
                    let p = Piece { x, y: l.y, ..piece(content, w, h, l.face) };
                    l.page.pieces.insert(l.line, p);
                    l.line += 1;
                    l.beside.push((*side, w + MARGIN, l.y + h));
                    l.x += if *side == Side::Left { w + MARGIN } else { 0 };
                }
            }
        }
        if l.page.pieces.len() > l.line {
            l.end_line();
        }
        l.pass_pictures();
    }
    let mut page = l.page;
    page.h = l.y;
    for p in &page.pieces {
        if let Content::Picture(picture) = &p.content {
            for ([x, y, w, h], link) in &picture.spots {
                page.spots.push(([p.x + x, p.y + y, *w, *h], page.links.len()));
                page.links.push(link.clone());
            }
        }
    }
    page
}

impl Page {
    fn link_at(&self, x: i32, y: i32) -> Option<&Link> {
        let inside = |[l, t, w, h]: [i32; 4]| x >= l && x < l + w && y >= t && y < t + h;
        let spot = self.spots.iter().find(|s| inside(s.0)).map(|s| s.1);
        let piece = || self.pieces.iter().find(|p| p.link.is_some() && inside([p.x, p.y, p.w, p.h]))?.link;
        self.links.get(spot.or_else(piece)?)
    }

    fn draw(&self, b: &mut Buf, dx: i32, dy: i32) {
        for (i, p) in self.pieces.iter().enumerate() {
            let (x, y) = (p.x + dx, p.y + dy);
            if y >= b.h || y + p.h <= 0 {
                continue;
            }
            let mut w = p.w;
            match &p.content {
                Content::Text(s) => {
                    b.text_in(p.face, x, y, s, p.color);
                    let goes_on = |n: &Piece| n.y == p.y && n.link == p.link && n.underline == p.underline;
                    if !self.pieces.get(i + 1).is_some_and(goes_on) {
                        w = p.face.width(s.trim_ascii_end());
                    }
                }
                Content::Bullet => {
                    let middle = y + p.face.ascent() * 2 / 3;
                    b.fill(x + 1, middle - 1, x + 5, middle + 1, p.color);
                    b.fill(x + 2, middle - 2, x + 4, middle + 2, p.color);
                }
                Content::Picture(picture) => {
                    for (line, row) in picture.px.chunks_exact(p.w as usize).zip(y..) {
                        for (&c, column) in line.iter().zip(x..) {
                            if (0..b.w).contains(&column) && (0..b.h).contains(&row) {
                                b.px[(row * b.w + column) as usize] = c;
                            }
                        }
                    }
                    continue;
                }
            }
            let link = p.link.map(|i| &self.links[i]).filter(|l| !l.plain);
            let base = y + p.face.ascent() + 1;
            if let Some(Link { popup: true, .. }) = link {
                (x..x + w).filter(|c| c & 2 == 0).for_each(|c| b.fill(c, base, c + 1, base + 1, p.color));
            } else if link.is_some() || p.underline {
                b.fill(x, base, x + w, base + 1, p.color);
            }
        }
    }
}

// ---- the window -----------------------------------------------------------------------------

/// A topic of a file, and how far it was read.
#[derive(Clone)]
struct Place {
    help: Rc<Help>,
    path: String,
    topic: usize,
    scroll: i32,
}

struct Viewer {
    frame: u32,
    pane: u32,
    now: Place,
    before: Vec<Place>,
    /// The part that stays still, and the one that moves.
    top: Page,
    page: Page,
    search: u32,
    words: Vec<(String, Vec<usize>)>,
    /// What was typed when the list of words was last placed.
    typed: String,
}

thread_local! {
    static VIEWER: RefCell<Option<Viewer>> = const { RefCell::new(None) };
    /// The topic over the others.
    static OVER: RefCell<Option<(u32, Page)>> = const { RefCell::new(None) };
}
static OPEN: AtomicBool = AtomicBool::new(false);

/// Runs `f` with the viewer, if its window is open. Nothing in `f` may send messages.
fn viewer<R>(f: impl FnOnce(&mut Viewer) -> R) -> Option<R> {
    VIEWER.with(|v| v.borrow_mut().as_mut().map(f))
}

/// Whether a window is of the help, not of the program.
pub(super) fn owns(s: &State, mut hwnd: u32) -> bool {
    while let Some(w) = s.windows.get(&hwnd) {
        if w.class.starts_with(PREFIX) {
            return true;
        }
        hwnd = w.parent;
    }
    false
}

pub(super) fn is_ours(hwnd: u32) -> bool {
    OPEN.load(Ordering::Relaxed) && owns(&STATE.lock().unwrap(), hwnd)
}

/// Handles the messages of its windows, which the program must not see.
pub(super) fn run() {
    static INSIDE: AtomicBool = AtomicBool::new(false);
    if !OPEN.load(Ordering::Relaxed) || INSIDE.swap(true, Ordering::Relaxed) {
        return;
    }
    loop {
        let message = {
            let mut s = STATE.lock().unwrap();
            let i = s.queue.iter().position(|m| owns(&s, m.hwnd));
            i.and_then(|i| s.queue.remove(i))
        };
        let Some(m) = message else { break };
        if m.message == WM_MOUSEMOVE {
            send(m.hwnd, WM_SETCURSOR, m.hwnd, 1 | WM_MOUSEMOVE << 16);
        }
        send(m.hwnd, m.message, m.wparam, m.lparam);
        if m.message == WM_CHAR {
            follow_typing();
        }
    }
    loop {
        let next = {
            let s = STATE.lock().unwrap();
            s.windows.iter().find(|&(&h, w)| w.need_paint && w.visible && owns(&s, h)).map(|(&h, _)| h)
        };
        let Some(h) = next else { break };
        send(h, WM_PAINT, 0, 0);
        if let Some(w) = STATE.lock().unwrap().windows.get_mut(&h) {
            w.need_paint = false;
        }
    }
    INSIDE.store(false, Ordering::Relaxed);
}

/// The wheel of the mouse moves the topic under the pointer.
pub(super) fn wheel(s: &mut State, down: bool) {
    let over = s.windows.iter().find(|(_, w)| w.class == PANE).map(|(&h, _)| h);
    if let Some(pane) = over {
        (0..3).for_each(|_| s.queue.push_back(Msg { hwnd: pane, message: WM_VSCROLL, wparam: down as u32, lparam: 0 }));
    }
}

/// The path of a help file, named by the program or by another help file.
fn find_file(name: &str, beside: &str) -> Option<String> {
    use crate::host::files;
    let file = name.rsplit(['\\', '/', ':']).next().unwrap_or(name);
    let whole = |n: &str| if file.contains('.') { n.to_string() } else { format!("{n}.HLP") };
    let folder = beside.rfind('\\').map_or("", |i| &beside[..=i]);
    let places = [whole(name), format!("{folder}{}", whole(file)), whole(file)];
    places.iter().find_map(|p| files::find(p)).map(|p| files::full_path(&p))
}

fn load(name: &str, beside: &str) -> Option<(Rc<Help>, String)> {
    let path = find_file(name, beside)?;
    if let Some(open) = viewer(|v| (v.now.path == path).then(|| v.now.help.clone())).flatten() {
        return Some((open, path));
    }
    let help = Help::open(std::fs::read(crate::host::files::host_path(&path)).ok()?)?;
    Some((Rc::new(help), path))
}

/// In place of the manual of the help window itself, a file of Windows that games do not bring.
const HELP_ON_HELP: &str = "This item is not implemented.\n\n\
    It opened the manual of the Windows help itself, a file that came with Windows and not with this program.\n\n\
    For help about the program, choose Contents in its Help menu.";

fn say(owner: u32, text: &str) {
    let [text, title] = [text, "Help"].map(|t| std::ffi::CString::new(text::to_ansi(t)).unwrap_or_default());
    unsafe { MessageBoxA(owner, text.as_ptr() as u32, title.as_ptr() as u32, 0x40) };
}

/// WinHelp: `text` is what `data` points to, for the commands that take one.
pub fn win_help(owner: u32, file: &str, command: u32, data: u32, text: &str) -> bool {
    const HELP_CONTEXT: u32 = 1;
    const HELP_QUIT: u32 = 2;
    const HELP_HELPONHELP: u32 = 4;
    const HELP_SETINDEX: u32 = 5;
    const HELP_CONTEXTPOPUP: u32 = 8;
    const HELP_FORCEFILE: u32 = 9;
    const HELP_KEY: u32 = 0x101;
    const HELP_COMMAND: u32 = 0x102;
    const HELP_PARTIALKEY: u32 = 0x105;
    const HELP_SETWINPOS: u32 = 0x203;
    match command {
        HELP_QUIT => {
            close();
            return true;
        }
        HELP_HELPONHELP => {
            say(owner, HELP_ON_HELP);
            return true;
        }
        HELP_SETINDEX | HELP_SETWINPOS => return true,
        _ => {}
    }
    let Some((help, path)) = load(file, "") else {
        say(owner, &format!("Cannot open the help file {}.", file.rsplit('\\').next().unwrap_or(file)));
        return false;
    };
    let place = |topic| Place { help: help.clone(), path: path.clone(), topic, scroll: 0 };
    let contents = help.contents();
    match command {
        HELP_CONTEXTPOPUP => {
            if let Some(topic) = help.topic_for_program(data) {
                open_popup(&place(topic), owner);
            }
        }
        HELP_CONTEXT => open(place(help.topic_for_program(data).unwrap_or(contents))),
        HELP_FORCEFILE if viewer(|v| v.now.path == path) == Some(true) => {}
        HELP_KEY | HELP_PARTIALKEY => {
            let words = help.keywords();
            let exact = words.iter().find(|w| w.0.eq_ignore_ascii_case(text)).filter(|w| w.1.len() == 1);
            open(place(exact.map_or(contents, |w| w.1[0])));
            if exact.is_none() {
                open_search(text);
            }
        }
        HELP_COMMAND => {
            open(place(contents));
            run_macro(text);
        }
        _ => open(place(contents)),
    }
    true
}

fn close() {
    close_popup();
    if let Some(frame) = viewer(|v| v.frame) {
        destroy(frame);
    }
}

fn add_class(name: &str, procedure: extern "stdcall" fn(u32, u32, u32, u32) -> u32) {
    const CS_SAVEBITS: u32 = 0x800; // the program does not have to paint again what they covered
    let mut raw = [0; 10];
    (raw[0], raw[6]) = (CS_SAVEBITS, cursor::ARROW);
    let class = Class { proc_: procedure as *const () as usize as u32, bg: 0, menu: 0, raw, is16: false };
    STATE.lock().unwrap().classes.insert(name.into(), class);
}

fn child(parent: u32, class: &str, text: &str, style: u32, [x, y, w, h]: [i32; 4], id: u32) -> u32 {
    let style = style | WS_CHILD | WS_VISIBLE;
    unsafe { create_window(class.into(), text.into(), style, x, y, w, h, parent, id, 0, 0, 0) }
}

/// Shows a topic, in the window already open or in a new one.
fn open(place: Place) {
    if let Some(frame) = viewer(|v| v.frame) {
        go(place, true);
        if is_minimized(frame) {
            set_minimized(frame, false);
        }
        bring_to_top(frame);
        return;
    }
    OPEN.store(true, Ordering::Relaxed); // the hooks of the program must not see the windows being made
    add_class(FRAME, frame_proc);
    add_class(PANE, pane_proc);
    // beside the window of the program when there is room, or else over its right side
    let (dw, dh) = (desktop_w() as i32, desktop_h() as i32);
    let (w, h) = (560.min(dw - 16), 560.min(dh - 40));
    let (x, y) = {
        let s = STATE.lock().unwrap();
        s.windows.get(&s.active).map_or((0, 0), |a| (a.x + a.w, a.y))
    };
    let (x, y) = (x.clamp(0, dw - w), y.clamp(0, dh - h));
    let style = WS_CAPTION | 0x0008_0000 | WS_THICKFRAME | 0x0002_0000 | WS_MAXIMIZEBOX;
    let frame = unsafe { create_window(FRAME.into(), "Help".into(), style, x, y, w, h, 0, 0, 0, 0, 0) };
    let pane = child(frame, PANE, "", scroll::WS_VSCROLL, [0, BAR, w, h], 0);
    let mut x = 4;
    for (id, label, w) in BUTTONS {
        child(frame, "button", label, 0, [x, 3, w, BAR - 7], id);
        x += w + 2;
    }
    let new = Viewer {
        frame,
        pane,
        now: place.clone(),
        before: Vec::new(),
        top: Page::default(),
        page: Page::default(),
        search: 0,
        words: Vec::new(),
        typed: String::new(),
    };
    VIEWER.with(|v| *v.borrow_mut() = Some(new));
    go(place, false);
    ShowWindow(frame, 5);
    SetFocus(pane);
}

/// Goes to a topic; `keep` remembers the present one for the Back button.
fn go(place: Place, keep: bool) {
    close_popup();
    let Some((frame, pane, title)) = viewer(|v| {
        v.now.scroll = scroll::range(v.pane, scroll::SB_VERT).map_or(0, |r| r.pos);
        let old = std::mem::replace(&mut v.now, place);
        if keep && (old.path != v.now.path || old.topic != v.now.topic) {
            v.before.push(old);
        }
        (v.frame, v.pane, v.now.help.title.clone())
    }) else {
        return;
    };
    set_text(frame, if title.is_empty() { "Windows Help".into() } else { title });
    arrange();
    let at = viewer(|v| v.now.scroll).unwrap_or(0);
    scroll::set_pos(pane, scroll::SB_VERT, at);
    repaint(&[frame, pane]);
}

fn repaint(windows: &[u32]) {
    for &h in windows {
        unsafe { InvalidateRect(h, 0, 0) };
    }
    touch();
}

/// Places the topic again, for the size that the window has.
fn arrange() {
    let Some((frame, pane, place, before)) = viewer(|v| (v.frame, v.pane, v.now.clone(), v.before.len())) else {
        return;
    };
    let (w, h) = with_buf(frame, |_, w, h| (w, h)).unwrap_or((0, 0));
    if w == 0 || h == 0 {
        return; // minimized
    }
    let (top, rest) = place.help.paragraphs(place.topic);
    let top = lay_out(&place.help.fonts, &top, w);
    let y = (BAR + if top.h > 0 { top.h + 1 } else { 0 }).min(h * 2 / 3);
    let room = h - y;
    // the bar takes its place only when the topic does not fit
    let mut page = lay_out(&place.help.fonts, &rest, w);
    if page.h > room {
        page = lay_out(&place.help.fonts, &rest, w - scroll::SIZE);
    }
    let range = (page.h - room).max(0);
    viewer(|v| (v.top, v.page) = (top, page));
    MoveWindow(pane, 0, y, w, room, 1);
    scroll::set_range(pane, scroll::SB_VERT, 0, range);
    let near = place.help.neighbors(place.topic);
    for (id, shown, on) in [
        (BACK, true, before > 0),
        (PREVIOUS, place.help.browse, near[0].is_some()),
        (NEXT, place.help.browse, near[1].is_some()),
    ] {
        let button = GetDlgItem(frame, id);
        ShowWindow(button, if shown { 8 } else { 0 });
        EnableWindow(button, on as i32);
        repaint(&[button]);
    }
}

fn scroll_to(change: impl FnOnce(i32, i32) -> i32) {
    let Some(pane) = viewer(|v| v.pane) else { return };
    let Some(range) = scroll::range(pane, scroll::SB_VERT) else { return };
    let h = with_buf(pane, |_, _, h| h).unwrap_or(0);
    scroll::set_pos(pane, scroll::SB_VERT, change(range.pos, h).clamp(0, range.max));
    repaint(&[pane]);
}

const LINE: i32 = 16;

fn command(id: u32) {
    let Some((place, last)) = viewer(|v| (v.now.clone(), v.before.last().cloned())) else { return };
    let to = |topic| Place { topic, scroll: 0, ..place.clone() };
    let near = place.help.neighbors(place.topic);
    match id {
        CONTENTS => go(to(place.help.contents()), true),
        SEARCH => open_search(""),
        BACK => {
            if let Some(last) = last {
                viewer(|v| v.before.pop());
                go(last, false);
            }
        }
        PREVIOUS | NEXT => {
            if let Some(topic) = near[(id == NEXT) as usize] {
                go(to(topic), true);
            }
        }
        _ => {}
    }
}

fn key(vk: u32) {
    match vk {
        0x1B => {
            if !close_popup() {
                close();
            }
        }
        0x21 => scroll_to(|at, h| at - h + LINE),
        0x22 | 0x20 => scroll_to(|at, h| at + h - LINE),
        0x23 => scroll_to(|_, _| i32::MAX),
        0x24 => scroll_to(|_, _| 0),
        0x26 => scroll_to(|at, _| at - LINE),
        0x28 => scroll_to(|at, _| at + LINE),
        0x43 => command(CONTENTS),
        0x53 => command(SEARCH),
        0x42 | 0x08 => command(BACK),
        0xBC => command(PREVIOUS),
        0xBE => command(NEXT),
        _ => {}
    }
}

fn follow(link: &Link) {
    match &link.target {
        Target::Macro(text) => run_macro(text),
        Target::Topic(name, file) => jump(file, |help| help.topic_of(*name), link.popup),
    }
}

/// Goes to the topic that `find` chooses in a file (the present one without a name), or opens it over the present one.
fn jump(file: &str, find: impl FnOnce(&Help) -> Option<usize>, popup: bool) {
    let Some(now) = viewer(|v| v.now.clone()) else { return };
    let target = if file.is_empty() { Some((now.help, now.path)) } else { load(file, &now.path) };
    let Some((help, path)) = target else { return };
    let Some(topic) = find(&help) else { return };
    let place = Place { help, path, topic, scroll: 0 };
    if popup { open_popup(&place, 0) } else { go(place, true) }
}

/// The macros that help files use in their links; the ones that run programs or change menus do nothing.
fn run_macro(text: &str) {
    let (name, arguments) = help::parse_macro(text);
    let argument = |i: usize| arguments.get(i).map_or("", |a| a.as_str());
    let file = argument(0);
    let number = |s: &str| s.strip_prefix("0x").map_or(s.parse().ok(), |h| u32::from_str_radix(h, 16).ok());
    match name.as_str() {
        "jumpid" | "ji" => jump(file, |h| h.topic_of(help::hash(argument(1))), false),
        "popupid" | "pi" => jump(file, |h| h.topic_of(help::hash(argument(1))), true),
        "jumpcontext" | "jc" => jump(file, |h| h.topic_for_program(number(argument(1))?), false),
        "popupcontext" | "pc" => jump(file, |h| h.topic_for_program(number(argument(1))?), true),
        "jumpcontents" => jump(file, |h| Some(h.contents()), false),
        "contents" => command(CONTENTS),
        "search" => command(SEARCH),
        "back" => command(BACK),
        "prev" => command(PREVIOUS),
        "next" => command(NEXT),
        "exit" => close(),
        _ => {}
    }
}

fn place_in(l: u32) -> (i32, i32) {
    (l as u16 as i16 as i32, (l >> 16) as u16 as i16 as i32)
}

/// The arrow of the pointer, or the hand over a link.
fn point(over_link: bool) {
    cursor::set(if over_link { cursor::HAND } else { cursor::ARROW });
}

fn painted(hwnd: u32, f: impl FnOnce(&mut Buf)) {
    with_buf(hwnd, |px, w, h| f(&mut Buf { px, w, h }));
}

extern "stdcall" fn frame_proc(hwnd: u32, msg: u32, w: u32, l: u32) -> u32 {
    match msg {
        WM_PAINT => {
            viewer(|v| {
                painted(hwnd, |b| {
                    b.fill(0, 0, b.w, BAR, draw::GRAY);
                    b.fill(0, BAR - 1, b.w, BAR, draw::BLACK);
                    b.fill(0, BAR, b.w, b.h, draw::WHITE);
                    v.top.draw(b, 0, BAR);
                    b.fill(0, BAR + v.top.h, b.w, BAR + v.top.h + 1, draw::BLACK);
                })
            });
            0
        }
        WM_SIZE => {
            arrange();
            repaint(&[hwnd]);
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = place_in(l);
            point(viewer(|v| v.top.link_at(x, y - BAR).is_some()) == Some(true));
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = place_in(l);
            if let Some(link) = viewer(|v| v.top.link_at(x, y - BAR).cloned()).flatten() {
                follow(&link);
            }
            0
        }
        WM_COMMAND => {
            command(w & 0xFFFF);
            if let Some(pane) = viewer(|v| v.pane).filter(|_| w & 0xFFFF != SEARCH) {
                SetFocus(pane); // the keys are for the topic, not for the button
            }
            0
        }
        WM_KEYDOWN => {
            key(w);
            0
        }
        WM_DESTROY => {
            OPEN.store(false, Ordering::Relaxed);
            VIEWER.with(|v| *v.borrow_mut() = None);
            OVER.with(|p| *p.borrow_mut() = None); // it goes with its owner
            0
        }
        _ => DefWindowProcA(hwnd, msg, w, l),
    }
}

extern "stdcall" fn pane_proc(hwnd: u32, msg: u32, w: u32, l: u32) -> u32 {
    let at = || scroll::range(hwnd, scroll::SB_VERT).map_or(0, |r| r.pos);
    match msg {
        WM_PAINT => {
            let at = at();
            viewer(|v| {
                painted(hwnd, |b| {
                    b.fill(0, 0, b.w, b.h, draw::WHITE);
                    v.page.draw(b, 0, -at);
                })
            });
            0
        }
        WM_VSCROLL => {
            match w & 0xFFFF {
                0 => scroll_to(|at, _| at - LINE),
                1 => scroll_to(|at, _| at + LINE),
                2 => scroll_to(|at, h| at - h + LINE),
                3 => scroll_to(|at, h| at + h - LINE),
                4 | 5 => scroll_to(|_, _| (w >> 16) as i32),
                _ => {}
            }
            0
        }
        WM_MOUSEMOVE | WM_LBUTTONUP => {
            let ((x, y), at) = (place_in(l), at());
            let link = viewer(|v| v.page.link_at(x, y + at).cloned()).flatten();
            if msg == WM_MOUSEMOVE {
                point(link.is_some());
            } else if let Some(link) = link {
                follow(&link);
            }
            0
        }
        WM_LBUTTONDOWN => {
            SetFocus(hwnd);
            0
        }
        WM_KEYDOWN => {
            key(w);
            0
        }
        _ => DefWindowProcA(hwnd, msg, w, l),
    }
}

// ---- a topic over the others ----------------------------------------------------------------

/// Opens a topic in a small window at the pointer, until the next click or key.
fn open_popup(place: &Place, owner: u32) {
    close_popup();
    let (dw, dh) = (desktop_w() as i32, desktop_h() as i32);
    let (_, rest) = place.help.paragraphs(place.topic);
    let mut page = lay_out(&place.help.fonts, &rest, 440.min(dw - 20));
    let (w, h) = (page.w + MARGIN + 4, (page.h + 2 * MARGIN).min(dh));
    // aligned to the left, a narrower window shows it all
    if rest.iter().any(|p| p.shape.align != Align::Left) {
        page = lay_out(&place.help.fonts, &rest, w);
    }
    let (x, y) = input::cursor();
    let y = if y + 16 + h <= dh { y + 16 } else { y - 16 - h };
    OPEN.store(true, Ordering::Relaxed);
    add_class(POPUP, popup_proc);
    let owner = viewer(|v| v.frame).unwrap_or(owner);
    let (x, y) = ((x - w / 3).clamp(0, (dw - w).max(0)), y.clamp(0, (dh - h).max(0)));
    let style = 0x8000_0000 | WS_VISIBLE;
    let popup = unsafe { create_window(POPUP.into(), String::new(), style, x, y, w, h, owner, 0, 0, 0, 0) };
    // the program can ask for one without the window
    OVER.with(|p| *p.borrow_mut() = Some((popup, page)));
    SetFocus(popup);
}

fn close_popup() -> bool {
    let Some((popup, _)) = OVER.with(|p| p.borrow_mut().take()) else { return false };
    destroy(popup);
    match viewer(|v| v.pane) {
        Some(pane) => drop(SetFocus(pane)),
        None => OPEN.store(false, Ordering::Relaxed),
    }
    true
}

extern "stdcall" fn popup_proc(hwnd: u32, msg: u32, w: u32, l: u32) -> u32 {
    const WM_ACTIVATE: u32 = 6;
    let link = || {
        let (x, y) = place_in(l);
        OVER.with(|p| p.borrow().as_ref().and_then(|(_, page)| page.link_at(x, y - MARGIN).cloned()))
    };
    match msg {
        WM_PAINT => OVER.with(|p| {
            if let Some((_, page)) = &*p.borrow() {
                painted(hwnd, |b| {
                    b.fill(0, 0, b.w, b.h, draw::BLACK);
                    b.fill(2, 2, b.w - 2, b.h - 2, draw::WHITE);
                    page.draw(b, 0, MARGIN);
                });
            }
            0
        }),
        WM_MOUSEMOVE => {
            point(link().is_some());
            0
        }
        WM_LBUTTONUP => {
            let link = link();
            close_popup();
            if let Some(link) = link {
                follow(&link);
            }
            0
        }
        WM_KEYDOWN => {
            close_popup();
            0
        }
        WM_ACTIVATE if w == 0 => {
            close_popup();
            0
        }
        _ => DefWindowProcA(hwnd, msg, w, l),
    }
}

// ---- search ---------------------------------------------------------------------------------

fn open_search(word: &str) {
    let Some((frame, search, help)) = viewer(|v| (v.frame, v.search, v.now.help.clone())) else { return };
    if is_window(search) {
        destroy(search);
    }
    let (w, h) = (420, 360 + CAPTION_H);
    let (x, y) = centered(w, h);
    let style = 0x8000_0000 | WS_CAPTION | 0x0008_0000 | WS_VISIBLE;
    let procedure = search_proc as *const () as usize as u32;
    let title = String::from("Search");
    let dlg = unsafe { create_window(DIALOG_CLASS.into(), title, style, x, y, w, h, frame, 0, 0, 0, procedure) };
    let list = 0x0080_0000 | scroll::WS_VSCROLL | listbox::LBS_NOTIFY | WS_TABSTOP;
    child(dlg, "static", "Type a word, or choose one:", 0, [10, 8, 300, 16], 0xFFFF);
    let typed = child(dlg, "edit", word, 0x0080_0000 | WS_TABSTOP, [10, 26, 300, 22], TYPED);
    let words = child(dlg, "listbox", "", list, [10, 52, 300, 150], WORDS);
    child(dlg, "static", "Topics:", 0, [10, 210, 300, 16], 0xFFFF);
    child(dlg, "listbox", "", list, [10, 228, 300, 120], FOUND);
    child(dlg, "button", "Go To", 1 | WS_TABSTOP, [322, 26, 88, 26], SHOW);
    child(dlg, "button", "Close", WS_TABSTOP, [322, 58, 88, 26], CLOSE);
    let all = help.keywords();
    all.iter().for_each(|k| add_line(words, &k.0));
    viewer(|v| (v.search, v.words, v.typed) = (dlg, all, String::new()));
    SetFocus(typed);
    if word.is_empty() { choose_word(0) } else { follow_typing() }
}

fn add_line(list: u32, text: &str) {
    let text = std::ffi::CString::new(text::to_ansi(text)).unwrap_or_default();
    send(list, 0x180, 0, text.as_ptr() as u32); // LB_ADDSTRING
}

/// Selects a word of the list, and shows its topics.
fn choose_word(n: usize) {
    let Some((dlg, help, topics)) =
        viewer(|v| Some((v.search, v.now.help.clone(), v.words.get(n)?.1.clone()))).flatten()
    else {
        return;
    };
    let (words, found) = (GetDlgItem(dlg, WORDS), GetDlgItem(dlg, FOUND));
    send(words, 0x186, n as u32, 0); // LB_SETCURSEL
    send(found, 0x184, 0, 0); // LB_RESETCONTENT
    topics.iter().for_each(|&t| add_line(found, &help.topic_title(t)));
    send(found, 0x186, 0, 0);
    repaint(&[words, found]);
}

/// The list goes to the first word that starts as what was typed.
fn follow_typing() {
    let Some(dlg) = viewer(|v| v.search).filter(|&d| is_window(d)) else { return };
    let typed = child_text(dlg, TYPED).to_lowercase();
    let word = viewer(|v| {
        if typed == v.typed {
            return None;
        }
        v.typed.clone_from(&typed);
        v.words.iter().position(|w| w.0.to_lowercase().starts_with(&typed))
    });
    if let Some(n) = word.flatten() {
        choose_word(n);
    }
}

extern "stdcall" fn search_proc(hwnd: u32, msg: u32, w: u32, _l: u32) -> u32 {
    if msg != WM_COMMAND {
        return 0;
    }
    const DOUBLE_CLICK: u32 = 2;
    let word = listbox::selection(GetDlgItem(hwnd, WORDS)).max(0) as usize;
    match (w & 0xFFFF, w >> 16) {
        (WORDS, 1) => choose_word(word),
        (SHOW, _) | (WORDS | FOUND, DOUBLE_CLICK) => {
            let n = listbox::selection(GetDlgItem(hwnd, FOUND)).max(0) as usize;
            let place = viewer(|v| Some(Place { topic: *v.words.get(word)?.1.get(n)?, scroll: 0, ..v.now.clone() }));
            destroy(hwnd);
            if let Some(place) = place.flatten() {
                go(place, true);
            }
            if let Some(pane) = viewer(|v| v.pane) {
                SetFocus(pane);
            }
        }
        (CLOSE, _) => destroy(hwnd),
        _ => {}
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(page: &Page) -> Vec<String> {
        let mut out: Vec<(i32, String)> = Vec::new();
        for p in &page.pieces {
            let Content::Text(s) = &p.content else { continue };
            if out.last().is_none_or(|l| l.0 != p.y) {
                out.push((p.y, String::new()));
            }
            out.last_mut().unwrap().1.push_str(&text::from_ansi(s));
        }
        out.into_iter().map(|l| l.1).collect()
    }

    fn place(items: Vec<Item>, shape: help::Shape, width: i32) -> Page {
        let fonts = vec![help::Font { points: 10, ..help::Font::default() }];
        lay_out(&fonts, &[Paragraph { shape, items }], width)
    }

    #[test]
    fn a_word_in_two_fonts_does_not_break() {
        let text = |s: &str| Item::Text(s.into());
        let items = vec![Item::Font(0), text("the city"), Item::Font(0), text("'s walls"), Item::Paragraph];
        let one = Face::Sized { points: 10, bold: false, italic: false }.width(b"the city");
        assert_eq!(lines(&place(items, help::Shape::default(), one + 2 * MARGIN + 2)), ["the ", "city's ", "walls"]);
    }

    #[test]
    fn links_answer_where_their_text_is() {
        let target = Link { target: Target::Topic(7, String::new()), popup: true, plain: false };
        let items = vec![
            Item::Font(0),
            Item::Text(b"See ".to_vec()),
            Item::Link(target.clone()),
            Item::Text(b"rules".to_vec()),
            Item::LinkEnd,
            Item::Paragraph,
        ];
        let page = place(items, help::Shape { left: 72, line: -30, ..Default::default() }, 400);
        let rules = page.pieces.iter().find(|p| p.link.is_some()).unwrap();
        assert_eq!(page.link_at(rules.x + 1, rules.y + 1), Some(&target));
        assert_eq!(page.link_at(MARGIN + pixels(72) + 1, 1), None);
        assert_eq!(page.h, 20);
    }
}
