//! Drawing without DirectDraw: on its surfaces, which are the only screen.

mod text;

pub use text::{draw_box, draw_text};

use std::collections::BTreeMap;
use std::sync::MutexGuard;

use wintux_core::font::Font;
use wintux_core::gdi::{self, ColorRef};

use crate::api::error::{Error, success, value_or};
use crate::api::user32;
use crate::api::{Export, export};
use crate::display::Surface;
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    let mut all = vec![
        export("CreatePalette", 4, create_palette as extern "stdcall" fn(_) -> _),
        export("CreatePen", 12, create_pen as extern "stdcall" fn(_, _, _) -> _),
        export("CreateRectRgn", 16, create_rect_rgn as extern "stdcall" fn(_, _, _, _) -> _),
        export("LineTo", 12, line_to as extern "stdcall" fn(_, _, _) -> _),
        export("MoveToEx", 16, move_to as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetCurrentPositionEx", 8, get_current_position as extern "stdcall" fn(_, _) -> _),
        export("DeleteObject", 4, delete_object as extern "stdcall" fn(_) -> _),
        export("SelectClipRgn", 8, select_clip_rgn as extern "stdcall" fn(_, _) -> _),
        export("SelectObject", 8, select_object as extern "stdcall" fn(_, _) -> _),
        export("SetBkColor", 8, set_bk_color as extern "stdcall" fn(_, _) -> _),
        export("SetBkMode", 8, set_bk_mode as extern "stdcall" fn(_, _) -> _),
        export("SetTextColor", 8, set_text_color as extern "stdcall" fn(_, _) -> _),
        export("GetDeviceCaps", 8, get_device_caps as extern "stdcall" fn(_, _) -> _),
        export("SetViewportOrgEx", 16, set_viewport_org as extern "stdcall" fn(_, _, _, _) -> _),
        export("GdiSetBatchLimit", 4, gdi_set_batch_limit as extern "stdcall" fn(_) -> _),
        export("CreateBitmapIndirect", 4, create_bitmap_indirect as extern "stdcall" fn(_) -> _),
        export("GetNearestPaletteIndex", 8, get_nearest_palette_index as extern "stdcall" fn(_, _) -> _),
        export("GetPaletteEntries", 16, get_palette_entries as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetStockObject", 4, get_stock_object as extern "stdcall" fn(_) -> _),
        export("GetSystemPaletteEntries", 16, get_system_palette_entries as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetSystemPaletteUse", 4, get_system_palette_use as extern "stdcall" fn(_) -> _),
        export("RealizePalette", 4, realize_palette as extern "stdcall" fn(_) -> _),
        export("SelectPalette", 12, select_palette as extern "stdcall" fn(_, _, _) -> _),
        export("SetPaletteEntries", 16, set_palette_entries as extern "stdcall" fn(_, _, _, _) -> _),
    ];
    all.extend(text::exports());
    all
}

/// Moves the point (0, 0) of the drawings of a context. The old place is written in `old`, when it is given.
extern "stdcall" fn set_viewport_org(context: u32, x: i32, y: i32, old: Address) -> i32 {
    let before = with_context(context, |context| std::mem::replace(&mut context.viewport, (x, y)));
    success(before.and_then(|(old_x, old_y)| {
        if old != Address(0) {
            old.write_numbers(&[old_x, old_y].map(i32::cast_unsigned))?;
        }
        Ok(())
    }))
}

/// From a `BITMAP`: its kind, width, height, bytes in a row, planes and bits of a point, and where its points are.
extern "stdcall" fn create_bitmap_indirect(description: Address) -> u32 {
    let bitmap = description.read_numbers().and_then(|[_, width, height, row, planes_and_bits, points]| {
        let fits = |side: u32| (1..=0x8000).contains(&side.cast_signed());
        let [planes, bits] = [planes_and_bits & 0xFFFF, planes_and_bits >> 16];
        // Each row ends at an even byte.
        let is_valid = fits(width) && fits(height) && planes == 1 && [1, 4, 8, 16, 24, 32].contains(&bits);
        if !is_valid || row % 2 != 0 || row < (width * bits).div_ceil(16) * 2 {
            return Ok(None);
        }
        let mut data = vec![0; row as usize * height as usize];
        if points != 0 {
            Address(points).read(&mut data)?;
        }
        Ok(Some(Bitmap { width, height, row: row as usize, bits, data }))
    });
    match bitmap {
        Ok(Some(bitmap)) => {
            let mut gdi = state::get().gdi();
            let handle = gdi.add(Object::Bitmap);
            gdi.bitmaps.insert(handle, bitmap);
            handle
        }
        Ok(None) => value_or(0, Err(Error::INVALID_PARAMETER)),
        Err(error) => value_or(0, Err(Error::from(error))),
    }
}

/// A bitmap that the program made.
pub fn bitmap(handle: u32) -> Option<Bitmap> {
    state::get().gdi().bitmaps.get(&handle).cloned()
}

/// We draw at once, so the number of drawings that Windows keeps before it draws them is only remembered. Zero asks
/// for the usual one, 20.
extern "stdcall" fn gdi_set_batch_limit(limit: u32) -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering};
    const USUAL: u32 = 20;
    static LIMIT: AtomicU32 = AtomicU32::new(USUAL);
    LIMIT.swap(if limit == 0 { USUAL } else { limit }, Ordering::Relaxed)
}

