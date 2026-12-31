//! Windows of the game and the messages that they receive. Nothing here calls the game.

#![deny(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use wintux_core::cursor::Cursor;
use wintux_core::input::{Button, Changes, Input, Key};
use wintux_core::pointer::{FastCursor, Follower};
use wintux_core::text::same_name;

use crate::clock;
use crate::signal::Signal;

/// A message for a window, or for a thread when `window` is zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub window: u32,
    pub number: u32,
    pub first: u32,
    pub second: u32,
    /// Milliseconds since the start.
    pub time: u32,
    /// Where the mouse was.
    pub pointer: (i32, i32),
}

pub const WM_CREATE: u32 = 0x01;
pub const WM_DESTROY: u32 = 0x02;
pub const WM_MOVE: u32 = 0x03;
pub const WM_SIZE: u32 = 0x05;
pub const WM_ACTIVATE: u32 = 0x06;
pub const WM_SETFOCUS: u32 = 0x07;
pub const WM_PAINT: u32 = 0x0F;
pub const WM_CLOSE: u32 = 0x10;
pub const WM_QUIT: u32 = 0x12;
pub const WM_ERASEBKGND: u32 = 0x14;
pub const WM_KILLFOCUS: u32 = 0x08;
pub const WM_ENABLE: u32 = 0x0A;
pub const WM_SETTEXT: u32 = 0x0C;
pub const WM_GETTEXT: u32 = 0x0D;
pub const WM_GETTEXTLENGTH: u32 = 0x0E;
pub const WM_SHOWWINDOW: u32 = 0x18;
pub const WM_ACTIVATEAPP: u32 = 0x1C;
pub const WM_SETCURSOR: u32 = 0x20;
pub const WM_SETFONT: u32 = 0x30;
pub const WM_GETFONT: u32 = 0x31;
pub const WM_DISPLAYCHANGE: u32 = 0x7E;
pub const WM_NCCREATE: u32 = 0x81;
pub const WM_NCDESTROY: u32 = 0x82;
pub const WM_NCHITTEST: u32 = 0x84;
pub const WM_GETDLGCODE: u32 = 0x87;
pub const WM_KEYDOWN: u32 = 0x100;
pub const WM_KEYUP: u32 = 0x101;
pub const WM_CHAR: u32 = 0x102;
pub const WM_SYSKEYDOWN: u32 = 0x104;
pub const WM_SYSKEYUP: u32 = 0x105;
pub const WM_INITDIALOG: u32 = 0x110;
pub const WM_COMMAND: u32 = 0x111;
pub const WM_SYSCOMMAND: u32 = 0x112;
pub const WM_TIMER: u32 = 0x113;
pub const WM_CTLCOLOREDIT: u32 = 0x133;
/// From a key pressed together with Alt to the usual one.
const WITH_ALT: u32 = 4;
/// From a button that is pressed to a double click.
const TO_DOUBLE_CLICK: u32 = 2;
pub const WM_MOUSEMOVE: u32 = 0x200;
pub const WM_LBUTTONDOWN: u32 = 0x201;
pub const WM_LBUTTONUP: u32 = 0x202;
pub const WM_LBUTTONDBLCLK: u32 = 0x203;
const WM_RBUTTONDOWN: u32 = 0x204;
const WM_MBUTTONDOWN: u32 = 0x207;
/// The last of the messages of the mouse in use.
pub const WM_MBUTTONUP: u32 = 0x208;
pub const WM_CAPTURECHANGED: u32 = 0x215;

#[derive(Clone)]
pub struct Class {
    pub name: String,
    pub procedure: u32,
    pub cursor: u32,
    /// The brush that paints its inside, or zero.
    pub background: u32,
    /// How many bytes each window has for the program to use.
    pub window_bytes: usize,
    /// Whether its windows are told about double clicks.
    pub has_double_clicks: bool,
}

pub struct Window {
    pub thread: u32,
    pub procedure: u32,
    /// The cursor of its class.
    pub cursor: u32,
    /// The brush of its class.
    pub background: u32,
    pub has_double_clicks: bool,
    pub module: u32,
    pub style: u32,
    pub extended_style: u32,
    pub id: u32,
    pub user_data: u32,
    pub extra: Vec<u8>,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub needs_paint: bool,
    /// Its title, or what is written in it.
    pub text: Vec<u8>,
    /// The window that it is inside of, or zero.
    pub parent: u32,
    /// The name of its class.
    pub class: String,
    /// The program is being told that it closes, and may ask for that again.
    pub is_closing: bool,
    pub whole: Whole,
}

/// What a window has only when the program shows several windows of Windows: see `Windows::is_whole`.
#[derive(Clone, Debug, Default)]
pub struct Whole {
    /// The windows with a higher number are in front.
    pub order: i32,
    /// How wide the frame is at the left, at the top, at the right and at the bottom.
    pub frame: [i32; 4],
    /// The window that it stays in front of.
    pub owner: u32,
    /// The part of its inside to paint, when `needs_paint`.
    pub update: Option<[i32; 4]>,
    pub needs_frame: bool,
    pub needs_erase: bool,
    /// `SW_SHOWMINIMIZED`, `SW_SHOWMAXIMIZED` or zero.
    pub shown_as: u32,
    /// Its place before it filled the screen.
    pub restored: [i32; 4],
    pub font: u32,
}

pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_DISABLED: u32 = 0x0800_0000;

/// Where the buttons are in `DIMOUSESTATE`, after the three axes, in the order of `Button`.
const MOUSE_BUTTONS: std::ops::Range<u8> = 12..16;

/// A message that another thread sent, and waits for the answer of.
pub struct Sent {
    pub message: Message,
    sender: u32,
    answer: Answer,
}

/// Empty until the window answers.
pub type Answer = Arc<OnceLock<u32>>;

/// The messages that wait for one thread.
struct Queue {
    /// They come before the ones that were posted.
    sent: VecDeque<Sent>,
    messages: VecDeque<Message>,
    /// The code of `PostQuitMessage`.
    quit: Option<u32>,
    changed: Arc<Signal>,
    /// When the last message that the program took was sent.
    time: u32,
}

/// Sends a message from time to time.
struct Timer {
    thread: u32,
    window: u32,
    number: u32,
    period: Duration,
    next: Instant,
    /// Called in the place of the window, unless it is zero.
    function: u32,
}

