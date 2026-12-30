//! What is drawn in a window: its background, the parts to paint again, and text in a rectangle.

use super::*;

/// Access to the client-area pixel buffer of a window.
pub fn with_buf<R>(hwnd: u32, f: impl FnOnce(&mut [u32], i32, i32) -> R) -> Option<R> {
    touch();
    let mut s = STATE.lock().unwrap();
    let win = s.windows.get_mut(&hwnd)?;
    let (cw, ch) = (win.cw, win.ch);
    Some(f(&mut win.buf, cw, ch))
}

/// Size of the client area of a window. Only asks: the window does not have to be shown again.
pub fn buf_size(hwnd: u32) -> Option<(i32, i32)> {
    STATE.lock().unwrap().windows.get(&hwnd).map(|w| (w.cw, w.ch))
}

/// Applies `f` to the pixels of every window.
pub fn each_buffer(f: impl Fn(&mut [u32])) {
    STATE.lock().unwrap().windows.values_mut().for_each(|w| f(&mut w.buf));
    touch();
}

pub(super) fn fill_background(hwnd: u32) {
    fill_background_in(hwnd, [0, 0, i32::MAX, i32::MAX]);
}

/// Paints part of the client area with the brush of the window's class.
pub(super) fn fill_background_in(hwnd: u32, area: [i32; 4]) {
    let bg = {
        let s = STATE.lock().unwrap();
        let Some(w) = s.windows.get(&hwnd) else { return };
        s.classes.get(&w.class).map_or(0, |c| c.bg)
    };
    if bg != 0 {
        let hdc = gdi32::dc_for_window(hwnd);
        fill_rect(hdc, area, bg);
        gdi32::release_dc(hdc);
    }
}

/// Paints a rectangle, in pixels, with a brush or a system color (its number plus one).
pub fn fill_rect(hdc: u32, rect: [i32; 4], brush: u32) {
    if (1..=31).contains(&brush) {
        gdi32::fill(hdc, rect, gdi32::sys_color(brush - 1));
    } else {
        gdi32::fill_with_brush(hdc, rect, brush);
    }
}

/// A top-level window is about to disappear: what it covered of the others has to be painted again. Every window keeps
/// its pixels here, but programs rely on this WM_PAINT to show what changed meanwhile. Returns the windows whose
/// uncovered part, in screen coordinates, `erase_exposed` has to erase; none for the classes that ask Windows to keep
/// what they cover, like the one of the dialog boxes.
#[must_use]
pub(super) fn expose_below(s: &mut State, hwnd: u32) -> Vec<(u32, [i32; 4])> {
    const CS_SAVEBITS: u32 = 0x800;
    let mut exposed = Vec::new();
    let Some(w) = s.windows.get(&hwnd).filter(|w| w.visible && w.style & WS_CHILD == 0) else { return exposed };
    let kept = w.class == DIALOG_CLASS || s.classes.get(&w.class).is_none_or(|c| c.raw[0] & CS_SAVEBITS != 0);
    let (x, y, r, b, z) = (w.x, w.y, w.x + w.w, w.y + w.h, w.z);
    let under = |w: &Window| {
        w.style & WS_CHILD == 0 && w.visible && w.z < z && w.x < r && w.y < b && w.x + w.w > x && w.y + w.h > y
    };
    for (&h, w) in s.windows.iter_mut().filter(|(_, w)| under(w)) {
        w.need_paint = true;
        if w.is16 && !kept {
            exposed.push((h, [x, y, r, b]));
        }
    }
    exposed
}

/// The same for a child window: its parent and the ones behind it inside the parent have to paint themselves again. Risk
/// draws its board only after the title, a child that covers the whole window, is gone.
pub(super) fn uncover_behind_child(s: &mut State, hwnd: u32) {
    let Some(w) = s.windows.get(&hwnd).filter(|w| w.is16 && w.visible && w.style & WS_CHILD != 0) else { return };
    let (parent, x, y, r, b, z) = (w.parent, w.x, w.y, w.x + w.w, w.y + w.h, w.z);
    let Some(p) = s.windows.get_mut(&parent) else { return };
    if x >= r || y >= b || x >= p.cw || y >= p.ch || r <= 0 || b <= 0 {
        return; // nothing of it was seen
    }
    p.need_paint = true;
    let behind = |w: &Window| {
        w.parent == parent
            && w.style & WS_CHILD != 0
            && w.visible
            && w.z < z
            && w.x < r
            && w.y < b
            && w.x + w.w > x
            && w.y + w.h > y
    };
    s.windows.values_mut().filter(|w| behind(w)).for_each(|w| w.need_paint = true);
}