/// Objects that always exist: this number plus the one by which programs ask for them.
const STOCK: u32 = 0x0100_0000;
const WHITE_BRUSH: u32 = STOCK;
const BLACK_PEN: u32 = STOCK + 7;
const SYSTEM_FONT: u32 = STOCK + 13;
const STOCK_PALETTE: u32 = STOCK + 15;

/// The context of the screen, which `GetDC` of user32 gives: it draws on the surface of DirectDraw that is shown.
pub const SCREEN: u32 = 0x0002_0001;

/// The objects of GDI that the program made, and the contexts in which it draws.
#[derive(Default)]
pub struct Gdi {
    /// The palettes, with their colors as `PALETTEENTRY`: red, green, blue and flags. While DirectDraw has the screen,
    /// only its own palettes change what is seen.
    palettes: BTreeMap<u32, Vec<[u8; 4]>>,
    chosen: Option<u32>,
    objects: BTreeMap<u32, Object>,
    contexts: BTreeMap<u32, Context>,
    bitmaps: BTreeMap<u32, Bitmap>,
    created: u32,
}

/// The points of a bitmap that the program made.
#[derive(Clone, Debug)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    /// Bytes in each row.
    pub row: usize,
    /// Bits for each point.
    pub bits: u32,
    pub data: Vec<u8>,
}

impl Gdi {
    /// A handle unlike any other: of a palette, another object or a context.
    fn new_handle(&mut self) -> u32 {
        const FIRST: u32 = 0x0200_0000;
        self.created += 1;
        FIRST + self.created * 4
    }

    fn add(&mut self, object: Object) -> u32 {
        let handle = self.new_handle();
        self.objects.insert(handle, object);
        handle
    }

    /// A context, which for the screen always exists.
    fn context(&mut self, handle: u32) -> Result<&mut Context, Error> {
        if handle == SCREEN {
            return Ok(self.contexts.entry(SCREEN).or_insert_with(|| Context::new(None)));
        }
        self.contexts.get_mut(&handle).ok_or(Error::INVALID_HANDLE)
    }

    /// The font of a context.
    fn font(&mut self, context: u32) -> Result<Font, Error> {
        let font = self.context(context)?.font;
        match self.objects.get(&font) {
            Some(Object::Font(font)) => Ok(*font),
            _ => Ok(Font::default()),
        }
    }

