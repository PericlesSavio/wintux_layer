//! MMSYSTEM.DLL: films in files (`.avi`, and the animations of Autodesk, `.flc` and `.fli`), through the `avivideo` and
//! `autodesk` devices of the Media Control Interface (MCI), which are the same one here. They are drawn
//! in the window that the program gives, or in one of their own. The pictures and the sound are read in `film.rs`.

use crate::api::far_to_linear;
use crate::gui::{gdi, user as user32};
use crate::host::files;
use crate::kernel::text_at;
use crate::multimedia::film::Film;
use crate::multimedia::midi::{
    ABORTED, ALIAS, BAD_TIME_FORMAT, CAPABILITY, CLOSE, DUPLICATE_ALIAS, ELEMENT, FILE_NOT_FOUND, FORMAT, FROM,
    INVALID_DEVICE_ID, INVALID_FILE, LENGTH, MEDIA, MM_MCINOTIFY, MODE, MODE_PLAY, MODE_STOP, NOTIFY, OPEN,
    OUT_OF_RANGE, PAUSE, PLAY, POSITION, READY, RESUME, SEEK, SET, STATUS, STOP, SUCCESSFUL, SUPERSEDED, TIME_FORMAT,
    TO, TO_START, TRACK, TRACKS, TYPE, TYPE_ID, UNRECOGNIZED_COMMAND, UNSUPPORTED_FUNCTION, WAIT,
};
use crate::multimedia::music;
use crate::user::{rd32, wr16, wr32};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

/// The numbers of the films start here; the ones of the songs are counted from 1, and the disc is 0x40.
const FIRST_ID: u16 = 0x81;
/// The device without a film, which programs open to see whether it is there.
const DEVICE_ID: u16 = 0x80;
const DIGITAL_VIDEO: u32 = 520;
const MODE_PAUSE: u32 = 529;

const STEP: u16 = 0x80E;
const CUE: u16 = 0x830;
const REALIZE: u16 = 0x840;
const WINDOW: u16 = 0x841;
const PUT: u16 = 0x842;
const WHERE: u16 = 0x843;
const UPDATE: u16 = 0x854;
const CONFIGURE: u16 = 0x87A;
const SET_AUDIO: u16 = 0x873;
const SIGNAL: u16 = 0x875;
const SET_VIDEO: u16 = 0x876;

const MM_MCISIGNAL: u32 = 0x3CB;

const WS_POPUP: u32 = 0x8000_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Format {
    Milliseconds = 0,
    Frames = 3,
}

struct Open {
    id: u16,
    /// How the commands written as text call it.
    name: String,
    film: Film,
    format: Format,
    window: u32,
    /// Whether the window was made here.
    is_own: bool,
    /// The style and the parent that the program wants for a window made here.
    wanted: (u32, u32),
    /// Left, top, width and height: the part of the picture that is shown, and where in the window.
    source: Option<[i32; 4]>,
    place: Option<[i32; 4]>,
    /// The frame where it stopped, or started to play.
    at: u32,
    state: State,
    /// The last frame that was drawn.
    drawn: Option<u32>,
    has_sound: bool,
    volume: f32,
    signal: Option<Signal>,
}

#[derive(Clone, Copy)]
enum State {
    Stopped,
    Playing(Playing),
    /// It goes on up to the same place.
    Paused(Playing),
}

#[derive(Clone, Copy)]
struct Playing {
    /// When it would have been at the first frame of the film.
    since: u32,
    from: u32,
    until: u32,
    repeats: bool,
    told: Option<u16>,
}

/// A message for when the film is at a frame.
#[derive(Clone, Copy)]
struct Signal {
    frame: u32,
    window: u32,
    value: u32,
}

/// How many were opened without a name.
static OPENED: AtomicU32 = AtomicU32::new(0);
static FILMS: Mutex<Vec<Open>> = Mutex::new(Vec::new());

fn with<T>(id: u16, action: impl FnOnce(&mut Open) -> Result<T, u32>) -> Result<T, u32> {
    FILMS.lock().unwrap().iter_mut().find(|f| f.id == id).map_or(Err(INVALID_DEVICE_ID), action)
}

impl Open {
    /// The frame of now, or the length at the end.
    fn now(&self) -> u32 {
        match self.state {
            State::Playing(p) => self.film.frame_at(user32::now_ms().wrapping_sub(p.since)).clamp(p.from, p.until),
            _ => self.at,
        }
    }

    fn out(&self, frame: u32) -> u32 {
        if self.format == Format::Frames { frame } else { self.film.time_of(frame) }
    }

    fn read(&self, place: u32) -> Result<u32, u32> {
        let frame = match self.format {
            Format::Frames => place,
            Format::Milliseconds => self.film.frame_at(place),
        };
        if frame > self.film.length() { Err(OUT_OF_RANGE) } else { Ok(frame) }
    }