/// Windows erases what a window uncovers at once, before the WM_PAINT: programs draw over it right away.
pub(super) fn erase_exposed(exposed: Vec<(u32, [i32; 4])>) {
    for (hwnd, [l, t, r, b]) in exposed {
        let (x, y) = client_position(hwnd);
        let Some(before) = with_buf(hwnd, |px, _, _| px.to_vec()) else { continue };
        erase(hwnd);
        with_buf(hwnd, |px, w, _| {
            if px.len() != before.len() {
                return; // the program changed the size of the window
            }
            for (i, (now, old)) in px.iter_mut().zip(before).enumerate() {
                let (px_x, px_y) = (x + i as i32 % w, y + i as i32 / w);
                if !(l..r).contains(&px_x) || !(t..b).contains(&px_y) {
                    *now = old;
                }
            }
        });
    }
}

/// Windows erases the background when a window appears; WM_PAINT comes later, without erasing.
pub(super) fn erase(hwnd: u32) {
    let hdc = GetDC(hwnd);
    if send(hwnd, WM_ERASEBKGND, hdc, 0) == 0 {
        fill_background(hwnd);
    }
    ReleaseDC(hwnd, hdc);
}

#[allow(non_snake_case)]
pub extern "stdcall" fn UpdateWindow(hwnd: u32) -> i32 {
    let pending = STATE.lock().unwrap().windows.get(&hwnd).is_some_and(|w| w.need_paint);
    if pending && is_shown(hwnd) {
        send(hwnd, WM_PAINT, 0, 0);
    }
    1
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn InvalidateRect(hwnd: u32, _rect: u32, erase: i32) -> i32 {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        w.need_paint = true;
        w.need_erase |= erase != 0;
    }
    1
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn BeginPaint(hwnd: u32, ps: *mut u32) -> u32 {
    unsafe {
        let hdc = GetDC(hwnd);
        let (erase, cw, ch) = {
            let mut s = STATE.lock().unwrap();
            let Some(w) = s.windows.get_mut(&hwnd) else { return 0 };
            w.need_paint = false;
            (std::mem::take(&mut w.need_erase), w.cw, w.ch)
        };
        if erase && send(hwnd, WM_ERASEBKGND, hdc, 0) == 0 {
            fill_background(hwnd);
        }
        // PAINTSTRUCT: hdc, fErase, rcPaint(4), fRestore, fIncUpdate, rgbReserved[32]
        std::ptr::write_bytes(ps as *mut u8, 0, 64);
        *ps = hdc;
        *ps.add(1) = erase as u32;
        *ps.add(4) = cw as u32;
        *ps.add(5) = ch as u32;
        hdc
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn EndPaint(hwnd: u32, ps: *const u32) -> i32 {
    ReleaseDC(hwnd, unsafe { *ps })
}

#[allow(non_snake_case)]
pub extern "stdcall" fn GetDC(hwnd: u32) -> u32 {
    const CS_OWNDC: u32 = 0x20;
    // a class can ask for one DC per window, which keeps its fonts and colors from one use to the next
    let mut s = STATE.lock().unwrap();
    let own = s
        .windows
        .get(&hwnd)
        .is_some_and(|w| w.is16 && s.classes.get(&w.class).is_some_and(|c| c.raw[0] & CS_OWNDC != 0));
    match s.windows.get_mut(&hwnd).filter(|_| own) {
        Some(w) => {
            if w.own_dc == 0 {
                w.own_dc = gdi32::dc_for_window(hwnd);
            }
            w.own_dc
        }
        None => gdi32::dc_for_window(hwnd),
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn ReleaseDC(_hwnd: u32, hdc: u32) -> i32 {
    if !STATE.lock().unwrap().windows.values().any(|w| w.own_dc == hdc) {
        gdi32::release_dc(hdc);
    }
    1
}

/// The picture of a program that is still busy when the time of the test ends.
pub fn save_late_shot() {
    if let Some(path) = input::capture_file() {
        dump_screenshot(&path);
    }
}

pub fn dump_screenshot(path: &str) {
    if trace() {
        for (h, w) in &STATE.lock().unwrap().windows {
            eprintln!(
                "[window {h:#x}] class={:?} title={:?} pos=({}, {}) size={}x{} client={}x{} style={:#x} visible={} parent={:#x}",
                w.class, w.title, w.x, w.y, w.w, w.h, w.cw, w.ch, w.style, w.visible, w.parent
            );
        }
    }
    let (w, h, desk) = composite();
    let n = STATE.lock().unwrap().windows.len();
    match crate::host::png::write(path, w, h, &desk) {
        Ok(()) => eprintln!("[{}] capture saved to {path} ({n} windows)", crate::host::name()),
        Err(e) => eprintln!("[{}] failed to save {path}: {e}", crate::host::name()),
    }
}

const DT_WORDBREAK: u32 = 0x10;

const DT_SINGLELINE: u32 = 0x20;

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn DrawTextA(hdc: u32, s: *const u8, n: i32, rect: *mut i32, flags: u32) -> i32 {
    unsafe {
        let Some((fg, bk)) = gdi32::text_style(hdc) else { return 0 };
        let bytes = if n < 0 {
            std::ffi::CStr::from_ptr(s as *const i8).to_bytes()
        } else {
            std::slice::from_raw_parts(s, n as usize)
        };
        const DT_NOPREFIX: u32 = 0x800;
        let label =
            if flags & DT_NOPREFIX != 0 { bytes.to_vec() } else { text::strip_mnemonic(&text::from_ansi(bytes)) };
        let (l, t, r, b) = (*rect, *rect.add(1), *rect.add(2), *rect.add(3));
        let font = fnt::get(gdi32::font_idx(hdc));
        let width = |s: &[u8]| font.as_ref().map_or_else(|| text::width(s), |f| f.width(s));
        let line_h = font.as_ref().map_or(text::LINE_H, |f| f.height);
        let lines = match flags & (DT_SINGLELINE | DT_WORDBREAK) {
            0 => text::wrap(&label, i32::MAX, width),
            DT_WORDBREAK => text::wrap(&label, r - l, width),
            _ => vec![label],
        };
        let (tw, lh) = (lines.iter().map(|s| width(s)).max().unwrap_or(0), line_h * lines.len() as i32);
        if flags & 0x400 != 0 {
            // DT_CALCRECT
            *rect.add(2) = l + tw;
            *rect.add(3) = t + lh;
            return lh;
        }
        // where a line starts: DT_CENTER / DT_RIGHT
        let start = |tw: i32| match flags & 3 {
            0 => l,
            2 => r - tw,
            _ => l + (r - l - tw) / 2,
        };
        // DT_VCENTER and DT_BOTTOM, which Windows only obeys in texts of a single line
        let y = match flags & 0xC {
            _ if flags & DT_SINGLELINE == 0 => t,
            0 => t,
            8 => b - lh,
            _ => t + (b - t - lh) / 2,
        };
        // SetTextAlign: the current position replaces the rectangle's corner, and y can be the baseline
        let align = gdi32::GetTextAlign(hdc);
        let from = (align & 1 != 0).then(|| gdi32::advance_position(hdc, tw));
        let y = from.map_or(y, |p| p.1);
        let ascent = font.as_ref().map_or(text::ASCENT, |f| f.ascent);
        let y = if align & 24 == 24 { y - ascent } else { y };
        gdi32::with_dc_target(hdc, |px, w, h| {
            // the part outside the rectangle is not drawn (except with DT_NOCLIP)
            let whole = flags & 0x100 != 0;
            let (cl, ct) = if whole { (0, 0) } else { (l.max(0), t.max(0)) };
            let (cr, cb) = if whole { (w, h) } else { (r.min(w), b.min(h)) };
            if cl >= cr || ct >= cb {
                return;
            }
            let row = |y: i32| (y * w + cl) as usize..(y * w + cr) as usize;
            let mut part: Vec<u32> = (ct..cb).flat_map(|y| px[row(y)].iter().copied()).collect();
            let (cw, ch) = (cr - cl, cb - ct);
            let mut bf = Buf { px: &mut part, w: cw, h: ch };
            for (i, line) in lines.iter().enumerate() {
                let tw = width(line);
                let (x, y) = (from.map_or_else(|| start(tw), |p| p.0) - cl, y - ct + i as i32 * line_h);
                if let Some(c) = bk {
                    bf.fill(x, y, x + tw, y + line_h, gdi32::colorref_to_px(c));
                }
                match &font {
                    Some(f) => {
                        f.draw(bf.px, bf.w, bf.h, x, y, line, gdi32::colorref_to_px(fg));
                    }
                    None => {
                        bf.text(x, y, line, gdi32::colorref_to_px(fg));
                    }
                }
            }
            for (y, line) in (ct..cb).zip(part.chunks_exact(cw as usize)) {
                px[row(y)].copy_from_slice(line);
            }
        });
        lh
    }
}

/// ValidateRect; `None`: the whole window. Outside of WM_PAINT, a program that drew a part of the window still has to be
/// told to paint the rest, as in Windows. What is missing is not kept, so the whole window is painted then.
pub fn validate_part(hwnd: u32, part: Option<[i32; 4]>) -> i32 {
    if let Some(w) = STATE.lock().unwrap().windows.get_mut(&hwnd) {
        let is_whole = part.is_none_or(|[l, t, r, b]| l <= 0 && t <= 0 && r >= w.cw && b >= w.ch);
        if is_whole || w.is_painting {
            w.need_paint = false;
        }
    }
    1
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn FrameRect(hdc: u32, r: *const i32, brush: u32) -> i32 {
    unsafe {
        let color =
            if (1..=31).contains(&brush) { Some(gdi32::sys_color(brush - 1)) } else { gdi32::brush_color(brush) };
        let Some(c) = color else { return 1 };
        let (l, t, rt, b) = (*r, *r.add(1), *r.add(2), *r.add(3));
        let px = gdi32::colorref_to_px(c);
        gdi32::with_dc_target(hdc, |buf, w, h| {
            let mut bf = Buf { px: buf, w, h };
            bf.fill(l, t, rt, t + 1, px);
            bf.fill(l, b - 1, rt, b, px);
            bf.fill(l, t, l + 1, b, px);
            bf.fill(rt - 1, t, rt, b, px);
        });
        1
    }
}

/// ScrollDC and ScrollWindow: moves the pixels of `area`; returns the rectangle left to be painted.
pub fn scroll_pixels(hdc: u32, dx: i32, dy: i32, area: Option<[i32; 4]>, clip: Option<[i32; 4]>) -> [i32; 4] {
    gdi32::with_dc_target(hdc, |px, w, h| {
        let whole = [0, 0, w, h];
        let meet = |a: [i32; 4], b: [i32; 4]| [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
        let clip = meet(whole, clip.unwrap_or(whole));
        let [l, t, r, b] = meet(clip, area.unwrap_or(whole));
        let before = px.to_vec();
        for y in clip[1]..clip[3] {
            for x in clip[0]..clip[2] {
                let (fx, fy) = (x - dx, y - dy);
                if fx >= l && fx < r && fy >= t && fy < b {
                    px[(y * w + x) as usize] = before[(fy * w + fx) as usize];
                }
            }
        }
        match (dx, dy) {
            (0, d) if d > 0 => [l, t, r, (t + d).min(b)],
            (0, d) if d < 0 => [l, (b + d).max(t), r, b],
            (d, 0) if d > 0 => [l, t, (l + d).min(r), b],
            (d, 0) if d < 0 => [(r + d).max(l), t, r, b],
            _ => [l, t, r, b],
        }
    })
    .unwrap_or([0; 4])
}