    /// The color of the pen of a context, if it draws.
    fn pen_color(&mut self, context: u32) -> Result<Option<ColorRef>, Error> {
        const STOCK_PENS: [Option<ColorRef>; 3] = [Some(0xFF_FFFF), Some(0), None];
        let pen = self.context(context)?.pen;
        Ok(match self.objects.get(&pen) {
            Some(&Object::Pen(color)) => color,
            _ => STOCK_PENS.get(pen.wrapping_sub(STOCK + 6) as usize).copied().flatten(),
        })
    }
}

/// What a program makes and then selects in a context.
#[derive(Clone, Copy, Debug)]
enum Object {
    Font(Font),
    /// The color of its lines: none for the pen that does not draw.
    Pen(Option<ColorRef>),
    /// A rectangle: left, top, right and bottom.
    Region([i32; 4]),
    /// Its points are in `Gdi::bitmaps`.
    Bitmap,
}

/// Where and how a program draws.
#[derive(Clone)]
pub struct Context {
    /// The surface of DirectDraw, or none for the one that is shown.
    surface: Option<u32>,
    font: u32,
    pen: u32,
    brush: u32,
    text_color: ColorRef,
    back_color: ColorRef,
    /// Whether text leaves what is behind its letters, or paints it with the color of the background.
    is_transparent: bool,
    /// Dots added after each letter of a text.
    character_extra: i32,
    position: (i32, i32),
    /// Nothing is drawn outside of it.
    clip: Option<[i32; 4]>,
    /// For a window, where it is on the screen: its corner is where its drawing starts, and nothing is drawn outside
    /// of it.
    window: Option<[i32; 4]>,
    /// How texts are placed from their point (`SetTextAlign`).
    text_align: u32,
    /// Where the point (0, 0) of the drawings goes, from the corner of the window or of the surface.
    viewport: (i32, i32),
}

impl Context {
    fn new(surface: Option<u32>) -> Self {
        Self {
            surface,
            font: SYSTEM_FONT,
            pen: BLACK_PEN,
            brush: WHITE_BRUSH,
            text_color: 0,
            back_color: 0xFF_FFFF,
            is_transparent: false,
            character_extra: 0,
            position: (0, 0),
            clip: None,
            window: None,
            text_align: 0,
            viewport: (0, 0),
        }
    }
}

/// A context to draw a window, which is at this place of the screen, until `release_context`.
pub fn window_context(place: [i32; 4]) -> u32 {
    let mut gdi = state::get().gdi();
    let handle = gdi.new_handle();
    gdi.contexts.insert(handle, Context { window: Some(place), ..Context::new(None) });
    handle
}

/// A context for a surface of DirectDraw, until `release_context`.
pub fn new_context(surface: u32) -> u32 {
    let mut gdi = state::get().gdi();
    let handle = gdi.new_handle();
    gdi.contexts.insert(handle, Context::new(Some(surface)));
    handle
}

pub fn release_context(handle: u32) -> bool {
    handle != SCREEN && state::get().gdi().contexts.remove(&handle).is_some()
}

/// The surface where a context draws, as pixels with their palette, and the part of it where drawing goes.
struct Canvas<'a> {
    surface: &'a Surface,
    palette: &'a [u32; 256],
    /// Left, top, right and bottom.
    limits: [i32; 4],
    /// Where the corner of what is drawn is on the surface.
    origin: (i32, i32),
}

