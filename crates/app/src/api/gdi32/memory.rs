//! Bitmaps, and contexts that draw on them.

use wintux_core::pixels::Format;

use super::{Bitmap, Context, Object, STOCK_BITMAP, release_context};
use crate::api::error::{Error, success, value_or};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("CreateBitmap", 20, create_bitmap as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("CreateCompatibleBitmap", 12, create_compatible_bitmap as extern "stdcall" fn(_, _, _) -> _),
        export("GetObjectA", 12, get_object as extern "stdcall" fn(_, _, _) -> _),
        export("CreateBitmapIndirect", 4, create_bitmap_indirect as extern "stdcall" fn(_) -> _),
        export("CreateCompatibleDC", 4, create_compatible_dc as extern "stdcall" fn(_) -> _),
        export("CreateICA", 16, create_information_context as extern "stdcall" fn(_, _, _, _) -> _),
        export("DeleteDC", 4, delete_dc as extern "stdcall" fn(_) -> _),
        export("RestoreDC", 8, restore_dc as extern "stdcall" fn(_, _) -> _),
        export("SaveDC", 4, save_dc as extern "stdcall" fn(_) -> _),
    ]
}

/// Bytes in a row, which ends at an even byte.
pub const fn row_of(width: u32, bits: u32) -> u32 {
    (width * bits).div_ceil(16) * 2
}

/// Without points to copy, they are all zero.
pub fn add_bitmap(
    [width, height]: [u32; 2],
    row: Option<u32>,
    [planes, bits]: [u32; 2],
    points: Address,
) -> Result<u32, Error> {
    let fits = |side: u32| (1..=0x8000).contains(&side);
    let is_valid = fits(width) && fits(height) && planes == 1 && [1, 4, 8, 16, 24, 32].contains(&bits);
    if !is_valid {
        return Err(Error::INVALID_PARAMETER);
    }
    let row = row.unwrap_or_else(|| row_of(width, bits));
    let size = row.checked_mul(height).filter(|_| row.is_multiple_of(2) && row >= row_of(width, bits));
    let mut data = vec![0; size.ok_or(Error::INVALID_PARAMETER)? as usize];
    if points != Address(0) {
        points.read(&mut data)?;
    }
    let mut gdi = state::get().gdi();
    let handle = gdi.add(Object::Bitmap);
    let format = match bits {
        24 => Some(Format::Rgb888),
        32 => Some(Format::Rgb8888),
        _ => Format::from_bits(bits),
    };
    let row = row as usize;
    let bitmap = Bitmap { width, height, row, bits, data, format, section: None, is_upside_down: false, colors: None };
    gdi.bitmaps.insert(handle, bitmap);
    Ok(handle)
}

/// As the screen, or as the bitmap of a context in memory.
pub extern "stdcall" fn create_compatible_bitmap(context: u32, width: u32, height: u32) -> u32 {
    let bits = {
        let mut gdi = state::get().gdi();
        let bitmap = gdi.context(context).ok().and_then(|context| context.bitmap);
        bitmap.map(|bitmap| gdi.bitmaps.get(&bitmap).map_or(1, |bitmap| bitmap.bits))
    };
    let bits = bits.unwrap_or_else(|| state::get().display().mode.format.bytes() * 8);
    value_or(0, add_bitmap([width, height], None, [1, bits], Address(0)))
}

/// The size of a `DIBSECTION`.
const SECTION_SIZE: u32 = 84;

/// What a `DIBSECTION` has after its `BITMAP`: a `BITMAPINFOHEADER`, the bits of each color, and the file where the
/// points are, which there is not.
fn describe_section(bitmap: &Bitmap) -> Vec<u32> {
    const HEADER_SIZE: u32 = 40;
    const NO_FIELDS: u32 = 0;
    const HAS_FIELDS: u32 = 3;
    let (kind, fields) = match bitmap.format {
        Some(Format::Rgb555) => (NO_FIELDS, [0x7C00, 0x3E0, 0x1F]),
        Some(Format::Rgb565) => (HAS_FIELDS, [0xF800, 0x7E0, 0x1F]),
        _ => (NO_FIELDS, [0; 3]),
    };
    let size = u32::try_from(bitmap.row).unwrap_or(0).saturating_mul(bitmap.height);
    let colors = if bitmap.bits <= 8 { 1 << bitmap.bits } else { 0 };
    let header = [HEADER_SIZE, bitmap.width, bitmap.height, bitmap.bits << 16 | 1, kind, size, 0, 0, colors, colors];
    [&header[..], &fields, &[0, 0]].concat()
}

