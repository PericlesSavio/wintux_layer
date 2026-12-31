//! `gdi32.dll`: contexts to draw on, with their pens, brushes, letters and pictures, and what games ask of them.

mod blit;
mod dib;
mod families;
mod figures;
mod memory;
mod outlines;
mod screen;
mod shapes;
mod text;
mod wide;

pub use dib::bitmap_from_picture;
pub use memory::create_bitmap;
pub use screen::{change_screen, close_screen};
pub use text::{add_font, draw_box, draw_tabbed, draw_text, tabbed_size};

use std::collections::{BTreeMap, BTreeSet};
use std::sync::MutexGuard;

use wintux_core::font::Font;
use wintux_core::gdi::{self, ColorRef};
use wintux_core::path::WindowsPath;
use wintux_core::pixels::{self, Format, Palette};

use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::api::{opengl32, user32};
use crate::display::{Area, Surface};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    let mut all = vec![
        export("AnimatePalette", 16, animate_palette as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetSystemPaletteUse", 8, set_system_palette_use as extern "stdcall" fn(_, _) -> _),
        export("ResizePalette", 8, resize_palette as extern "stdcall" fn(_, _) -> _),
        export("CreatePalette", 4, create_palette as extern "stdcall" fn(_) -> _),
        export("CreatePen", 12, create_pen as extern "stdcall" fn(_, _, _) -> _),
        export("CreateRectRgn", 16, create_rect_rgn as extern "stdcall" fn(_, _, _, _) -> _),
        export("LineTo", 12, line_to as extern "stdcall" fn(_, _, _) -> _),
        export("MoveToEx", 16, move_to as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetCurrentPositionEx", 8, get_current_position as extern "stdcall" fn(_, _) -> _),
        export("DeleteObject", 4, delete_object as extern "stdcall" fn(_) -> _),
        export("RectInRegion", 8, rect_in_region as extern "stdcall" fn(_, _) -> _),
        export("GetCurrentObject", 8, get_current_object as extern "stdcall" fn(_, _) -> _),
        export("SelectClipRgn", 8, select_clip_rgn as extern "stdcall" fn(_, _) -> _),
        export("SelectObject", 8, select_object as extern "stdcall" fn(_, _) -> _),
        export("SetBkColor", 8, set_bk_color as extern "stdcall" fn(_, _) -> _),
        export("SetBkMode", 8, set_bk_mode as extern "stdcall" fn(_, _) -> _),
        export("SetTextColor", 8, set_text_color as extern "stdcall" fn(_, _) -> _),
        export("GetDeviceCaps", 8, get_device_caps as extern "stdcall" fn(_, _) -> _),
        export("GdiFlush", 0, gdi_flush as extern "stdcall" fn() -> _),
        export("GdiSetBatchLimit", 4, gdi_set_batch_limit as extern "stdcall" fn(_) -> _),
        export("GetNearestPaletteIndex", 8, get_nearest_palette_index as extern "stdcall" fn(_, _) -> _),
        export("GetPaletteEntries", 16, get_palette_entries as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetStockObject", 4, get_stock_object as extern "stdcall" fn(_) -> _),
        export("CreateHalftonePalette", 4, create_halftone_palette as extern "stdcall" fn(_) -> _),
        export("GetSystemPaletteEntries", 16, get_system_palette_entries as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetSystemPaletteUse", 4, get_system_palette_use as extern "stdcall" fn(_) -> _),
        export("RealizePalette", 4, realize_palette as extern "stdcall" fn(_) -> _),
        export("GetLayout", 4, get_layout as extern "stdcall" fn(_) -> _),
        export("SetLayout", 8, set_layout as extern "stdcall" fn(_, _) -> _),
        export("SelectPalette", 12, select_palette as extern "stdcall" fn(_, _, _) -> _),
        export("SetPaletteEntries", 16, set_palette_entries as extern "stdcall" fn(_, _, _, _) -> _),
    ];
    all.extend([
        export("ChoosePixelFormat", 8, opengl32::choose_pixel_format as extern "stdcall" fn(_, _) -> _),
        export("DescribePixelFormat", 16, opengl32::describe_pixel_format as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetPixelFormat", 4, opengl32::get_pixel_format as extern "stdcall" fn(_) -> _),
        export("SetPixelFormat", 12, opengl32::set_pixel_format as extern "stdcall" fn(_, _, _) -> _),
        export("SwapBuffers", 4, opengl32::swap_buffers as extern "stdcall" fn(_) -> _),
        export("GetDeviceGammaRamp", 8, no_gamma_ramp as extern "stdcall" fn(_, _) -> _),
        export("SetDeviceGammaRamp", 8, no_gamma_ramp as extern "stdcall" fn(_, _) -> _),
    ]);
    all.extend(blit::exports());
    all.extend(dib::exports());
    all.extend(figures::exports());
    all.extend(families::exports());
    all.extend(memory::exports());
    all.extend(outlines::exports());
    all.extend(shapes::exports());
    all.extend(text::exports());
    all.extend(wide::exports());
    all
}

/// The card does not change the colors of the screen: games then make their own pictures lighter.
extern "stdcall" fn no_gamma_ramp(_context: u32, _ramp: Address) -> i32 {
    success(Err(Error::NOT_SUPPORTED))
}

/// A bitmap that the program made.
pub fn bitmap(handle: u32) -> Option<Bitmap> {
    state::get().gdi().bitmaps.get(&handle).cloned()
}

/// for the usual one, 20.
extern "stdcall" fn gdi_flush() -> i32 {
    1
}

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
/// The bitmap of one point that a context in memory has before the program chooses another one.
const STOCK_BITMAP: u32 = STOCK + 21;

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
    /// What `SaveDC` kept of each context.
    saved: BTreeMap<u32, Vec<Context>>,
    /// The files of fonts that the program added, with their places in the list of `wintux_core::font`.
    font_files: Vec<(WindowsPath, usize)>,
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
    /// How its points are, for the ones that can be drawn on.
    format: Option<Format>,
    /// For the ones that the program writes by itself, where the points are in its memory, and not in `data`.
    section: Option<Address>,
    /// Whether the first row is the lowest one.
    is_upside_down: bool,
    /// Its own colors, when it has them.
    colors: Option<Box<Palette>>,
}

impl Bitmap {
    /// Where a point is in the data.
    const fn place(&self, x: u32, y: u32) -> usize {
        let y = if self.is_upside_down { self.height - 1 - y } else { y };
        y as usize * self.row + (x * self.bits / 8) as usize
    }

    /// Bits of a point, when several of them share a byte and are drawn as if they had one each.
    fn shared_bits(&self) -> Option<u32> {
        Some(self.bits).filter(|&bits| bits < 8 && self.format == Some(Format::Indexed))
    }

    /// Bytes from a point on, as they are kept.
    fn read_bytes(&self, x: u32, y: u32, bytes: &mut [u8]) -> Result<(), Error> {
        match self.address(x, y)? {
            Some(address) => address.read(bytes)?,
            None => bytes.copy_from_slice(&self.data[self.place(x, y)..][..bytes.len()]),
        }
        Ok(())
    }

    fn write_bytes(&mut self, x: u32, y: u32, bytes: &[u8]) -> Result<(), Error> {
        if let Some(address) = self.address(x, y)? {
            address.write(bytes)?;
        } else {
            let place = self.place(x, y);
            self.data[place..][..bytes.len()].copy_from_slice(bytes);
        }
        Ok(())
    }

    /// The bytes that these dots share, and how many dots of the first byte come before them.
    fn read_shared(&self, x: u32, y: u32, count: usize, bits: u32) -> Result<(Vec<u8>, u32), Error> {
        let skipped = x % (8 / bits);
        let mut bytes = vec![0; ((skipped as usize + count) * bits as usize).div_ceil(8)];
        self.read_bytes(x, y, &mut bytes)?;
        Ok((bytes, skipped))
    }

    /// Reads dots of a row, which are all inside.
    fn read_dots(&self, x: u32, y: u32, dots: &mut [u8]) -> Result<(), Error> {
        let Some(bits) = self.shared_bits() else { return self.read_bytes(x, y, dots) };
        let (bytes, skipped) = self.read_shared(x, y, dots.len(), bits)?;
        pixels::unpack(bits, skipped, &bytes, dots);
        Ok(())
    }

    /// Writes dots of a row, which are all inside.
    fn write_dots(&mut self, x: u32, y: u32, dots: &[u8]) -> Result<(), Error> {
        let Some(bits) = self.shared_bits() else { return self.write_bytes(x, y, dots) };
        let (mut bytes, skipped) = self.read_shared(x, y, dots.len(), bits)?;
        pixels::pack(bits, skipped, dots, &mut bytes);
        self.write_bytes(x, y, &bytes)
    }

    /// Where a point is in the memory of the program, if it is there.
    fn address(&self, x: u32, y: u32) -> Result<Option<Address>, Error> {
        let Some(section) = self.section else { return Ok(None) };
        Ok(Some(section.after(u32::try_from(self.place(x, y)).map_err(|_| Error::INVALID_PARAMETER)?)?))
    }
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

    /// A font of the program, or one of those that always exist.
    fn any_font(&self, handle: u32) -> Option<Font> {
        match self.objects.get(&handle) {
            Some(Object::Font(font)) => Some(*font),
            _ => (STOCK + 10..=STOCK + 17).contains(&handle).then(Font::default).filter(|_| handle != STOCK_PALETTE),
        }
    }

    /// The font of a context.
    fn font(&mut self, context: u32) -> Result<Font, Error> {
        let font = self.context(context)?.font;
        match self.objects.get(&font) {
            Some(Object::Font(font)) => Ok(*font),
            _ => Ok(Font::default()),
        }
    }

    /// The color of a brush, or nothing for the one that does not paint. `None` when it is not a brush.
    fn brush_color(&self, brush: u32) -> Option<Option<ColorRef>> {
        match self.objects.get(&brush) {
            Some(&Object::Brush(color)) => Some(color),
            _ => brush_color(brush),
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
    /// The color with which it paints, if it does.
    Brush(Option<ColorRef>),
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
    /// For a context in memory, the bitmap where it draws.
    bitmap: Option<u32>,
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
    /// Nothing is drawn inside of these either (`ExcludeClipRect`).
    holes: Vec<[i32; 4]>,
    /// of it.
    window: Option<[i32; 4]>,
    /// For windows that may be one over the other, what is seen of the window.
    sight: Sight,
    /// The window itself, or zero: a context that a program keeps goes with its window.
    owner: u32,
    /// How texts are placed from their point (`SetTextAlign`).
    text_align: u32,
    viewport: (i32, i32),
    logical: (i32, i32),
}

impl Context {
    /// Where a rectangle goes once the origins of the context move it.
    fn on_device(&self, rect: [i32; 4]) -> [i32; 4] {
        let ((view_x, view_y), (x, y)) = (self.viewport, self.logical);
        moved(rect, (view_x.saturating_sub(x), view_y.saturating_sub(y)))
    }

    /// Leaves, of where drawing goes, only what is also in this rectangle, which the viewport moves. Returns it.
    fn cut(&mut self, rect: [i32; 4]) -> [i32; 4] {
        let rect = self.on_device(rect);
        let old = self.clip.unwrap_or([i32::MIN, i32::MIN, i32::MAX, i32::MAX]);
        let new = [old[0].max(rect[0]), old[1].max(rect[1]), old[2].min(rect[2]), old[3].min(rect[3])];
        self.clip = Some(new);
        new
    }

    fn new(surface: Option<u32>) -> Self {
        Self {
            surface,
            bitmap: None,
            font: SYSTEM_FONT,
            pen: BLACK_PEN,
            brush: WHITE_BRUSH,
            text_color: 0,
            back_color: 0xFF_FFFF,
            is_transparent: false,
            character_extra: 0,
            position: (0, 0),
            clip: None,
            holes: Vec::new(),
            window: None,
            sight: Sight::default(),
            owner: 0,
            text_align: 0,
            viewport: (0, 0),
            logical: (0, 0),
        }
    }
}

/// What is seen of a window, by places of the screen.
#[derive(Clone, Default)]
pub struct Sight {
    /// Nothing of it is seen outside of it.
    pub limits: Option<[i32; 4]>,
    /// What is in front of it.
    pub covers: Vec<[i32; 4]>,
    /// Whether the context is also of its frame.
    pub has_frame: bool,
}

/// The same as `window_context`, for a window that others may cover.
pub fn sight_context(owner: u32, place: [i32; 4], sight: Sight) -> u32 {
    let handle = window_context(owner, place);
    let _ = with_context(handle, |context| context.sight = sight);
    handle
}

/// What is seen of the windows changed: their contexts learn it.
pub fn change_sights(find: impl Fn(u32, bool) -> Option<([i32; 4], Sight)>) {
    let owners: Vec<(u32, u32, bool)> = {
        let gdi = state::get().gdi();
        let of_windows = gdi.contexts.iter().filter(|(_, context)| context.owner != 0);
        of_windows.map(|(&handle, context)| (handle, context.owner, context.sight.has_frame)).collect()
    };
    for (handle, owner, has_frame) in owners {
        if let Some((place, sight)) = find(owner, has_frame) {
            let _ = with_context(handle, |context| {
                context.window = Some(place);
                context.sight = sight;
            });
        }
    }
}

/// Leaves only a rectangle of a window to draw on.
pub fn cut_context(context: u32, rect: [i32; 4]) {
    let _ = with_context(context, |context| context.clip = Some(rect));
}

/// Chooses how a context writes. Without a font, the one of the system for boxes.
pub fn choose_letters(context: u32, font: u32, color: ColorRef) {
    let _ = with_context(context, |context| {
        context.font = if font == 0 { STOCK + 17 } else { font };
        context.text_color = color;
        context.is_transparent = true;
    });
}

/// Draws a bitmap at the corner of a context.
pub fn draw_bitmap(context: u32, bitmap: u32) {
    const COPY: u32 = 0x00CC_0020;
    let target = state::get().gdi().context(context).cloned();
    if let (Ok(dots), Ok(target)) = (blit::whole(bitmap), target) {
        let _ = dots.draw(&target, COPY, None);
    }
}

pub fn delete(object: u32) {
    delete_object(object);
}

pub fn text_color(context: u32) -> ColorRef {
    with_context(context, |context| context.text_color).unwrap_or(0)
}

/// How wide the letters of a font are, and how tall.
pub fn letter_size(font: u32) -> [i32; 2] {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let font = state::get().gdi().any_font(font).unwrap_or_default();
    let width = crate::thread::with_whole_precision(|| font.width_of(LETTERS));
    [(width / 26).div_ceil(2), font.height].map(|size| i32::try_from(size).unwrap_or(8).max(1))
}

/// How wide a line of text is with a font, and how tall.
pub fn text_size(font: u32, text: &[u8]) -> [i32; 2] {
    let font = state::get().gdi().any_font(font).unwrap_or_default();
    let width = crate::thread::with_whole_precision(|| font.width_of(text));
    [width, font.height].map(|size| i32::try_from(size).unwrap_or(0))
}

pub fn fill_with_color(context: u32, rect: [i32; 4], color: ColorRef) {
    let context = state::get().gdi().context(context).cloned();
    if let Ok(context) = context {
        let _ = draw(&context, |canvas| canvas.fill(rect, color));
    }
}

/// A context to draw a window, which is at this place of the screen, until `release_context`.
pub fn window_context(owner: u32, place: [i32; 4]) -> u32 {
    let mut gdi = state::get().gdi();
    let handle = gdi.new_handle();
    gdi.contexts.insert(handle, Context { window: Some(place), owner, ..Context::new(None) });
    handle
}

/// The window of a context. `None` for the context of the screen.
pub fn window_of(context: u32) -> Option<u32> {
    state::get().gdi().contexts.get(&context).map(|context| context.owner).filter(|&owner| owner != 0)
}

/// The windows that have contexts.
pub fn window_owners() -> BTreeSet<u32> {
    state::get().gdi().contexts.values().map(|context| context.owner).filter(|&owner| owner != 0).collect()
}

/// A window has a new place on the screen: its contexts go there.
pub fn move_contexts(owner: u32, place: [i32; 4]) {
    for context in state::get().gdi().contexts.values_mut().filter(|context| context.owner == owner) {
        context.window = Some(place);
    }
}

/// A context for a surface of DirectDraw, until `release_context`.
pub fn new_context(surface: u32) -> u32 {
    let mut gdi = state::get().gdi();
    let handle = gdi.new_handle();
    gdi.contexts.insert(handle, Context::new(Some(surface)));
    handle
}

pub fn release_context(handle: u32) -> bool {
    let mut gdi = state::get().gdi();
    gdi.saved.remove(&handle);
    handle != SCREEN && gdi.contexts.remove(&handle).is_some()
}

/// Where dots are written.
enum Target<'a> {
    Surface(&'a Surface, &'a [[i32; 4]]),
    Bitmap(&'a mut Bitmap),
}

/// The parts of a row that nothing covers, each with where it starts and ends.
fn uncovered(x: u32, y: u32, width: u32, covers: &[[i32; 4]]) -> Vec<(u32, u32)> {
    let mut parts = vec![(x, x + width)];
    for &[left, top, right, bottom] in covers.iter().filter(|cover| (cover[1]..cover[3]).contains(&y.cast_signed())) {
        debug_assert!(top <= bottom, "it has rows");
        let (left, right) = (left.max(0).cast_unsigned(), right.max(0).cast_unsigned());
        parts = parts
            .into_iter()
            .flat_map(|(start, end)| [(start, end.min(left)), (start.max(right), end)])
            .filter(|(start, end)| start < end)
            .collect();
    }
    parts
}

impl Target<'_> {
    /// Reads dots of a row, which are all inside.
    fn read(&self, x: u32, y: u32, dots: &mut [u8]) -> Result<(), Error> {
        match self {
            Self::Surface(surface, _) => surface.address(x, y)?.read(dots)?,
            Self::Bitmap(bitmap) => bitmap.read_dots(x, y, dots)?,
        }
        Ok(())
    }

    /// Writes dots of a row, which are all inside.
    fn write(&mut self, x: u32, y: u32, dots: &[u8]) -> Result<(), Error> {
        match self {
            Self::Surface(surface, []) => surface.address(x, y)?.write(dots)?,
            Self::Surface(surface, covers) => {
                let size = surface.format.bytes();
                let width = u32::try_from(dots.len()).unwrap_or(0) / size;
                for (start, end) in uncovered(x, y, width, covers) {
                    let part = &dots[((start - x) * size) as usize..((end - x) * size) as usize];
                    surface.address(start, y)?.write(part)?;
                }
            }
            Self::Bitmap(bitmap) => bitmap.write_dots(x, y, dots)?,
        }
        Ok(())
    }
}

struct Canvas<'a> {
    target: Target<'a>,
    format: Format,
    palette: &'a [u32; 256],
    /// Left, top, right and bottom.
    limits: [i32; 4],
    /// Where the corner of what is drawn is on the target.
    origin: (i32, i32),
}

impl Canvas<'_> {
    fn pixel(&self, color: ColorRef) -> u32 {
        gdi::pixel(color, self.format, self.palette)
    }

    /// The part of a rectangle that is inside the limits, on the target: its corner, its width and its rows.
    fn inside(&self, rect: [i32; 4]) -> Option<Area> {
        let [left, top, right, bottom] = moved(rect, self.origin);
        let [min_x, min_y, max_x, max_y] = self.limits;
        let part = |start: i32, end: i32| {
            let (start, end) = (u32::try_from(start).ok()?, u32::try_from(end).ok()?);
            (start < end).then(|| (start, end - start))
        };
        let (x, width) = part(left.max(min_x), right.min(max_x))?;
        let (y, height) = part(top.max(min_y), bottom.min(max_y))?;
        Some(Area { x, y, width, height })
    }

    /// The dots of the part of a rectangle that is inside the limits, a row after the other.
    fn keep(&self, rect: [i32; 4]) -> Result<Option<(Area, Vec<u8>)>, Error> {
        let Some(area) = self.inside(rect) else { return Ok(None) };
        let row = (area.width * self.format.bytes()) as usize;
        let mut rows = vec![0; row * area.height as usize];
        for (y, row) in (area.y..).zip(rows.chunks_exact_mut(row)) {
            self.target.read(area.x, y, row)?;
        }
        Ok(Some((area, rows)))
    }

    /// Paints the part of a rectangle that is inside the limits.
    fn fill(&mut self, rect: [i32; 4], color: ColorRef) -> Result<(), Error> {
        let Some(area) = self.inside(rect) else { return Ok(()) };
        let mut row = vec![0; (area.width * self.format.bytes()) as usize];
        self.format.fill(&mut row, self.pixel(color));
        (area.y..area.y + area.height).try_for_each(|y| self.target.write(area.x, y, &row))
    }

    /// Turns the colors of a rectangle into their opposites, as the caret of Windows does.
    fn invert(&mut self, rect: [i32; 4]) -> Result<(), Error> {
        let Some(area) = self.inside(rect) else { return Ok(()) };
        let mut row = vec![0; (area.width * self.format.bytes()) as usize];
        for y in area.y..area.y + area.height {
            self.target.read(area.x, y, &mut row)?;
            row.iter_mut().for_each(|byte| *byte = !*byte);
            self.target.write(area.x, y, &row)?;
        }
        Ok(())
    }

    /// Paints dots, of which those outside the limits are left out.
    fn dots(&mut self, dots: impl Iterator<Item = (i32, i32)>, color: ColorRef) -> Result<(), Error> {
        let [left, top, right, bottom] = self.limits;
        let value = self.pixel(color).to_le_bytes();
        let value = &value[..self.format.bytes() as usize];
        let (from_x, from_y) = self.origin;
        let dots = dots.map(|(x, y)| (x.saturating_add(from_x), y.saturating_add(from_y)));
        for (x, y) in dots.filter(|&(x, y)| (left..right).contains(&x) && (top..bottom).contains(&y)) {
            self.target.write(x.cast_unsigned(), y.cast_unsigned(), value)?;
        }
        Ok(())
    }
}

/// Draws with a context. Without its surface, such as on the screen before DirectDraw has one, nothing is drawn; nor
/// in memory without a bitmap that can be drawn on.
fn draw(context: &Context, action: impl FnOnce(&mut Canvas) -> Result<(), Error>) -> Result<(), Error> {
    if context.window.is_some() && context.bitmap.is_none() && context.surface.is_none() {
        screen::open_screen();
    }
    let display = state::get().display();
    let primary = display.surfaces.values().find(|surface| surface.is_primary);
    // Surfaces off the screen, and bitmaps, show their colors with the palette of the screen.
    let screen_palette = primary.and_then(|primary| primary.palette);
    let colors_of = |palette: Option<u32>| {
        palette.and_then(|palette| display.palettes.get(&palette)).map_or(&[0; 256], |palette| &*palette.colors)
    };
    let (mut gdi, own_colors);
    let (target, format, size, palette) = if let Some(bitmap) = context.bitmap {
        gdi = state::get().gdi();
        let Some(bitmap) = gdi.bitmaps.get_mut(&bitmap) else { return Ok(()) };
        let Some(format) = bitmap.format else { return Ok(()) };
        let size = [bitmap.width, bitmap.height];
        own_colors = bitmap.colors.clone();
        let palette = own_colors.as_deref().unwrap_or_else(|| colors_of(screen_palette));
        (Target::Bitmap(bitmap), format, size, palette)
    } else {
        let surface = match context.surface {
            Some(surface) => display.surfaces.get(&surface),
            None => primary,
        };
        let Some(surface) = surface else { return Ok(()) };
        let size = [surface.width, surface.height];
        (
            Target::Surface(surface, &context.sight.covers),
            surface.format,
            size,
            colors_of(surface.palette.or(screen_palette)),
        )
    };
    let [width, height] = size.map(|size| i32::try_from(size).unwrap_or(i32::MAX));
    let [left, top, right, bottom] = context.window.unwrap_or([0, 0, width, height]);
    // The region that cuts is not moved by the viewport.
    let clip = context.clip.map_or([left, top, right, bottom], |clip| moved(clip, (left, top)));
    let origin = (
        left.saturating_add(context.viewport.0).saturating_sub(context.logical.0),
        top.saturating_add(context.viewport.1).saturating_sub(context.logical.1),
    );
    let limits = [
        left.max(clip[0]).max(0),
        top.max(clip[1]).max(0),
        right.min(clip[2]).min(width),
        bottom.min(clip[3]).min(height),
    ];
    let limits = context.sight.limits.map_or(limits, |seen| {
        [limits[0].max(seen[0]), limits[1].max(seen[1]), limits[2].min(seen[2]), limits[3].min(seen[3])]
    });
    let mut canvas = Canvas { target, format, palette, limits, origin };
    // What is inside of the holes is put back after drawing.
    let holes: Result<Vec<_>, _> = context
        .holes
        .iter()
        .map(|&hole| canvas.keep(moved(hole, (left.saturating_sub(origin.0), top.saturating_sub(origin.1)))))
        .collect();
    let holes = holes?;
    let drawn = action(&mut canvas);
    for (area, rows) in holes.into_iter().flatten() {
        for (y, row) in (area.y..).zip(rows.chunks_exact((area.width * format.bytes()) as usize)) {
            canvas.target.write(area.x, y, row)?;
        }
    }
    drawn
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
        Some(Object::Brush(_)) => &mut selected.brush,
        Some(Object::Region(rect)) => {
            selected.clip = Some(rect);
            selected.holes.clear();
            return SIMPLE_REGION;
        }
        // Only a context in memory draws on a bitmap.
        Some(Object::Bitmap) => return selected.bitmap.as_mut().map_or(0, |old| std::mem::replace(old, object)),
        None if object == STOCK_BITMAP => {
            return selected.bitmap.as_mut().map_or(0, |old| std::mem::replace(old, object));
        }
        None if is_stock(10, 14) || is_stock(16, 17) => &mut selected.font,
        None if is_stock(6, 8) => &mut selected.pen,
        None if brush_color(object).is_some() => &mut selected.brush,
        None => return 0,
    };
    std::mem::replace(field, object)
}

/// Whether some part of a rectangle is inside a region. The sides may come in any order.
extern "stdcall" fn rect_in_region(region: u32, rect: Address) -> i32 {
    let Some(&Object::Region(region)) = state::get().gdi().objects.get(&region) else { return 0 };
    let Ok(rect) = rect.read_numbers::<4>() else { return 0 };
    let in_order =
        |[left, top, right, bottom]: [i32; 4]| [left.min(right), top.min(bottom), left.max(right), top.max(bottom)];
    let [left, top, right, bottom] = in_order(region);
    let rect = in_order(rect.map(u32::cast_signed));
    (left.max(rect[0]) < right.min(rect[2]) && top.max(rect[1]) < bottom.min(rect[3])).into()
}

/// What is selected of a kind of object.
extern "stdcall" fn get_current_object(context: u32, kind: u32) -> u32 {
    let mut gdi = state::get().gdi();
    let palette = gdi.chosen.unwrap_or(STOCK_PALETTE);
    let Ok(context) = gdi.context(context) else { return 0 };
    match kind {
        1 => context.pen,
        2 => context.brush,
        5 => palette,
        6 => context.font,
        7 if let Some(bitmap) = context.bitmap => bitmap,
        _ => {
            drop(gdi);
            state::get().report.add_not_found(format!("gdi32.dll: GetCurrentObject, of the kind {kind}"));
            0
        }
    }
}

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
            context.holes.clear();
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
    let (color, context) = {
        let mut gdi = state::get().gdi();
        (gdi.brush_color(brush).ok_or(Error::INVALID_HANDLE)?, gdi.context(context)?.clone())
    };
    let Some(color) = color else { return Ok(()) };
    draw(&context, |canvas| canvas.fill(rect, color))
}

