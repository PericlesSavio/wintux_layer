//! What the host shows: every top-level window and every open menu is a surface of its own, with its own pixels.
//! There is no desktop: each surface becomes one X11 window (`host::x11`). The frames have the Windows 3.1 look and
//! are part of the surface, so the geometry the program computes is exactly what is on the screen.

use super::input::{self};
use super::*;

const NAVY: u32 = 0xFF00_0080;

/// Surfaces of open menus: this bit plus the menu level (window handles are 16-bit).
const MENU_ID: u32 = 0x1_0000;

#[derive(Clone, PartialEq)]
pub struct Surface {
    /// Window handle, or `MENU_ID` plus the level for a menu.
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub title: String,
    /// The window it stays above (0 = none).
    pub owner: u32,
    pub is_menu: bool,
    pub minimized: bool,
    /// Kept above the others, while the program is the one in use.
    pub above: bool,
    /// Stacking order: higher = closer to the front.
    pub z: u64,
}

/// Every surface to be shown, back to front.
pub fn surfaces() -> Vec<Surface> {
    let s = STATE.lock().unwrap();
    let mut out: Vec<Surface> = s
        .windows
        .iter()
        .filter(|(_, w)| w.style & WS_CHILD == 0 && w.visible)
        .map(|(&id, w)| {
            let (x, y, width, height) = outer_rect(&s, id, w);
            Surface {
                id,
                x,
                y,
                w: width,
                h: height,
                title: w.title.clone(),
                owner: top_owner(&s, w),
                is_menu: false,
                minimized: w.minimized,
                above: w.z & order::TOPMOST != 0 && !order::away(),
                z: w.z,
            }
        })
        .filter(|f| f.w > 0 && f.h > 0)
        .collect();
    out.sort_by_key(|f| f.z);
    if let Some(p) = &s.popup {
        for (i, lv) in p.levels.iter().enumerate() {
            let (w, h) = level_size(lv.menu);
            out.push(Surface {
                id: MENU_ID + i as u32,
                x: lv.x,
                y: lv.y,
                w,
                h,
                title: String::new(),
                owner: p.owner,
                is_menu: true,
                minimized: false,
                above: false,
                z: u64::MAX,
            });
        }
    }
    out
}

/// Top-level window that owns `w`: the program may name a child window as the owner.
fn top_owner(s: &State, w: &Window) -> u32 {
    let mut h = w.parent;
    while let Some(p) = s.windows.get(&h) {
        if p.style & WS_CHILD == 0 && p.visible {
            return h;
        }
        h = p.parent;
    }
    0
}

/// Position and size on screen: while the frame is being dragged, those the window will have on release.
fn outer_rect(s: &State, id: u32, w: &Window) -> (i32, i32, i32, i32) {
    match &s.resize {
        Some(r) if r.hwnd == id => {
            let (cx, cy) = input::cursor();
            r.geometry(cx, cy)
        }
        _ => (w.x, w.y - w.grip, w.w, w.h + w.grip),
    }
}

/// Pixels (0xAARRGGBB) of a surface, or `None` when it no longer exists.
pub fn render(id: u32) -> Option<(i32, i32, Vec<u32>)> {
    let s = STATE.lock().unwrap();
    if id >= MENU_ID {
        let lv = s.popup.as_ref()?.levels.get((id - MENU_ID) as usize)?;
        let (w, h) = level_size(lv.menu);
        let mut px = vec![draw::WHITE; (w * h) as usize];
        draw_menu(&mut Buf { px: &mut px, w, h }, lv);
        return Some((w, h, px));
    }
    let win = s.windows.get(&id)?;
    let (_, _, w, h) = outer_rect(&s, id, win);
    if w <= 0 || h <= 0 {
        return None;
    }
    let mut px = vec![draw::WHITE; (w as usize) * (h as usize)];
    let mut b = Buf { px: &mut px, w, h };
    if win.grip > 0 {
        // the color is the one of the program's own title bar, just below
        let color = win.buf.get((win.cw * 2 + win.cw / 2) as usize).map_or(draw::WHITE, |c| c | 0xFF00_0000);
        let above = (win.grip * w) as usize;
        let mut rest = Buf { px: &mut b.px[above..], w, h: h - win.grip };
        draw_window(&s, &mut rest, id, win);
        b.fill(0, 0, w, win.grip, draw::BLACK);
        b.fill(1, 1, w - 1, win.grip + 1, color);
    } else {
        draw_window(&s, &mut b, id, win);
    }
    Some((w, h, px))
}