    fn tell(&self, window: Option<u16>, how: u32) {
        if let Some(window) = window {
            user32::post_message(window.into(), MM_MCINOTIFY, how, self.id.into());
        }
    }

    /// Stops where it is, and tells the window how.
    fn stop(&mut self, how: u32) {
        self.at = self.now();
        let state = std::mem::replace(&mut self.state, State::Stopped);
        if let State::Playing(p) | State::Paused(p) = state {
            music::stop_film(self.id);
            self.tell(p.told, how);
        }
    }

    fn pause(&mut self) {
        if let State::Playing(p) = self.state {
            self.at = self.now();
            self.state = State::Paused(p);
            music::stop_film(self.id);
        }
    }

    fn resume(&mut self) {
        if let State::Paused(p) = self.state {
            self.start(self.at, p);
        }
    }

    fn start(&mut self, at: u32, p: Playing) {
        let time = self.film.time_of(at);
        self.at = at;
        self.state = State::Playing(Playing { since: user32::now_ms().wrapping_sub(time), ..p });
        if let Some(sound) = self.film.sound().filter(|_| self.has_sound) {
            music::play_film(self.id, sound, [time, self.film.time_of(p.until)], self.volume);
        }
    }

    fn play(&mut self, from: Option<u32>, to: Option<u32>, repeats: bool, told: Option<u16>) -> Result<(), u32> {
        let from = from.map_or(Ok(self.now()), |place| self.read(place))?;
        let until = to.map_or(Ok(self.film.length()), |place| self.read(place))?;
        if from > until {
            return Err(OUT_OF_RANGE);
        }
        self.stop(SUPERSEDED);
        self.start(from, Playing { since: 0, from, until, repeats: repeats && from < until, told });
        self.draw();
        Ok(())
    }

    fn seek(&mut self, frame: u32) {
        self.stop(ABORTED);
        self.at = frame.min(self.film.length());
        self.draw();
    }

    fn size(&self) -> [i32; 4] {
        [0, 0, self.film.width as i32, self.film.height as i32]
    }

    /// Where it is drawn: a window made here is filled.
    fn destination(&self) -> [i32; 4] {
        self.place.unwrap_or_else(|| {
            let mut client = [0; 4];
            if self.is_own && unsafe { user32::GetClientRect(self.window, client.as_mut_ptr()) } != 0 && client[2] > 0 {
                client
            } else {
                self.size()
            }
        })
    }

    /// Draws the frame of now, if the window does not show it yet.
    fn draw(&mut self) {
        let frame = self.now().min(self.film.length().saturating_sub(1));
        if self.window == 0 || self.drawn == Some(frame) || !user32::is_window(self.window) {
            return;
        }
        let hdc = user32::GetDC(self.window);
        self.draw_in(hdc, frame);
        user32::ReleaseDC(self.window, hdc);
        self.drawn = Some(frame);
    }

    fn draw_in(&mut self, hdc: u32, frame: u32) {
        const COPY: u32 = 0x00CC_0020;
        let ([_, _, width, height], [x, y, w, h]) = (self.size(), self.destination());
        let mut picture = self.film.frame(frame);
        let (mut across, mut down) = (width, height);
        if let Some([left, top, w, h]) = self.source {
            let (left, top) = (left.clamp(0, width - 1), top.clamp(0, height - 1));
            (across, down) = (w.clamp(1, width - left), h.clamp(1, height - top));
            let rows = picture.chunks_exact(width as usize).skip(top as usize).take(down as usize);
            picture = rows.flat_map(|row| row[left as usize..][..across as usize].to_vec()).collect();
        }
        gdi::blit_pixels(hdc, x, y, w, h, Some(&picture), across, down, COPY);
    }

    /// What is due now: the next frame, the message for a frame, and the end.
    fn advance(&mut self) {
        let State::Playing(p) = self.state else { return };
        self.draw();
        let now = self.now();
        if let Some(signal) = self.signal.filter(|s| now >= s.frame) {
            self.signal = None;
            user32::post_message(signal.window, MM_MCISIGNAL, self.id.into(), signal.value);
        }
        if now < p.until {
            return;
        }
        if p.repeats {
            music::stop_film(self.id);
            self.start(p.from, p);
        } else {
            self.stop(SUCCESSFUL);
        }
    }