#[derive(Default)]
pub struct Windows {
    /// Whether the windows are as in Windows: with frames, one over the other, and with boxes made of them. The games
    /// that fill the screen with one window do not need it.
    pub is_whole: bool,
    classes: Vec<(u16, Class)>,
    windows: BTreeMap<u32, Window>,
    queues: BTreeMap<u32, Queue>,
    created: u32,
    /// How many times the program showed the cursor, minus how many it hid it. Visible from zero up.
    pub cursor_count: i32,
    /// The cursors that the program made, which WinTux draws over the game.
    pub cursors: BTreeMap<u32, Cursor>,
    pub cursor: u32,
    /// The window that receives the keyboard and the mouse.
    pub active: Option<u32>,
    /// A window inside the active one that receives the keyboard instead of it, such as a box to write in.
    pub focus: Option<u32>,
    /// The window that asked for everything that the mouse does.
    pub capture: Option<u32>,
    pub pointer: (i32, i32),
    /// Where the program moved the mouse to, until the screen knows it.
    pub moved: Option<(i32, i32)>,
    /// The first and the last position that the pointer can have on each axis, when there is a picture.
    pub edges: Option<[(i32, i32); 2]>,
    /// How far the mouse went since DirectInput last asked.
    motion: [i32; 2],
    follower: Follower,
    /// For a game that takes its cursor farther than the mouse.
    pub fast_cursor: Option<FastCursor>,
    /// When the game stopped using the mouse, if it does not use it now.
    mouse_left: Option<u32>,
    /// The keys that went down or up, for DirectInput.
    pub key_changes: Changes,
    /// The same for the mouse: how far it went, and its buttons.
    pub mouse_changes: Changes,
    /// Set when the keyboard and the mouse change, for a game that asked DirectInput for it.
    pub key_event: Option<Arc<Signal>>,
    pub mouse_event: Option<Arc<Signal>>,
    /// The keys and the buttons that are down.
    keys: BTreeMap<u8, Key>,
    /// The last character that each key wrote.
    characters: BTreeMap<u8, u8>,
    /// Each key that was ever pressed, by its code: what it writes depends on the keyboard of the user.
    pressed: BTreeMap<u8, Key>,
    has_caps_lock: bool,
    /// What the program knows from its messages: the keys and the buttons that are down, and the ones turned on.
    known: BTreeSet<u8>,
    turned_on: BTreeSet<u8>,
    buttons: Vec<Button>,
    /// The last click that could become a double one: the window, the button, when and where.
    clicked: Option<(u32, Button, u32, (i32, i32))>,
    timers: Vec<Timer>,
}

/// Which messages the program wants now.
#[derive(Clone, Copy)]
pub struct Filter {
    /// Zero for any window.
    pub window: u32,
    pub first: u32,
    /// Zero together with `first` for any message.
    pub last: u32,
}

impl Filter {
    fn accepts(self, window: u32, number: u32) -> bool {
        (self.window == 0 || self.window == window)
            && ((self.first, self.last) == (0, 0) || (self.first..=self.last).contains(&number))
    }
}

/// How a program names a class: by its text or by the number that `RegisterClass` returned.
pub enum ClassName {
    Text(String),
    Atom(u16),
}

/// The numbers of the names that programs register start here.
const FIRST_ATOM: u16 = 0xC000;

impl Windows {
    /// Returns the number of the class. `None` when the name is in use.
    pub fn register(&mut self, class: Class) -> Option<u16> {
        if self.classes.iter().any(|(_, other)| same_name(&other.name, &class.name)) {
            return None;
        }
        let atom = self.classes.last().map_or(Some(FIRST_ATOM), |(last, _)| last.checked_add(1))?;
        self.classes.push((atom, class));
        Some(atom)
    }

    /// Forgets a class. The windows that it already has keep what they need. `false` when there is no such class.
    pub fn unregister(&mut self, name: &ClassName) -> bool {
        let count = self.classes.len();
        self.classes.retain(|(atom, class)| match name {
            ClassName::Text(name) => !same_name(&class.name, name),
            ClassName::Atom(wanted) => atom != wanted,
        });
        self.classes.len() < count
    }

    pub fn class(&self, name: &ClassName) -> Option<Class> {
        let is_it = |(atom, class): &&(u16, Class)| match name {
            ClassName::Text(text) => same_name(&class.name, text),
            ClassName::Atom(number) => atom == number,
        };
        self.classes.iter().find(is_it).map(|(_, class)| class.clone())
    }

    /// Gives another procedure to a class, and returns the one that it had.
    pub fn change_procedure(&mut self, name: &str, procedure: u32) -> u32 {
        let class = self.classes.iter_mut().find(|(_, class)| same_name(&class.name, name));
        class.map_or(0, |(_, class)| std::mem::replace(&mut class.procedure, procedure))
    }

    pub fn add(&mut self, window: Window) -> u32 {
        // Never used again, and unlike any handle of another kind.
        const FIRST: u32 = 0x1_0000;
        self.created += 1;
        let handle = FIRST + self.created * 4;
        self.windows.insert(handle, window);
        handle
    }

    pub fn get(&mut self, handle: u32) -> Option<&mut Window> {
        self.windows.get_mut(&handle)
    }

    /// The window of the screen that comes right after another one, or the first. The newest is in front. Windows
    /// inside others are not of the screen.
    pub fn below(&self, handle: Option<u32>) -> Option<u32> {
        if self.is_whole {
            let screen = self.of_screen();
            let position = handle.map_or(Some(screen.len()), |handle| screen.iter().position(|&other| other == handle));
            return position.and_then(|position| position.checked_sub(1)).map(|position| screen[position]);
        }
        let mut before = self.windows.range(..handle.unwrap_or(u32::MAX)).rev();
        before.find(|(_, window)| window.style & WS_CHILD == 0).map(|(&next, _)| next)
    }

    /// Where a window is on the screen: left, top, right and bottom.
    pub fn place(&self, handle: u32) -> Option<[i32; 4]> {
        let window = self.windows.get(&handle)?;
        let (mut x, mut y, mut current) = (window.x, window.y, window);
        while current.style & WS_CHILD != 0
            && let Some(parent) = self.windows.get(&current.parent)
        {
            let [left, top, ..] = parent.whole.frame;
            (x, y) = (x.saturating_add(parent.x + left), y.saturating_add(parent.y + top));
            current = parent;
        }
        Some([x, y, x.saturating_add(window.width), y.saturating_add(window.height)])
    }

    /// The same for its inside, without its frame.
    pub fn inner_place(&self, handle: u32) -> Option<[i32; 4]> {
        let [left, top, right, bottom] = self.place(handle)?;
        let frame = self.windows.get(&handle)?.whole.frame;
        let (left, top) = (left + frame[0], top + frame[1]);
        Some([left, top, (right - frame[2]).max(left), (bottom - frame[3]).max(top)])
    }

    /// From the one behind all the others to the one in front.
    fn in_order(&self, mut found: Vec<u32>) -> Vec<u32> {
        if self.is_whole {
            found.sort_by_key(|handle| self.windows.get(handle).map(|window| window.whole.order));
        }
        found
    }