/// Offset of the client area inside a top-level window.
pub(super) fn client_offset(w: &Window) -> (i32, i32) {
    if has_caption(w) {
        let f = title_frame(w.style);
        (f, f + CAPTION_H + if w.menu != 0 { MENU_H } else { 0 })
    } else {
        let f = plain_frame(w.style);
        (f, f)
    }
}

pub(super) fn has_caption(w: &Window) -> bool {
    style_of_frame(w.kind, w.proc_, w.style) & WS_CAPTION == WS_CAPTION
}

/// A window inside another with a title bar of its own.
pub(super) fn is_framed_child(w: &Window) -> bool {
    w.style & WS_CHILD != 0 && has_caption(w)
}

/// Place of a window with a title bar inside its parent: at the bottom, only the title bar, when it is minimized, and
/// where it will be on release while the frame is dragged.
pub(super) fn child_rect(s: &State, id: u32, w: &Window) -> (i32, i32, i32, i32) {
    const WIDTH: i32 = 160;
    if w.minimized {
        let before =
            s.windows.range(..id).filter(|(_, o)| o.parent == w.parent && o.minimized && o.visible).count() as i32;
        let (pw, ph) = s.windows.get(&w.parent).map_or((0, 0), |p| (p.cw, p.ch));
        let (columns, h) = ((pw / WIDTH).max(1), CAPTION_H + 2 * title_frame(w.style));
        return (before % columns * WIDTH, ph - h * (before / columns + 1), WIDTH, h);
    }
    match &s.resize {
        Some(r) if r.hwnd == id => {
            let (cx, cy) = input::cursor();
            r.geometry(cx, cy)
        }
        _ => (w.x, w.y, w.w, w.h),
    }
}

/// Buttons of the title bar, right to left: (left edge, kind).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Button {
    System,
    Minimize,
    Maximize,
}

/// Rectangles of the title bar buttons, relative to the window: (left, right, button).
pub(super) fn buttons(style: u32, w: i32) -> Vec<(i32, i32, Button)> {
    let (f, size) = (title_frame(style), CAPTION_H - 1);
    let mut out = Vec::new();
    if style & WS_SYSMENU != 0 {
        out.push((f, f + size, Button::System));
    }
    let mut right = w - f;
    for (bit, kind) in [(WS_MAXIMIZEBOX, Button::Maximize), (WS_MINIMIZEBOX, Button::Minimize)] {
        if style & bit != 0 {
            out.push((right - size, right, kind));
            right -= size + 1;
        }
    }
    out
}

fn draw_window(s: &State, b: &mut Buf, id: u32, w: &Window) {
    let (bw, bh) = (b.w, b.h);
    if has_caption(w) {
        draw_frame(s, b, id, w);
    } else {
        match plain_frame(w.style) {
            3 => {
                // double frame of a dialog box: black outside, light gray and shadow inside
                b.fill(0, 0, bw, bh, draw::BLACK);
                b.fill(1, 1, bw - 1, bh - 1, draw::GRAY);
                b.fill(2, 2, bw - 2, bh - 2, draw::DARK);
            }
            1 => b.fill(0, 0, bw, bh, draw::BLACK),
            _ => {}
        }
    }
    if w.minimized && w.style & WS_CHILD != 0 {
        return;
    }
    let (cx, cy) = client_offset(w);
    let edge = if has_caption(w) { title_frame(w.style) } else { plain_frame(w.style) };
    // while the window is being resized the client area keeps its old pixels until the program gets WM_SIZE
    let clip = (bw - edge, bh - edge);
    blit(b, clip, cx, cy, &w.buf, w.cw, w.ch, false);
    draw_children(s, b, clip, id, cx, cy, w.cw, w.ch);
    scroll::draw_all(b, cx, cy, w);
    if is_largest(s, id, w)
        && let Some(picture) = crate::vga::picture()
    {
        draw_picture(b, clip, (cx, cy), (w.cw, w.ch), &picture);
    }
}

