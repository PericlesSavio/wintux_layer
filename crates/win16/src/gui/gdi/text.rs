//! Text: its font, colors and place, and its size.

use super::*;

/// Index of the loaded bitmap font selected in the DC (0 = built-in font).
pub fn font_idx(hdc: u32) -> u32 {
    let g = GDI.lock().unwrap();
    match g.dcs.get(&hdc).and_then(|d| lookup(&g, d.font)) {
        Some(Obj::Font { fnt, .. }) => fnt,
        _ => 0,
    }
}

/// (text color, background color or None if transparent) of the DC.
pub fn text_style(hdc: u32) -> Option<(u32, Option<u32>)> {
    let g = GDI.lock().unwrap();
    let dc = g.dcs.get(&hdc)?;
    Some((dc.text_color, (!dc.transparent).then_some(dc.bk_color)))
}

#[allow(non_snake_case)]
pub extern "stdcall" fn SetTextAlign(hdc: u32, v: u32) -> u32 {
    GDI.lock().unwrap().dcs.get_mut(&hdc).map_or(u32::MAX, |d| std::mem::replace(&mut d.align, v))
}

#[allow(non_snake_case)]
pub extern "stdcall" fn GetTextAlign(hdc: u32) -> u32 {
    GDI.lock().unwrap().dcs.get(&hdc).map_or(u32::MAX, |d| d.align)
}

/// Current position, which TA_UPDATECP texts start from and move by their width.
pub fn advance_position(hdc: u32, width: i32) -> (i32, i32) {
    let mut g = GDI.lock().unwrap();
    let Some(d) = g.dcs.get_mut(&hdc) else { return (0, 0) };
    let at = d.pos;
    d.pos.0 += width;
    at
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn TextOutA(hdc: u32, x: i32, y: i32, s: *const u8, n: i32) -> i32 {
    unsafe {
        let Some((fg, bk)) = text_style(hdc) else { return 0 };
        let text = std::slice::from_raw_parts(s, n.max(0) as usize);
        let (mut x, mut y) = (x, y);
        let align = GetTextAlign(hdc);
        let font = crate::gui::fnt::get(font_idx(hdc));
        let (tw, lh, asc) = match &font {
            Some(f) => (f.width(text), f.height, f.ascent),
            None => (crate::gui::text::width(text), crate::gui::text::LINE_H, crate::gui::text::ASCENT),
        };
        if align & 1 != 0 {
            // TA_UPDATECP: ignores x/y, uses the current position and advances it by the text width.
            (x, y) = advance_position(hdc, tw);
        }
        match align & 6 {
            6 => x -= tw / 2,
            2 => x -= tw,
            _ => {}
        }
        if align & 24 == 24 {
            y -= asc;
        } else if align & 8 != 0 {
            y -= lh;
        }
        if std::env::var_os("WIN16_GDI_TRACE").is_some() {
            let d = with_dc_target(hdc, |_, w, h| (w, h));
            eprintln!("[gdi] text dc={hdc:x}{d:?} ({x},{y}) {:?} fg={fg:x}", String::from_utf8_lossy(text));
        }
        with_dc_target(hdc, |px, w, h| {
            let mut b = crate::gui::draw::Buf { px, w, h };
            if let Some(c) = bk {
                b.fill(x, y, x + tw, y + lh, colorref_to_px(c));
            }
            match &font {
                Some(f) => {
                    f.draw(b.px, b.w, b.h, x, y, text, colorref_to_px(fg));
                }
                None => {
                    b.text(x, y, text, colorref_to_px(fg));
                }
            }
        });
        1
    }
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn GetTextExtentPoint32A(hdc: u32, s: *const u8, n: i32, size: *mut i32) -> i32 {
    unsafe {
        let text = std::slice::from_raw_parts(s, n.max(0) as usize);
        match crate::gui::fnt::get(font_idx(hdc)) {
            Some(f) => {
                *size = f.width(text);
                *size.add(1) = f.height;
            }
            None => {
                *size = crate::gui::text::width(text);
                *size.add(1) = crate::gui::text::LINE_H;
            }
        }
        1
    }
}

#[allow(non_snake_case)]
pub unsafe extern "stdcall" fn GetTextMetricsA(hdc: u32, tm: *mut i32) -> i32 {
    unsafe {
        // TEXTMETRIC: tmHeight, tmAscent, tmDescent, tmInternalLeading, tmExternalLeading,
        //             tmAveCharWidth, tmMaxCharWidth, ...
        std::ptr::write_bytes(tm as *mut u8, 0, 56);
        if let Some(f) = crate::gui::fnt::get(font_idx(hdc)) {
            *tm = f.height;
            *tm.add(1) = f.ascent;
            *tm.add(2) = f.height - f.ascent;
            *tm.add(3) = f.internal_leading;
            *tm.add(4) = f.external_leading;
            *tm.add(5) = f.avg_width;
            *tm.add(6) = f.max_width;
            return 1;
        }
        *tm = crate::gui::text::LINE_H;
        *tm.add(1) = crate::gui::text::ASCENT;
        *tm.add(2) = crate::gui::text::LINE_H - crate::gui::text::ASCENT;
        *tm.add(5) = 8;
        *tm.add(6) = 16;
        1
    }
}

/// Text color of the DC (COLORREF).
pub fn text_color_of(hdc: u32) -> u32 {
    text_style(hdc).map_or(0, |t| t.0)
}