impl Canvas<'_> {
    fn pixel(&self, color: ColorRef) -> u32 {
        gdi::pixel(color, self.surface.format, self.palette)
    }

    /// Paints the part of a rectangle that is inside the limits.
    fn fill(&self, rect: [i32; 4], color: ColorRef) -> Result<(), Error> {
        let (x, y) = self.origin;
        let [left, top, right, bottom] = moved(rect, (x, y));
        let [min_x, min_y, max_x, max_y] = self.limits;
        let area = self.surface.area([left.max(min_x), top.max(min_y), right.min(max_x), bottom.min(max_y)]);
        Ok(area.map(|area| self.surface.fill(area, self.pixel(color))).transpose().map(|_| ())?)
    }

    /// Turns the colors of a rectangle into their opposites, as the caret of Windows does.
    fn invert(&self, rect: [i32; 4]) -> Result<(), Error> {
        let [left, top, right, bottom] = moved(rect, self.origin);
        let [min_x, min_y, max_x, max_y] = self.limits;
        let size = self.surface.format.bytes() as usize;
        for y in top.max(min_y)..bottom.min(max_y) {
            for x in left.max(min_x)..right.min(max_x) {
                let place = self.surface.address(x.cast_unsigned(), y.cast_unsigned())?;
                let mut value = [0; 4];
                place.read(&mut value[..size])?;
                place.write(&value[..size].iter().map(|byte| !byte).collect::<Vec<u8>>())?;
            }
        }
        Ok(())
    }

    /// Paints dots, of which those outside the limits are left out.
    fn dots(&self, dots: impl Iterator<Item = (i32, i32)>, color: ColorRef) -> Result<(), Error> {
        let [left, top, right, bottom] = self.limits;
        let value = self.pixel(color).to_le_bytes();
        let value = &value[..self.surface.format.bytes() as usize];
        let (from_x, from_y) = self.origin;
        let dots = dots.map(|(x, y)| (x.saturating_add(from_x), y.saturating_add(from_y)));
        for (x, y) in dots.filter(|&(x, y)| (left..right).contains(&x) && (top..bottom).contains(&y)) {
            self.surface.address(x.cast_unsigned(), y.cast_unsigned())?.write(value)?;
        }
        Ok(())
    }
}

/// Draws with a context. Without its surface, such as on the screen before DirectDraw has one, nothing is drawn.
fn draw(context: &Context, action: impl FnOnce(&Canvas) -> Result<(), Error>) -> Result<(), Error> {
    let display = state::get().display();
    let primary = display.surfaces.values().find(|surface| surface.is_primary);
    let surface = match context.surface {
        Some(surface) => display.surfaces.get(&surface),
        None => primary,
    };
    let Some(surface) = surface else { return Ok(()) };
    // Surfaces off the screen show their colors with the palette of the screen.
    let palette = surface.palette.or(primary.and_then(|primary| primary.palette));
    let palette =
        palette.and_then(|palette| display.palettes.get(&palette)).map_or(&[0; 256], |palette| &*palette.colors);
    let [width, height] = [surface.width, surface.height].map(|size| i32::try_from(size).unwrap_or(i32::MAX));
    let [left, top, right, bottom] = context.window.unwrap_or([0, 0, width, height]);
    // The region that cuts is not moved by the viewport.
    let clip = context.clip.map_or([left, top, right, bottom], |clip| moved(clip, (left, top)));
    let origin = (left.saturating_add(context.viewport.0), top.saturating_add(context.viewport.1));
    let limits = [
        left.max(clip[0]).max(0),
        top.max(clip[1]).max(0),
        right.min(clip[2]).min(width),
        bottom.min(clip[3]).min(height),
    ];
    action(&Canvas { surface, palette, limits, origin })
}

/// A rectangle moved by some distance.
fn moved([left, top, right, bottom]: [i32; 4], (x, y): (i32, i32)) -> [i32; 4] {
    [left.saturating_add(x), top.saturating_add(y), right.saturating_add(x), bottom.saturating_add(y)]
}

/// Reads a context and maybe changes it.
fn with_context<T>(handle: u32, action: impl FnOnce(&mut Context) -> T) -> Result<T, Error> {
    state::get().gdi().context(handle).map(action)
}

/// From a `LOGPALETTE`: its version, how many colors it has, and the colors.
extern "stdcall" fn create_palette(from: Address) -> u32 {
    let read = || {
        let [first] = from.read_numbers()?;
        let mut colors = vec![[0; 4]; (first >> 16) as usize];
        from.after(4)?.read(colors.as_flattened_mut())?;
        let mut gdi = state::get().gdi();
        let palette = gdi.new_handle();
        gdi.palettes.insert(palette, colors);
        Ok(palette)
    };
    value_or(0, read())
}