fn is_largest(s: &State, id: u32, w: &Window) -> bool {
    let area = |w: &Window| w.cw * w.ch;
    let others = s.windows.iter().filter(|(h, o)| **h != id && o.style & WS_CHILD == 0 && o.visible);
    w.style & WS_CHILD == 0 && others.map(|(_, o)| area(o)).max().unwrap_or(0) < area(w)
}

/// The screen that the program took for itself, in the place of the client area.
fn draw_picture(b: &mut Buf, clip: (i32, i32), at: (i32, i32), size: (i32, i32), picture: &[u32]) {
    use crate::vga::{HEIGHT, WIDTH};
    let right = (at.0 + size.0).min(clip.0);
    let bottom = (at.1 + size.1).min(clip.1);
    b.fill(at.0, at.1, right, bottom, draw::BLACK);
    let (x0, y0, w, h) = crate::vga::place(size.0, size.1);
    let (x0, y0) = (at.0 + x0, at.1 + y0);
    for y in y0..(y0 + h).min(bottom) {
        let row = (y - y0) as usize * HEIGHT / h as usize * WIDTH;
        for x in x0..(x0 + w).min(right) {
            b.px[(y * b.w + x) as usize] = picture[row + (x - x0) as usize * WIDTH / w as usize];
        }
    }
}

/// Child windows over their parent, oldest first, clipped to the parent's client area.
#[allow(clippy::too_many_arguments)]
fn draw_children(s: &State, b: &mut Buf, clip: (i32, i32), parent: u32, ox: i32, oy: i32, pw: i32, ph: i32) {
    let clip = (clip.0.min(ox + pw), clip.1.min(oy + ph));
    let shown = |w: &Window| w.parent == parent && w.style & WS_CHILD != 0 && w.visible;
    let mut children: Vec<(&u32, &Window)> = s.windows.iter().filter(|(_, w)| shown(w)).collect();
    children.sort_by_key(|(_, w)| w.z);
    for (h, w) in children {
        // Rodent's Revenge hides its labels by placing them above the top edge of their parent
        let before = (w.x < 0 || w.y < 0).then(|| b.px.to_vec());
        draw_child(s, b, clip, *h, w, ox, oy);
        if let Some(before) = before {
            put_back_before(b, &before, ox, oy);
        }
    }
}

/// Undoes what was drawn to the left of `ox` and above `oy`.
fn put_back_before(b: &mut Buf, before: &[u32], ox: i32, oy: i32) {
    let width = b.w.max(1) as usize;
    let left = ox.clamp(0, b.w) as usize;
    for (y, (row, old)) in b.px.chunks_exact_mut(width).zip(before.chunks_exact(width)).enumerate() {
        let end = if (y as i32) < oy { width } else { left };
        row[..end].copy_from_slice(&old[..end]);
    }
}

/// A child window and the ones inside it. `clip`: right and bottom; the caller deals with the other two sides.
fn draw_child(s: &State, b: &mut Buf, clip: (i32, i32), h: u32, w: &Window, ox: i32, oy: i32) {
    let (mut x, mut y) = (ox + w.x, oy + w.y);
    if has_caption(w) {
        let (x, y, width, height) = child_rect(s, h, w);
        if width > 0 && height > 0 {
            let mut px = vec![draw::WHITE; (width * height) as usize];
            draw_window(s, &mut Buf { px: &mut px, w: width, h: height }, h, w);
            blit_inside(b, clip, (ox, oy), (ox + x, oy + y), &px, (width, height));
        }
        return;
    }
    let frame = child_frame(w.kind, w.proc_, w.style);
    for line in 0..frame {
        // one line, or as the double frame of a dialog box: black outside, light gray and shadow inside
        let color = match line {
            0 => draw::BLACK,
            _ if line == frame - 1 => draw::DARK,
            _ => draw::GRAY,
        };
        let (left, top, right, bottom) = (x + line, y + line, x + w.w - line, y + w.h - line);
        let (r, end) = (right.min(clip.0), bottom.min(clip.1));
        b.fill(left, top, r, (top + 1).min(clip.1), color);
        b.fill(left, top, (left + 1).min(clip.0), end, color);
        b.fill(left, bottom - 1, r, end, color);
        b.fill(right - 1, top, r, end, color);
    }
    (x, y) = (x + frame, y + frame);
    if w.kind == "scrollbar" {
        scroll::draw(b, x, y, w, scroll::SB_CTL);
        return;
    }
    scroll::draw_all(b, x, y, w);
    blit(b, clip, x, y, &w.buf, w.cw, w.ch, true);
    draw_children(s, b, clip, h, x, y, w.cw, w.ch);
}

