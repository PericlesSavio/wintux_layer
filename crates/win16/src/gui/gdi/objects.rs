//! Brushes, pens and fonts, the colors of the system, and the choice of one for a DC.

use super::*;

/// The LOGFONT of the fonts of the system.
fn system_font() -> LogFont {
    let mut log = [0; 25];
    (log[0], log[4]) = (crate::gui::text::LINE_H as u16, 400);
    for (word, pair) in log[9..].iter_mut().zip(b"MS Sans Serif\0".chunks(2)) {
        *word = u16::from_le_bytes([pair[0], pair[1]]);
    }
    log
}

/// The color of the desktop, as COLORREF.
pub static DESKTOP_COLOR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x808000);

/// The ones the program changed, only for itself.
static SYS_COLORS: Mutex<BTreeMap<u32, u32>> = Mutex::new(BTreeMap::new());

/// SetSysColors. The color of the desktop is not the program's.
pub fn set_sys_color(i: u32, color: u32) {
    if i != 1 {
        SYS_COLORS.lock().unwrap().insert(i, color & 0xFF_FFFF);
    }
}

/// System colors (COLOR_*), as COLORREF.
pub fn sys_color(i: u32) -> u32 {
    if let Some(color) = SYS_COLORS.lock().unwrap().get(&i) {
        return *color;
    }
    match i {
        1 => DESKTOP_COLOR.load(Ordering::Relaxed), // DESKTOP (default: teal)
        2 | 13 => 0x800000,                         // ACTIVECAPTION, HIGHLIGHT
        5 | 9 | 14 | 20 => 0xFFFFFF,                // WINDOW, CAPTIONTEXT, HIGHLIGHTTEXT, BTNHIGHLIGHT
        6..=8 => 0x000000,                          // WINDOWFRAME, MENUTEXT, WINDOWTEXT
        18 | 19 => 0x000000,                        // BTNTEXT, INACTIVECAPTIONTEXT
        12 | 16 | 17 => 0x808080,                   // APPWORKSPACE, BTNSHADOW, GRAYTEXT
        _ => 0xC0C0C0,
    }
}

pub(super) fn stock(i: u32) -> Option<Obj> {
    Some(match i {
        0 => Obj::Brush(Paint::Solid(0xFFFFFF)),
        1 => Obj::Brush(Paint::Solid(0xC0C0C0)),
        2 => Obj::Brush(Paint::Solid(0x808080)),
        3 => Obj::Brush(Paint::Solid(0x404040)),
        4 => Obj::Brush(Paint::Solid(0x000000)),
        5 => Obj::Brush(Paint::Nothing),
        6 => Obj::Pen(Some(0xFFFFFF)),
        7 => Obj::Pen(Some(0x000000)),
        8 => Obj::Pen(None),
        10..=17 => Obj::Font { fnt: 0, log: system_font() },
        _ => return None,
    })
}

pub(super) const STOCK_BASE: u32 = 0x0F00;

/// Color (COLORREF) of a brush; `None` if it is null, a picture or not a brush.
pub fn brush_color(h: u32) -> Option<u32> {
    match brush_paint(h)? {
        Paint::Solid(c) | Paint::Hatch(_, c) => Some(c),
        _ => None,
    }
}

/// The brush that paints nothing (NULL_BRUSH).
pub fn is_no_brush(h: u32) -> bool {
    matches!(brush_paint(h), Some(Paint::Nothing))
}

pub fn brush_paint(h: u32) -> Option<Paint> {
    match lookup(&GDI.lock().unwrap(), h) {
        Some(Obj::Brush(p)) => Some(p),
        _ => None,
    }
}

/// Color (COLORREF) of a pen; `Some(None)` is the null pen.
pub fn pen_color(h: u32) -> Option<Option<u32>> {
    match lookup(&GDI.lock().unwrap(), h) {
        Some(Obj::Pen(c)) => Some(c),
        _ => None,
    }
}

