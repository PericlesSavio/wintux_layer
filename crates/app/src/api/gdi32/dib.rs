//! Pictures described by the program (`BITMAPINFO`), in its own memory.

use wintux_core::pixels::{Format, Palette};

use super::blit::{Dots, whole};
use super::memory::create_compatible_bitmap;
use super::{Bitmap, Context, Object, colors_for};
use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("GetDIBColorTable", 16, get_dib_color_table as extern "stdcall" fn(_, _, _, _) -> _),
        export(
            "SetDIBitsToDevice",
            48,
            set_di_bits_to_device as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _, _, _) -> _,
        ),
        export("CreateDIBSection", 24, create_dib_section as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("CreateDIBitmap", 24, create_di_bitmap as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("GetDIBits", 28, get_di_bits as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
        export("GetBrushOrgEx", 8, get_brush_org as extern "stdcall" fn(_, _) -> _),
        export("SetBrushOrgEx", 16, set_brush_org as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetDIBColorTable", 16, set_dib_color_table as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetDIBits", 28, set_di_bits as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
        export("SetStretchBltMode", 8, set_stretch_mode as extern "stdcall" fn(_, _) -> _),
        export("StretchDIBits", 52, stretch_di_bits as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _, _, _, _) -> _),
    ]
}

/// The largest side of a picture.
const MAX_SIDE: u32 = 0x4000;

/// How a picture is.
struct Description {
    width: u32,
    height: u32,
    is_upside_down: bool,
    bits: u32,
    format: Format,
    colors: Option<Box<Palette>>,
}

impl Description {
    /// Bytes in a row, which ends at a multiple of four.
    const fn row(&self) -> u32 {
        (self.width * self.bits).div_ceil(32) * 4
    }

    /// The picture as a bitmap whose points are at this place of the memory of the program.
    fn into_bitmap(self, points: Address) -> Bitmap {
        Bitmap {
            width: self.width,
            height: self.height,
            row: self.row() as usize,
            bits: self.bits,
            data: Vec::new(),
            format: Some(self.format),
            section: Some(points),
            is_upside_down: self.is_upside_down,
            colors: self.colors,
        }
    }
}

/// How many colors a picture with a palette may have.
const fn color_count(bits: u32) -> u32 {
    1 << if bits < 8 { bits } else { 8 }
}

/// Repeats the colors of a picture with fewer than 256, so that the nearest one to another color is always its own.
fn repeat_colors(palette: &mut Palette, bits: u32) {
    let (own, others) = palette.split_at_mut(color_count(bits) as usize);
    others.iter_mut().zip(own.iter().cycle()).for_each(|(other, color)| *other = *color);
}

/// From `RGBQUAD`: blue, green, red and nothing.
fn read_colors(from: Address, first: usize, count: u32, to: &mut Palette) -> Result<u32, Error> {
    let Some(room) = to.get_mut(first..) else { return Ok(0) };
    let count = room.len().min(count as usize);
    let mut bytes = vec![0; count * 4];
    from.read(&mut bytes)?;
    for (color, bytes) in room.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *color = u32::from_le_bytes(*bytes) & 0xFF_FFFF;
    }
    Ok(u32::try_from(count).unwrap_or(0))
}

/// The colors of a picture that has, instead of them, their numbers in the palette that the program chose.
fn read_numbers_of_colors(from: Address, count: u32, to: &mut Palette) -> Result<(), Error> {
    let chosen = colors_for(8);
    let mut bytes = vec![0; count as usize * 2];
    from.read(&mut bytes)?;
    for (color, &number) in to.iter_mut().zip(bytes.as_chunks::<2>().0) {
        *color = chosen.get(usize::from(u16::from_le_bytes(number))).copied().unwrap_or(0);
    }
    Ok(())
}