/// Copies `src` to (dx, dy) without passing `clip` (right, bottom). `keyed`: pixels never painted are skipped.
#[allow(clippy::too_many_arguments)]
fn blit(b: &mut Buf, clip: (i32, i32), dx: i32, dy: i32, src: &[u32], sw: i32, sh: i32, keyed: bool) {
    let (x0, x1) = (dx.max(0), (dx + sw).min(clip.0).min(b.w));
    let (y0, y1) = (dy.max(0), (dy + sh).min(clip.1).min(b.h));
    if x0 >= x1 {
        return;
    }
    for y in y0..y1 {
        let from = ((y - dy) * sw + x0 - dx) as usize;
        let to = (y * b.w + x0) as usize;
        let n = (x1 - x0) as usize;
        let (row, out) = (&src[from..from + n], &mut b.px[to..to + n]);
        if keyed {
            for (o, &p) in out.iter_mut().zip(row) {
                if p >> 24 != 0 {
                    *o = p;
                }
            }
        } else {
            out.copy_from_slice(row);
        }
    }
}

/// Like `blit`, for a window that may also start before the area of its parent.
fn blit_inside(b: &mut Buf, clip: (i32, i32), from: (i32, i32), at: (i32, i32), src: &[u32], size: (i32, i32)) {
    let (cut_x, cut_y) = ((from.0 - at.0).max(0), (from.1 - at.1).max(0));
    let (w, h) = (size.0 - cut_x, size.1 - cut_y);
    if w <= 0 || h <= 0 {
        return;
    }
    let mut px = Vec::with_capacity((w * h) as usize);
    for row in src.chunks_exact(size.0 as usize).skip(cut_y as usize) {
        px.extend(row[cut_x as usize..].iter().map(|p| p | 0xFF00_0000));
    }
    blit(b, clip, at.0 + cut_x, at.1 + cut_y, &px, w, h, true);
}

fn draw_frame(s: &State, b: &mut Buf, id: u32, w: &Window) {
    let (bw, bh) = (b.w, b.h);
    let f = title_frame(w.style);
    let active = if w.style & WS_CHILD != 0 { mdi::is_active(id) } else { s.active == id };
    b.fill(0, 0, bw, bh, draw::BLACK);
    if f > 1 {
        b.fill(1, 1, bw - 1, bh - 1, draw::GRAY);
        b.fill(f - 1, f - 1, bw - f + 1, bh - f + 1, draw::BLACK);
    }
    if w.style & WS_THICKFRAME != 0 {
        // the marks of the corners, where the frame resizes in both directions
        let n = f + CAPTION_H - 1;
        for x in [n, bw - n - 1] {
            b.fill(x, 0, x + 1, f, draw::BLACK);
            b.fill(x, bh - f, x + 1, bh, draw::BLACK);
        }
        for y in [n, bh - n - 1] {
            b.fill(0, y, f, y + 1, draw::BLACK);
            b.fill(bw - f, y, bw, y + 1, draw::BLACK);
        }
    }
    b.fill(f, f, bw - f, bh - f, draw::WHITE);
    // title bar
    let (top, bottom) = (f, f + CAPTION_H - 1);
    b.fill(f, top, bw - f, bottom, if active { NAVY } else { draw::WHITE });
    b.fill(f, bottom, bw - f, bottom + 1, draw::BLACK);
    let (mut left, mut right) = (f, bw - f);
    for (l, r, kind) in buttons(w.style, bw) {
        draw_button(b, l, top, r, bottom, kind, w.restore.is_some());
        if kind == Button::System {
            b.fill(r, top, r + 1, bottom, draw::BLACK);
            left = r + 1;
        } else {
            b.fill(l - 1, top, l, bottom, draw::BLACK);
            right = right.min(l - 1);
        }
    }
    let title = text::to_ansi(&w.title);
    let mut title = &title[..];
    while !title.is_empty() && text::width(title) > right - left - 4 {
        title = &title[..title.len() - 1];
    }
    let x = ((bw - text::width(title)) / 2).clamp(left + 2, (right - text::width(title)).max(left + 2));
    b.text(x, top + 1, title, if active { draw::WHITE } else { draw::BLACK });
    if w.menu != 0 {
        let y = f + CAPTION_H;
        let open = s.popup.as_ref().filter(|p| p.owner == id && p.bar_menu == w.menu).and_then(|p| p.bar_index);
        for (i, (x0, x1, it)) in open_menu::bar_layout(w, f).into_iter().enumerate() {
            let off = it.flags & (menu::MF_GRAYED | menu::MF_DISABLED) != 0;
            let hot = open == Some(i);
            if hot {
                b.fill(x0, y, x1, y + MENU_H - 1, NAVY);
            }
            let color = if off {
                draw::DARK
            } else if hot {
                draw::WHITE
            } else {
                draw::BLACK
            };
            menu_text(b, x0 + 7, y + 1, &it.text, color);
        }
        b.fill(f, y + MENU_H - 1, bw - f, y + MENU_H, draw::BLACK);
    }
}