/// The colors of a palette from `first`, up to `count`. Returns how many there are.
fn palette_colors(palette: u32, first: u32, count: u32) -> Option<(MutexGuard<'static, Gdi>, std::ops::Range<usize>)> {
    let gdi = state::get().gdi();
    let size = gdi.palettes.get(&palette)?.len();
    let start = (first as usize).min(size);
    let end = start.saturating_add(count as usize).min(size);
    Some((gdi, start..end))
}

/// Returns how many colors changed.
extern "stdcall" fn set_palette_entries(palette: u32, first: u32, count: u32, from: Address) -> u32 {
    let Some((mut gdi, range)) = palette_colors(palette, first, count) else { return 0 };
    let Some(colors) = gdi.palettes.get_mut(&palette) else { return 0 };
    let changed = from.read(colors[range.clone()].as_flattened_mut());
    if changed.is_ok() { u32::try_from(range.len()).unwrap_or(0) } else { 0 }
}

/// Returns how many colors were written or, without a place to write, how many the palette has.
/// The color of a palette nearest to one, or `CLR_INVALID`.
extern "stdcall" fn get_nearest_palette_index(palette: u32, color: ColorRef) -> u32 {
    const CLR_INVALID: u32 = u32::MAX;
    let [red, green, blue, _] = color.to_le_bytes();
    let gdi = state::get().gdi();
    let colors =
        gdi.palettes.get(&palette).map(|colors| colors.iter().map(|&[red, green, blue, _]| [red, green, blue]));
    colors.and_then(|colors| gdi::nearest(colors, [red, green, blue])).unwrap_or(CLR_INVALID)
}

extern "stdcall" fn get_palette_entries(palette: u32, first: u32, count: u32, to: Address) -> u32 {
    let Some((gdi, range)) = palette_colors(palette, first, count) else { return 0 };
    let Some(colors) = gdi.palettes.get(&palette) else { return 0 };
    if to == Address(0) {
        return u32::try_from(colors.len()).unwrap_or(0);
    }
    if to.write(colors[range.clone()].as_flattened()).is_ok() { u32::try_from(range.len()).unwrap_or(0) } else { 0 }
}

/// Pens of any width draw lines one dot wide.
extern "stdcall" fn create_pen(style: u32, _width: u32, color: ColorRef) -> u32 {
    const NULL_STYLE: u32 = 5;
    state::get().gdi().add(Object::Pen((style != NULL_STYLE).then_some(color)))
}

extern "stdcall" fn create_rect_rgn(left: i32, top: i32, right: i32, bottom: i32) -> u32 {
    state::get().gdi().add(Object::Region([left, top, right, bottom]))
}

/// Returns what was selected before of the same kind. A region is copied, and then the kind of region is returned.
extern "stdcall" fn select_object(context: u32, object: u32) -> u32 {
    const SIMPLE_REGION: u32 = 2;
    let mut gdi = state::get().gdi();
    let kind = gdi.objects.get(&object).copied();
    let Ok(selected) = gdi.context(context) else { return 0 };
    let is_stock = |first: u32, last: u32| (STOCK + first..=STOCK + last).contains(&object);
    let field = match kind {
        Some(Object::Font(_)) => &mut selected.font,
        Some(Object::Pen(_)) => &mut selected.pen,
        Some(Object::Region(rect)) => {
            selected.clip = Some(rect);
            return SIMPLE_REGION;
        }
        Some(Object::Bitmap) => {
            drop(gdi);
            state::get().report.add_not_found("gdi32.dll: SelectObject, of a bitmap".to_owned());
            return 0;
        }
        None if is_stock(10, 14) || is_stock(16, 17) => &mut selected.font,
        None if is_stock(6, 8) => &mut selected.pen,
        None if brush_color(object).is_some() => &mut selected.brush,
        None => return 0,
    };
    std::mem::replace(field, object)
}