/// With `usage` 1, the colors are numbers of the palette of the context, and a screen with a palette takes the points
/// as they are.
fn read(info: Address, usage: u32) -> Result<Description, Error> {
    const NORMAL: u32 = 0;
    const WITH_MASKS: u32 = 3;
    let [size, width, height, planes_and_bits, compression, _, _, _, used] = info.read_numbers()?;
    let bits = planes_and_bits >> 16;
    let is_upside_down = height.cast_signed() > 0;
    let height = height.cast_signed().unsigned_abs();
    let format = match (bits, compression) {
        (1 | 4 | 8, NORMAL) => Some(Format::Indexed),
        (16, NORMAL) => Some(Format::Rgb555),
        (16, WITH_MASKS) => {
            let green = info.after(size)?.after(4)?.read_u32()?;
            Some(if green == 0x7E0 { Format::Rgb565 } else { Format::Rgb555 })
        }
        (24, NORMAL) => Some(Format::Rgb888),
        (32, NORMAL | WITH_MASKS) => Some(Format::Rgb8888),
        _ => None,
    };
    let is_side = |side| (1..=MAX_SIDE).contains(&side);
    let Some(format) = format.filter(|_| is_side(width) && is_side(height)) else {
        let what = format!("gdi32.dll: a picture of {width}x{height} with {bits} bits, compression {compression}");
        state::get().report.add_not_found(what);
        return Err(Error::INVALID_PARAMETER);
    };
    let mut colors = None;
    let has_palette = || {
        let display = state::get().display();
        display.mode.format == Format::Indexed && display.is_of_direct_draw()
    };
    if format == Format::Indexed && (usage == 0 || !has_palette()) {
        let mut palette = [0; 256];
        let count = if used == 0 { color_count(bits) } else { used.min(color_count(bits)) };
        if usage == 0 {
            read_colors(info.after(size)?, 0, count, &mut palette)?;
        } else {
            read_numbers_of_colors(info.after(size)?, count, &mut palette)?;
        }
        repeat_colors(&mut palette, bits);
        colors = Some(Box::new(palette));
    }
    Ok(Description { width, height, is_upside_down, bits, format, colors })
}

/// A bitmap whose points the program reads and writes by itself. Where they are is written in `points`.
extern "stdcall" fn create_dib_section(
    _context: u32,
    info: Address,
    usage: u32,
    points: Address,
    file: u32,
    _place: u32,
) -> u32 {
    if file != 0 {
        state::get().report.add_not_found("gdi32.dll: CreateDIBSection in a file".to_owned());
        return value_or(0, Err(Error::INVALID_PARAMETER));
    }
    let create = || {
        let description = read(info, usage)?;
        let size = description.row() * description.height;
        let section = Address(state::get().heaps().take(size)?);
        section.clear(size)?;
        let bitmap = description.into_bitmap(section);
        if points != Address(0) {
            points.write_u32(section.0)?;
        }
        let mut gdi = state::get().gdi();
        let handle = gdi.add(Object::Bitmap);
        gdi.bitmaps.insert(handle, bitmap);
        Ok(handle)
    };
    value_or(0, create())
}

/// Changes colors of the bitmap of a context. Returns how many.
extern "stdcall" fn set_dib_color_table(context: u32, first: u32, count: u32, from: Address) -> u32 {
    let set = || {
        let mut gdi = state::get().gdi();
        let bitmap = gdi.context(context)?.bitmap.ok_or(Error::INVALID_HANDLE)?;
        let bitmap = gdi.bitmaps.get_mut(&bitmap).ok_or(Error::INVALID_HANDLE)?;
        let colors = bitmap.colors.get_or_insert_with(|| Box::new([0; 256]));
        let count = count.min(color_count(bitmap.bits).saturating_sub(first));
        let count = read_colors(from, first as usize, count, colors)?;
        repeat_colors(colors, bitmap.bits);
        Ok(count)
    };
    value_or(0, set())
}

/// Takes a part of a picture of the program: its corner, its width and its rows, which are inside of it.
fn read_dots(
    picture: Description,
    points: Address,
    [x, y, width, height]: [u32; 4],
    corner: (i32, i32),
) -> Result<Dots, Error> {
    let format = picture.format;
    let bitmap = picture.into_bitmap(points);
    let line = (width * format.bytes()) as usize;
    let mut data = vec![0; line * height as usize];
    for (y, to) in (y..y + height).zip(data.chunks_exact_mut(line.max(1))) {
        bitmap.read_dots(x, y, to)?;
    }
    let palette = bitmap.colors.map_or([0; 256], |colors| *colors);
    Ok(Dots { corner, width, height, format, palette, data })
}