fn draw_button(b: &mut Buf, l: i32, t: i32, r: i32, bot: i32, kind: Button, maximized: bool) {
    b.fill(l, t, r, bot, draw::GRAY);
    let (cx, cy) = ((l + r) / 2, (t + bot) / 2);
    if kind == Button::System {
        // the bar of the system menu box
        b.fill(cx - 5, cy, cx + 7, cy + 2, draw::DARK);
        b.fill(cx - 6, cy - 1, cx + 6, cy + 2, draw::BLACK);
        b.fill(cx - 5, cy, cx + 5, cy + 1, draw::WHITE);
        return;
    }
    b.frame(l, t, r, bot, draw::WHITE, draw::DARK);
    b.fill(l + 1, bot - 2, r - 1, bot - 1, draw::DARK);
    b.fill(r - 2, t + 1, r - 1, bot - 1, draw::DARK);
    let mut arrow = |y: i32, up: bool| {
        for i in 0..4 {
            let half = if up { i } else { 3 - i };
            b.fill(cx - 1 - half, y + i, cx + half, y + i + 1, draw::BLACK);
        }
    };
    match (kind, maximized) {
        (Button::Minimize, _) => arrow(cy - 2, false),
        (_, false) => arrow(cy - 2, true),
        (_, true) => {
            arrow(cy - 5, true);
            arrow(cy + 1, false);
        }
    }
}

/// Menu text with the character after `&` underlined; returns nothing, the caller measures with `text::width`.
fn menu_text(b: &mut Buf, x: i32, y: i32, label: &str, color: u32) {
    let plain = text::strip_mnemonic(label);
    b.text(x, y, &plain, color);
    if let Some(pos) = mnemonic_pos(label) {
        let from = x + text::width(&plain[..pos]);
        b.fill(from, y + 14, from + text::width(&plain[pos..=pos]) - 1, y + 15, color);
    }
}

/// Index, in the text without `&`, of the underlined character.
pub(super) fn mnemonic_pos(label: &str) -> Option<usize> {
    let bytes = text::to_ansi(label);
    let (mut i, mut out) = (0, 0);
    while i < bytes.len() {
        if bytes[i] == b'&' {
            i += 1;
            match bytes.get(i) {
                Some(b'&') => {}
                Some(_) => return Some(out),
                None => return None,
            }
        }
        out += 1;
        i += 1;
    }
    None
}

/// The letter that chooses an item of an open menu: the underlined one or, without it, the first.
pub(super) fn item_letter(label: &str) -> Option<u8> {
    mnemonic(label).or_else(|| label.bytes().next().map(|c| c.to_ascii_uppercase()))
}

/// The underlined character of a menu item, in upper case.
pub(super) fn mnemonic(label: &str) -> Option<u8> {
    mnemonic_pos(label).and_then(|p| text::strip_mnemonic(label).get(p).map(u8::to_ascii_uppercase))
}