    fn status(&self, item: u32, from_start: bool) -> Result<u32, u32> {
        const WINDOW_HANDLE: u32 = 0x4001;
        const SPEED: u32 = 0x4003;
        const FRAME_RATE: u32 = 0x400E;
        const HAS_SOUND: u32 = 0x4014;
        const HAS_PICTURE: u32 = 0x4018;
        const VOLUME: u32 = 0x4019;
        const IS_VISIBLE: u32 = 0x4021;
        const FORWARD: u32 = 0x402C;
        Ok(match item {
            LENGTH => self.out(self.film.length()),
            POSITION if from_start => 0,
            POSITION => self.out(self.now()),
            TRACKS | TRACK | MEDIA | READY | HAS_PICTURE | FORWARD => 1,
            MODE => match self.state {
                State::Stopped => MODE_STOP,
                State::Playing(_) => MODE_PLAY,
                State::Paused(_) => MODE_PAUSE,
            },
            FORMAT => self.format as u32,
            WINDOW_HANDLE => self.window,
            SPEED => 1000,
            FRAME_RATE => self.film.frame_at(1_000_000),
            HAS_SOUND => u32::from(self.has_sound && self.film.sound().is_some()),
            VOLUME => (self.volume * 1000.0) as u32,
            IS_VISIBLE => u32::from(user32::is_shown(self.window)),
            _ => return Err(UNSUPPORTED_FUNCTION),
        })
    }
}

/// Shows the next frames, and tells the windows about the films that ended. Called each time the program looks at its
/// messages or at the clock.
pub(crate) fn tick() {
    FILMS.lock().unwrap().iter_mut().for_each(Open::advance);
}

fn open(path: &str, name: &str, wanted: (u32, u32)) -> Result<u16, u32> {
    if FILMS.lock().unwrap().iter().any(|f| f.name.eq_ignore_ascii_case(name)) {
        return Err(DUPLICATE_ALIAS);
    }
    let place = files::host_path(&files::find(path).unwrap_or_else(|| path.into()));
    let read = std::fs::read(place).map_err(|e| (FILE_NOT_FOUND, e.to_string()));
    let film = read.and_then(|file| Film::new(file).map_err(|e| (INVALID_FILE, e))).map_err(|(error, why)| {
        crate::cpu::journal::warn(&format!("film: {path}: {why}"));
        error
    })?;
    Ok(add(film, name, wanted))
}

fn add(film: Film, name: &str, wanted: (u32, u32)) -> u16 {
    let mut films = FILMS.lock().unwrap();
    let id = (FIRST_ID..).find(|id| !films.iter().any(|f| f.id == *id)).unwrap_or(FIRST_ID);
    films.push(Open {
        id,
        name: name.into(),
        film,
        format: Format::Frames,
        window: 0,
        is_own: false,
        wanted,
        source: None,
        place: None,
        at: 0,
        state: State::Stopped,
        drawn: None,
        has_sound: true,
        volume: 1.0,
        signal: None,
    });
    id
}

/// The window of a film, made now if there is none. Not with the films locked: a program is told about new windows.
fn window_of(id: u16) -> Result<u32, u32> {
    let (window, (style, parent), [_, _, w, h], title, is_animation) =
        with(id, |f| Ok((f.window, f.wanted, f.size(), f.name.clone(), f.film.is_animation())))?;
    if window != 0 {
        return Ok(window);
    }
    let style = if style == 0 { WS_POPUP | WS_CAPTION | WS_SYSMENU } else { style };
    let [left, top, right, bottom] = user32::outside_of([0, 0, w, h], style, false);
    let (x, y) = match style & WS_CHILD != 0 {
        // the player of Autodesk puts them in the middle
        is_child if is_animation => {
            let mut room = [0; 4];
            if is_child {
                unsafe { user32::GetClientRect(parent, room.as_mut_ptr()) };
            } else {
                (room[2], room[3]) = (user32::GetSystemMetrics(0), user32::GetSystemMetrics(1));
            }
            (((room[2] - (right - left)) / 2).max(0), ((room[3] - (bottom - top)) / 2).max(0))
        }
        true => (0, 0),
        false => (100, 100),
    };
    let active = user32::active_window();
    let window = unsafe {
        user32::create_window("static".into(), title, style, x, y, right - left, bottom - top, parent, 0, 0, 0, 0)
    };
    user32::keep_active(active); // it is still hidden
    with(id, |f| {
        (f.window, f.is_own, f.drawn) = (window, true, None);
        Ok(window)
    })
}

fn show(id: u16, how: u32) -> Result<(), u32> {
    let window = window_of(id)?;
    user32::ShowWindow(window, how);
    Ok(())
}

/// The window of the program, or zero for one made here.
fn set_window(id: u16, window: u32) -> Result<(), u32> {
    let old = with(id, |f| {
        let old = (f.is_own && f.window != window).then_some(f.window);
        (f.is_own, f.drawn) = (f.is_own && old.is_none(), None);
        f.window = window;
        Ok(old)
    })?;
    if let Some(old) = old {
        user32::DestroyWindow(old);
    }
    Ok(())
}

