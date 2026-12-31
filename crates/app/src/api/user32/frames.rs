//! Windows as Windows has them: with frames, one over the other, each part painted when it is seen again, and the mouse
//! for the one under it. Only for programs with dialog boxes that they draw by themselves (`learn_of`), and while a game
//! that draws with GDI shows a box (`over_game`): otherwise a game fills the screen with one window, and counts on that
//! simpler way.

use std::sync::atomic::{AtomicBool, Ordering};

use wintux_core::dialog;
use wintux_core::text::decode;

use super::places::screen_size;
use super::queue::send;
use super::thread;
use crate::api::error::{Error, FALSE, TRUE, success};
use crate::api::gdi32::{self, Sight};
use crate::guest::Address;
use crate::messages::{
    Filter, Message, WM_ACTIVATE, WM_ACTIVATEAPP, WM_CLOSE, WM_DESTROY, WM_ENABLE, WM_ERASEBKGND, WM_KILLFOCUS,
    WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOVE, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WM_QUIT, WM_SETFOCUS, WM_SHOWWINDOW,
    WM_SIZE, WM_SYSCOMMAND, WM_SYSKEYDOWN, WS_CHILD, WS_DISABLED, WS_VISIBLE, pair,
};
use crate::state;
use crate::window;

const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_BORDER: u32 = 0x0080_0000;
const WS_DLGFRAME: u32 = 0x0040_0000;
const WS_THICKFRAME: u32 = 0x0004_0000;
const WS_EX_CLIENTEDGE: u32 = 0x200;
const WM_NCCALCSIZE: u32 = 0x83;
const WM_NCPAINT: u32 = 0x85;
const WM_NCACTIVATE: u32 = 0x86;
const WM_MOUSEACTIVATE: u32 = 0x21;
pub const WM_WINDOWPOSCHANGING: u32 = 0x46;
const WM_WINDOWPOSCHANGED: u32 = 0x47;
/// From a message of the mouse inside a window to the one of the same in its frame.
const TO_FRAME: u32 = 0x160;
const IN_TITLE: u32 = 2;
const IN_CLOSE: u32 = 20;
const INSIDE: u32 = 1;
const NOWHERE_HERE: u32 = u32::MAX;
const TITLE_HEIGHT: i32 = 19;
const MAXIMIZED: u32 = 3;

pub fn is_whole() -> bool {
    state::get().windows().is_whole
}

/// A library is in memory. When it has a box that the program draws by itself, all the windows are whole.
pub fn learn_of(module: u32) {
    if is_whole() {
        return;
    }
    let names = state::get().modules().resource_numbers(module, dialog::KIND);
    let is_drawn =
        |name: u32| super::boxes::template_of(module, name).is_ok_and(|(_, whole)| whole.is_drawn_by_program());
    if names.into_iter().any(is_drawn) {
        super::boxes::register_classes();
        state::get().windows().is_whole = true;
    }
}

/// While it exists, the windows are whole, and the boxes stay inside the window of the game.
pub struct OverGame(());

static IS_OVER_GAME: AtomicBool = AtomicBool::new(false);

/// Makes the windows whole for a box over the picture of the game. `None` when they already are, or when nothing would
/// be seen: without a window of the game, without a screen, or when DirectDraw has it.
pub fn over_game() -> Option<OverGame> {
    if !window::is_shown() || super::painting::uses_direct_draw() {
        return None;
    }
    {
        let mut windows = state::get().windows();
        if windows.is_whole || windows.only_place().is_none() {
            return None;
        }
        // The orders of another time: now they are as the windows were made.
        for handle in windows.all() {
            if let Some(window) = windows.get(handle) {
                window.whole = crate::messages::Whole::default();
            }
        }
        windows.is_whole = true;
    }
    IS_OVER_GAME.store(true, Ordering::Relaxed);
    super::boxes::register_classes();
    follow();
    Some(OverGame(()))
}

impl Drop for OverGame {
    fn drop(&mut self) {
        super::boxes::forget_classes();
        IS_OVER_GAME.store(false, Ordering::Relaxed);
        state::get().windows().is_whole = false;
        // What the game keeps draws on all of its windows again.
        gdi32::change_sights(|window, _| Some((super::painting::drawn_place(window)?, Sight::default())));
        super::painting::paint_all();
    }
}

/// The nearest place where a box is inside the window of the game: the rest of the screen is not shown.
pub fn inside_game([x, y, width, height]: [i32; 4]) -> (i32, i32) {
    let place = if IS_OVER_GAME.load(Ordering::Relaxed) { state::get().windows().widest_place() } else { None };
    let Some([left, top, right, bottom]) = place else { return (x, y) };
    (x.clamp(left, (right - width).max(left)), y.clamp(top, (bottom - height).max(top)))
}