fn draw_menu(b: &mut Buf, lv: &open_menu::Level) {
    let (w, h) = (b.w, b.h);
    b.fill(0, 0, w, h, draw::WHITE);
    b.frame(0, 0, w, h, draw::BLACK, draw::BLACK);
    let mut y = 2;
    for (i, it) in menu::items(lv.menu).iter().enumerate() {
        let ih = open_menu::item_height(it);
        if it.flags & menu::MF_SEPARATOR != 0 {
            b.fill(1, y + ih / 2, w - 1, y + ih / 2 + 1, draw::BLACK);
            y += ih;
            continue;
        }
        let off = it.flags & (menu::MF_GRAYED | menu::MF_DISABLED) != 0;
        let hot = lv.hover == Some(i);
        if hot {
            b.fill(1, y, w - 1, y + ih, NAVY);
        }
        let color = match (off, hot) {
            (true, _) => draw::DARK,
            (_, true) => draw::WHITE,
            _ => draw::BLACK,
        };
        let (left, right) = it.text.split_once('\t').unwrap_or((&it.text, ""));
        menu_text(b, 20, y + 1, left, color);
        if !right.is_empty() {
            let shortcut = text::strip_mnemonic(right);
            b.text(w - 20 - text::width(&shortcut), y + 1, &shortcut, color);
        }
        if it.flags & menu::MF_CHECKED != 0 {
            for k in 0..7 {
                let dy = if k < 3 { k } else { 4 - k };
                b.fill(7 + k, y + 9 + dy, 8 + k, y + 11 + dy, color);
            }
        }
        if it.sub != 0 {
            for k in 0..5 {
                b.fill(w - 13 + k, y + 5 + k, w - 12 + k, y + 14 - k, color);
            }
        }
        y += ih;
    }
}

/// All surfaces drawn in one picture, over the desktop color. For captures and for `crate::screen`.
pub fn composite() -> (usize, usize, Vec<u32>) {
    let (w, h) = (desktop_w(), desktop_h());
    let mut px = vec![gdi32::colorref_to_px(gdi32::sys_color(1)); w * h];
    let mut b = Buf { px: &mut px, w: w as i32, h: h as i32 };
    for f in surfaces().into_iter().filter(|f| !f.minimized) {
        if let Some((sw, sh, src)) = render(f.id) {
            blit(&mut b, (w as i32, h as i32), f.x, f.y, &src, sw, sh, false);
        }
    }
    (w, h, px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_bar_buttons_follow_the_window_style() {
        let all = buttons(WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX, 200);
        assert_eq!(all, [(4, 22, Button::System), (178, 196, Button::Maximize), (159, 177, Button::Minimize)]);
        assert_eq!(buttons(WS_MINIMIZEBOX, 200), [(181, 199, Button::Minimize)]);
        assert!(buttons(0, 200).is_empty());
    }

    #[test]
    fn mnemonics() {
        assert_eq!(mnemonic("&Game"), Some(b'G'));
        assert_eq!(mnemonic("E&xit\tAlt+F4"), Some(b'X'));
        assert_eq!(mnemonic("Black && &White"), Some(b'W'));
        assert_eq!((mnemonic("None"), mnemonic("Odd&")), (None, None));
    }

    #[test]
    fn a_child_never_shows_before_the_edges_of_its_parent() {
        let mut px = [7u32; 12];
        put_back_before(&mut Buf { px: &mut px, w: 4, h: 3 }, &[1; 12], 2, 1);
        assert_eq!(px, [1, 1, 1, 1, 1, 1, 7, 7, 1, 1, 7, 7]);
    }

    #[test]
    fn blit_clips_on_every_side() {
        let src = [1u32, 2, 3, 4];
        for (dx, dy) in [(-1, -1), (2, 2), (-5, 0), (0, 9)] {
            let mut px = [0u32; 9];
            blit(&mut Buf { px: &mut px, w: 3, h: 3 }, (3, 3), dx, dy, &src, 2, 2, false);
            let painted: u32 = px.iter().sum();
            assert_eq!(
                painted,
                match (dx, dy) {
                    (-1, -1) => 4,
                    (2, 2) => 1,
                    _ => 0,
                }
            );
        }
    }
}