    /// Puts a window in front of the others that are where it is, or behind them.
    pub fn put(&mut self, handle: u32, is_in_front: bool) {
        let Some(window) = self.windows.get(&handle) else { return };
        let is_inside = window.style & WS_CHILD != 0;
        let beside = if is_inside { self.children(window.parent) } else { self.of_screen() };
        let orders = beside.iter().filter(|&&other| other != handle).filter_map(|other| self.windows.get(other));
        let orders = orders.map(|window| window.whole.order);
        let order = if is_in_front {
            orders.max().map_or(0, |last| last + 1)
        } else {
            orders.min().map_or(0, |first| first - 1)
        };
        if let Some(window) = self.windows.get_mut(&handle) {
            window.whole.order = order;
        }
    }

    /// The window of the screen that this one is, or is inside of.
    pub fn outermost(&self, mut handle: u32) -> u32 {
        while let Some(window) =
            self.windows.get(&handle).filter(|window| window.style & WS_CHILD != 0 && window.parent != 0)
        {
            handle = window.parent;
        }
        handle
    }

    /// Whether it and all those that it is inside of are visible.
    pub fn is_seen(&self, mut handle: u32) -> bool {
        loop {
            let Some(window) = self.windows.get(&handle).filter(|window| window.style & WS_VISIBLE != 0) else {
                return false;
            };
            if window.style & WS_CHILD == 0 || window.parent == 0 {
                return true;
            }
            handle = window.parent;
        }
    }

    /// All the windows.
    pub fn all(&self) -> Vec<u32> {
        self.windows.keys().copied().collect()
    }

    /// The windows inside another one, directly or not, from the oldest.
    pub fn inside(&self, parent: u32) -> Vec<u32> {
        let is_inside = |window: &Window| {
            let mut next = (window.style & WS_CHILD != 0).then_some(window.parent);
            while let Some(handle) = next.filter(|&handle| handle != parent) {
                let holder = self.windows.get(&handle).filter(|holder| holder.style & WS_CHILD != 0);
                next = holder.map(|holder| holder.parent);
            }
            next.is_some()
        };
        self.windows.iter().filter(|(_, window)| is_inside(window)).map(|(&handle, _)| handle).collect()
    }

    /// The windows directly inside another one, from the oldest.
    pub fn children(&self, parent: u32) -> Vec<u32> {
        let is_it = |window: &Window| window.style & WS_CHILD != 0 && window.parent == parent;
        self.in_order(self.windows.iter().filter(|(_, window)| is_it(window)).map(|(&handle, _)| handle).collect())
    }

    /// For a window inside another one, the one behind it there, if there is any. `None` for a window of the screen.
    pub fn next_inside(&self, handle: u32) -> Option<Option<u32>> {
        let window = self.windows.get(&handle).filter(|window| window.style & WS_CHILD != 0)?;
        if self.is_whole {
            return Some(self.children(window.parent).into_iter().rev().skip_while(|&other| other != handle).nth(1));
        }
        Some(self.children(window.parent).into_iter().rfind(|&other| other < handle))
    }

    /// The visible window at a point of the screen: the one in front, and of those inside it, the deepest.
    pub fn at(&self, (x, y): (i32, i32)) -> Option<u32> {
        let has_point = |handle: u32| {
            let is_visible = self.windows.get(&handle).is_some_and(|window| {
                // A control that cannot be used leaves the mouse to the window that it is in.
                let is_out = self.is_whole && window.style & (WS_CHILD | WS_DISABLED) == WS_CHILD | WS_DISABLED;
                window.style & WS_VISIBLE != 0 && !is_out
            });
            let place = self.place(handle).filter(|_| is_visible);
            place.is_some_and(|[left, top, right, bottom]| (left..right).contains(&x) && (top..bottom).contains(&y))
        };
        let mut found = self.of_screen().into_iter().rev().find(|&handle| has_point(handle))?;
        let is_inner = |handle: u32| {
            let place = self.inner_place(handle);
            place.is_some_and(|[left, top, right, bottom]| (left..right).contains(&x) && (top..bottom).contains(&y))
        };
        while is_inner(found)
            && let Some(inside) = self.children(found).into_iter().rev().find(|&handle| has_point(handle))
        {
            found = inside;
        }
        Some(found)
    }

    /// The window that receives the mouse at a point when one inside another leaves it to the others: the next one
    /// behind it in the same window, or that window.
    pub fn below_at(&self, handle: u32, (x, y): (i32, i32)) -> Option<u32> {
        let parent = self.windows.get(&handle).filter(|window| window.style & WS_CHILD != 0)?.parent;
        let has_point = |other: u32| {
            let place = self
                .place(other)
                .filter(|_| self.style(other).is_some_and(|style| style & (WS_VISIBLE | WS_DISABLED) == WS_VISIBLE));
            place.is_some_and(|[left, top, right, bottom]| (left..right).contains(&x) && (top..bottom).contains(&y))
        };
        let behind = self.children(parent).into_iter().rev().skip_while(|&other| other != handle).skip(1);
        behind.into_iter().find(|&other| has_point(other)).or(Some(parent)).filter(|&found| found != 0)
    }

    /// The windows of the screen that a thread made.
    pub fn of_thread(&self, thread: u32) -> Vec<u32> {
        let is_it = |window: &Window| window.thread == thread && window.style & WS_CHILD == 0;
        self.windows.iter().filter(|(_, window)| is_it(window)).map(|(&handle, _)| handle).collect()
    }

    /// The windows of the screen, of all threads.
    pub fn of_screen(&self) -> Vec<u32> {
        let found = self.windows.iter().filter(|(_, window)| window.style & WS_CHILD == 0);
        self.in_order(found.map(|(&handle, _)| handle).collect())
    }

    /// All the visible windows, from the oldest.
    pub fn visible(&self) -> Vec<u32> {
        let visible = self.windows.iter().filter(|(_, window)| window.style & WS_VISIBLE != 0);
        visible.map(|(&handle, _)| handle).collect()
    }

    /// Where the only window on the screen is, when there is one alone. The ones without a size, as Delphi makes for
    /// each program, are not seen.
    pub fn only_place(&self) -> Option<[i32; 4]> {
        let is_shown = |window: &Window| {
            window.style & (WS_CHILD | WS_VISIBLE) == WS_VISIBLE && window.width > 0 && window.height > 0
        };
        if self.is_whole {
            // The one that all the others are over.
            let shown = self.windows.iter().filter(|(_, window)| is_shown(window));
            let places: Vec<[i32; 4]> = shown.filter_map(|(&handle, _)| self.place(handle)).collect();
            let has = |whole: &[i32; 4], [left, top, right, bottom]: [i32; 4]| {
                whole[0] <= left && whole[1] <= top && whole[2] >= right && whole[3] >= bottom
            };
            return places.iter().find(|whole| places.iter().all(|&place| has(whole, place))).copied();
        }
        let mut shown = self.windows.iter().filter(|(_, window)| is_shown(window));
        let (&handle, _) = shown.next()?;
        let [left, top, right, bottom] = self.place(handle).filter(|_| shown.next().is_none())?;
        let edges = self.empty_edges(handle, [left, top, right, bottom]);
        Some([left, top, right - edges, bottom - edges])
    }