pub fn new_brush(p: Paint) -> u32 {
    add(Obj::Brush(p))
}

pub fn is_object(h: u32) -> bool {
    lookup(&GDI.lock().unwrap(), h).is_some()
}

#[allow(non_snake_case)]
pub extern "stdcall" fn GetStockObject(i: u32) -> u32 {
    if stock(i).is_some() { STOCK_BASE + i } else { 0 }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn CreateSolidBrush(color: u32) -> u32 {
    add(Obj::Brush(Paint::Solid(color)))
}

#[allow(non_snake_case)]
pub extern "stdcall" fn CreatePen(style: u32, _width: i32, color: u32) -> u32 {
    add(Obj::Pen(if style == 5 { None } else { Some(color) })) // PS_NULL = 5
}

#[allow(non_snake_case)]
pub extern "stdcall" fn SelectObject(hdc: u32, h: u32) -> u32 {
    let mut g = GDI.lock().unwrap();
    if let Some(Obj::Bitmap { .. }) = g.objs.get(&h) {
        // apart, not to copy the picture. Only in a memory DC, which always has one: Visual Basic also tries with the
        // one of a window, and goes on drawing in the window
        return g.dcs.get_mut(&hdc).filter(|dc| dc.bitmap != 0).map_or(0, |dc| std::mem::replace(&mut dc.bitmap, h));
    }
    let Some(obj) = lookup(&g, h) else { return 0 };
    let Some(dc) = g.dcs.get_mut(&hdc) else { return 0 };
    let slot = match obj {
        Obj::Brush(_) => &mut dc.brush,
        Obj::Pen(_) => &mut dc.pen,
        Obj::Font { .. } => &mut dc.font,
        Obj::Bitmap { .. } => &mut dc.bitmap,
        Obj::Region(r) => {
            let kind = region_kind(&r);
            dc.clip = Some(r);
            return kind;
        }
    };
    std::mem::replace(slot, h)
}

#[allow(non_snake_case)]
pub extern "stdcall" fn DeleteObject(h: u32) -> i32 {
    DIBS.lock().unwrap().remove(&h);
    BMP_DIM.lock().unwrap().remove(&h);
    (GDI.lock().unwrap().objs.remove(&h).is_some() || palette::delete(h)) as i32
}

/// Logical font; `fnt` = index+1 from `fnt::find` of the bitmap font that draws it (0 = built-in font).
pub fn create_font(fnt: u32, log: LogFont) -> u32 {
    add(Obj::Font { fnt, log })
}

/// The description a font was created with.
pub fn logical_font(h: u32) -> Option<LogFont> {
    match lookup(&GDI.lock().unwrap(), h) {
        Some(Obj::Font { log, .. }) => Some(log),
        _ => None,
    }
}

/// The letters of a font, for the controls of the system; the ones of the system itself without a font.
pub fn face_of_font(h: u32) -> crate::gui::text::Face {
    match lookup(&GDI.lock().unwrap(), h) {
        Some(Obj::Font { fnt, .. }) if fnt != 0 => crate::gui::text::Face::Own(fnt),
        _ => crate::gui::text::Face::System,
    }
}

#[allow(non_snake_case)]
pub extern "stdcall" fn CreatePatternBrush(bitmap: u32) -> u32 {
    let Some(Obj::Bitmap { w, h, px, mono }) = lookup(&GDI.lock().unwrap(), bitmap) else { return 0 };
    add(Obj::Brush(Paint::Tile { w, h, px: px.into(), mono }))
}

/// A brush with the picture of a DIB in one piece: header, colors and pixels.
pub unsafe fn dib_brush(dib: u32) -> u32 {
    let Some((w, h, px)) = (unsafe { decode_dib(dib, None) }) else { return 0 };
    add(Obj::Brush(Paint::Tile { w, h, px: px.into(), mono: false }))
}
