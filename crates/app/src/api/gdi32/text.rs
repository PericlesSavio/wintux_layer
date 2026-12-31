//! Fonts and text. TrueType fonts are drawn with Liberation Sans or with the file that the program added, and the others with Spleen, at the size that the
//! program asks for.

use wintux_core::edit;
use wintux_core::font::Font;
use wintux_core::{gdi, text, text_box};

use super::shapes::intersect_clip_rect;
use super::{DOTS_PER_INCH, Object, draw, with_context};
use crate::api::error::{Error, success, value_or};
use crate::api::wide::{address_of, narrow_part};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::{state, thread};

pub fn exports() -> Vec<Export> {
    vec![
        export("CreateFontIndirectA", 4, create_font_indirect as extern "stdcall" fn(_) -> _),
        export("SetTextCharacterExtra", 8, set_text_character_extra as extern "stdcall" fn(_, _) -> _),
        export("CreateFontA", 56, create_font as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _, _, _, _, _) -> _),
        export("GetTextExtentPointA", 16, get_text_extent_point as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetTextExtentPoint32A", 16, get_text_extent_point as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetCharWidthA", 16, get_char_width as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetTextMetricsA", 8, get_text_metrics as extern "stdcall" fn(_, _) -> _),
        export("ExtTextOutA", 32, ext_text_out as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
        export("TextOutA", 20, text_out as extern "stdcall" fn(_, _, _, _, _) -> _),
        export(
            "CreateFontW",
            56,
            create_wide_font as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _, _, _, _, _) -> _,
        ),
        export("GetTextExtentPointW", 16, get_wide_text_extent as extern "stdcall" fn(_, _, _, _) -> _),
        export("GetTextExtentPoint32W", 16, get_wide_text_extent as extern "stdcall" fn(_, _, _, _) -> _),
        export("TextOutW", 20, wide_text_out as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("ExtTextOutW", 32, ext_wide_text_out as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
        export("SetMapMode", 8, set_map_mode as extern "stdcall" fn(_, _) -> _),
        export("SetTextAlign", 8, set_text_align as extern "stdcall" fn(_, _) -> _),
        export("GetTextExtentExPointA", 28, get_text_extent_ex_point as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
    ]
}

/// Longest text that is drawn.
const MAX_TEXT: u32 = 0x1_0000;

/// From a `LOGFONTA`: its height, width, weight and the name of its face are in use. Angles are not.
pub extern "stdcall" fn create_font_indirect(from: Address) -> u32 {
    const NAME: u32 = 28;
    const NAME_SIZE: usize = 32;
    let Ok([height, width, _, _, weight]) = from.read_numbers().map(|numbers| numbers.map(u32::cast_signed)) else {
        return 0;
    };
    let mut name = [0; NAME_SIZE];
    if from.after(NAME).and_then(|name_at| name_at.read(&mut name)).is_err() {
        return 0;
    }
    add_font(name.split(|&byte| byte == 0).next().unwrap_or_default(), height, width, weight)
}

/// The same as `CreateFontIndirectA`, with the fields of `LOGFONTA` given one by one.
extern "stdcall" fn create_font(
    height: i32,
    width: i32,
    _angle: i32,
    _orientation: i32,
    weight: i32,
    _italic: u32,
    _underline: u32,
    _strike_out: u32,
    _characters: u32,
    _precision: u32,
    _clip: u32,
    _quality: u32,
    _family: u32,
    name: Address,
) -> u32 {
    const NAME_SIZE: u32 = 31;
    let name = if name == Address(0) { Some(Vec::new()) } else { name.read_text(NAME_SIZE).ok().flatten() };
    name.map_or(0, |name| add_font(&name, height, width, weight))
}

extern "stdcall" fn create_wide_font(
    height: i32,
    width: i32,
    _angle: i32,
    _orientation: i32,
    weight: i32,
    _italic: u32,
    _underline: u32,
    _strike_out: u32,
    _characters: u32,
    _precision: u32,
    _clip: u32,
    _quality: u32,
    _family: u32,
    name: Address,
) -> u32 {
    let name = if name == Address(0) { Ok(Vec::new()) } else { narrow_part(name, -1) };
    name.map_or(0, |name| add_font(&name, height, width, weight))
}

/// How a unit of the program becomes dots: only one by one. Returns the way before, or zero.
extern "stdcall" fn set_map_mode(_context: u32, mode: u32) -> u32 {
    const DOTS: u32 = 1;
    if mode == DOTS {
        return DOTS;
    }
    state::get().report.add_not_found(format!("gdi32.dll: SetMapMode {mode}"));
    value_or(0, Err(Error::INVALID_PARAMETER))
}

pub fn add_font(name: &[u8], height: i32, width: i32, weight: i32) -> u32 {
    let name = text::decode(name);
    let font = thread::with_whole_precision(|| Font::named(&name, height, width, weight));
    state::get().gdi().add(Object::Font(font))
}

fn read_text(text: Address, count: i32) -> Result<Vec<u8>, Error> {
    let count = u32::try_from(count).map_err(|_| Error::INVALID_PARAMETER)?.min(MAX_TEXT);
    let mut bytes = vec![0; count as usize];
    text.read(&mut bytes)?;
    Ok(bytes)
}

/// Returns the space between letters that there was, or `0x8000_0000` without such a context.
extern "stdcall" fn set_text_character_extra(context: u32, extra: i32) -> i32 {
    let old = state::get().gdi().context(context).map(|chosen| std::mem::replace(&mut chosen.character_extra, extra));
    old.unwrap_or(i32::MIN)
}

/// The width of a line of text, with the space that the context adds after each letter.
fn width_of(font: &Font, extra: i32, text: &[u8]) -> i32 {
    let letters = i32::try_from(text.len()).unwrap_or(i32::MAX);
    let width = i32::try_from(thread::with_whole_precision(|| font.width_of(text))).unwrap_or(i32::MAX);
    width.saturating_add(extra.saturating_mul(letters))
}

/// The font and the space between letters of a context.
fn font_of(context: u32) -> Result<(Font, i32), Error> {
    let mut gdi = state::get().gdi();
    Ok((gdi.font(context)?, gdi.context(context)?.character_extra))
}

/// The width of each letter, from the first to the last one asked for.
extern "stdcall" fn get_char_width(context: u32, first: u32, last: u32, to: Address) -> i32 {
    let measure = || {
        let (Ok(first), Ok(last)) = (u8::try_from(first), u8::try_from(last)) else {
            return Err(Error::INVALID_PARAMETER);
        };
        let (font, _) = font_of(context)?;
        let widths: Vec<u32> = (first..=last).map(|letter| width_of(&font, 0, &[letter]).cast_unsigned()).collect();
        Ok(to.write_numbers(&widths)?)
    };
    success(measure())
}

/// The width and height of a line of text, as `SIZE`, whose tabs go to the next of the places given in `stops`. With one
/// place, the others repeat its distance; without any, they are eight letters apart.
pub fn tabbed_size(context: u32, text: &[u8], stops: &[i32]) -> Result<[i32; 2], Error> {
    place_tabbed(context, text, stops, 0).map(|(_, size)| size)
}

/// The same line, drawn from its point. The places of the tabs start at `origin`. Returns its size.
pub fn draw_tabbed(
    context: u32,
    (x, y): (i32, i32),
    text: &[u8],
    stops: &[i32],
    origin: i32,
) -> Result<[i32; 2], Error> {
    let (pieces, size) = place_tabbed(context, text, stops, x.saturating_sub(origin))?;
    let chosen = state::get().gdi().context(context)?.clone();
    let ascent = {
        let (font, _) = font_of(context)?;
        i32::try_from(thread::with_whole_precision(|| font.ascent_and_descent()).0).unwrap_or(0)
    };
    let ((left, top), _) = gdi::place_text(chosen.text_align, (x, y), size.into(), ascent);
    if !chosen.is_transparent {
        let [width, height] = size;
        let whole = [left, top, left.saturating_add(width), top.saturating_add(height)];
        draw(&chosen, |canvas| canvas.fill(whole, chosen.back_color))?;
    }
    for (start, piece) in pieces {
        draw_line(context, left.saturating_add(start), top, piece)?;
    }
    Ok(size)
}

/// Where a piece of a line starts, and its text.
type Piece<'a> = (i32, &'a [u8]);

/// The pieces between the tabs, with where each one starts, and the size of the whole line. It starts `offset` after
/// the point from which the places of the tabs are counted.
fn place_tabbed<'a>(
    context: u32,
    text: &'a [u8],
    stops: &[i32],
    offset: i32,
) -> Result<(Vec<Piece<'a>>, [i32; 2]), Error> {
    const LETTERS: i32 = 8;
    let (font, extra) = font_of(context)?;
    let distance = match stops {
        [] => width_of(&font, 0, b"x") * LETTERS,
        [distance, ..] => *distance,
    }
    .max(1);
    let mut at = offset;
    let mut pieces = Vec::new();
    for (index, piece) in text.split(|&byte| byte == b'\t').enumerate() {
        if index > 0 {
            let next = stops.iter().copied().find(|&stop| stops.len() > 1 && stop > at);
            at = next.unwrap_or_else(|| at.div_euclid(distance).saturating_add(1).saturating_mul(distance));
        }
        pieces.push((at.saturating_sub(offset), piece));
        at = at.saturating_add(width_of(&font, extra, piece));
    }
    Ok((pieces, [at.saturating_sub(offset), i32::try_from(font.height).unwrap_or(0)]))
}

/// The width and height of a line of text, as `SIZE`.
extern "stdcall" fn get_text_extent_point(context: u32, text: Address, count: i32, to: Address) -> i32 {
    let measure = || {
        let (font, extra) = font_of(context)?;
        let text = read_text(text, count)?;
        let width = width_of(&font, extra, &text).cast_unsigned();
        Ok(to.write_numbers(&[width, font.height])?)
    };
    success(measure())
}

extern "stdcall" fn get_wide_text_extent(context: u32, text: Address, count: i32, to: Address) -> i32 {
    match narrow_part(text, count) {
        Ok(text) => get_text_extent_point(context, address_of(&text), length_of(&text), to),
        Err(error) => success(Err(error.into())),
    }
}

fn length_of(text: &[u8]) -> i32 {
    i32::try_from(text.len()).unwrap_or(0)
}

/// `TEXTMETRICA`: eleven numbers and then nine bytes, with three of padding.
pub fn metrics(font: &Font) -> Vec<u8> {
    const NORMAL: u32 = 400;
    const BOLD: u32 = 700;
    /// `FF_MODERN`, with the bit of a variable pitch clear.
    const FIXED_PITCH: u8 = 0x30;
    /// `FF_SWISS`, with the bits of a variable pitch, of a vector font and of TrueType.
    const TRUETYPE: u8 = 0x27;
    /// The bit of a variable pitch alone.
    const VARIABLE_PITCH: u8 = 0x01;
    let ((ascent, descent), (average, widest)) = (font.ascent_and_descent(), font.widths());
    let weight = if font.is_bold { BOLD } else { NORMAL };
    let pitch = match (font.is_truetype(), font.has_one_width()) {
        (true, _) => TRUETYPE,
        (_, true) => FIXED_PITCH,
        _ => VARIABLE_PITCH,
    };
    let aspect = DOTS_PER_INCH;
    let numbers = [font.height, ascent, descent, font.leading(), 0, average, widest, weight, 0, aspect, aspect];
    let bytes = [b' ', 0xFF, b'?', b' ', 0, 0, 0, pitch, 0, 0, 0, 0];
    numbers.into_iter().flat_map(u32::to_le_bytes).chain(bytes).collect()
}

pub extern "stdcall" fn get_text_metrics(context: u32, to: Address) -> i32 {
    let font = state::get().gdi().font(context);
    success(font.and_then(|font| Ok(to.write(&thread::with_whole_precision(|| metrics(&font)))?)))
}

/// The same as `TextOutA`, in a rectangle that may be painted with the color of the background, may cut the text, or
/// both.
extern "stdcall" fn ext_text_out(
    context: u32,
    x: i32,
    y: i32,
    options: u32,
    rect: Address,
    text: Address,
    count: i32,
    spaces: Address,
) -> i32 {
    const PAINTED: u32 = 0x2;
    const CUT: u32 = 0x4;
    if spaces != Address(0) && count > 0 {
        state::get().report.add_not_found("gdi32.dll: ExtTextOutA, the space of each letter".to_owned());
    }
    let paint = || {
        if rect == Address(0) || options & (PAINTED | CUT) == 0 {
            return Ok(None);
        }
        let rect = rect.read_numbers()?.map(u32::cast_signed);
        let chosen = state::get().gdi().context(context)?.clone();
        if options & PAINTED != 0 {
            draw(&chosen, |canvas| canvas.fill(rect, chosen.back_color))?;
        }
        Ok((options & CUT != 0).then_some((rect, chosen.clip)))
    };
    let cut = match paint() {
        Ok(cut) => cut,
        Err(error) => return success(Err(error)),
    };
    if count <= 0 {
        return success(Ok(()));
    }
    if let Some(([left, top, right, bottom], _)) = cut {
        intersect_clip_rect(context, left, top, right, bottom);
    }
    let result = text_out(context, x, y, text, count);
    if let Some((_, clip)) = cut {
        let _ = with_context(context, |context| context.clip = clip);
    }
    result
}

extern "stdcall" fn wide_text_out(context: u32, x: i32, y: i32, text: Address, count: i32) -> i32 {
    match narrow_part(text, count) {
        Ok(text) => text_out(context, x, y, address_of(&text), length_of(&text)),
        Err(error) => success(Err(error.into())),
    }
}

extern "stdcall" fn ext_wide_text_out(
    context: u32,
    x: i32,
    y: i32,
    options: u32,
    rect: Address,
    text: Address,
    count: i32,
    spaces: Address,
) -> i32 {
    // Without letters, only the rectangle is painted.
    let text = if count <= 0 { Ok(Vec::new()) } else { narrow_part(text, count) };
    match text {
        Ok(text) => ext_text_out(context, x, y, options, rect, address_of(&text), length_of(&text), spaces),
        Err(error) => success(Err(error.into())),
    }
}

/// Writes a line of text, placed from its point as the alignment of the context says.
extern "stdcall" fn text_out(context: u32, x: i32, y: i32, text: Address, count: i32) -> i32 {
    success(read_text(text, count).and_then(|text| {
        let (font, chosen) = {
            let mut gdi = state::get().gdi();
            (gdi.font(context)?, gdi.context(context)?.clone())
        };
        let size = (width_of(&font, chosen.character_extra, &text), i32::try_from(font.height).unwrap_or(0));
        let ascent = i32::try_from(thread::with_whole_precision(|| font.ascent_and_descent()).0).unwrap_or(0);
        let moves = chosen.text_align & gdi::UPDATE_POSITION != 0;
        let from = if moves { chosen.position } else { (x, y) };
        let ((left, top), next) = gdi::place_text(chosen.text_align, from, size, ascent);
        draw_line(context, left, top, &text)?;
        if moves {
            with_context(context, |chosen| chosen.position = next)?;
        }
        Ok(())
    }))
}

/// Returns the alignment that the context had, or `GDI_ERROR` without the context.
extern "stdcall" fn set_text_align(context: u32, align: u32) -> u32 {
    value_or(u32::MAX, with_context(context, |chosen| std::mem::replace(&mut chosen.text_align, align)))
}

/// Measures a line of text, and how many of its letters fit in `room`, with the width of each start of it.
extern "stdcall" fn get_text_extent_ex_point(
    context: u32,
    text: Address,
    count: i32,
    room: i32,
    fit: Address,
    widths: Address,
    to: Address,
) -> i32 {
    let measure = || {
        let (font, extra) = font_of(context)?;
        let text = read_text(text, count)?;
        let starts: Vec<i32> = (1..=text.len()).map(|length| width_of(&font, extra, &text[..length])).collect();
        let fitting = starts.iter().take_while(|&&width| width <= room).count();
        if fit != Address(0) {
            fit.write_u32(u32::try_from(fitting).unwrap_or(u32::MAX))?;
        }
        if widths != Address(0) {
            widths.write_numbers(&starts[..fitting].iter().map(|width| width.cast_unsigned()).collect::<Vec<_>>())?;
        }
        Ok(to.write_numbers(&[width_of(&font, extra, &text).cast_unsigned(), font.height])?)
    };
    success(measure())
}

/// Draws the text of a box to write in, of this size, with a font, and maybe the caret after it.
pub fn draw_box(context: u32, font: u32, size: [i32; 2], text: &[u8], has_caret: bool) -> Result<(), Error> {
    let (font, chosen) = {
        let mut gdi = state::get().gdi();
        if font != 0 {
            gdi.context(context)?.font = font;
        }
        (gdi.font(context)?, gdi.context(context)?.clone())
    };
    let width = width_of(&font, chosen.character_extra, text);
    let height = i32::try_from(font.height).unwrap_or(0);
    let layout = edit::layout(width, height, size);
    draw_line(context, layout.x, layout.y, text)?;
    if !has_caret {
        return Ok(());
    }
    draw(&chosen, |canvas| canvas.invert([layout.caret, layout.y, layout.caret + 1, layout.y + height]))
}

/// Draws a text in a rectangle, as `DrawText`, or only measures it. Returns the rectangle that the text takes,
/// and how much of the text is in it.
pub fn draw_text(context: u32, text: &[u8], rect: [i32; 4], flags: u32) -> Result<([i32; 4], usize), Error> {
    const NO_CLIP: u32 = 0x100;
    const CALCULATE: u32 = 0x400;
    let (font, extra) = font_of(context)?;
    let height = i32::try_from(font.height).unwrap_or(0);
    let placed = text_box::place(text, flags, rect, |line| width_of(&font, extra, line), height);
    if flags & CALCULATE != 0 {
        // Windows only measures: the left side stays where it was, also for a text in the middle or at the right.
        let [left, top, right, bottom] = placed.taken;
        return Ok(([rect[0], top, rect[0].saturating_add(right.saturating_sub(left)), bottom], placed.used));
    }
    let clip = {
        let mut gdi = state::get().gdi();
        let chosen = gdi.context(context)?;
        let old = chosen.clip;
        if flags & NO_CLIP == 0 {
            chosen.cut(rect);
        }
        old
    };
    let drawn = placed.lines.iter().try_for_each(|(x, y, line)| draw_line(context, *x, *y, line));
    let drawn = drawn.and_then(|()| {
        placed.marks.iter().try_for_each(|&(row, column)| {
            let (x, y, line) = &placed.lines[row];
            let left = x.saturating_add(width_of(&font, extra, &line[..column]));
            let right = left.saturating_add(width_of(&font, extra, &line[column..=column]));
            let under = y.saturating_add_unsigned(font.ascent_and_descent().0 + 1);
            let chosen = state::get().gdi().context(context)?.clone();
            draw(&chosen, |canvas| canvas.fill([left, under, right, under + 1], chosen.text_color))
        })
    });
    state::get().gdi().context(context)?.clip = clip;
    drawn.map(|()| (placed.taken, placed.used))
}

/// Draws a line of text from its top left corner, with the colors of the context.
fn draw_line(context: u32, x: i32, y: i32, text: &[u8]) -> Result<(), Error> {
    let (font, context) = {
        let mut gdi = state::get().gdi();
        (gdi.font(context)?, gdi.context(context)?.clone())
    };
    let letters: Vec<_> = thread::with_whole_precision(|| text.iter().map(|&letter| font.letter(letter)).collect());
    let width = width_of(&font, context.character_extra, text);
    let height = i32::try_from(font.height).unwrap_or(0);
    draw(&context, |canvas| {
        if !context.is_transparent {
            canvas.fill([x, y, x.saturating_add(width), y + height], context.back_color)?;
        }
        let mut left = x;
        let dots = letters.iter().flat_map(|letter| {
            let start = left;
            left = left.saturating_add_unsigned(letter.advance).saturating_add(context.character_extra);
            letter.dots.iter().map(move |&(column, row)| (start.saturating_add(column), y.saturating_add(row)))
        });
        canvas.dots(dots, context.text_color)
    })
}