    pub fn style(&self, handle: u32) -> Option<u32> {
        self.windows.get(&handle).map(|window| window.style)
    }

    /// Where the largest window on the screen is.
    pub fn widest_place(&self) -> Option<[i32; 4]> {
        let shown = self.of_screen().into_iter().filter(|&handle| self.is_seen(handle));
        let places = shown.filter_map(|handle| self.place(handle));
        places.max_by_key(|[left, top, right, bottom]| i64::from(right - left) * i64::from(bottom - top))
    }

    /// The edges of the windows inside another one are not drawn, as no frame is. When one of them fills its window,
    /// the room that the program left for its edges stays empty, at the right and at the bottom: this is its size.
    fn empty_edges(&self, handle: u32, place: [i32; 4]) -> i32 {
        const WS_EX_CLIENTEDGE: u32 = 0x200;
        const TWO_EDGES: i32 = 4;
        let has_edges = |inside: u32| {
            let window = self.windows.get(&inside);
            window.is_some_and(|window| window.extended_style & WS_EX_CLIENTEDGE != 0)
                && self.place(inside) == Some(place)
        };
        if self.children(handle).into_iter().any(has_edges) { TWO_EDGES } else { 0 }
    }

    /// The first window of the screen with a class and a title, each of them only when it is given.
    pub fn find(&self, class: Option<&str>, title: Option<&[u8]>) -> Option<u32> {
        let is_it = |window: &Window| {
            window.style & WS_CHILD == 0
                && class.is_none_or(|class| same_name(&window.class, class))
                && title.is_none_or(|title| window.text == title)
        };
        self.windows.iter().rev().find(|(_, window)| is_it(window)).map(|(&handle, _)| handle)
    }

    pub fn remove(&mut self, handle: u32) {
        self.windows.remove(&handle);
        if self.active == Some(handle) {
            self.active = None;
        }
        if self.focus == Some(handle) {
            self.focus = None;
        }
        if self.capture == Some(handle) {
            self.capture = None;
        }
        self.timers.retain(|timer| timer.window != handle);
        let mut unanswered: Vec<Sent> = Vec::new();
        for queue in self.queues.values_mut() {
            queue.messages.retain(|message| message.window != handle);
            let sent = std::mem::take(&mut queue.sent);
            let (lost, kept): (VecDeque<Sent>, _) = sent.into_iter().partition(|sent| sent.message.window == handle);
            queue.sent = kept;
            unanswered.extend(lost);
        }
        unanswered.iter().for_each(|sent| self.answer(sent, 0));
    }

    /// The windows of a thread do not outlive it.
    pub fn end_thread(&mut self, thread: u32) {
        let owned: Vec<u32> =
            self.windows.iter().filter(|(_, window)| window.thread == thread).map(|(&handle, _)| handle).collect();
        owned.into_iter().for_each(|handle| self.remove(handle));
        self.queues.remove(&thread);
    }

    /// Gives a message to the thread of its window, which answers it when it looks for messages.
    pub fn send(&mut self, owner: u32, sender: u32, message: Message) -> Answer {
        let answer = Answer::default();
        let queue = self.queue(owner);
        queue.sent.push_back(Sent { message, sender, answer: Arc::clone(&answer) });
        queue.changed.set();
        answer
    }

    /// The next message that other threads sent to this one.
    pub fn next_sent(&mut self, thread: u32) -> Option<Sent> {
        self.queue(thread).sent.pop_front()
    }

    /// Wakes the thread that sent a message, with the answer.
    pub fn answer(&mut self, sent: &Sent, value: u32) {
        // Each one is answered once.
        let _ = sent.answer.set(value);
        self.queue(sent.sender).changed.set();
    }

    fn queue(&mut self, thread: u32) -> &mut Queue {
        self.queues.entry(thread).or_insert_with(|| Queue {
            sent: VecDeque::new(),
            messages: VecDeque::new(),
            quit: None,
            changed: Arc::new(Signal::new(false, false)),
            time: 0,
        })
    }

    pub fn post(&mut self, thread: u32, message: Message) {
        let queue = self.queue(thread);
        queue.messages.push_back(message);
        queue.changed.set();
    }

    /// Asks the main window of the game to close, as Windows does when the user closes it: the active one, or the
    /// one that holds it, or else the first window. Returns whether there was one.
    pub fn ask_to_close(&mut self, time: u32) -> bool {
        let mut window = self
            .active
            .or_else(|| self.windows.iter().find(|(_, window)| window.parent == 0).map(|(&handle, _)| handle));
        while let Some(parent) =
            window.and_then(|handle| self.windows.get(&handle)).map(|found| found.parent).filter(|&parent| parent != 0)
        {
            window = Some(parent);
        }
        let Some((window, thread)) = window.and_then(|handle| Some((handle, self.windows.get(&handle)?.thread))) else {
            return false;
        };
        let pointer = self.pointer;
        self.post(thread, Message { window, number: WM_CLOSE, first: 0, second: 0, time, pointer });
        true
    }

    pub fn quit(&mut self, thread: u32, code: u32) {
        self.queue(thread).quit = Some(code);
    }

    /// The cursor that the program made and shows now, and where it is.
    pub fn drawn_cursor(&self) -> Option<(Cursor, (i32, i32))> {
        self.cursors.get(&self.cursor).filter(|_| self.has_cursor()).map(|cursor| (cursor.clone(), self.pointer))
    }

    /// Whether the mouse can be seen: the program chose a cursor and did not hide it.
    pub fn has_cursor(&self) -> bool {
        self.cursor != 0 && self.cursor_count >= 0
    }

    /// When the last message that a thread took was sent.
    pub fn time(&mut self, thread: u32) -> u32 {
        self.queue(thread).time
    }

    /// Makes the message with the character of a key, which is the next one that the thread receives. Returns whether the
    /// message was of a key.
    pub fn translate(&mut self, thread: u32, message: Message) -> bool {
        if matches!(message.number, WM_KEYDOWN | WM_SYSKEYDOWN)
            && let Some(&character) = u8::try_from(message.first).ok().and_then(|code| self.characters.get(&code))
        {
            let number = message.number - WM_KEYDOWN + WM_CHAR;
            self.queue(thread).messages.push_front(Message { number, first: character.into(), ..message });
        }
        matches!(message.number, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP)
    }