/// Without a region, drawing goes anywhere. Returns the kind of region.
extern "stdcall" fn select_clip_rgn(context: u32, region: u32) -> u32 {
    const NULL_REGION: u32 = 1;
    const SIMPLE_REGION: u32 = 2;
    const ERROR: u32 = 0;
    let mut gdi = state::get().gdi();
    let rect = match gdi.objects.get(&region) {
        Some(&Object::Region(rect)) => Some(rect),
        _ if region == 0 => None,
        _ => return ERROR,
    };
    match gdi.context(context) {
        Ok(context) => {
            context.clip = rect;
            if rect.is_some() { SIMPLE_REGION } else { NULL_REGION }
        }
        Err(_) => ERROR,
    }
}

/// Moves the place where the next line starts, and says where it was as `POINT`.
/// Where the next line starts, as `POINT`.
extern "stdcall" fn get_current_position(context: u32, to: Address) -> i32 {
    let position = with_context(context, |context| context.position);
    success(position.and_then(|(x, y)| Ok(to.write_numbers(&[x.cast_unsigned(), y.cast_unsigned()])?)))
}

extern "stdcall" fn move_to(context: u32, x: i32, y: i32, old: Address) -> i32 {
    let moved = with_context(context, |context| std::mem::replace(&mut context.position, (x, y)));
    success(moved.and_then(|(old_x, old_y)| {
        if old != Address(0) {
            old.write_numbers(&[old_x, old_y].map(i32::cast_unsigned))?;
        }
        Ok(())
    }))
}

/// Draws a line with the pen, from where the last one ended to just before this point.
extern "stdcall" fn line_to(context: u32, x: i32, y: i32) -> i32 {
    let line = || {
        let (color, context) = {
            let mut gdi = state::get().gdi();
            let color = gdi.pen_color(context)?;
            let context = gdi.context(context)?;
            let start = std::mem::replace(&mut context.position, (x, y));
            (color, Context { position: start, ..context.clone() })
        };
        let Some(color) = color else { return Ok(()) };
        draw(&context, |canvas| canvas.dots(gdi::line(context.position, (x, y)).into_iter(), color))
    };
    success(line())
}

/// Returns the color that was in use, or `CLR_INVALID`.
extern "stdcall" fn set_text_color(context: u32, color: ColorRef) -> ColorRef {
    value_or(u32::MAX, with_context(context, |context| std::mem::replace(&mut context.text_color, color)))
}

extern "stdcall" fn set_bk_color(context: u32, color: ColorRef) -> ColorRef {
    value_or(u32::MAX, with_context(context, |context| std::mem::replace(&mut context.back_color, color)))
}

/// Returns the mode that was in use.
extern "stdcall" fn set_bk_mode(context: u32, mode: u32) -> u32 {
    const TRANSPARENT: u32 = 1;
    const OPAQUE: u32 = 2;
    if !matches!(mode, TRANSPARENT | OPAQUE) {
        return 0;
    }
    let old = with_context(context, |context| std::mem::replace(&mut context.is_transparent, mode == TRANSPARENT));
    value_or(0, old.map(|was| if was { TRANSPARENT } else { OPAQUE }))
}

/// The colors of a box to write in, as Windows has them, for a window that does not choose others. Returns the brush
/// of its background.
pub fn box_colors(context: u32) -> u32 {
    const COLOR_WINDOW: u32 = 5;
    const COLOR_WINDOWTEXT: u32 = 8;
    let colors = with_context(context, |context| {
        context.text_color = user32::system_color(COLOR_WINDOWTEXT);
        context.back_color = user32::system_color(COLOR_WINDOW);
        context.is_transparent = false;
    });
    // A system color plus one is its brush.
    if colors.is_ok() { COLOR_WINDOW + 1 } else { 0 }
}

/// The color of a brush, or nothing for the one that does not paint. A system color plus one is a brush too.
fn brush_color(brush: u32) -> Option<Option<ColorRef>> {
    const STOCK_COLORS: [ColorRef; 5] = [0xFF_FFFF, 0xC0_C0C0, 0x80_8080, 0x40_4040, 0];
    const NULL_BRUSH: u32 = STOCK + 5;
    match brush {
        1..=31 => Some(Some(user32::system_color(brush - 1))),
        NULL_BRUSH => Some(None),
        _ => STOCK_COLORS.get(brush.checked_sub(STOCK)? as usize).map(|&color| Some(color)),
    }
}