/// How wide the usual frame of a window is on each side.
pub fn usual_frame(style: u32, extended_style: u32) -> [i32; 4] {
    let mut side = if style & WS_THICKFRAME != 0 {
        4
    } else if style & WS_DLGFRAME != 0 {
        3
    } else {
        i32::from(style & WS_BORDER != 0)
    };
    if extended_style & WS_EX_CLIENTEDGE != 0 {
        side += 2;
    }
    [side, side + if style & WS_CAPTION == WS_CAPTION { TITLE_HEIGHT } else { 0 }, side, side]
}

/// Asks the window how wide its frame is, which programs that draw their own change.
pub fn measure_frame(window: u32) {
    let Some([left, top, right, bottom]) = outer_place(window) else { return };
    let (width, height) = (right - left, bottom - top);
    let measure = || -> Result<[i32; 4], Error> {
        let place = state::get().heaps().take(64)?;
        Address(place).write_numbers(&[left, top, right, bottom].map(i32::cast_unsigned))?;
        send(window, WM_NCCALCSIZE, 0, place);
        let inner = Address(place).read_numbers::<4>()?.map(u32::cast_signed);
        state::get().heaps().give_back(place);
        Ok(inner)
    };
    if let Ok([x, y, end_x, end_y]) = measure() {
        let frame = [
            (x - left).clamp(0, width),
            (y - top).clamp(0, height),
            (right - end_x).clamp(0, width),
            (bottom - end_y).clamp(0, height),
        ];
        if let Some(window) = state::get().windows().get(window) {
            window.whole.frame = frame;
        }
    }
}

/// The place of the whole window, as its parent counts it.
fn outer_place(window: u32) -> Option<[i32; 4]> {
    state::get().windows().get(window).map(|found| [found.x, found.y, found.x + found.width, found.y + found.height])
}

fn common(first: [i32; 4], second: [i32; 4]) -> Option<[i32; 4]> {
    let both = [first[0].max(second[0]), first[1].max(second[1]), first[2].min(second[2]), first[3].min(second[3])];
    (both[0] < both[2] && both[1] < both[3]).then_some(both)
}

/// Where a window is drawn, and what is seen of it.
fn sight(handle: u32, has_frame: bool) -> Option<([i32; 4], Sight)> {
    let mut windows = state::get().windows();
    let place = if has_frame { windows.place(handle)? } else { windows.inner_place(handle)? };
    let mut covers = Vec::new();
    let mut limits = place;
    if !windows.is_seen(handle) {
        return Some((place, Sight { limits: Some([0; 4]), covers, has_frame }));
    }
    let style = windows.get(handle)?.style;
    let visible = |windows: &mut crate::messages::Windows, list: Vec<u32>| -> Vec<[i32; 4]> {
        let shown: Vec<u32> = list
            .into_iter()
            .filter(|&other| windows.get(other).is_some_and(|window| window.style & WS_VISIBLE != 0))
            .collect();
        shown.into_iter().filter_map(|other| windows.place(other)).collect()
    };
    if style & WS_CLIPCHILDREN != 0 {
        let inside = windows.children(handle);
        covers.extend(visible(&mut windows, inside));
    }
    let mut current = handle;
    loop {
        let (style, parent) = windows.get(current).map(|window| (window.style, window.parent))?;
        let is_inside = style & WS_CHILD != 0 && parent != 0;
        if !is_inside || style & WS_CLIPSIBLINGS != 0 {
            let beside = if is_inside { windows.children(parent) } else { windows.of_screen() };
            let front = beside.into_iter().skip_while(|&other| other != current).skip(1).collect();
            covers.extend(visible(&mut windows, front));
        }
        if !is_inside {
            break;
        }
        limits = common(limits, windows.inner_place(parent)?).unwrap_or([0; 4]);
        current = parent;
    }
    covers.retain(|&cover| common(cover, limits).is_some());
    Some((place, Sight { limits: Some(limits), covers, has_frame }))
}

/// A context for the inside of a window, or for all of it.
pub fn context(window: u32, has_frame: bool) -> Option<u32> {
    let (place, sight) = sight(window, has_frame)?;
    Some(gdi32::sight_context(window, place, sight))
}

pub fn follow() {
    gdi32::change_sights(sight);
}

/// All or a part of the inside of a window has to be painted, and what is inside of it too.
pub fn invalidate(handle: u32, part: Option<[i32; 4]>, is_erased: bool) {
    let mut windows = state::get().windows();
    let Some(place) = windows.inner_place(handle) else { return };
    let whole = [0, 0, place[2] - place[0], place[3] - place[1]];
    let Some(part) = common(part.unwrap_or(whole), whole) else { return };
    let Some(window) = windows.get(handle) else { return };
    add_update(window, part, is_erased);
    if window.style & WS_CLIPCHILDREN != 0 {
        return;
    }
    let on_screen = [part[0] + place[0], part[1] + place[1], part[2] + place[0], part[3] + place[1]];
    for inside in windows.inside(handle) {
        spoil(&mut windows, inside, on_screen);
    }
}