/// Puts rows of a picture in a bitmap, counted from its lowest one. Returns how many.
extern "stdcall" fn set_di_bits(
    _context: u32,
    bitmap: u32,
    first: u32,
    count: u32,
    points: Address,
    info: Address,
    usage: u32,
) -> u32 {
    let set = || {
        let description = read(info, usage)?;
        let count = count.min(description.height.saturating_sub(first));
        let top = if description.is_upside_down { description.height - first - count } else { first };
        let width = description.width;
        // Only these rows are in the memory of the program.
        let picture = Description { height: count, ..description };
        let dots = read_dots(picture, points, [0, 0, width, count], (0, top.cast_signed()))?;
        const COPY: u32 = 0x00CC_0020;
        dots.draw(&Context { bitmap: Some(bitmap), ..Context::new(None) }, COPY, None)?;
        Ok(count)
    };
    value_or(0, set())
}

/// A bitmap as the screen, which starts with a picture when the program asks for it.
extern "stdcall" fn create_di_bitmap(
    context: u32,
    header: Address,
    start: u32,
    points: Address,
    info: Address,
    usage: u32,
) -> u32 {
    const WITH_PICTURE: u32 = 4;
    let Ok([_, width, height]) = header.read_numbers() else { return value_or(0, Err(Error::NOACCESS)) };
    let height = height.cast_signed().unsigned_abs();
    let bitmap = create_compatible_bitmap(context, width, height);
    if bitmap != 0 && start & WITH_PICTURE != 0 {
        success(if set_di_bits(context, bitmap, 0, height, points, info, usage) == 0 {
            Err(Error::INVALID_PARAMETER)
        } else {
            Ok(())
        });
    }
    bitmap
}

/// The points of a picture kept as runs of the same color (`BI_RLE8`), with rows of a whole number of 32 bits.
fn unpack_runs(packed: &[u8], width: usize, height: usize) -> Vec<u8> {
    let row = width.next_multiple_of(4);
    let mut points = vec![0; row * height];
    let (mut x, mut y) = (0, 0);
    let mut packed = packed.iter().copied();
    while let (Some(count), Some(value)) = (packed.next(), packed.next()) {
        let mut put = |x: &mut usize, value: u8| {
            if *x < width && y < height {
                points[y * row + *x] = value;
            }
            *x += 1;
        };
        match (count, value) {
            (0, 0) => (x, y) = (0, y + 1),
            (0, 1) => break,
            (0, 2) => {
                let (Some(right), Some(up)) = (packed.next(), packed.next()) else { break };
                (x, y) = (x + usize::from(right), y + usize::from(up));
            }
            (0, count) => {
                (0..count).map_while(|_| packed.next()).for_each(|value| put(&mut x, value));
                if count % 2 != 0 {
                    packed.next();
                }
            }
            (count, value) => (0..count).for_each(|_| put(&mut x, value)),
        }
    }
    points
}

/// A bitmap from a resource, which is a picture (`BITMAPINFO`) with its points after its colors. Pictures of 1 and 4
/// bits become of 8 first. The bitmap is as the screen, or, for `keeps_format`, as the picture, with points that the
/// program can read.
pub fn bitmap_from_picture(data: &[u8], keeps_format: bool) -> Result<u32, Error> {
    const HEADER: usize = 40;
    let bad = Error::INVALID_PARAMETER;
    let number = |at: usize| data.get(at..).and_then(<[u8]>::first_chunk).copied().map(u32::from_le_bytes).ok_or(bad);
    let (size, width, bits, compression) = (number(0)?, number(4)?, number(12)? >> 16, number(16)?);
    let used = number(32)?;
    if size > 0x100 || width > MAX_SIDE {
        return Err(bad);
    }
    let colors = match (bits, used) {
        (1..=8, 0) => 1 << bits,
        (1..=8, used) => used.min(1 << bits),
        (_, used) => used.min(256),
    };
    let masks = if compression == 3 && size as usize == HEADER { 3 } else { 0 };
    let points_at = size as usize + (colors + masks) as usize * 4;
    let points = data.get(points_at..).ok_or(bad)?;
    let mut picture = data[..points_at].to_vec();
    let height = number(8)?;
    let unpacked = (bits == 8 && compression == 1 && height <= MAX_SIDE).then(|| {
        picture[16..24].fill(0);
        unpack_runs(points, width as usize, height as usize)
    });
    let points = unpacked.as_deref().unwrap_or(points);
    if matches!(bits, 1 | 4) {
        let row = (width as usize * bits as usize).div_ceil(32) * 4;
        picture[14] = 8;
        // The size of the points is not the one written anymore, and zero means that nobody says it.
        picture[20..24].fill(0);
        picture[32..36].copy_from_slice(&colors.to_le_bytes());
        for line in points.chunks_exact(row) {
            let mut wide: Vec<u8> = match bits {
                4 => line.iter().flat_map(|&byte| [byte >> 4, byte & 0xF]).collect(),
                _ => line.iter().flat_map(|&byte| (0..8).rev().map(move |bit| byte >> bit & 1)).collect(),
            };
            wide.resize((width as usize).next_multiple_of(4), 0);
            picture.extend(wide);
        }
    } else {
        picture.extend(points);
    }
    let place = Address(state::get().heaps().take(u32::try_from(picture.len()).map_err(|_| bad)?)?);
    let make = || {
        const WITH_PICTURE: u32 = 4;
        place.write(&picture)?;
        let points = place.after(u32::try_from(points_at).map_err(|_| bad)?)?;
        let description = read(place, 0)?;
        if picture.len() - points_at < (description.row() * description.height) as usize {
            return Err(bad);
        }
        if keeps_format {
            let bitmap = create_dib_section(0, place, 0, Address(0), 0, 0);
            let section = state::get().gdi().bitmaps.get(&bitmap).and_then(|bitmap| bitmap.section);
            let size = (description.row() * description.height) as usize;
            section.ok_or(bad)?.write(&picture[points_at..points_at + size])?;
            return Ok(bitmap);
        }
        Ok(create_di_bitmap(0, place, WITH_PICTURE, points, place, 0))
    };
    let made = make();
    state::get().heaps().give_back(place.0);
    made
}

