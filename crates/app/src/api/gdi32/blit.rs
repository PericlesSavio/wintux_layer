//! Copies of rectangles between contexts.

use std::collections::BTreeMap;

use wintux_core::gdi::{self, ColorRef};
use wintux_core::pixels::{Format, Palette};

use super::{Canvas, Context, draw};
use crate::api::error::{Error, success};
use crate::api::{Export, export};
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("BitBlt", 36, bit_blt as extern "stdcall" fn(_, _, _, _, _, _, _, _, _) -> _),
        export("PatBlt", 24, pat_blt as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("StretchBlt", 44, stretch_blt as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _, _) -> _),
    ]
}

const COPY: u32 = 0x00CC_0020;

/// Points taken from somewhere, row after row without spaces.
pub struct Dots {
    /// Where the first one goes, in the drawings of the context that receives them.
    pub corner: (i32, i32),
    pub width: u32,
    pub height: u32,
    pub format: Format,
    pub palette: Palette,
    pub data: Vec<u8>,
}

impl Dots {
    fn row(&self) -> usize {
        (self.width * self.format.bytes()) as usize
    }

    /// The same picture with another size: each point becomes several, or some are left out.
    pub fn stretch(self, width: u32, height: u32) -> Self {
        if (width, height) == (self.width, self.height) {
            return self;
        }
        let new_row = (width * self.format.bytes()) as usize;
        let mut data = vec![0; new_row * height as usize];
        for (y, row) in (0u64..).zip(data.chunks_exact_mut(new_row)) {
            let from = usize::try_from(y * u64::from(self.height) / u64::from(height)).unwrap_or(0) * self.row();
            self.format.copy(row, &self.data[from..from + self.row()], None);
        }
        Self { width, height, data, ..self }
    }

    /// The same colors as another format keeps them.
    fn convert(&self, canvas: &Canvas) -> Vec<u8> {
        let is_same = self.format == canvas.format
            && (self.format != Format::Indexed || self.palette == *canvas.palette || canvas.palette == &[0; 256]);
        if is_same {
            return self.data.clone();
        }
        // Finding the nearest color of a palette is slow, and pictures have few colors.
        let mut known: BTreeMap<u32, u32> = BTreeMap::new();
        let bytes = canvas.format.bytes() as usize;
        let mut data = Vec::with_capacity((self.width * self.height) as usize * bytes);
        let mut last = (u32::MAX, 0);
        for color in self.format.colors(&self.data, &self.palette) {
            if color != last.0 {
                let [blue, green, red, _] = color.to_le_bytes();
                let find = || canvas.pixel(u32::from_le_bytes([red, green, blue, 0]));
                let value =
                    if canvas.format == Format::Indexed { *known.entry(color).or_insert_with(find) } else { find() };
                last = (color, value);
            }
            data.extend_from_slice(&last.1.to_le_bytes()[..bytes]);
        }
        data
    }

    /// Draws the points in a context. Its brush is used by the operations that need one.
    pub fn draw(&self, to: &Context, operation: u32, brush: Option<ColorRef>) -> Result<(), Error> {
        let (left, top) = self.corner;
        draw(to, |canvas| {
            let rect = [left, top, left.saturating_add_unsigned(self.width), top.saturating_add_unsigned(self.height)];
            let Some(area) = canvas.inside(rect) else { return Ok(()) };
            let data = self.convert(canvas);
            let bytes = canvas.format.bytes() as usize;
            let skipped = |at: u32, origin: i32, start: i32| {
                usize::try_from(i64::from(at) - i64::from(origin) - i64::from(start)).unwrap_or(0)
            };
            let (skip_x, skip_y) = (skipped(area.x, canvas.origin.0, left), skipped(area.y, canvas.origin.1, top));
            let size = area.width as usize * bytes;
            let rows = data.chunks_exact(self.width as usize * bytes).skip(skip_y);
            for (y, row) in (area.y..area.y + area.height).zip(rows) {
                let row = &row[skip_x * bytes..][..size];
                if operation == COPY {
                    canvas.target.write(area.x, y, row)?;
                } else {
                    paint_row(canvas, (area.x, y), row, operation, brush)?;
                }
            }
            Ok(())
        })
    }
}

/// Combines a row with what is there and with the brush.
fn paint_row(
    canvas: &mut Canvas,
    (x, y): (u32, u32),
    source: &[u8],
    operation: u32,
    brush: Option<ColorRef>,
) -> Result<(), Error> {
    let mut there = vec![0; source.len()];
    canvas.target.read(x, y, &mut there)?;
    let mut pattern = vec![0; source.len()];
    if let Some(color) = brush {
        canvas.format.fill(&mut pattern, canvas.pixel(color));
    }
    for ((there, &source), &pattern) in there.iter_mut().zip(source).zip(&pattern) {
        *there = gdi::combine(operation, pattern, source, *there);
    }
    canvas.target.write(x, y, &there)
}