fn add_update(window: &mut crate::messages::Window, part: [i32; 4], is_erased: bool) {
    let old = window.whole.update.filter(|_| window.needs_paint).unwrap_or(part);
    window.whole.update = Some([old[0].min(part[0]), old[1].min(part[1]), old[2].max(part[2]), old[3].max(part[3])]);
    window.whole.needs_erase |= is_erased;
    window.needs_paint = true;
}

/// What a window shows in this place of the screen is lost.
fn spoil(windows: &mut crate::messages::Windows, handle: u32, area: [i32; 4]) {
    let (Some(outer), Some(inner)) = (windows.place(handle), windows.inner_place(handle)) else { return };
    let Some(window) = windows.get(handle) else { return };
    if window.style & WS_VISIBLE == 0 || common(outer, area).is_none() {
        return;
    }
    window.whole.needs_frame |= outer != inner;
    match common(inner, area) {
        Some([left, top, right, bottom]) => {
            add_update(window, [left - inner[0], top - inner[1], right - inner[0], bottom - inner[1]], true);
        }
        // Only for its frame.
        None => window.needs_paint |= outer != inner,
    }
}

/// Something that was in this place of the screen is not there now: all that is there is painted again.
pub fn expose(area: [i32; 4]) {
    let mut windows = state::get().windows();
    let shown: Vec<u32> = windows.visible().into_iter().filter(|&handle| windows.is_seen(handle)).collect();
    let (width, height) = {
        let mode = state::get().display().mode;
        (mode.width.cast_signed(), mode.height.cast_signed())
    };
    let Some(area) = common(area, [0, 0, width, height]) else { return };
    let is_covered =
        shown.iter().filter_map(|&handle| windows.place(handle)).any(|place| common(place, area) == Some(area));
    for handle in shown {
        spoil(&mut windows, handle, area);
    }
    drop(windows);
    if !is_covered {
        // The desktop, which here is black.
        const BLACK_BRUSH: u32 = 0x0100_0004;
        let context = gdi32::sight_context(0, [0, 0, width, height], Sight::default());
        let _ = gdi32::fill_rect(context, area, BLACK_BRUSH);
        gdi32::release_context(context);
    }
}

/// `BeginPaint`: the frame when it needs it, the background, and a context for the part to paint. Returns the context,
/// whether the background is still to be painted, and the part.
pub fn begin_paint(handle: u32) -> Option<(u32, bool, [i32; 4])> {
    let (part, needs_frame, needs_erase) = {
        let mut windows = state::get().windows();
        let window = windows.get(handle)?;
        const ALL: [i32; 4] = [0, 0, i32::MAX, i32::MAX];
        let update = window.whole.update.take();
        let part = if window.needs_paint { update.unwrap_or(ALL) } else { [0; 4] };
        window.needs_paint = false;
        let needs = &mut window.whole;
        (part, std::mem::take(&mut needs.needs_frame), std::mem::take(&mut needs.needs_erase))
    };
    if needs_frame {
        send(handle, WM_NCPAINT, 1, 0);
    }
    let context = context(handle, false)?;
    let [left, top, right, bottom] = state::get().windows().inner_place(handle)?;
    let part = common(part, [0, 0, right - left, bottom - top]).unwrap_or([0; 4]);
    gdi32::cut_context(context, part);
    let is_left = needs_erase && send(handle, WM_ERASEBKGND, context, 0) == 0;
    Some((context, is_left, part))
}

/// The window does not paint: what it did not do is done as Windows does.
pub fn paint_nothing(handle: u32) {
    if let Some((context, ..)) = begin_paint(handle) {
        gdi32::release_context(context);
    }
}

pub fn validate(handle: u32) {
    if let Some(window) = state::get().windows().get(handle) {
        window.needs_paint = false;
        window.whole.update = None;
        window.whole.needs_erase = false;
    }
}

/// Paints now a window that needs it, and those inside it.
pub fn update(handle: u32) {
    let all = {
        let windows = state::get().windows();
        [vec![handle], windows.inside(handle)].concat()
    };
    for window in all {
        let needs_paint = {
            let mut windows = state::get().windows();
            windows.is_seen(window) && windows.get(window).is_some_and(|window| window.needs_paint)
        };
        if needs_paint {
            send(window, WM_PAINT, 0, 0);
        }
    }
}

const SAME_SIZE: u32 = 0x1;
const SAME_PLACE: u32 = 0x2;
const SAME_ORDER: u32 = 0x4;
const NO_PAINT: u32 = 0x8;
const NOT_ACTIVE: u32 = 0x10;
const NEW_FRAME: u32 = 0x20;
const SHOW: u32 = 0x40;
const HIDE: u32 = 0x80;