    /// A key that was pressed at least once, by its code.
    pub fn pressed(&self, code: u8) -> Option<Key> {
        self.pressed.get(&code).copied()
    }

    /// The keys that are down now, whether the program has heard of them or not.
    pub fn keys_down(&self) -> impl Iterator<Item = &Key> {
        self.keys.values()
    }

    /// The same for the buttons of the mouse.
    pub fn buttons_down(&self) -> &[Button] {
        &self.buttons
    }

    /// Whether a key or a button was down when the thread received its last message.
    pub fn is_down(&self, code: u8) -> bool {
        self.known.contains(&code)
    }

    /// The program says how the keys are: down with the highest bit, turned on with the lowest one.
    pub fn set_keys(&mut self, states: &[u8]) {
        for (code, state) in (0..=u8::MAX).zip(states) {
            for (keys, bit) in [(&mut self.known, 0x80), (&mut self.turned_on, 1)] {
                if state & bit == 0 {
                    keys.remove(&code);
                } else {
                    keys.insert(code);
                }
            }
        }
    }

    /// Whether a key, or a button of the mouse by its code, is down now, whatever the program read from its messages.
    pub fn is_down_now(&self, code: u8) -> bool {
        let button = match code {
            1 => Some(Button::Left),
            2 => Some(Button::Right),
            4 => Some(Button::Middle),
            _ => None,
        };
        button.map_or_else(|| self.keys.contains_key(&code), |button| self.buttons.contains(&button))
    }

    /// Whether a key was pressed an odd number of times, as `Caps Lock` needs.
    pub fn is_turned_on(&self, code: u8) -> bool {
        self.turned_on.contains(&code)
    }

    /// Learns from a message that the program receives.
    fn learn(&mut self, message: Message) {
        let button = |down: u32| message.number.wrapping_sub(down) <= TO_DOUBLE_CLICK;
        let (code, is_down) = match message.number {
            WM_KEYDOWN | WM_SYSKEYDOWN => (u8::try_from(message.first).unwrap_or(0), true),
            WM_KEYUP | WM_SYSKEYUP => (u8::try_from(message.first).unwrap_or(0), false),
            number if button(WM_LBUTTONDOWN) => (1, number != WM_LBUTTONDOWN + 1),
            number if button(WM_RBUTTONDOWN) => (2, number != WM_RBUTTONDOWN + 1),
            number if button(WM_MBUTTONDOWN) => (4, number != WM_MBUTTONDOWN + 1),
            _ => return,
        };
        if !is_down {
            self.known.remove(&code);
        } else if self.known.insert(code) && !self.turned_on.remove(&code) {
            self.turned_on.insert(code);
        }
    }

    /// Whether this click and the one before it, which is then forgotten, are a double click.
    fn is_double_click(&mut self, button: Button, time: u32) -> bool {
        /// What Windows uses until the user changes it.
        const LONGEST: u32 = 500;
        const FARTHEST: u32 = 2;
        let Some(window) = self.mouse_window() else { return false };
        let is_double = self.clicked.is_some_and(|(old_window, old_button, old_time, (x, y))| {
            (old_window, old_button) == (window, button)
                && time.wrapping_sub(old_time) <= LONGEST
                && x.abs_diff(self.pointer.0).max(y.abs_diff(self.pointer.1)) <= FARTHEST
                && self.windows.get(&window).is_some_and(|window| window.has_double_clicks)
        });
        self.clicked = (!is_double).then_some((window, button, time, self.pointer));
        is_double
    }

    /// The mouse went this far, for DirectInput.
    fn move_mouse(&mut self, gone: [i32; 2], time: u32) {
        for ((motion, gone), place) in self.motion.iter_mut().zip(gone).zip([0, 4]) {
            *motion += gone;
            self.mouse_changes.add_motion(place, gone, time, MOUSE_BUTTONS);
        }
    }

    fn come_back(&mut self, time: u32) {
        let gone = self.follower.come_back(self.pointer, time);
        self.move_mouse(gone, time);
    }

    /// The cursor that the game moves by itself may not be where the pointer is: it goes there when the mouse moves.
    pub fn align_mouse(&mut self) {
        self.motion = [0, 0];
        self.follower.align();
    }

    /// The game starts using the mouse. Some games stop and start again all the time, and their cursor stays the same.
    pub fn acquire_mouse(&mut self, time: u32) {
        const SHORT: u32 = 500;
        if self.mouse_left.take().is_none_or(|left| time.wrapping_sub(left) > SHORT) {
            self.align_mouse();
        }
    }

    pub fn leave_mouse(&mut self, time: u32) {
        self.mouse_left = Some(time);
    }

    /// How far the mouse went since the last time, for DirectInput.
    pub fn take_motion(&mut self, time: u32) -> [i32; 2] {
        self.come_back(time);
        self.follower.heard(time);
        match &mut self.fast_cursor {
            Some(fast) => fast.slow_down(&mut self.motion),
            None => std::mem::take(&mut self.motion),
        }
    }

    /// The program asks DirectInput for what the mouse did. `after_mouse_changes` comes when it has its answer.
    pub fn before_mouse_changes(&mut self, time: u32) {
        self.come_back(time);
    }

    pub fn after_mouse_changes(&mut self, time: u32) {
        if self.mouse_changes.are_all_taken() {
            self.follower.heard(time);
        }
    }

