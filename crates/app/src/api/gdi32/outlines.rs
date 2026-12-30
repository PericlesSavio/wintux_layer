//! What programs ask about the shapes of the letters of a TrueType font.

use wintux_core::font::Font;

use super::{Context, text};
use crate::api::error::{Error, success};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::{state, thread};

pub fn exports() -> Vec<Export> {
    vec![
        export("GetCharABCWidthsA", 16, get_letter_spaces as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetGlyphOutlineA", 28, get_glyph as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
        export("GetMapMode", 4, get_map_mode as extern "stdcall" fn(_) -> _),
        export("GetOutlineTextMetricsA", 12, get_outline_metrics as extern "stdcall" fn(_, _, _) -> _),
    ]
}

fn font_of(context: u32) -> Result<Font, Error> {
    state::get().gdi().font(context)
}

/// Always `MM_TEXT`, as nothing else is accepted.
extern "stdcall" fn get_map_mode(context: u32) -> u32 {
    state::get().gdi().context(context).map_or(0, |_: &mut Context| 1)
}

/// `OUTLINETEXTMETRICA`, with the names of the font after it. Without a place, only its size. Zero for a font that is
/// not TrueType.
extern "stdcall" fn get_outline_metrics(context: u32, size: u32, to: Address) -> u32 {
    const FIXED: usize = 212;
    const NAMES: [&[u8]; 4] = [b"Arial\0", b"Arial\0", b"Regular\0", b"Arial\0"];
    let Ok(font) = font_of(context) else { return 0 };
    if !font.is_truetype() {
        return 0;
    }
    let whole = FIXED + NAMES.iter().map(|name| name.len()).sum::<usize>();
    let whole_size = u32::try_from(whole).unwrap_or(0);
    if to == Address(0) {
        return whole_size;
    }
    let mut data = vec![0; whole];
    let mut put = |place: usize, value: u32| data[place..place + 4].copy_from_slice(&value.to_le_bytes());
    let metrics = thread::with_whole_precision(|| text::metrics(&font));
    let ((ascent, descent), (_, widest)) = thread::with_whole_precision(|| (font.ascent_and_descent(), font.widths()));
    let (below, em) = (descent.wrapping_neg(), font.height.saturating_sub(font.leading()));
    let (small, half) = (font.height * 2 / 3, font.height / 3);
    for (place, value) in [
        (0, whole_size),
        (72, if font.is_bold { 0x20 } else { 0x40 }),
        (80, 1),
        (92, em),
        (96, ascent),
        (100, below),
        (108, ascent * 3 / 4),
        (112, ascent / 2),
        (120, ascent),
        (124, widest),
        (128, below),
        (132, ascent),
        (136, below),
        (144, 9),
        (148, small),
        (152, small),
        (160, descent),
        (164, small),
        (168, small),
        (176, half),
        (180, 1),
        (184, ascent / 3),
        (188, 1),
        (192, (descent / 2).wrapping_neg()),
    ] {
        put(place, value);
    }
    let mut next = FIXED;
    for (index, name) in NAMES.iter().enumerate() {
        // Each name is told by its distance from the start.
        put(196 + index * 4, u32::try_from(next).unwrap_or(0));
        next += name.len();
    }
    data[4..4 + metrics.len()].copy_from_slice(&metrics);
    let mut next = FIXED;
    for name in NAMES {
        data[next..next + name.len()].copy_from_slice(name);
        next += name.len();
    }
    data.truncate(size as usize);
    if to.write(&data).is_ok() { u32::try_from(data.len()).unwrap_or(0) } else { 0 }
}

/// The box around the dots of a letter, from the corner of its place: left, top, right and bottom.
fn edges(dots: &[(i32, i32)]) -> [i32; 4] {
    let range = |values: &mut dyn Iterator<Item = i32>| {
        values.fold(None, |range: Option<(i32, i32)>, value| {
            Some(range.map_or((value, value + 1), |(start, end)| (start.min(value), end.max(value + 1))))
        })
    };
    let (left, right) = range(&mut dots.iter().map(|dot| dot.0)).unwrap_or((0, 1));
    let (top, bottom) = range(&mut dots.iter().map(|dot| dot.1)).unwrap_or((0, 1));
    [left, top, right, bottom]
}

/// `ABC` for each letter: the space before it, its width and the space after it.
extern "stdcall" fn get_letter_spaces(context: u32, first: u32, last: u32, to: Address) -> i32 {
    let measure = || {
        let font = font_of(context)?;
        let (Ok(first), Ok(last)) = (u8::try_from(first), u8::try_from(last)) else {
            return Err(Error::INVALID_PARAMETER);
        };
        if !font.is_truetype() {
            return Err(Error::INVALID_PARAMETER);
        }
        let numbers: Vec<u32> = thread::with_whole_precision(|| {
            let spaces = |code| {
                let letter = font.letter(code);
                let [left, _, right, _] = edges(&letter.dots);
                [left, right - left, letter.advance.cast_signed() - right]
            };
            (first..=last).flat_map(spaces).map(i32::cast_unsigned).collect()
        });
        Ok(to.write_numbers(&numbers)?)
    };
    success(measure())
}

/// `GLYPHMETRICS`, and the dots of the letter: one bit for each, or one byte with how much of the dot it covers, which
/// here is all or nothing.
extern "stdcall" fn get_glyph(
    context: u32,
    letter: u32,
    format: u32,
    metrics: Address,
    size: u32,
    to: Address,
    _matrix: Address,
) -> u32 {
    const FAILED: u32 = u32::MAX;
    const ONLY_METRICS: u32 = 0;
    let most = match format & 0x7F {
        ONLY_METRICS | 1 => 0,
        4 => 4,
        5 => 16,
        6 => 64,
        _ => {
            state::get().report.add_not_found(format!("gdi32.dll: GetGlyphOutlineA, of the format {format}"));
            return FAILED;
        }
    };
    let Ok(font) = font_of(context) else { return FAILED };
    let letter = letter.to_le_bytes()[0];
    let (letter, (ascent, _)) = thread::with_whole_precision(|| (font.letter(letter), font.ascent_and_descent()));
    let [left, top, right, bottom] = edges(&letter.dots);
    let (width, height) = ((right - left).cast_unsigned(), (bottom - top).cast_unsigned());
    let above = ascent.cast_signed() - top;
    // The last number has how far the next letter is, and nothing in its upper half.
    let numbers = [width, height, left.cast_unsigned(), above.cast_unsigned(), letter.advance & 0xFFFF];
    let written = metrics.write_numbers(&numbers);
    if written.is_err() {
        return FAILED;
    }
    if format & 0x7F == ONLY_METRICS || letter.dots.is_empty() {
        return 0;
    }
    let row = (if most == 0 { width.div_ceil(8) } else { width }).next_multiple_of(4) as usize;
    let mut data = vec![0; row * height as usize];
    for &(x, y) in &letter.dots {
        let (x, y) = ((x - left).cast_unsigned() as usize, (y - top).cast_unsigned() as usize);
        if most == 0 { data[y * row + x / 8] |= 0x80 >> (x % 8) } else { data[y * row + x] = most }
    }
    let whole = u32::try_from(data.len()).unwrap_or(FAILED);
    if to == Address(0) || size == 0 {
        return whole;
    }
    if size < whole || to.write(&data).is_err() { FAILED } else { whole }
}