/// `SetWindowPos`.
pub fn set_place(handle: u32, after: u32, [x, y, width, height]: [i32; 4], flags: u32) -> i32 {
    let Some(old) = outer_place(handle) else { return success(Err(Error::INVALID_WINDOW_HANDLE)) };
    let old_size = (old[2] - old[0], old[3] - old[1]);
    let mut wanted =
        [handle, after, x.cast_unsigned(), y.cast_unsigned(), width.cast_unsigned(), height.cast_unsigned()]
            .into_iter()
            .chain([flags])
            .collect::<Vec<u32>>();
    if flags & SAME_PLACE != 0 {
        wanted[2..4].copy_from_slice(&[old[0], old[1]].map(i32::cast_unsigned));
    }
    if flags & SAME_SIZE != 0 {
        wanted[4..6].copy_from_slice(&[old_size.0, old_size.1].map(i32::cast_unsigned));
    }
    let Ok(place) = state::get().heaps().take(28) else { return FALSE };
    let told = Address(place).write_numbers(&wanted).map(|()| send(handle, WM_WINDOWPOSCHANGING, 0, place));
    let Ok([_, after, x, y, width, height, flags]) = told.and_then(|_| Address(place).read_numbers()) else {
        state::get().heaps().give_back(place);
        return FALSE;
    };
    let [x, y, width, height] = [x, y, width, height].map(u32::cast_signed);
    let (width, height) = (width.max(0), height.max(0));
    let before = state::get().windows().place(handle);
    let (was_visible, order) = {
        let mut windows = state::get().windows();
        let Some(window) = windows.get(handle) else { return FALSE };
        let (was_visible, order) = (window.style & WS_VISIBLE != 0, window.whole.order);
        if flags & SAME_PLACE == 0 {
            (window.x, window.y) = (x, y);
        }
        if flags & SAME_SIZE == 0 {
            (window.width, window.height) = (width, height);
        }
        if flags & SHOW != 0 {
            window.style |= WS_VISIBLE;
        } else if flags & HIDE != 0 {
            window.style &= !WS_VISIBLE;
        }
        if flags & SAME_ORDER == 0 {
            place_after(&mut windows, handle, after);
        }
        (was_visible, order)
    };
    let is_moved = outer_place(handle).is_some_and(|new| (new[0], new[1]) != (old[0], old[1]));
    let is_sized = outer_place(handle).is_some_and(|new| (new[2] - new[0], new[3] - new[1]) != old_size);
    if is_sized || flags & NEW_FRAME != 0 {
        measure_frame(handle);
    }
    follow();
    let is_visible = state::get().windows().get(handle).is_some_and(|window| window.style & WS_VISIBLE != 0);
    let is_reordered = state::get().windows().get(handle).is_some_and(|window| window.whole.order != order);
    let has_changed = is_moved || is_sized || is_reordered || was_visible != is_visible || flags & NEW_FRAME != 0;
    if has_changed && flags & NO_PAINT == 0 {
        let after = state::get().windows().place(handle);
        if was_visible && let Some(area) = before {
            expose(area);
        }
        if is_visible && let Some(area) = after.filter(|_| after != before || !was_visible) {
            expose(area);
        }
    }
    if is_visible && !was_visible && flags & NOT_ACTIVE == 0 || is_visible && flags & (NOT_ACTIVE | SAME_ORDER) == 0 {
        activate(handle);
    }
    let changed = [handle, after, x.cast_unsigned(), y.cast_unsigned(), width.cast_unsigned(), height.cast_unsigned()];
    let is_same = |is_changed: bool, flag: u32| if is_changed { 0 } else { flag };
    let told = flags & !(SAME_SIZE | SAME_PLACE) | is_same(is_sized, SAME_SIZE) | is_same(is_moved, SAME_PLACE);
    if Address(place).write_numbers(&[&changed[..], &[told]].concat()).is_ok() {
        send(handle, WM_WINDOWPOSCHANGED, 0, place);
    }
    state::get().heaps().give_back(place);
    if was_visible && !is_visible {
        leave(handle);
    }
    TRUE
}

/// Gives a window its own size again, which it may change.
pub fn measure_again(handle: u32) {
    if let Some([left, top, right, bottom]) = outer_place(handle) {
        set_place(handle, 0, [left, top, right - left, bottom - top], SAME_PLACE | SAME_ORDER | NOT_ACTIVE);
    }
}

/// Puts a window right behind another one, or in the place that a small number means.
fn place_after(windows: &mut crate::messages::Windows, handle: u32, after: u32) {
    const BEHIND_ALL: u32 = 1;
    let is_owned = |windows: &mut crate::messages::Windows, other: u32| {
        windows.get(other).is_some_and(|window| window.whole.owner == handle)
    };
    match after {
        BEHIND_ALL => windows.put(handle, false),
        // In front, with those that it owns before it.
        0 | u32::MAX | 0xFFFF_FFFE => raise(windows, handle),
        _ => {
            let Some(order) = windows.get(after).map(|window| window.whole.order) else { return };
            for other in windows.all() {
                if let Some(window) = windows.get(other).filter(|window| window.whole.order >= order) {
                    window.whole.order += 1;
                }
            }
            if let Some(window) = windows.get(handle) {
                window.whole.order = order;
            }
        }
    }
    let owned: Vec<u32> = windows.of_screen().into_iter().filter(|&other| is_owned(windows, other)).collect();
    for other in owned {
        windows.put(other, true);
    }
}