/// Puts a part of a picture of the program in a context, stretched to a rectangle. Returns how many rows were read.
extern "stdcall" fn stretch_di_bits(
    context: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    from_x: i32,
    from_y: i32,
    from_width: i32,
    from_height: i32,
    points: Address,
    info: Address,
    usage: u32,
    operation: u32,
) -> u32 {
    let stretch = || {
        let description = read(info, usage)?;
        let sizes = [width, height, from_width, from_height].map(u32::try_from);
        let [Ok(width), Ok(height), Ok(from_width), Ok(from_height)] = sizes else {
            state::get().report.add_not_found("gdi32.dll: StretchDIBits that turns the picture around".to_owned());
            return Ok(0);
        };
        let (Ok(from_x), Ok(from_y)) = (u32::try_from(from_x), u32::try_from(from_y)) else { return Ok(0) };
        let from_width = from_width.min(description.width.saturating_sub(from_x));
        let from_height = from_height.min(description.height.saturating_sub(from_y));
        if [width, height, from_width, from_height].contains(&0) {
            return Ok(0);
        }
        // The rows of a picture that is upside down are counted from the lowest one.
        let top = if description.is_upside_down { description.height - from_y - from_height } else { from_y };
        let dots = read_dots(description, points, [from_x, top, from_width, from_height], (x, y))?;
        let (context, brush) = {
            let mut gdi = state::get().gdi();
            let context = gdi.context(context)?.clone();
            let brush = gdi.brush_color(context.brush).flatten();
            (context, brush)
        };
        dots.stretch(width, height).draw(&context, operation, brush)?;
        Ok(from_height)
    };
    value_or(0, stretch())
}

/// Gives rows of a bitmap, counted from its lowest one, in the way that the program describes, or only says how the
/// bitmap is. Returns how many.
extern "stdcall" fn get_di_bits(
    _context: u32,
    bitmap: u32,
    first: u32,
    count: u32,
    points: Address,
    info: Address,
    usage: u32,
) -> u32 {
    let get = || {
        let (width, height, bits) = {
            let gdi = state::get().gdi();
            let bitmap = gdi.bitmaps.get(&bitmap).ok_or(Error::INVALID_HANDLE)?;
            (bitmap.width, bitmap.height, bitmap.bits)
        };
        let [size, _, _, planes_and_bits] = info.read_numbers()?;
        if points == Address(0) || planes_and_bits >> 16 == 0 {
            let bits = if planes_and_bits >> 16 == 0 { bits } else { planes_and_bits >> 16 };
            let bytes = (width * bits).div_ceil(32) * 4 * height;
            info.write_numbers(&[size, width, height, bits << 16 | 1, 0, bytes])?;
            return Ok(1);
        }
        let description = read(info, usage)?;
        let count = count.min(height.saturating_sub(first));
        let dots = whole(bitmap)?;
        let mut palette = dots.palette;
        if description.format == Format::Indexed {
            if dots.format != Format::Indexed || description.bits < bits {
                palette = colors_for(description.bits);
            }
            let (table, used) = (info.after(size)?, color_count(description.bits));
            if usage == 0 {
                table.write_numbers(&palette[..used as usize])?;
            } else {
                // The colors are numbers of the palette of the context.
                let numbers: Vec<u8> = (0..used).flat_map(|number| number.to_le_bytes().into_iter().take(2)).collect();
                table.write(&numbers)?;
            }
            repeat_colors(&mut palette, description.bits);
        }
        // The program receives the rows through a bitmap that uses its memory.
        let top = if description.is_upside_down { height - first - count } else { first };
        let colors = Some(Box::new(palette));
        let temporary = Description { height: count, colors, ..description }.into_bitmap(points);
        let handle = {
            let mut gdi = state::get().gdi();
            let handle = gdi.add(Object::Bitmap);
            gdi.bitmaps.insert(handle, temporary);
            handle
        };
        const COPY: u32 = 0x00CC_0020;
        let dots = Dots { corner: (0, -top.cast_signed()), ..dots };
        let drawn = dots.draw(&Context { bitmap: Some(handle), ..Context::new(None) }, COPY, None);
        {
            let mut gdi = state::get().gdi();
            gdi.bitmaps.remove(&handle);
            gdi.objects.remove(&handle);
        }
        drawn.map(|()| count)
    };
    value_or(0, get())
}