/// Turns the colors of a rectangle into their opposites.
pub fn invert_rect(context: u32, rect: [i32; 4]) -> Result<(), Error> {
    let context = state::get().gdi().context(context)?.clone();
    draw(&context, |canvas| canvas.invert(rect))
}

/// From left to right, as in English.
extern "stdcall" fn get_layout(_context: u32) -> u32 {
    0
}

/// There is no other. Returns the one before, which was that one.
extern "stdcall" fn set_layout(_context: u32, layout: u32) -> u32 {
    if layout != 0 {
        state::get().report.add_not_found(format!("gdi32.dll: SetLayout to {layout:#x}"));
    }
    0
}

/// Returns the palette that was in use.
extern "stdcall" fn select_palette(_context: u32, palette: u32, _is_background: i32) -> u32 {
    let mut gdi = state::get().gdi();
    if palette != STOCK_PALETTE && !gdi.palettes.contains_key(&palette) {
        return 0;
    }
    gdi.chosen.replace(palette).unwrap_or(STOCK_PALETTE)
}

/// A screen of 256 colors that is not of DirectDraw gets the ones of the palette that was chosen. Returns how many
/// changed: none, as the program would then draw everything again, and what is there already has the new ones.
extern "stdcall" fn realize_palette(_context: u32) -> u32 {
    screen::show_palette();
    0
}