fn raise(windows: &mut crate::messages::Windows, handle: u32) {
    windows.put(handle, true);
    let owned: Vec<u32> = windows
        .of_screen()
        .into_iter()
        .filter(|&other| windows.get(other).is_some_and(|window| window.whole.owner == handle))
        .collect();
    for other in owned {
        raise(windows, other);
    }
}

/// `ShowWindow`. Returns whether it was visible.
pub fn show(handle: u32, command: u32) -> bool {
    const HIDE_IT: u32 = 0;
    const RESTORE: [u32; 3] = [1, 9, 10];
    const WITHOUT_ACTIVE: [u32; 3] = [4, 7, 8];
    let found = {
        let mut windows = state::get().windows();
        windows.get(handle).map(|window| {
            (
                window.style,
                window.whole.shown_as,
                window.whole.restored,
                [window.x, window.y, window.width, window.height],
            )
        })
    };
    let Some((style, shown_as, restored, place)) = found else { return false };
    let was_visible = style & WS_VISIBLE != 0;
    let is_visible = command != HIDE_IT;
    if was_visible != is_visible {
        send(handle, WM_SHOWWINDOW, is_visible.into(), 0);
    }
    let (width, height) = screen_size();
    let (new, as_now) = match command {
        MAXIMIZED if shown_as != MAXIMIZED => (Some([0, 0, width, height]), MAXIMIZED),
        command if RESTORE.contains(&command) && shown_as != 0 => (Some(restored), 0),
        _ => (None, shown_as),
    };
    if let Some(window) = state::get().windows().get(handle) {
        const WS_MAXIMIZE: u32 = 0x0100_0000;
        window.whole.shown_as = as_now;
        window.style = window.style & !WS_MAXIMIZE | if as_now == MAXIMIZED { WS_MAXIMIZE } else { 0 };
        if new.is_some() && as_now == MAXIMIZED {
            window.whole.restored = place;
        }
    }
    let quiet = if WITHOUT_ACTIVE.contains(&command) || style & WS_CHILD != 0 { NOT_ACTIVE | SAME_ORDER } else { 0 };
    let flags = if is_visible { SHOW | quiet } else { HIDE | NOT_ACTIVE | SAME_ORDER };
    match new {
        Some(place) => set_place(handle, 0, place, flags | NEW_FRAME),
        None => set_place(handle, 0, [0; 4], flags | SAME_PLACE | SAME_SIZE),
    };
    if is_visible && !was_visible {
        let Some([left, top, right, bottom]) = state::get().windows().inner_place(handle) else { return false };
        send(handle, WM_SIZE, if as_now == MAXIMIZED { 2 } else { 0 }, pair(right - left, bottom - top));
        send(handle, WM_MOVE, 0, pair(left, top));
    }
    was_visible
}

/// The window is not seen any more: another one is the active one, and the keyboard goes to it.
fn leave(handle: u32) {
    let (is_active, next, focus_parent) = {
        let mut windows = state::get().windows();
        let owner = windows.get(handle).map_or(0, |window| window.whole.owner);
        let is_usable = |windows: &mut crate::messages::Windows, other: u32| {
            other != handle
                && windows.get(other).is_some_and(|window| {
                    window.style & (WS_VISIBLE | WS_DISABLED) == WS_VISIBLE && window.width > 0 && window.height > 0
                })
        };
        let next = if is_usable(&mut windows, owner) {
            Some(owner)
        } else {
            windows.of_screen().into_iter().rev().find(|&other| is_usable(&mut windows, other))
        };
        let lost = windows.focus.is_some_and(|focus| focus == handle || windows.inside(handle).contains(&focus));
        let parent = windows.get(handle).filter(|window| window.style & WS_CHILD != 0).map(|window| window.parent);
        if windows.capture.is_some_and(|capture| capture == handle || windows.inside(handle).contains(&capture)) {
            windows.capture = None;
        }
        (windows.active == Some(handle), next, parent.filter(|_| lost))
    };
    if is_active {
        match next {
            Some(next) => activate(next),
            None => {
                let mut windows = state::get().windows();
                windows.active = None;
                windows.focus = None;
            }
        }
    } else if let Some(parent) = focus_parent {
        focus(parent);
    }
}