    /// Tells the active window what the user did.
    pub fn receive(&mut self, input: Input, time: u32) {
        let (number, first, second) = match input {
            Input::Key { key, is_down } => {
                let was_down = self.keys.contains_key(&key.code);
                // A key held down repeats its message, and does not change.
                if was_down != is_down {
                    self.key_changes.add_key(&key, is_down, time);
                    self.key_event.iter().for_each(|event| event.set());
                }
                let has_alt = self.keys.contains_key(&Key::ALT) && !self.keys.contains_key(&Key::CONTROL);
                if is_down {
                    self.has_caps_lock ^= key.code == Key::CAPS_LOCK && !was_down;
                    self.keys.insert(key.code, key);
                    self.pressed.insert(key.code, key);
                    let character = key.character(
                        self.keys.contains_key(&Key::SHIFT),
                        self.has_caps_lock,
                        self.keys.contains_key(&Key::CONTROL),
                    );
                    match character {
                        Some(character) => self.characters.insert(key.code, character),
                        None => self.characters.remove(&key.code),
                    };
                } else {
                    self.keys.remove(&key.code);
                }
                let is_alone = key.code == Key::ALT && !self.keys.contains_key(&Key::CONTROL);
                let number = if is_down { WM_KEYDOWN } else { WM_KEYUP };
                let is_for_system = has_alt || is_alone || key.code == Key::F10;
                // One repetition, the key, whether it is a later one, Alt, and how the key was and is.
                let flags = [(key.is_extended, 24), (has_alt, 29), (was_down, 30), (!is_down, 31)];
                let details = flags
                    .iter()
                    .fold(1 | u32::from(key.scan) << 16, |all, &(is_set, bit)| all | u32::from(is_set) << bit);
                (number + if is_for_system { WITH_ALT } else { 0 }, key.code.into(), details)
            }
            // It has no messages: the game asks for its state.
            Input::Pad { .. } => return,
            Input::Pointer { x, y } => {
                if self.pointer == (x, y) {
                    return;
                }
                let gone = self.follower.moved(self.pointer, (x, y), self.edges.filter(|_| self.buttons.is_empty()));
                self.pointer = (x, y);
                self.move_mouse(gone, time);
                self.come_back(time);
                self.mouse_event.iter().for_each(|event| event.set());
                (WM_MOUSEMOVE, self.mouse_state(), self.pointer_details())
            }
            Input::Button { button, is_down } => {
                self.buttons.retain(|&other| other != button);
                if is_down {
                    self.buttons.push(button);
                }
                self.mouse_event.iter().for_each(|event| event.set());
                let place = MOUSE_BUTTONS.start + button as u8;
                self.mouse_changes.add(place, if is_down { Changes::DOWN } else { 0 }, time);
                let is_double = is_down && self.is_double_click(button, time);
                let number = match button {
                    Button::Left => WM_LBUTTONDOWN,
                    Button::Right => WM_RBUTTONDOWN,
                    Button::Middle => WM_MBUTTONDOWN,
                };
                let change = if is_double { TO_DOUBLE_CLICK } else { u32::from(!is_down) };
                (number + change, self.mouse_state(), self.pointer_details())
            }
        };
        let target = if matches!(input, Input::Key { .. }) { self.focus.or(self.active) } else { self.mouse_window() };
        let Some((handle, owner)) = target.and_then(|handle| Some((handle, self.windows.get(&handle)?.thread))) else {
            return;
        };
        let message = Message { window: handle, number, first, second, time, pointer: self.pointer };
        // The program only knows the last position, however fast the mouse moves.
        if let Some(last) = self.queue(owner).messages.back_mut()
            && number == WM_MOUSEMOVE
            && (last.window, last.number) == (handle, number)
        {
            *last = message;
            return;
        }
        self.post(owner, message);
    }

    /// The user went to another program, which receives what happens from now on.
    pub fn release_all(&mut self, time: u32) {
        for key in std::mem::take(&mut self.keys).into_values() {
            self.receive(Input::Key { key, is_down: false }, time);
        }
        for button in std::mem::take(&mut self.buttons) {
            self.receive(Input::Button { button, is_down: false }, time);
        }
    }

    fn mouse_state(&self) -> u32 {
        let button = |button| match button {
            Button::Left => 0x01,
            Button::Right => 0x02,
            Button::Middle => 0x10,
        };
        let key = |code, flag| if self.keys.contains_key(&code) { flag } else { 0 };
        let buttons: u32 = self.buttons.iter().map(|&pressed| button(pressed)).sum();
        buttons | key(Key::SHIFT, 0x04) | key(Key::CONTROL, 0x08)
    }

    /// The window that receives the mouse.
    fn mouse_window(&self) -> Option<u32> {
        if self.is_whole {
            let is_usable = |&handle: &u32| {
                self.windows.get(&self.outermost(handle)).is_some_and(|window| window.style & WS_DISABLED == 0)
            };
            return self.capture.or_else(|| self.at(self.pointer).filter(is_usable));
        }
        self.capture.or(self.active)
    }

    /// The position inside that window, in two numbers of 16 bits.
    fn pointer_details(&self) -> u32 {
        if self.is_whole {
            let place = self.mouse_window().and_then(|handle| self.inner_place(handle)).unwrap_or_default();
            return pair(self.pointer.0 - place[0], self.pointer.1 - place[1]);
        }
        let start = self
            .mouse_window()
            .and_then(|handle| self.windows.get(&handle))
            .map_or((0, 0), |window| (window.x, window.y));
        pair(self.pointer.0 - start.0, self.pointer.1 - start.1)
    }

    /// What a thread that found no message must wait for.
    pub fn changed(&mut self, thread: u32) -> Arc<Signal> {
        Arc::clone(&self.queue(thread).changed)
    }

    /// The next message. The end of the program comes after what was posted, and painting after everything.
    pub fn next(&mut self, thread: u32, filter: Filter, remove: bool) -> Option<Message> {
        let queue = self.queue(thread);
        let position = queue.messages.iter().position(|message| filter.accepts(message.window, message.number));
        if let Some(position) = position {
            let message = queue.messages.get(position).copied();
            if remove {
                queue.messages.remove(position);
                queue.time = message.map_or(queue.time, |message| message.time);
                message.into_iter().for_each(|message| self.learn(message));
            }
            return message;
        }
        // Always delivered, whatever the program asked for.
        if let Some(first) = queue.quit {
            if remove {
                queue.quit = None;
            }
            return Some(Message { number: WM_QUIT, first, ..Message::default() });
        }
        // It comes back until the window is painted.
        let waits = |(handle, window): &(&u32, &Window)| {
            window.thread == thread && window.needs_paint && filter.accepts(**handle, WM_PAINT)
        };
        let mut waiting = self.windows.iter().filter(waits).map(|(&handle, _)| handle);
        let waiting = if self.is_whole {
            // The ones inside come after the one that they are in, which could paint over them.
            let depth = |&handle: &u32| {
                std::iter::successors(Some(handle), |handle| {
                    self.windows.get(handle).filter(|window| window.style & WS_CHILD != 0).map(|window| window.parent)
                })
                .count()
            };
            waiting.filter(|&handle| self.is_seen(handle)).min_by_key(depth)
        } else {
            waiting.next()
        };
        if let Some(window) = waiting {
            return Some(Message { window, number: WM_PAINT, ..Message::default() });
        }
        // Only when there is nothing else, so a slow program does not receive more than it can handle.
        let now = Instant::now();
        let is_due = |timer: &&mut Timer| timer.thread == thread && timer.next <= now;
        let mut due = self.timers.iter_mut().filter(is_due).filter(|timer| filter.accepts(timer.window, WM_TIMER));
        let timer = due.next()?;
        if remove {
            // The ones that were lost are not made up for.
            timer.next += timer.period;
            if timer.next <= now {
                timer.next = now + timer.period;
            }
        }
        Some(Message {
            window: timer.window,
            number: WM_TIMER,
            first: timer.number,
            second: timer.function,
            time: clock::milliseconds(),
            pointer: self.pointer,
        })
    }