extern "stdcall" fn get_system_palette_use(_context: u32) -> u32 {
    const WITH_SYSTEM_COLORS: u32 = 1;
    WITH_SYSTEM_COLORS
}

extern "stdcall" fn delete_object(object: u32) -> i32 {
    let is_stock = (STOCK..STOCK + 32).contains(&object);
    let (is_done, section) = {
        let mut gdi = state::get().gdi();
        let section = gdi.bitmaps.remove(&object).and_then(|bitmap| bitmap.section);
        (is_stock || gdi.palettes.remove(&object).is_some() || gdi.objects.remove(&object).is_some(), section)
    };
    if let Some(section) = section {
        state::get().heaps().give_back(section.0);
    }
    is_done.into()
}

extern "stdcall" fn get_stock_object(number: u32) -> u32 {
    STOCK + number
}

/// The usual size of letters in Windows.
const DOTS_PER_INCH: u32 = 96;

extern "stdcall" fn get_device_caps(_context: u32, what: u32) -> u32 {
    const WIDTH: u32 = 8;
    const HEIGHT: u32 = 10;
    const BITS: u32 = 12;
    const PLANES: u32 = 14;
    /// `RASTERCAPS`: the ways of copying pictures, which are all done here.
    const COPIES: u32 = 38;
    const EVERY_COPY: u32 = 0x2A99;
    const HAS_PALETTE: u32 = 0x100;
    // The dots of an inch.
    const ACROSS: u32 = 88;
    const DOWN: u32 = 90;
    match what {
        WIDTH => state::get().display().mode.width,
        HEIGHT => state::get().display().mode.height,
        BITS => state::get().display().mode.format.bytes() * 8,
        PLANES => 1,
        COPIES if state::get().display().mode.format == Format::Indexed => EVERY_COPY | HAS_PALETTE,
        COPIES => EVERY_COPY,
        ACROSS | DOWN => DOTS_PER_INCH,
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

const PALETTE_SIZE: usize = 256;

/// A palette with the colors of Windows at its ends, and others between them, as red, green, blue and flags.
fn with_system_colors(mut colors: [[u8; 4]; PALETTE_SIZE]) -> [[u8; 4]; PALETTE_SIZE] {
    const HALF: usize = 10;
    for (index, [red, green, blue]) in SYSTEM_COLORS.into_iter().enumerate() {
        let place = if index < HALF { index } else { PALETTE_SIZE - 2 * HALF + index };
        colors[place] = [red, green, blue, 0];
    }
    colors
}

/// Returns how many colors were written or, without a place to write, how many there are.
extern "stdcall" fn get_system_palette_entries(_context: u32, first: u32, count: u32, to: Address) -> u32 {
    const COUNT: u32 = 256;
    if to == Address(0) {
        return COUNT;
    }
    let entries = with_system_colors([[0; 4]; PALETTE_SIZE]);
    let end = first.saturating_add(count).min(COUNT);
    let Some(chosen) = entries.get(first as usize..end as usize) else { return 0 };
    if to.write(chosen.as_flattened()).is_ok() { end - first } else { 0 }
}

/// A palette to show pictures of any colors: 8 levels of red and of green, and 4 of blue.
fn halftone_colors() -> [[u8; 4]; PALETTE_SIZE] {
    let level = |value: usize, step: usize| u8::try_from(value * step).unwrap_or(u8::MAX);
    with_system_colors(std::array::from_fn(|index| {
        [level(index & 7, 0x20), level(index >> 3 & 7, 0x20), level(index >> 6, 0x40), 0]
    }))
}

extern "stdcall" fn create_halftone_palette(_context: u32) -> u32 {
    let mut gdi = state::get().gdi();
    let palette = gdi.new_handle();
    gdi.palettes.insert(palette, halftone_colors().to_vec());
    palette
}

/// The colors that a picture without its own ones gets when it goes to one with a palette of this many bits: the ones
/// of the palette that the program chose or, without it, colors of every kind.
fn colors_for(bits: u32) -> Palette {
    let of = |[red, green, blue]: [u8; 3]| u32::from_le_bytes([blue, green, red, 0]);
    let mut colors = [0; 256];
    match bits {
        1 => colors[1] = 0xFF_FFFF,
        // The ones of the oldest cards: from both ends of the ones of Windows, without the four that are only its own.
        4 => {
            let own = SYSTEM_COLORS.iter().enumerate().filter(|(index, _)| !(8..12).contains(index));
            colors.iter_mut().zip(own).for_each(|(color, (_, &own))| *color = of(own));
        }
        _ => {
            let gdi = state::get().gdi();
            let chosen = gdi.chosen.and_then(|palette| gdi.palettes.get(&palette)).cloned();
            let chosen = chosen.unwrap_or_else(|| halftone_colors().to_vec());
            let chosen = chosen.into_iter().map(|[red, green, blue, _]| of([red, green, blue]));
            colors.iter_mut().zip(chosen).for_each(|(color, chosen)| *color = chosen);
        }
    }
    colors
}

/// The same change as `SetPaletteEntries`: what was drawn already keeps its colors.
extern "stdcall" fn animate_palette(palette: u32, first: u32, count: u32, from: Address) -> i32 {
    (set_palette_entries(palette, first, count, from) != 0).into()
}

/// The screen has room for every color, so nothing changes. Returns what was chosen before.
extern "stdcall" fn set_system_palette_use(context: u32, _wanted: u32) -> u32 {
    get_system_palette_use(context)
}

extern "stdcall" fn resize_palette(palette: u32, size: u32) -> i32 {
    const LARGEST: u32 = 1024;
    let mut gdi = state::get().gdi();
    let found = gdi.palettes.get_mut(&palette).filter(|_| (1..=LARGEST).contains(&size));
    found.map(|colors| colors.resize(size as usize, [0; 4])).is_some().into()
}

#[cfg(test)]
mod tests {
    use super::uncovered;

    #[test]
    fn a_row_shows_only_what_nothing_covers() {
        let covers = [[2, 0, 4, 10], [6, 5, 20, 10], [-5, 5, 1, 10]];
        assert_eq!(uncovered(0, 0, 10, &covers), [(0, 2), (4, 10)]);
        assert_eq!(uncovered(0, 5, 10, &covers), [(1, 2), (4, 6)]);
        assert_eq!(uncovered(0, 10, 10, &covers), [(0, 10)]);
        assert_eq!(uncovered(2, 0, 2, &covers), []);
    }
}