/// The window comes to the front and receives the keyboard.
pub fn activate(handle: u32) {
    let handle = state::get().windows().outermost(handle);
    let (old, old_focus, is_first) = {
        let mut windows = state::get().windows();
        let Some(window) = windows.get(handle) else { return };
        if window.style & (WS_DISABLED | WS_VISIBLE) != WS_VISIBLE {
            return;
        }
        let old = windows.active;
        if old == Some(handle) {
            return;
        }
        raise(&mut windows, handle);
        (old, windows.focus, old.is_none())
    };
    follow();
    if let Some(old) = old {
        send(old, WM_NCACTIVATE, 0, handle);
        send(old, WM_ACTIVATE, 0, handle);
    }
    {
        let mut windows = state::get().windows();
        windows.active = Some(handle);
        windows.focus = None;
    }
    if let Some(focus) = old_focus.or(old) {
        send(focus, WM_KILLFOCUS, handle, 0);
    }
    if is_first {
        send(handle, WM_ACTIVATEAPP, 1, 0);
    }
    let place = state::get().windows().place(handle);
    if let Some(place) = place {
        expose(place);
    }
    send(handle, WM_NCACTIVATE, 1, old.unwrap_or(0));
    send(handle, WM_ACTIVATE, 1, old.unwrap_or(0));
    // The box chooses which of its controls has the keyboard. Otherwise it is the window itself.
    let has_focus = state::get().windows().focus.is_some();
    if !has_focus && state::get().windows().active == Some(handle) {
        send(handle, WM_SETFOCUS, old_focus.or(old).unwrap_or(0), 0);
    }
}

/// The keyboard goes to a window or a control. Returns who had it.
pub fn focus(handle: u32) -> u32 {
    let (outer, is_usable) = {
        let mut windows = state::get().windows();
        let outer = windows.outermost(handle);
        (outer, handle == 0 || windows.get(handle).is_some_and(|window| window.style & WS_DISABLED == 0))
    };
    let old = super::focus::get_focus();
    if !is_usable || old == handle {
        return old;
    }
    if handle != 0 && state::get().windows().active != Some(outer) {
        activate(outer);
    }
    {
        let mut windows = state::get().windows();
        windows.focus = (handle != 0 && handle != outer).then_some(handle);
    }
    send(old, WM_KILLFOCUS, handle, 0);
    send(handle, WM_SETFOCUS, old, 0);
    old
}

/// `EnableWindow`: returns whether it was disabled.
pub fn enable(handle: u32, is_enabled: bool) -> i32 {
    let was_disabled = {
        let mut windows = state::get().windows();
        let Some(window) = windows.get(handle) else { return FALSE };
        let was_disabled = window.style & WS_DISABLED != 0;
        window.style = window.style & !WS_DISABLED | if is_enabled { 0 } else { WS_DISABLED };
        was_disabled
    };
    if was_disabled == is_enabled {
        if !is_enabled && state::get().windows().focus == Some(handle) {
            focus(0);
        }
        send(handle, WM_ENABLE, is_enabled.into(), 0);
    }
    was_disabled.into()
}

/// `DestroyWindow`: also those that it owns, and those inside it.
pub fn destroy(handle: u32) {
    let owned: Vec<u32> = {
        let mut windows = state::get().windows();
        let all = windows.all();
        all.into_iter().filter(|&other| windows.get(other).is_some_and(|window| window.whole.owner == handle)).collect()
    };
    owned.into_iter().for_each(destroy);
    show(handle, 0);
    tell_end(handle, WM_DESTROY);
    tell_end(handle, WM_NCDESTROY);
    let all = [state::get().windows().inside(handle), vec![handle]].concat();
    for window in all {
        super::boxes::forget(window);
        state::get().windows().remove(window);
    }
}

fn tell_end(handle: u32, number: u32) {
    let inside = state::get().windows().children(handle);
    if number == WM_DESTROY {
        send(handle, number, 0, 0);
    }
    inside.into_iter().for_each(|window| tell_end(window, number));
    if number != WM_DESTROY {
        send(handle, number, 0, 0);
    }
}

/// Before the program receives a message of the mouse: which part of the window it is of, as the window says, and the
/// window that it activates. A message for the frame is another one. Returns the message, and the part.
pub fn route(mut message: Message, is_removed: bool) -> (Message, u32) {
    if !(WM_MOUSEMOVE..=WM_MBUTTONUP).contains(&message.number) || state::get().windows().capture.is_some() {
        return (message, INSIDE);
    }
    let place = pair(message.pointer.0, message.pointer.1);
    let mut part = send(message.window, WM_NCHITTEST, 0, place);
    while part == NOWHERE_HERE {
        // The one behind it there, or the one that they are in.
        let Some(next) = state::get().windows().below_at(message.window, message.pointer) else {
            part = INSIDE;
            break;
        };
        message.window = next;
        let corner = state::get().windows().inner_place(next).unwrap_or_default();
        message.second = pair(message.pointer.0 - corner[0], message.pointer.1 - corner[1]);
        part = send(next, WM_NCHITTEST, 0, place);
    }
    let is_press = matches!((message.number - WM_MOUSEMOVE) % 3, 1) && message.number > WM_MOUSEMOVE;
    if is_press && is_removed {
        let outer = state::get().windows().outermost(message.window);
        const WITHOUT_ACTIVE: [u32; 2] = [3, 4];
        let answer =
            send(message.window, WM_MOUSEACTIVATE, outer, pair(part.cast_signed(), message.number.cast_signed()));
        if !WITHOUT_ACTIVE.contains(&answer) {
            activate(outer);
        }
    }
    if part != INSIDE {
        message.number -= TO_FRAME;
        message.first = part;
        message.second = place;
    }
    (message, part)
}