/// Describes a bitmap as `BITMAP`, or a font as `LOGFONTA`. Without a place to write, returns the size that it needs.
pub extern "stdcall" fn get_object(object: u32, size: u32, to: Address) -> u32 {
    let palette_size = state::get().gdi().palettes.get(&object).map(Vec::len);
    if let Some(count) = palette_size {
        // Only how many colors a palette has, in two bytes.
        let count = u16::try_from(count).unwrap_or(u16::MAX);
        let is_given = to == Address(0) || size >= 2 && to.write(&count.to_le_bytes()).is_ok();
        return if is_given { 2 } else { 0 };
    }
    let description = {
        let gdi = state::get().gdi();
        if let Some(bitmap) = gdi.bitmaps.get(&object) {
            let row = u32::try_from(bitmap.row).unwrap_or(0);
            let points = bitmap.section.map_or(0, |section| section.0);
            let short = vec![0, bitmap.width, bitmap.height, row, bitmap.bits << 16 | 1, points];
            // `DIBSECTION`, for a program with a place for it: the same, and more.
            let is_long = points != 0 && to != Address(0) && size >= SECTION_SIZE;
            Some(if is_long { [short, describe_section(bitmap)].concat() } else { short })
        } else if let Some(font) = gdi.any_font(object) {
            // The height is of the whole line; the name and the rest are the usual ones.
            let weight = if font.is_bold { 700 } else { 400 };
            Some([vec![font.height, 0, 0, 0, weight], vec![0; 10]].concat())
        } else {
            None
        }
    };
    let Some(description) = description else {
        state::get().report.add_not_found(format!("gdi32.dll: GetObjectA of {object:#x}"));
        return 0;
    };
    let needed = u32::try_from(description.len() * 4).unwrap_or(0);
    if to == Address(0) {
        return needed;
    }
    if size < needed {
        return 0;
    }
    if to.write_numbers(&description).is_ok() { needed } else { 0 }
}

pub extern "stdcall" fn create_bitmap(width: u32, height: u32, planes: u32, bits: u32, points: Address) -> u32 {
    value_or(0, add_bitmap([width, height], None, [planes, bits], points))
}

/// From a `BITMAP`: its kind, width, height, bytes in a row, planes and bits of a point, and where its points are.
extern "stdcall" fn create_bitmap_indirect(description: Address) -> u32 {
    let numbers = description.read_numbers().map_err(Error::from);
    value_or(
        0,
        numbers.and_then(|[_, width, height, row, planes_and_bits, points]| {
            let kind = [planes_and_bits & 0xFFFF, planes_and_bits >> 16];
            add_bitmap([width, height], Some(row), kind, Address(points))
        }),
    )
}

/// A context that draws on the bitmap that the program will select. All screens are alike here, so the one that it
/// must be like does not matter.
extern "stdcall" fn create_compatible_dc(_like: u32) -> u32 {
    let mut gdi = state::get().gdi();
    let handle = gdi.new_handle();
    gdi.contexts.insert(handle, Context { bitmap: Some(STOCK_BITMAP), ..Context::new(None) });
    handle
}

/// A context only to ask about a device, which is the screen.
extern "stdcall" fn create_information_context(_driver: u32, _device: u32, _port: u32, _settings: u32) -> u32 {
    create_compatible_dc(0)
}

extern "stdcall" fn delete_dc(context: u32) -> i32 {
    success(if release_context(context) { Ok(()) } else { Err(Error::INVALID_HANDLE) })
}

/// Keeps what is chosen in a context, and returns how many times this was done.
extern "stdcall" fn save_dc(context: u32) -> u32 {
    let mut gdi = state::get().gdi();
    let kept = gdi.context(context).map(|context| context.clone());
    value_or(
        0,
        kept.map(|kept| {
            let saved = gdi.saved.entry(context).or_default();
            saved.push(kept);
            u32::try_from(saved.len()).unwrap_or(u32::MAX)
        }),
    )
}

/// Chooses again what was kept at `level`, as `SaveDC` returned it or, when negative, counted from the last one. What
/// was kept after it is lost.
extern "stdcall" fn restore_dc(context: u32, level: i32) -> i32 {
    let mut gdi = state::get().gdi();
    let kept = gdi.saved.get_mut(&context).and_then(|saved| {
        let count = i32::try_from(saved.len()).ok()?;
        let place = if level < 0 { count.checked_add(level)? } else { level - 1 };
        let place = usize::try_from(place).ok().filter(|&place| place < saved.len())?;
        saved.drain(place..).next()
    });
    success(match kept {
        Some(kept) => gdi.context(context).map(|context| *context = kept),
        None => Err(Error::INVALID_PARAMETER),
    })
}