    /// Starts a timer, or changes it. Without a window, or with the number zero, it gets a new number. Returns the number.
    pub fn set_timer(&mut self, thread: u32, window: u32, number: u32, period: Duration, function: u32) -> u32 {
        let number = if window == 0 || number == 0 {
            self.timers.iter().map(|timer| timer.number).max().unwrap_or(0) + 1
        } else {
            number
        };
        self.remove_timer(window, number);
        self.timers.push(Timer { thread, window, number, period, next: Instant::now() + period, function });
        number
    }

    /// `false` when there is no such timer.
    pub fn remove_timer(&mut self, window: u32, number: u32) -> bool {
        let count = self.timers.len();
        self.timers.retain(|timer| (timer.window, timer.number) != (window, number));
        self.timers.len() < count
    }

    /// How long until the next timer that a thread is waiting for.
    pub fn until_timer(&self, thread: u32, filter: Filter) -> Option<Duration> {
        let wanted = |timer: &&Timer| timer.thread == thread && filter.accepts(timer.window, WM_TIMER);
        let next = self.timers.iter().filter(wanted).map(|timer| timer.next).min()?;
        Some(next.saturating_duration_since(Instant::now()))
    }
}

/// Two numbers of 16 bits in one, as messages carry them.
pub fn pair(low: i32, high: i32) -> u32 {
    low.cast_unsigned() & 0xFFFF | high.cast_unsigned() << 16
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANY: Filter = Filter { window: 0, first: 0, last: 0 };

    fn message(window: u32, number: u32) -> Message {
        Message { window, number, ..Message::default() }
    }

    #[test]
    fn messages_come_in_order_and_the_end_comes_last() {
        let mut windows = Windows::default();
        windows.quit(1, 5);
        for number in [0x400, 0x401] {
            windows.post(1, message(8, number));
        }
        windows.post(2, message(8, 0x500));
        assert_eq!(windows.next(1, ANY, false), Some(message(8, 0x400)));
        assert_eq!(windows.next(1, Filter { first: 0x401, last: 0x4FF, ..ANY }, true), Some(message(8, 0x401)));
        assert_eq!(windows.next(1, Filter { window: 4, ..ANY }, false).map(|found| found.number), Some(WM_QUIT));
        assert_eq!(windows.next(1, ANY, true), Some(message(8, 0x400)));
        assert_eq!(windows.next(1, ANY, true), Some(Message { first: 5, ..message(0, WM_QUIT) }));
        assert_eq!(windows.next(1, ANY, true), None);
    }

    #[test]
    fn class_is_found_by_name_and_by_number_and_registered_once() {
        let mut windows = Windows::default();
        let class = |name: &str| Class {
            background: 0,
            name: name.to_owned(),
            procedure: 7,
            cursor: 0,
            window_bytes: 0,
            has_double_clicks: false,
        };
        let atom = windows.register(class("Game")).unwrap();
        assert_eq!(windows.register(class("GAME")), None);
        assert_ne!(windows.register(class("Other")), Some(atom));
        for name in [ClassName::Text("game".to_owned()), ClassName::Atom(atom)] {
            assert_eq!(windows.class(&name).map(|class| class.name), Some("Game".to_owned()));
        }
        assert!(windows.unregister(&ClassName::Text("gAME".to_owned())));
        assert!(!windows.unregister(&ClassName::Atom(atom)));
    }

    fn window() -> Window {
        Window {
            background: 0,
            thread: 1,
            procedure: 0,
            cursor: 0,
            has_double_clicks: true,
            module: 0,
            style: 0,
            extended_style: 0,
            id: 0,
            user_data: 0,
            extra: Vec::new(),
            x: 0,
            y: 0,
            width: 640,
            height: 480,
            needs_paint: false,
            text: Vec::new(),
            parent: 0,
            class: String::new(),
            is_closing: false,
            whole: Whole::default(),
        }
    }

    #[test]
    fn only_window_is_known_without_its_empty_edges() {
        const VISIBLE_INSIDE: u32 = WS_CHILD | WS_VISIBLE;
        let mut windows = Windows::default();
        let main = windows.add(Window { style: WS_VISIBLE, width: 644, height: 484, ..window() });
        windows.add(Window { style: WS_VISIBLE, width: 0, height: 0, ..window() });
        let small = Window { style: VISIBLE_INSIDE, extended_style: 0x200, parent: main, ..window() };
        let inside = windows.add(small);
        assert_eq!(windows.only_place(), Some([0, 0, 644, 484]));
        // It fills the main one, and has edges.
        let inside = windows.get(inside).unwrap();
        (inside.width, inside.height) = (644, 484);
        assert_eq!(windows.only_place(), Some([0, 0, 640, 480]));
        windows.add(Window { style: WS_VISIBLE, ..window() });
        assert_eq!(windows.only_place(), None);
    }

    #[test]
    fn closing_asks_the_main_window() {
        let mut windows = Windows::default();
        assert!(!windows.ask_to_close(5));
        let main = windows.add(window());
        let inside = windows.add(Window { parent: main, thread: 2, ..window() });
        windows.active = Some(inside);
        assert!(windows.ask_to_close(5));
        assert_eq!(windows.next(2, ANY, true), None);
        assert_eq!(windows.next(1, ANY, true), Some(Message { time: 5, ..message(main, WM_CLOSE) }));
        // Without an active one, the first window that is in no other.
        windows.active = None;
        assert!(windows.ask_to_close(6) && windows.next(1, ANY, true).map(|found| found.window) == Some(main));
    }

    /// Gives what the user did to an active window, and returns what it receives.
    fn receive(inputs: &[Input]) -> Vec<(u32, u32, u32)> {
        let mut windows = Windows::default();
        windows.active = Some(windows.add(window()));
        inputs.iter().for_each(|&input| windows.receive(input, 5));
        let messages = std::iter::from_fn(|| windows.next(1, ANY, true));
        messages.map(|message| (message.number, message.first, message.second)).collect()
    }

    fn key(code: u8, scan: u8, is_down: bool) -> Input {
        let written = [Some(code.to_ascii_lowercase()), Some(code)];
        Input::Key { key: Key { code, scan, is_extended: false, written }, is_down }
    }

    #[test]
    fn keys_say_how_they_were_and_are() {
        let a = |is_down| key(b'A', 0x1E, is_down);
        let expected = [(0x100, 0x41, 0x001E_0001), (0x100, 0x41, 0x401E_0001), (0x101, 0x41, 0xC01E_0001)];
        assert_eq!(receive(&[a(true), a(true), a(false)]), expected);
        let expected = [(0x104, 0x12, 0x0038_0001), (0x104, 0x41, 0x201E_0001), (0x105, 0x12, 0xE038_0001)];
        assert_eq!(receive(&[key(Key::ALT, 0x38, true), a(true), key(Key::ALT, 0x38, false)]), expected);
    }

    #[test]
    fn keys_go_to_the_window_with_the_focus() {
        let mut windows = Windows::default();
        windows.active = Some(windows.add(window()));
        let inside = windows.add(Window { style: WS_CHILD, ..window() });
        windows.focus = Some(inside);
        windows.receive(key(b'A', 0x1E, true), 5);
        assert_eq!(windows.next(1, ANY, true).map(|message| message.window), Some(inside));
        assert_eq!(windows.below(None), windows.active);
        windows.remove(inside);
        windows.receive(key(b'A', 0x1E, false), 5);
        assert_eq!(windows.next(1, ANY, true).map(|message| message.window), windows.active);
    }

    #[test]
    fn keys_are_down_now_before_the_program_reads_them() {
        let mut windows = Windows::default();
        windows.active = Some(windows.add(window()));
        windows.receive(key(b'A', 0x1E, true), 5);
        windows.receive(Input::Button { button: Button::Right, is_down: true }, 5);
        assert!(windows.is_down_now(b'A') && windows.is_down_now(2) && !windows.is_down(b'A'));
        assert!(!windows.is_down_now(1) && !windows.is_down_now(b'B'));
    }

    #[test]
    fn keys_write_before_what_comes_next() {
        let mut windows = Windows::default();
        windows.active = Some(windows.add(window()));
        for input in [key(b'A', 0x1E, true), key(b'A', 0x1E, false)] {
            windows.receive(input, 5);
        }
        let down = windows.next(1, ANY, true).unwrap();
        assert!(windows.translate(1, down));
        let written = windows.next(1, ANY, true).unwrap();
        assert_eq!((written.number, written.first, written.second), (WM_CHAR, u32::from(b'a'), down.second));
        assert!(!windows.translate(1, written));
        let up = windows.next(1, ANY, true).unwrap();
        assert!(windows.translate(1, up));
        assert_eq!(windows.next(1, ANY, true), None);
    }

    #[test]
    fn keys_are_as_the_last_message_said() {
        let mut windows = Windows::default();
        windows.active = Some(windows.add(window()));
        let button = |is_down| Input::Button { button: Button::Left, is_down };
        for input in [key(b'A', 0x1E, true), button(true), key(b'A', 0x1E, false), button(false)] {
            windows.receive(input, 5);
        }
        let mut states = Vec::new();
        while windows.next(1, ANY, true).is_some() {
            states.push((windows.is_down(b'A'), windows.is_turned_on(b'A'), windows.is_down(1)));
        }
        assert_eq!(states, [(true, true, false), (true, true, true), (false, true, true), (false, true, false)]);
    }

    #[test]
    fn timer_waits_for_everything_else_and_repeats() {
        let mut windows = Windows::default();
        let handle = windows.add(window());
        let period = Duration::from_millis(40);
        assert_eq!(windows.until_timer(1, ANY), None);
        assert_eq!(windows.set_timer(1, handle, 3, period, 9), 3);
        assert_eq!(windows.set_timer(1, 0, 3, Duration::from_secs(1000), 0), 4);
        windows.post(1, message(handle, 0x400));
        std::thread::sleep(period * 2);
        assert_eq!(windows.until_timer(1, ANY), Some(Duration::ZERO));
        let mut numbers = || windows.next(1, ANY, true).map(|message| (message.number, message.first, message.second));
        assert_eq!(numbers(), Some((0x400, 0, 0)));
        assert_eq!(numbers(), Some((WM_TIMER, 3, 9)));
        assert_eq!(numbers(), None);
        std::thread::sleep(period * 2);
        assert_eq!(numbers(), Some((WM_TIMER, 3, 9)));
        assert!(windows.remove_timer(handle, 3));
        assert!(!windows.remove_timer(handle, 3));
        std::thread::sleep(period * 2);
        assert_eq!(windows.next(1, ANY, true), None);
    }

    #[test]
    fn two_clicks_in_the_same_place_are_a_double_one() {
        let clicks = |clicks: &[(u32, i32)]| {
            let mut windows = Windows::default();
            windows.active = Some(windows.add(window()));
            for &(time, x) in clicks {
                windows.receive(Input::Pointer { x, y: 9 }, time);
                windows.receive(Input::Button { button: Button::Left, is_down: true }, time);
                windows.receive(Input::Button { button: Button::Left, is_down: false }, time + 1);
            }
            let numbers = std::iter::from_fn(|| windows.next(1, ANY, true)).map(|message| message.number);
            numbers.filter(|number| matches!(number, 0x201 | 0x203)).collect::<Vec<_>>()
        };
        assert_eq!(clicks(&[(0, 5), (500, 7), (600, 7)]), [0x201, 0x203, 0x201]);
        assert_eq!(clicks(&[(0, 5), (501, 5)]), [0x201, 0x201]);
        assert_eq!(clicks(&[(0, 5), (100, 8)]), [0x201, 0x201]);
    }

    #[test]
    fn mouse_carries_what_is_pressed_and_moves_only_once() {
        let button = |is_down| Input::Button { button: Button::Right, is_down };
        let inputs = [
            Input::Pointer { x: 1, y: 1 },
            Input::Pointer { x: 3, y: 2 },
            button(true),
            Input::Pointer { x: 3, y: 2 },
            key(Key::SHIFT, 0x2A, true),
            Input::Pointer { x: 4, y: 2 },
            button(false),
        ];
        let mouse: Vec<_> = receive(&inputs).into_iter().filter(|message| message.0 >= WM_MOUSEMOVE).collect();
        assert_eq!(mouse, [(0x200, 0, 0x2_0003), (0x204, 2, 0x2_0003), (0x200, 6, 0x2_0004), (0x205, 4, 0x2_0004)]);
    }

    #[test]
    fn nothing_stays_pressed_when_the_user_leaves() {
        let mut windows = Windows::default();
        windows.active = Some(windows.add(window()));
        windows.receive(key(b'A', 0x1E, true), 1);
        windows.receive(Input::Button { button: Button::Left, is_down: true }, 2);
        windows.release_all(3);
        windows.release_all(4);
        let messages = std::iter::from_fn(|| windows.next(1, ANY, true));
        let found: Vec<_> = messages.map(|message| (message.number, message.time)).collect();
        assert_eq!(found, [(0x100, 1), (0x201, 2), (0x101, 3), (0x202, 3)]);
        assert_eq!(windows.time(1), 3);
    }
}