/// What Windows does with the messages of frames and places. `None` for the other ones.
pub fn answer(handle: u32, number: u32, first: u32, second: u32) -> Option<u32> {
    const WM_NCLBUTTONDOWN: u32 = 0xA1;
    const WM_NCLBUTTONDBLCLK: u32 = 0xA3;
    const TITLE_BUTTONS: [(u32, u32); 3] = [(IN_CLOSE, SC_CLOSE), (8, SC_MINIMIZE), (9, SC_MAXIMIZE)];
    Some(match number {
        WM_NCCALCSIZE => {
            let (style, extended_style) = {
                let mut windows = state::get().windows();
                windows.get(handle).map(|window| (window.style, window.extended_style))?
            };
            let frame = usual_frame(style, extended_style);
            let [left, top, right, bottom] = Address(second).read_numbers().ok()?.map(u32::cast_signed);
            let inner = [left + frame[0], top + frame[1], right - frame[2], bottom - frame[3]];
            let _ = Address(second).write_numbers(&inner.map(i32::cast_unsigned));
            0
        }
        WM_NCHITTEST => {
            let (x, y) = point(second);
            let windows = state::get().windows();
            let ([left, top, right, bottom], outer) = (windows.inner_place(handle)?, windows.place(handle)?);
            if (left..right).contains(&x) && (top..bottom).contains(&y) {
                INSIDE
            } else if (outer[1]..top).contains(&y) && top - outer[1] >= TITLE_HEIGHT {
                let [button, _, end, _] = close_button([left, top, right, bottom]);
                let style = windows.style(handle)?;
                if has_close_button(style) && (button..end).contains(&x) { IN_CLOSE } else { IN_TITLE }
            } else {
                const IN_BORDER: u32 = 18;
                IN_BORDER
            }
        }
        WM_NCPAINT => {
            paint_frame(handle);
            0
        }
        WM_NCACTIVATE => {
            paint_frame(handle);
            1
        }
        WM_PAINT => {
            paint_nothing(handle);
            0
        }
        // Alt and F4.
        WM_SYSKEYDOWN if first == 0x73 => {
            let outer = state::get().windows().outermost(handle);
            send(outer, WM_SYSCOMMAND, SC_CLOSE, 0);
            0
        }
        // The colors of the controls: white for the ones to write in and the lists, and gray for the others.
        0x133 | 0x134 => gdi32::box_colors(first),
        0x132 | 0x135..=0x138 => 16,
        WM_WINDOWPOSCHANGING => 0,
        WM_WINDOWPOSCHANGED => {
            let flags = Address(second).after(24).and_then(Address::read_u32).unwrap_or(SAME_SIZE | SAME_PLACE);
            let [left, top, right, bottom] = state::get().windows().inner_place(handle)?;
            let parent = {
                let mut windows = state::get().windows();
                let parent =
                    windows.get(handle).filter(|window| window.style & WS_CHILD != 0).map(|window| window.parent);
                parent.and_then(|parent| windows.inner_place(parent)).unwrap_or_default()
            };
            if flags & SAME_PLACE == 0 {
                send(handle, WM_MOVE, 0, pair(left - parent[0], top - parent[1]));
            }
            if flags & SAME_SIZE == 0 {
                let shown = state::get().windows().get(handle).map_or(0, |window| window.whole.shown_as);
                send(handle, WM_SIZE, if shown == MAXIMIZED { 2 } else { 0 }, pair(right - left, bottom - top));
            }
            0
        }
        WM_MOUSEACTIVATE => {
            let parent = {
                let mut windows = state::get().windows();
                windows.get(handle).filter(|window| window.style & WS_CHILD != 0).map(|window| window.parent)
            };
            match parent {
                Some(parent) if parent != 0 => send(parent, number, first, second),
                _ => 1,
            }
        }
        // As Windows, the window itself takes the keyboard.
        WM_ACTIVATE => {
            if first & 0xFFFF != 0 {
                focus(handle);
            }
            0
        }
        WM_NCLBUTTONDOWN if first == IN_TITLE => {
            drag(handle);
            0
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
            if let Some((_, command)) = TITLE_BUTTONS.iter().find(|(part, _)| *part == first) {
                send(handle, WM_SYSCOMMAND, *command, second);
            }
            0
        }
        WM_SYSCOMMAND => {
            match first & 0xFFF0 {
                SC_CLOSE => {
                    send(handle, WM_CLOSE, 0, 0);
                }
                SC_MOVE => drag(handle),
                SC_MAXIMIZE => {
                    show(handle, MAXIMIZED);
                }
                SC_RESTORE => {
                    show(handle, 9);
                }
                // There is nowhere to reduce it to.
                _ => {}
            }
            0
        }
        _ => return None,
    })
}