/// Paints a rectangle, given as left, top, right and bottom, with a brush.
pub fn fill_rect(context: u32, rect: [i32; 4], brush: u32) -> Result<(), Error> {
    let color = brush_color(brush).ok_or(Error::INVALID_HANDLE)?;
    let Some(color) = color else { return Ok(()) };
    let context = state::get().gdi().context(context).map(|context| context.clone())?;
    draw(&context, |canvas| canvas.fill(rect, color))
}

/// Returns the palette that was in use.
extern "stdcall" fn select_palette(_context: u32, palette: u32, _is_background: i32) -> u32 {
    let mut gdi = state::get().gdi();
    if palette != STOCK_PALETTE && !gdi.palettes.contains_key(&palette) {
        return 0;
    }
    gdi.chosen.replace(palette).unwrap_or(STOCK_PALETTE)
}

/// Returns how many colors of the screen changed: none, because DirectDraw has it.
extern "stdcall" fn realize_palette(_context: u32) -> u32 {
    0
}

extern "stdcall" fn get_system_palette_use(_context: u32) -> u32 {
    const WITH_SYSTEM_COLORS: u32 = 1;
    WITH_SYSTEM_COLORS
}

extern "stdcall" fn delete_object(object: u32) -> i32 {
    let is_stock = (STOCK..STOCK + 32).contains(&object);
    let mut gdi = state::get().gdi();
    gdi.bitmaps.remove(&object);
    (is_stock || gdi.palettes.remove(&object).is_some() || gdi.objects.remove(&object).is_some()).into()
}

extern "stdcall" fn get_stock_object(number: u32) -> u32 {
    STOCK + number
}

extern "stdcall" fn get_device_caps(_context: u32, what: u32) -> u32 {
    const WIDTH: u32 = 8;
    const HEIGHT: u32 = 10;
    const BITS: u32 = 12;
    const PLANES: u32 = 14;
    match what {
        WIDTH => state::get().display().mode.width,
        HEIGHT => state::get().display().mode.height,
        BITS => state::get().display().mode.format.bytes() * 8,
        PLANES => 1,
        _ => {
            state::get().report.add_not_found(format!("GetDeviceCaps {what}"));
            0
        }
    }
}

/// The twenty colors that Windows keeps for itself, half at each end of the palette, as red, green and blue.
const SYSTEM_COLORS: [[u8; 3]; 20] = [
    [0, 0, 0],
    [128, 0, 0],
    [0, 128, 0],
    [128, 128, 0],
    [0, 0, 128],
    [128, 0, 128],
    [0, 128, 128],
    [192, 192, 192],
    [192, 220, 192],
    [166, 202, 240],
    [255, 251, 240],
    [160, 160, 164],
    [128, 128, 128],
    [255, 0, 0],
    [0, 255, 0],
    [255, 255, 0],
    [0, 0, 255],
    [255, 0, 255],
    [0, 255, 255],
    [255, 255, 255],
];

/// Returns how many colors were written or, without a place to write, how many there are.
extern "stdcall" fn get_system_palette_entries(_context: u32, first: u32, count: u32, to: Address) -> u32 {
    const COUNT: u32 = 256;
    const HALF: usize = 10;
    if to == Address(0) {
        return COUNT;
    }
    let mut entries = [[0; 4]; COUNT as usize];
    for (index, [red, green, blue]) in SYSTEM_COLORS.into_iter().enumerate() {
        let place = if index < HALF { index } else { COUNT as usize - 2 * HALF + index };
        entries[place] = [red, green, blue, 0];
    }
    let end = first.saturating_add(count).min(COUNT);
    let Some(chosen) = entries.get(first as usize..end as usize) else { return 0 };
    if to.write(chosen.as_flattened()).is_ok() { end - first } else { 0 }
}
