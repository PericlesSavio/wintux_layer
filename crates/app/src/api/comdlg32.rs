//! `comdlg32.dll`: the boxes that Windows has for every program, to choose a file or a color. They are the ones of the
//! desktop. The game only sees its own folder, so a file has to be there.

#![deny(unsafe_code)]

use std::path::PathBuf;

use wintux_core::path::WindowsPath;
use wintux_core::text::{decode, encode_known};

use crate::api::error::{FALSE, TRUE};
use crate::api::{Export, export};
use crate::guest::{Address, BadAddress};
use crate::state;
use crate::window;

pub fn exports() -> Vec<Export> {
    vec![
        export("ChooseColorA", 4, choose_color as extern "stdcall" fn(_) -> _),
        export("GetOpenFileNameA", 4, get_open_file_name as extern "stdcall" fn(_) -> _),
        export("GetSaveFileNameA", 4, get_save_file_name as extern "stdcall" fn(_) -> _),
    ]
}

extern "stdcall" fn get_open_file_name(description: Address) -> i32 {
    choose_file(description, false).is_ok_and(|is_chosen| is_chosen).into()
}

extern "stdcall" fn get_save_file_name(description: Address) -> i32 {
    choose_file(description, true).is_ok_and(|is_chosen| is_chosen).into()
}

const LONGEST: u32 = 1024;

fn read_text(place: u32) -> Result<String, BadAddress> {
    if place == 0 {
        return Ok(String::new());
    }
    Ok(Address(place).read_text(LONGEST)?.map(|text| decode(&text)).unwrap_or_default())
}

/// The patterns of the filter in use: pairs of a name and its patterns, one after the other, and an empty text at the
/// end. The first pair is number one.
fn patterns(mut place: Address, number: u32) -> Result<String, BadAddress> {
    if place == Address(0) {
        return Ok("*".to_owned());
    }
    for index in 0..number.clamp(1, 64) * 2 {
        let text = place.read_text(LONGEST)?.unwrap_or_default();
        if text.is_empty() {
            break;
        }
        if index == number.max(1) * 2 - 1 {
            // Linux tells upper from lower case, and "*.*" there needs a dot.
            let one_by_one = decode(&text).split(';').map(str::trim).map(str::to_owned).collect::<Vec<_>>();
            let of_both = one_by_one.iter().flat_map(|pattern| match pattern.as_str() {
                "*.*" => vec!["*".to_owned()],
                pattern => vec![pattern.to_lowercase(), pattern.to_uppercase()],
            });
            return Ok(of_both.collect::<Vec<_>>().join(" "));
        }
        place = place.after(u32::try_from(text.len() + 1).map_err(|_| BadAddress)?)?;
    }
    Ok("*".to_owned())
}

/// Asks for a file and writes its path in the `OPENFILENAMEA`. Without a screen, or without a choice, it is as if the
/// user had canceled.
fn choose_file(description: Address, is_new: bool) -> Result<bool, BadAddress> {
    const CHANGED_FOLDER_STAYS: u32 = 0x08;
    // The words: the filter is 3, its number 6, the path 7 and 8, the name 9 and 10, the folder 11, the title 12, the
    // flags 13, where the name and its ending start 14, and the usual ending 15.
    let words: [u32; 16] = description.read_numbers()?;
    let [_, _, _, filter, _, _, number, path, path_size, name, name_size, folder, title, flags, _, ending] = words;
    if !window::is_shown() {
        state::get().report.add_not_found("a file that the user would choose".to_owned());
        return Ok(false);
    }
    let current = state::get().current_folder().clone();
    let folder = WindowsPath::parse(&read_text(folder)?, &current).unwrap_or_else(|_| current.clone());
    let written = WindowsPath::parse(&read_text(path)?, &folder).ok();
    let mut start: PathBuf = state::get().folder.place_of(&folder);
    // With a slash at the end, it is a folder and not a file.
    start.push(written.and_then(|path| path.parts.last().cloned()).unwrap_or_default());
    let title = match read_text(title)? {
        title if title.is_empty() => "WinTux Layer".to_owned(),
        title => title,
    };
    let patterns = patterns(Address(filter), number)?;
    let (found, chosen) = loop {
        let Some(mut chosen) = window::ask_file(&title, &start, &patterns, is_new) else { return Ok(false) };
        let ending = read_text(ending)?;
        if chosen.extension().is_none() && !ending.is_empty() {
            chosen.set_extension(ending);
        }
        match state::get().folder.windows_path(&chosen) {
            Some(found) => break (found, chosen),
            None => window::tell_file_is_outside(&chosen),
        }
    };
    let mut text = encode_known(&found.to_string()).0;
    let name_at = text.iter().rposition(|&byte| byte == b'\\').map_or(0, |at| at + 1);
    let ending_at = text[name_at..].iter().rposition(|&byte| byte == b'.').map_or(0, |at| name_at + at + 1);
    let mut name_text = text[name_at..].to_vec();
    text.push(0);
    name_text.push(0);
    if text.len() > path_size as usize {
        state::get().report.add_not_found(format!("room for the path {}", chosen.display()));
        return Ok(false);
    }
    Address(path).write(&text)?;
    if name != 0 && name_text.len() <= name_size as usize {
        Address(name).write(&name_text)?;
    }
    let places = u32::try_from(name_at | ending_at << 16).unwrap_or(0);
    description.after(14 * 4)?.write_u32(places)?;
    if flags & CHANGED_FOLDER_STAYS == 0 {
        let mut folder = found;
        folder.parts.pop();
        *state::get().current_folder() = folder;
    }
    Ok(true)
}

/// Asks for a color and writes it in the `CHOOSECOLORA`, where the fourth word is the color.
extern "stdcall" fn choose_color(description: Address) -> i32 {
    const COLOR_AT: u32 = 12;
    const USES_COLOR: u32 = 1;
    let choose = || {
        let [_, _, _, color, _, flags] = description.read_numbers()?;
        if !window::is_shown() {
            state::get().report.add_not_found("a color that the user would choose".to_owned());
            return Ok(false);
        }
        let [red, green, blue, _] = if flags & USES_COLOR == 0 { [0; 4] } else { color.to_le_bytes() };
        let Some([red, green, blue]) = window::ask_color([red, green, blue]) else { return Ok(false) };
        description.after(COLOR_AT)?.write_u32(u32::from_le_bytes([red, green, blue, 0]))?;
        Ok::<bool, BadAddress>(true)
    };
    if choose().is_ok_and(|is_chosen| is_chosen) { TRUE } else { FALSE }
}