const SC_MOVE: u32 = 0xF010;
const SC_MINIMIZE: u32 = 0xF020;
const SC_MAXIMIZE: u32 = 0xF030;
const SC_CLOSE: u32 = 0xF060;
const SC_RESTORE: u32 = 0xF120;

/// The two halves of a number, each with its sign.
pub fn point(value: u32) -> (i32, i32) {
    let half = |value: u32| i32::from((value & 0xFFFF) as u16 as i16);
    (half(value), half(value >> 16))
}

/// The user moves the window by its title, until the button is released.
fn drag(handle: u32) {
    let (start, [left, top, width, height]) = {
        let mut windows = state::get().windows();
        let start = windows.pointer;
        let Some(window) = windows.get(handle).filter(|window| window.whole.shown_as != MAXIMIZED) else { return };
        let place = [window.x, window.y, window.width, window.height];
        windows.capture = Some(handle);
        (start, place)
    };
    const LEFT: u8 = 1;
    let any = Filter { window: 0, first: 0, last: 0 };
    loop {
        let (message, changed, is_down) = {
            let mut windows = state::get().windows();
            let message = windows.next(thread(), any, true);
            (message, windows.changed(thread()), windows.is_down_now(LEFT))
        };
        match message {
            Some(message) if message.number == WM_QUIT => {
                super::queue::post_quit_message(message.first.cast_signed());
                break;
            }
            Some(message) if (WM_MOUSEMOVE..=WM_MBUTTONUP).contains(&message.number) => {
                let (x, y) = (message.pointer.0 - start.0, message.pointer.1 - start.1);
                let (x, y) = inside_game([left + x, top + y, width, height]);
                set_place(handle, 0, [x, y, 0, 0], SAME_SIZE | SAME_ORDER | NOT_ACTIVE);
            }
            Some(message) => {
                send(message.window, message.number, message.first, message.second);
            }
            None if is_down => {
                crate::thread::waiting(|| changed.wait(Some(std::time::Duration::from_millis(50))));
            }
            None => {}
        }
        if !is_down {
            break;
        }
    }
    state::get().windows().capture = None;
}

fn has_close_button(style: u32) -> bool {
    const WS_SYSMENU: u32 = 0x0008_0000;
    style & WS_CAPTION == WS_CAPTION && style & WS_SYSMENU != 0
}

/// Where the button that closes is, in the title above the inside of a window.
fn close_button([_, top, right, _]: [i32; 4]) -> [i32; 4] {
    [right - 18, top - TITLE_HEIGHT + 2, right - 2, top - 3]
}

fn paint_close_button(context: u32, place: [i32; 4]) {
    const GRAY: u32 = 16;
    const BLACK_BRUSH: u32 = 0x0100_0004;
    let _ = gdi32::fill_rect(context, place, GRAY);
    super::controls::paint_edge(context, place, true);
    for step in 0..7 {
        let y = place[1] + 3 + step;
        for x in [place[0] + 4 + step, place[0] + 10 - step] {
            let _ = gdi32::fill_rect(context, [x, y, x + 2, y + 1], BLACK_BRUSH);
        }
    }
}

/// The frame of Windows 98: a raised edge, and the title in white on blue, or on gray when it is not the active one.
fn paint_frame(handle: u32) {
    let found = {
        let mut windows = state::get().windows();
        let is_active = windows.active == Some(handle);
        windows.get(handle).map(|window| {
            (window.whole.frame, window.width, window.height, window.style, decode(&window.text), is_active)
        })
    };
    let Some((frame, width, height, style, title, is_active)) = found else { return };
    if frame == [0; 4] {
        return;
    }
    let Some(context) = context(handle, true) else { return };
    const GRAY: u32 = 16;
    let whole = [0, 0, width, height];
    for side in [
        [0, 0, width, frame[1]],
        [0, height - frame[3], width, height],
        [0, 0, frame[0], height],
        [width - frame[2], 0, width, height],
    ] {
        let _ = gdi32::fill_rect(context, side, GRAY);
    }
    if style & (WS_THICKFRAME | WS_DLGFRAME) != 0 {
        super::controls::paint_edge(context, whole, true);
    } else {
        super::controls::paint_border(context, whole, 7);
    }
    if style & WS_CAPTION == WS_CAPTION {
        let area = [frame[0], frame[1] - TITLE_HEIGHT, width - frame[2], frame[1] - 1];
        let (back, letters) = if is_active { (3, 9) } else { (4, 19) };
        let _ = gdi32::fill_rect(context, area, back);
        gdi32::choose_letters(context, super::boxes::title_font(), super::system_color(letters));
        const ONE_LINE_IN_MIDDLE: u32 = 0x24;
        let text = wintux_core::text::encode_known(&title).0;
        let _ = gdi32::draw_text(context, &text, [area[0] + 3, area[1], area[2], area[3]], ONE_LINE_IN_MIDDLE);
        if has_close_button(style) {
            paint_close_button(context, close_button([frame[0], frame[1], width - frame[2], height]));
        }
    }
    gdi32::release_context(context);
}
