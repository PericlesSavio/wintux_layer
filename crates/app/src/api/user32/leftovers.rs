//! Small functions with little to do here: bars, carets and help belong to the desktop, or do not exist.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use wintux_core::{resources, text};

use super::resources::find_named;
use super::{edit, exists};
use crate::api::error::{Error, FALSE, TRUE, success, value_or};
use crate::api::kernel32::files;
use crate::api::{Export, export, gdi32};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("DrawFocusRect", 8, draw_focus_rect as extern "stdcall" fn(_, _) -> _),
        export("ExcludeUpdateRgn", 8, exclude_update_region as extern "stdcall" fn(_, _) -> _),
        export("GetTabbedTextExtentA", 20, get_tabbed_text_extent as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("HideCaret", 4, hide_caret as extern "stdcall" fn(_) -> _),
        export("LoadBitmapA", 8, load_bitmap as extern "stdcall" fn(_, _) -> _),
        export("OemToCharA", 8, oem_to_char as extern "stdcall" fn(_, _) -> _),
        export("SetScrollPos", 16, set_scroll_position as extern "stdcall" fn(_, _, _, _) -> _),
        export("SetScrollRange", 20, set_scroll_range as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("ShowCaret", 4, show_caret as extern "stdcall" fn(_) -> _),
        export("TranslateMDISysAccel", 8, translate_inside_keys as extern "stdcall" fn(_, _) -> _),
        export("WinHelpA", 16, win_help as extern "stdcall" fn(_, _, _, _) -> _),
    ]
}

/// Turns one point of each two of the border into its opposite color: drawn again, it goes away.
extern "stdcall" fn draw_focus_rect(context: u32, rect: Address) -> i32 {
    let draw = || {
        let [left, top, right, bottom] = rect.read_numbers()?.map(u32::cast_signed);
        // Larger than any screen: a wrong rectangle would take forever.
        const LARGEST: i32 = 0x4000;
        if right.saturating_sub(left) > LARGEST || bottom.saturating_sub(top) > LARGEST {
            return Err(Error::INVALID_PARAMETER);
        }
        let rows = (left..right).flat_map(|x| [(x, top), (x, bottom - 1)]);
        let columns = (top + 1..bottom - 1).flat_map(|y| [(left, y), (right - 1, y)]);
        for (x, y) in rows.chain(columns).filter(|(x, y)| (x + y) % 2 == 0) {
            gdi32::invert_rect(context, [x, y, x + 1, y + 1])?;
        }
        Ok(())
    };
    success(draw())
}

/// The windows are painted whole, so no part is taken out: tells only whether there is something to paint.
extern "stdcall" fn exclude_update_region(_context: u32, window: u32) -> u32 {
    const FAILED: u32 = 0;
    const NOTHING: u32 = 1;
    const ONE_RECTANGLE: u32 = 2;
    match state::get().windows().get(window) {
        Some(window) if window.needs_paint => ONE_RECTANGLE,
        Some(_) => NOTHING,
        None => FAILED,
    }
}

/// The size of a line of text with tabs: the width in the lower half, and the height in the upper one.
extern "stdcall" fn get_tabbed_text_extent(
    context: u32,
    from: Address,
    count: i32,
    stops: i32,
    places: Address,
) -> u32 {
    const LONGEST: i32 = 0x1000;
    let measure = || {
        let [count, stops] = [count, stops].map(|count| usize::try_from(count.min(LONGEST)));
        let (Ok(count), Ok(stops)) = (count, stops) else { return Err(Error::INVALID_PARAMETER) };
        let mut line = vec![0; count];
        from.read(&mut line)?;
        let mut bytes = vec![0; stops * 4];
        places.read(&mut bytes)?;
        let stops: Vec<i32> = bytes.as_chunks::<4>().0.iter().map(|&bytes| i32::from_le_bytes(bytes)).collect();
        let [width, height] = gdi32::tabbed_size(context, &line, &stops)?;
        Ok(crate::messages::pair(width, height))
    };
    value_or(0, measure())
}

extern "stdcall" fn hide_caret(window: u32) -> i32 {
    success(exists(window).map(|()| edit::change_caret(window, true)))
}

extern "stdcall" fn show_caret(window: u32) -> i32 {
    success(exists(window).map(|()| edit::change_caret(window, false)))
}

extern "stdcall" fn load_bitmap(module: u32, name: Address) -> u32 {
    load_bitmap_image(module, name, 0)
}

/// The same, or from a file `.bmp`, with the flags of `LoadImageA`. Its size is always the one of the picture.
pub fn load_bitmap_image(module: u32, name: Address, flags: u32) -> u32 {
    const FROM_FILE: u32 = 0x10;
    const KEEPS_FORMAT: u32 = 0x2000;
    /// Before the picture, a file has 14 bytes about itself.
    const FILE_HEADER: usize = 14;
    let load = || {
        let keeps_format = flags & KEEPS_FORMAT != 0;
        if flags & FROM_FILE != 0 {
            let data = files::locate_existing(&files::read_path(name)?)?.read()?;
            let picture = data.strip_prefix(b"BM").and_then(|data| data.get(FILE_HEADER - 2..));
            return gdi32::bitmap_from_picture(picture.ok_or(Error::INVALID_PARAMETER)?, keeps_format);
        }
        let (place, size) = find_named(module, resources::BITMAP, name)?;
        let mut data = vec![0; size as usize];
        place.read(&mut data)?;
        gdi32::bitmap_from_picture(&data, keeps_format)
    };
    value_or(0, load())
}

/// The two places may be the same.
extern "stdcall" fn oem_to_char(from: Address, to: Address) -> i32 {
    const LONGEST: u32 = 0x10_0000;
    let convert = || {
        let mut line = from.read_text(LONGEST)?.ok_or(Error::INVALID_PARAMETER)?;
        line.iter_mut().for_each(|byte| *byte = text::from_oem(*byte));
        line.push(0);
        Ok(to.write(&line)?)
    };
    success(convert())
}

/// Where the bars of the windows are, by window and kind. They are not drawn.
static BARS: Mutex<BTreeMap<(u32, u32), i32>> = Mutex::new(BTreeMap::new());

/// Returns where the bar was.
extern "stdcall" fn set_scroll_position(window: u32, bar: u32, position: i32, _is_drawn: i32) -> i32 {
    match exists(window) {
        Ok(()) => BARS.lock().unwrap_or_else(PoisonError::into_inner).insert((window, bar), position).unwrap_or(0),
        Err(error) => success(Err(error)),
    }
}

extern "stdcall" fn set_scroll_range(window: u32, _bar: u32, _first: i32, _last: i32, _is_drawn: i32) -> i32 {
    success(exists(window))
}

/// The keys that change between the windows inside another one, or close them, do nothing here.
extern "stdcall" fn translate_inside_keys(_inside: u32, _message: Address) -> i32 {
    FALSE
}

/// There is no program that shows the help files of Windows. Closing the help always works.
extern "stdcall" fn win_help(_window: u32, file: Address, command: u32, _data: u32) -> i32 {
    const QUIT: u32 = 2;
    const LONGEST: u32 = 1024;
    if command == QUIT {
        return TRUE;
    }
    let name = file.read_text(LONGEST).ok().flatten().map(|name| text::decode(&name)).unwrap_or_default();
    state::get().report.add_not_found(format!("the help of the program, which cannot be shown: {name}"));
    FALSE
}