/// The brushes have one color, which starts nowhere.
extern "stdcall" fn set_brush_org(_context: u32, _x: i32, _y: i32, old: Address) -> i32 {
    success(if old == Address(0) { Ok(()) } else { old.write_numbers(&[0, 0]).map_err(Error::from) })
}

extern "stdcall" fn get_brush_org(_context: u32, to: Address) -> i32 {
    success(to.write_numbers(&[0, 0]).map_err(Error::from))
}

/// Pictures are always stretched by leaving points out. Returns the mode that was in use: that one.
extern "stdcall" fn set_stretch_mode(_context: u32, _mode: i32) -> i32 {
    const LEAVE_OUT: i32 = 3;
    LEAVE_OUT
}

/// Gives colors of the bitmap of a context. Returns how many.
extern "stdcall" fn get_dib_color_table(context: u32, first: u32, count: u32, to: Address) -> u32 {
    let get = || {
        let mut gdi = state::get().gdi();
        let bitmap = gdi.context(context)?.bitmap.ok_or(Error::INVALID_HANDLE)?;
        let bitmap = gdi.bitmaps.get(&bitmap).ok_or(Error::INVALID_HANDLE)?;
        let Some(colors) = bitmap.colors.as_deref().and_then(|colors| colors.get(first as usize..)) else {
            return Ok(0);
        };
        let left = color_count(bitmap.bits).saturating_sub(first);
        let colors = &colors[..colors.len().min(count.min(left) as usize)];
        to.write_numbers(colors)?;
        Ok(u32::try_from(colors.len()).unwrap_or(0))
    };
    value_or(0, get())
}

/// Puts a part of a picture of the program in a context, with its own size. The rows may come in parts, which begin
/// at one that is not the first.
extern "stdcall" fn set_di_bits_to_device(
    context: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    from_x: i32,
    from_y: i32,
    first: u32,
    count: u32,
    points: Address,
    info: Address,
    usage: u32,
) -> u32 {
    const COPY: u32 = 0x00CC_0020;
    if first != 0 || count.cast_signed() < from_y + height {
        state::get().report.add_not_found("gdi32.dll: SetDIBitsToDevice, of a part of the rows".to_owned());
        return 0;
    }
    let drawn = stretch_di_bits(context, x, y, width, height, from_x, from_y, width, height, points, info, usage, COPY);
    if drawn == 0 { 0 } else { count }
}

#[cfg(test)]
mod tests {
    use super::unpack_runs;

    #[test]
    fn unpacks_runs_of_colors() {
        // A run, letters as they are with one byte of padding, a jump, and the end.
        let packed = [3, 7, 0, 0, 0, 3, 1, 2, 3, 0, 0, 2, 0, 1, 1, 9, 0, 1, 5, 5];
        assert_eq!(unpack_runs(&packed, 4, 3), [7, 7, 7, 0, 1, 2, 3, 0, 0, 0, 0, 9]);
        // What does not fit is left out, and a cut picture is not an error.
        assert_eq!(unpack_runs(&[200, 1, 0, 0, 0, 9, 4], 2, 1), [1, 1, 0, 0]);
    }
}