fn play(id: u16, from: Option<u32>, to: Option<u32>, repeats: bool, told: Option<u16>) -> Result<(), u32> {
    const SHOW: u32 = 5;
    window_of(id)?;
    if with(id, |f| Ok(f.is_own && !user32::is_shown(f.window)))? {
        show(id, SHOW)?;
    }
    with(id, |f| f.play(from, to, repeats, told))
}

fn close(id: u16) -> Result<(), u32> {
    with(id, |f| {
        f.stop(ABORTED);
        Ok(())
    })?;
    set_window(id, 0)?;
    FILMS.lock().unwrap().retain(|f| f.id != id);
    Ok(())
}

pub(crate) fn close_all() {
    let ids: Vec<u16> = FILMS.lock().unwrap().iter().map(|f| f.id).collect();
    for id in ids {
        let _ = close(id);
    }
}

/// Waits for the end of a film, with the program stopped, as it asked. Ctrl+Break ends it.
fn wait_for(id: u16) {
    while with(id, |f| Ok(matches!(f.state, State::Playing(p) if !p.repeats))) == Ok(true) {
        if user32::is_break_pressed() {
            let _ = with(id, |f| {
                f.stop(ABORTED);
                Ok(())
            });
            return;
        }
        if !user32::shot_mode() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        user32::tick_virtual(5);
        tick();
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Area {
    Source,
    Destination,
    Window,
}

/// `None` puts it back as it was. The place of a window only changes when it was made here.
fn put(id: u16, area: Area, rect: Option<[i32; 4]>) -> Result<(), u32> {
    if area == Area::Window {
        let window = window_of(id)?;
        if let Some([x, y, w, h]) = rect
            && with(id, |f| Ok(f.is_own))?
        {
            user32::MoveWindow(window, x, y, w, h, 1);
        }
        return with(id, |f| {
            f.drawn = None;
            Ok(())
        });
    }
    with(id, |f| {
        *(if area == Area::Source { &mut f.source } else { &mut f.place }) = rect;
        f.drawn = None;
        Ok(())
    })
}

fn place(id: u16, area: Area, is_whole: bool) -> Result<[i32; 4], u32> {
    with(id, |f| {
        Ok(match area {
            _ if is_whole => f.size(),
            Area::Source => f.source.unwrap_or(f.size()),
            Area::Destination => f.destination(),
            Area::Window => {
                let mut client = [0; 4];
                unsafe { user32::GetClientRect(f.window, client.as_mut_ptr()) };
                client
            }
        })
    })
}

fn capability(item: u32) -> Result<u32, u32> {
    Ok(match item {
        2 | 3 | 5 | 8 => 1, // has sound and video, uses files, plays
        4 => DIGITAL_VIDEO,
        1 | 6 | 7 | 9 => 0,   // records, is made of parts, ejects, saves
        0x4001 | 0x4006 => 1, // stretches, has palettes
        0x4000 | 0x4002 | 0x4004 | 0x4005 | 0x4008 | 0x4009 => 0,
        _ => return Err(UNSUPPORTED_FUNCTION),
    })
}

fn is_film(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    [".avi", ".flc", ".fli"].iter().any(|kind| path.ends_with(kind))
}

/// The names of the devices: the one of Windows, and the one of the player of Autodesk.
fn is_device(name: &str) -> bool {
    ["avivideo", "autodesk", "mciaap.drv"].iter().any(|device| name.eq_ignore_ascii_case(device))
}

pub(crate) fn id_of(name: &str) -> Option<u16> {
    FILMS.lock().unwrap().iter().find(|f| f.name.eq_ignore_ascii_case(name)).map(|f| f.id)
}

// ---- commands in numbers --------------------------------------------------------------------

/// mciSendCommand, when it is for this device: its error, or 0.
pub(crate) fn send_command(id: u16, message: u16, flags: u32, p: u32) -> Option<u32> {
    let done = match (message, id) {
        (OPEN, _) => open_command(flags, p)?,
        (_, DEVICE_ID) => device_command(message, p),
        _ if with(id, |_| Ok(())).is_ok() => command(id, message, flags, p),
        _ => return None,
    };
    Some(done.err().unwrap_or(0))
}

/// The device without a film.
fn device_command(message: u16, p: u32) -> Result<(), u32> {
    if message == CAPABILITY && p != 0 {
        unsafe { wr32(p + 4, capability(rd32(p + 8))?) };
    }
    Ok(())
}

/// The parameters are the ones of the sequencer, in `midi.rs`, and then the style and the parent of the window.
fn open_command(flags: u32, p: u32) -> Option<Result<(), u32>> {
    const STYLE: u32 = 0x1_0000;
    const PARENT: u32 = 0x2_0000;
    if p == 0 {
        return None;
    }
    let number = |flag: u32, at: u32| if flags & flag != 0 { unsafe { rd32(p + at) } } else { 0 };
    let text = |flag: u32, at: u32| match number(flag, at) {
        0 => String::new(),
        far => text_at(far_to_linear(far)),
    };
    let file = text(ELEMENT, 12);
    let is_this = match flags & (TYPE | TYPE_ID) {
        0 => is_film(&file),
        TYPE => is_device(&text(TYPE, 8)),
        _ => number(TYPE_ID, 8) & 0xFFFF == DIGITAL_VIDEO,
    };
    is_this.then(|| {
        let id = if file.is_empty() {
            DEVICE_ID
        } else {
            let alias = text(ALIAS, 16);
            // through this function, the same file may be open twice
            let name =
                if alias.is_empty() { format!("{file}#{}", OPENED.fetch_add(1, Ordering::Relaxed)) } else { alias };
            open(&file, &name, (number(STYLE, 20), number(PARENT, 24) & 0xFFFF))?
        };
        unsafe { wr16(p + 4, id) };
        Ok(())
    })
}

fn command(id: u16, message: u16, flags: u32, p: u32) -> Result<(), u32> {
    const FROM_START: u32 = 0x200;
    const ON: u32 = 0x2000;
    const OFF: u32 = 0x4000;
    /// Of the commands of films, whose flags start here.
    const RECT: u32 = 0x1_0000;
    const SOURCE: u32 = 0x2_0000;
    const WHOLE_WINDOW: u32 = 0x20_0000;
    const CLIENT: u32 = 0x40_0000;
    const MAX: u32 = 0x40_0000;
    let number = |at: u32| if p == 0 { 0 } else { unsafe { rd32(p + at) } };
    let word = |at: u32| if p == 0 { 0 } else { unsafe { rd32(p + at) as u16 } };
    let given = |flag: u32, at: u32| (flags & flag != 0).then(|| number(at));
    let told = given(NOTIFY, 0).map(|w| w as u16);
    let area = |windows: u32| match flags {
        f if f & windows != 0 => Area::Window,
        f if f & SOURCE != 0 => Area::Source,
        _ => Area::Destination,
    };
    match message {
        PLAY => {
            const REPEATS: u32 = 0x1_0000;
            play(id, given(FROM, 4), given(TO, 8), flags & REPEATS != 0, told)?;
            if flags & WAIT != 0 {
                wait_for(id);
            }
            return Ok(());
        }
        CLOSE => {
            let window = told;
            close(id)?;
            if let Some(window) = window {
                user32::post_message(window.into(), MM_MCINOTIFY, SUCCESSFUL, id.into());
            }
            return Ok(());
        }
        STOP => with(id, |f| {
            f.stop(ABORTED);
            Ok(())
        })?,
        PAUSE => with(id, |f| {
            f.pause();
            Ok(())
        })?,
        RESUME => with(id, |f| {
            f.resume();
            Ok(())
        })?,
        CUE if flags & TO == 0 => {}
        SEEK | CUE => with(id, |f| {
            let to = match flags & (TO_START | TO) {
                TO_START => 0,
                TO => f.read(number(4))?,
                _ => f.film.length(),
            };
            f.seek(to);
            Ok(())
        })?,
        STEP => {
            const REVERSE: u32 = 0x1_0000;
            const COUNT: u32 = 0x2_0000;
            let count = given(COUNT, 4).unwrap_or(1);
            with(id, |f| {
                let now = f.now();
                f.seek(if flags & REVERSE != 0 { now.saturating_sub(count) } else { now.saturating_add(count) });
                Ok(())
            })?;
        }
        SET | SET_AUDIO if flags & (ON | OFF) != 0 => {
            const VIDEO: u32 = 0x1000;
            const AUDIO: u32 = 0x800;
            if message == SET_AUDIO || flags & (VIDEO | AUDIO) == AUDIO {
                with(id, |f| {
                    set_sound(f, flags & ON != 0);
                    Ok(())
                })?;
            }
        }
        SET => {
            if let Some(format) = given(TIME_FORMAT, 4) {
                with(id, |f| set_format(f, format))?;
            }
        }
        SET_AUDIO => {
            const VOLUME: u32 = 0x4002;
            if number(4) == VOLUME {
                with(id, |f| {
                    set_volume(f, number(8));
                    Ok(())
                })?;
            }
        }
        SET_VIDEO | REALIZE | CONFIGURE => {} // the colors are always the ones of the film
        STATUS | CAPABILITY if p != 0 => {
            const WINDOW_HANDLE: u32 = 0x4001;
            let item = number(8);
            let value = match message {
                CAPABILITY => capability(item)?,
                _ if item == WINDOW_HANDLE => window_of(id)?,
                _ => ask(id, item, flags & FROM_START != 0)?,
            };
            unsafe { wr32(p + 4, value) };
        }
        WINDOW => {
            const HANDLE: u32 = 0x1_0000;
            const SHOW: u32 = 0x4_0000;
            const TITLE: u32 = 0x8_0000;
            if flags & HANDLE != 0 {
                set_window(id, word(4).into())?;
            }
            if flags & SHOW != 0 {
                show(id, word(8).into())?;
            }
            if let Some(title) = given(TITLE, 12) {
                user32::set_text(window_of(id)?, text_at(far_to_linear(title)));
            }
        }
        PUT => {
            let rect = (flags & RECT != 0).then(|| [4, 6, 8, 10].map(|at| i32::from(word(at) as i16)));
            put(id, area(WHOLE_WINDOW | CLIENT), rect)?;
        }
        WHERE if p != 0 => {
            let rect = place(id, area(WHOLE_WINDOW), flags & MAX != 0)?;
            (0..4).for_each(|i| unsafe { wr16(p + 4 + i * 2, rect[i as usize] as u16) });
        }
        UPDATE => {
            const HDC: u32 = 0x2_0000;
            with(id, |f| {
                let frame = f.now().min(f.film.length().saturating_sub(1));
                if flags & HDC != 0 && word(12) != 0 {
                    f.draw_in(word(12).into(), frame);
                } else {
                    f.drawn = None;
                    f.draw();
                }
                Ok(())
            })?;
        }
        SIGNAL => {
            const AT: u32 = 0x1_0000;
            const CANCEL: u32 = 0x8_0000;
            with(id, |f| {
                if flags & CANCEL != 0 {
                    f.signal = None;
                } else if flags & AT != 0 {
                    f.signal = Some(Signal { frame: f.read(number(4))?, window: word(0).into(), value: number(12) });
                } else {
                    return Err(UNSUPPORTED_FUNCTION); // again and again, each so many frames
                }
                Ok(())
            })?;
        }
        _ => return Err(UNSUPPORTED_FUNCTION),
    }
    if let Some(window) = told {
        user32::post_message(window.into(), MM_MCINOTIFY, SUCCESSFUL, id.into());
    }
    Ok(())
}

/// The sound comes back when it plays again.
fn set_sound(film: &mut Open, is_on: bool) {
    film.has_sound = is_on;
    if !is_on {
        music::stop_film(film.id);
    }
}

/// From 0 to 1000.
fn set_volume(film: &mut Open, volume: u32) {
    film.volume = volume.min(1000) as f32 / 1000.0;
    music::set_film_volume(film.id, film.volume);
}

fn set_format(film: &mut Open, number: u32) -> Result<(), u32> {
    let known = [Format::Milliseconds, Format::Frames].into_iter().find(|f| *f as u32 == number);
    film.format = known.ok_or(BAD_TIME_FORMAT)?;
    Ok(())
}

/// Some programs only ask for the state, in a loop, until the film ends: it counts as a look at the clock.
fn ask(id: u16, item: u32, from_start: bool) -> Result<u32, u32> {
    user32::read_clock();
    tick();
    with(id, |f| f.status(item, from_start))
}

// ---- commands in words ----------------------------------------------------------------------

/// mciSendString, when it is for this device.
pub(crate) fn text_command(words: &[String], window: u16) -> Option<Result<String, u32>> {
    let lower: Vec<String> = words.iter().map(|w| w.to_ascii_lowercase()).collect();
    let word = |i: usize| lower.get(i).map_or("", String::as_str);
    let after = |key: &str| lower.iter().skip(2).position(|w| w == key).and_then(|i| words.get(i + 3));
    if word(0) == "sysinfo" && is_device(word(1)) {
        return Some(if word(2) == "quantity" { Ok("1".into()) } else { Err(UNSUPPORTED_FUNCTION) });
    }
    if is_device(word(1)) {
        return Some(match word(0) {
            "capability" => text_capability(&lower),
            _ => Ok(String::new()), // the device without a film
        });
    }
    let name = words.get(1)?;
    if word(0) != "open" {
        let id = match id_of(name) {
            Some(id) => id,
            // a file that is not open is opened just to be played
            None if word(0) == "play" && is_film(name) => match open(name, name, (0, 0)) {
                Ok(id) => id,
                Err(error) => return Some(Err(error)),
            },
            None => return None,
        };
        return Some(film_command(id, words, &lower, window));
    }
    let (named, file) = match name.split_once('!') {
        Some((kind, file)) => (Some(kind), file),
        None => (after("type").map(String::as_str), name.as_str()),
    };
    if !named.map_or(is_film(file), is_device) {
        return None;
    }
    let style = match after("style").map(|w| w.to_ascii_lowercase()).as_deref() {
        Some("child") => WS_CHILD,
        Some("popup") => WS_POPUP,
        Some(number) => number.parse().unwrap_or(0),
        None => 0,
    };
    let parent = after("parent").and_then(|w| w.parse().ok()).unwrap_or(0);
    Some(open(file, after("alias").map_or(file, String::as_str), (style, parent)).map(|id| id.to_string()))
}

fn text_capability(lower: &[String]) -> Result<String, u32> {
    let item = match lower[2..].join(" ").as_str() {
        "device type" => return Ok("digitalvideo".into()),
        "can record" => 1,
        "has audio" => 2,
        "has video" => 3,
        "uses files" => 5,
        "compound device" => 6,
        "can eject" => 7,
        "can play" => 8,
        "can save" => 9,
        "can stretch" => 0x4001,
        "uses palettes" => 0x4006,
        "can reverse" => 0x4004,
        _ => return Err(UNSUPPORTED_FUNCTION),
    };
    capability(item).map(truth)
}

fn truth(value: u32) -> String {
    if value == 0 { "false" } else { "true" }.into()
}

/// The four numbers after "at".
fn rect_of(lower: &[String]) -> Result<Option<[i32; 4]>, u32> {
    let Some(at) = lower.iter().position(|w| w == "at") else { return Ok(None) };
    let numbers: Vec<i32> = lower[at + 1..].iter().map_while(|w| w.parse().ok()).collect();
    numbers.get(..4).and_then(|n| n.try_into().ok()).map(Some).ok_or(OUT_OF_RANGE)
}

fn film_command(id: u16, words: &[String], lower: &[String], window: u16) -> Result<String, u32> {
    let word = |i: usize| lower.get(i).map_or("", String::as_str);
    let has = |key: &str| lower.iter().skip(2).any(|w| w == key);
    let after = |key: &str| lower.iter().skip(2).position(|w| w == key).and_then(|i| lower.get(i + 3));
    let number = |key: &str| after(key).map(|n| n.parse::<u32>().map_err(|_| OUT_OF_RANGE)).transpose();
    let told = has("notify").then_some(window);
    let area = || match word(2) {
        "source" => Area::Source,
        "window" => Area::Window,
        _ => Area::Destination,
    };
    // these have only a window to tell, and sometimes a number, as the ones that are not written
    let simple = |message: u16, flags: u32, value: u32| {
        let parameters = [u32::from(window), value, 0, 0, 0];
        let flags = flags | if has("notify") { NOTIFY } else { 0 };
        command(id, message, flags, parameters.as_ptr() as usize as u32)
    };
    match word(0) {
        "play" => {
            play(id, number("from")?, number("to")?, has("repeat"), told)?;
            if has("wait") {
                wait_for(id);
            }
        }
        "stop" => simple(STOP, 0, 0)?,
        "pause" => simple(PAUSE, 0, 0)?,
        "resume" => simple(RESUME, 0, 0)?,
        "close" => simple(CLOSE, 0, 0)?,
        "realize" | "configure" | "setvideo" => {}
        "update" => simple(UPDATE, 0, 0)?,
        "cue" => match number("to")? {
            Some(to) => simple(CUE, TO, to)?,
            None => simple(CUE, 0, 0)?,
        },
        "seek" => match after("to").map(String::as_str) {
            Some("start") => simple(SEEK, 0x100, 0)?,
            Some("end") => simple(SEEK, 0x200, 0)?,
            Some(to) => simple(SEEK, TO, to.parse().map_err(|_| OUT_OF_RANGE)?)?,
            None => return Err(OUT_OF_RANGE),
        },
        "step" => {
            let count = number("by")?.unwrap_or(1);
            simple(STEP, 0x2_0000 | if has("reverse") { 0x1_0000 } else { 0 }, count)?;
        }
        "set" if has("format") => {
            let format = if has("frames") {
                Format::Frames
            } else if has("ms") || has("milliseconds") {
                Format::Milliseconds
            } else {
                return Err(BAD_TIME_FORMAT);
            };
            with(id, |f| set_format(f, format as u32))?;
        }
        "set" | "setaudio" if has("on") || has("off") => {
            if word(0) == "setaudio" || has("audio") {
                with(id, |f| {
                    set_sound(f, has("on"));
                    Ok(())
                })?;
            }
        }
        "set" => {}
        "setaudio" => {
            if let Some(volume) = after("to").filter(|_| has("volume")) {
                let volume: u32 = volume.parse().map_err(|_| OUT_OF_RANGE)?;
                with(id, |f| {
                    set_volume(f, volume);
                    Ok(())
                })?;
            }
        }
        "put" => put(id, area(), rect_of(lower)?)?,
        "where" => {
            let [x, y, w, h] = place(id, area(), has("max"))?;
            return Ok(format!("{x} {y} {w} {h}"));
        }
        "window" => {
            if let Some(handle) = after("handle") {
                set_window(id, handle.parse().unwrap_or(0))?;
            }
            if let Some(text) = lower.iter().skip(2).position(|w| w == "text").and_then(|i| words.get(i + 3)) {
                user32::set_text(window_of(id)?, text.clone());
            }
            if let Some(how) = after("state") {
                let how = match how.as_str() {
                    "hide" => 0,
                    "minimize" | "iconic" => 6,
                    "maximize" | "maximized" => 3,
                    "restore" | "normal" => 9,
                    _ => 5,
                };
                show(id, how)?;
            }
        }
        "capability" => return text_capability(lower),
        "status" => return text_status(id, lower),
        _ => return Err(UNRECOGNIZED_COMMAND),
    }
    Ok(String::new())
}

fn text_status(id: u16, lower: &[String]) -> Result<String, u32> {
    let what: Vec<&str> = lower[2..].iter().map(String::as_str).filter(|w| !matches!(*w, "wait" | "notify")).collect();
    let item = match what[..] {
        ["length", ..] => LENGTH,
        ["position" | "start", ..] => POSITION,
        ["mode"] => MODE,
        ["ready"] => READY,
        ["media", "present"] => MEDIA,
        ["time", "format"] => FORMAT,
        ["number", "of", "tracks"] => TRACKS,
        ["current", "track"] => TRACK,
        ["window", "handle"] => return window_of(id).map(|window| window.to_string()),
        ["window", "visible"] => 0x4021,
        ["speed"] => 0x4003,
        ["frame", "rate"] | ["nominal", "frame", "rate"] => 0x400E,
        ["audio"] => 0x4014,
        ["video"] => 0x4018,
        ["volume"] => 0x4019,
        ["forward"] => 0x402C,
        _ => return Err(UNSUPPORTED_FUNCTION),
    };
    let value = ask(id, item, what.contains(&"start"))?;
    Ok(match item {
        MODE => match value {
            MODE_PLAY => "playing",
            MODE_PAUSE => "paused",
            _ => "stopped",
        }
        .into(),
        FORMAT => if value == Format::Frames as u32 { "frames" } else { "milliseconds" }.into(),
        READY | MEDIA | 0x4021 | 0x402C => truth(value),
        0x4014 | 0x4018 => if value == 0 { "off" } else { "on" }.into(),
        _ => value.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(command: &str) -> Vec<String> {
        command.split(' ').map(String::from).collect()
    }

    fn say(command: &str) -> Result<String, u32> {
        text_command(&words(command), 0).expect("a command for a film")
    }

    #[test]
    fn a_film_is_asked_and_moved_with_words() {
        let id = add(Film::new(crate::multimedia::film::tests::film(b"CRAM")).unwrap(), "words", (0, 0));
        assert_eq!(id_of("WORDS"), Some(id));
        assert_eq!(say("status words length"), Ok("4".into()));
        assert_eq!(say("seek words to 3"), Ok(String::new()));
        assert_eq!(say("set words time format ms"), Ok(String::new()));
        assert_eq!(say("status words position"), Ok("1500".into()));
        assert_eq!(say("status words length"), Ok("2000".into()));
        assert_eq!(say("seek words to 2500"), Err(OUT_OF_RANGE));
        assert_eq!(say("put words destination at 10 20 30 40"), Ok(String::new()));
        assert_eq!(say("where words destination"), Ok("10 20 30 40".into()));
        assert_eq!(say("where words source"), Ok("0 0 4 4".into()));
        assert_eq!(say("put words destination at 10 20"), Err(OUT_OF_RANGE));
        assert_eq!(say("status words mode"), Ok("stopped".into()));
        assert!(text_command(&words("play another.mid"), 0).is_none());
        FILMS.lock().unwrap().retain(|f| f.id != id);
    }

    #[test]
    fn a_film_goes_on_from_where_it_paused_and_ends() {
        let id = add(Film::new(crate::multimedia::film::tests::film(b"CRAM")).unwrap(), "paused", (0, 0));
        let mode = || with(id, |f| f.status(MODE, false));
        // without a window, nothing is drawn; the clock of the tests does not have to advance
        with(id, |f| f.play(Some(3), None, false, None)).unwrap();
        with(id, |f| {
            f.pause();
            Ok(())
        })
        .unwrap();
        assert_eq!((mode(), with(id, |f| Ok(f.now()))), (Ok(MODE_PAUSE), Ok(3)));
        with(id, |f| {
            f.resume();
            assert!(matches!(f.state, State::Playing(p) if p.until == 4));
            f.at = 4;
            f.start(4, Playing { since: 0, from: 3, until: 4, repeats: false, told: None });
            f.advance();
            Ok(())
        })
        .unwrap();
        assert_eq!((mode(), with(id, |f| Ok(f.now()))), (Ok(MODE_STOP), Ok(4)));
        FILMS.lock().unwrap().retain(|f| f.id != id);
    }
}