/// Takes the part that exists of a rectangle. Its corner is counted from the one of the rectangle.
fn take(from: &Context, [x, y, width, height]: [i32; 4]) -> Result<Option<Dots>, Error> {
    let mut taken = None;
    draw(from, |canvas| {
        let Some(area) = canvas.inside([x, y, x.saturating_add(width), y.saturating_add(height)]) else {
            return Ok(());
        };
        let row = (area.width * canvas.format.bytes()) as usize;
        let mut data = vec![0; row * area.height as usize];
        for (y, row) in (area.y..).zip(data.chunks_exact_mut(row)) {
            canvas.target.read(area.x, y, row)?;
        }
        let start = |at: u32, origin: i32, from: i32| at.cast_signed().saturating_sub(origin).saturating_sub(from);
        taken = Some(Dots {
            corner: (start(area.x, canvas.origin.0, x), start(area.y, canvas.origin.1, y)),
            width: area.width,
            height: area.height,
            format: canvas.format,
            palette: *canvas.palette,
            data,
        });
        Ok(())
    })?;
    Ok(taken)
}

/// All the points of a bitmap.
pub fn whole(bitmap: u32) -> Result<Dots, Error> {
    let size = {
        let gdi = state::get().gdi();
        let bitmap = gdi.bitmaps.get(&bitmap).ok_or(Error::INVALID_HANDLE)?;
        [bitmap.width, bitmap.height].map(u32::cast_signed)
    };
    let context = Context { bitmap: Some(bitmap), ..Context::new(None) };
    take(&context, [0, 0, size[0], size[1]])?.ok_or(Error::INVALID_PARAMETER)
}

/// Whether the result depends on what is drawn, and not only on the brush and on what is there.
const fn has_source(operation: u32) -> bool {
    let table = operation >> 16;
    (table >> 2 ^ table) & 0x33 != 0
}

type Place = [i32; 4];

/// Copies a rectangle, as x, y, width and height, from a context to another one, or to the same one.
fn blit(to: u32, to_place: Place, from: Option<(u32, Place)>, operation: u32) -> Result<(), Error> {
    let [x, y, width, height] = to_place;
    let (to, from, brush) = {
        let mut gdi = state::get().gdi();
        let to = gdi.context(to)?.clone();
        let brush = gdi.brush_color(to.brush).flatten();
        // What cuts the drawings does not cut what is read.
        let from = match from {
            Some((from, place)) => Some((Context { clip: None, ..gdi.context(from)?.clone() }, place)),
            None => None,
        };
        (to, from, brush)
    };
    let (Ok(new_width), Ok(new_height)) = (u32::try_from(width), u32::try_from(height)) else {
        state::get().report.add_not_found("gdi32.dll: a copy that turns the picture around".to_owned());
        return Ok(());
    };
    if new_width == 0 || new_height == 0 {
        return Ok(());
    }
    let Some((from, from_place)) = from.filter(|_| has_source(operation)) else {
        // Only the brush: a row of any points, as wide as what is painted.
        return draw(&to, |canvas| {
            let Some(area) = canvas.inside([x, y, x.saturating_add(width), y.saturating_add(height)]) else {
                return Ok(());
            };
            let row = vec![0; (area.width * canvas.format.bytes()) as usize];
            (area.y..area.y + area.height).try_for_each(|y| paint_row(canvas, (area.x, y), &row, operation, brush))
        });
    };
    let [_, _, from_width, from_height] = from_place;
    if from_width <= 0 || from_height <= 0 {
        state::get().report.add_not_found("gdi32.dll: a copy that turns the picture around".to_owned());
        return Ok(());
    }
    // All of it before writing: the two may be the same place.
    let Some(mut dots) = take(&from, from_place)? else { return Ok(()) };
    if (from_width, from_height) != (width, height) {
        // The part that exists, as large as it is in the result.
        let scale = |part: i64, new: i32, old: i32| part * i64::from(new) / i64::from(old);
        let size = |part: u32, new, old| u32::try_from(scale(part.into(), new, old).max(1)).unwrap_or(1);
        let (new_width, new_height) = (size(dots.width, width, from_width), size(dots.height, height, from_height));
        let corner = |part: i32, new, old| i32::try_from(scale(part.into(), new, old)).unwrap_or(0);
        dots.corner = (corner(dots.corner.0, width, from_width), corner(dots.corner.1, height, from_height));
        dots = dots.stretch(new_width, new_height);
    }
    dots.corner = (x.saturating_add(dots.corner.0), y.saturating_add(dots.corner.1));
    dots.draw(&to, operation, brush)
}

extern "stdcall" fn bit_blt(
    to: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    from: u32,
    from_x: i32,
    from_y: i32,
    operation: u32,
) -> i32 {
    let source = (from != 0).then_some((from, [from_x, from_y, width, height]));
    success(blit(to, [x, y, width, height], source, operation))
}

extern "stdcall" fn stretch_blt(
    to: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    from: u32,
    from_x: i32,
    from_y: i32,
    from_width: i32,
    from_height: i32,
    operation: u32,
) -> i32 {
    let source = (from != 0).then_some((from, [from_x, from_y, from_width, from_height]));
    success(blit(to, [x, y, width, height], source, operation))
}

extern "stdcall" fn pat_blt(to: u32, x: i32, y: i32, width: i32, height: i32, operation: u32) -> i32 {
    success(blit(to, [x, y, width, height], None, operation))
}
