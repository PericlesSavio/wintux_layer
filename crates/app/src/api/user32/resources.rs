//! Texts and shortcuts that the program carries inside.

use wintux_core::resources::{self, Name};
use wintux_core::text;

use super::queue::send;
use crate::api::error::{Error, FALSE, TRUE, value_or};
use crate::api::kernel32::{find_resource, read_name, resource_data};
use crate::api::{Export, export};
use crate::guest::{Address, BadAddress};
use crate::messages::{WM_COMMAND, WM_KEYDOWN, WM_SYSKEYDOWN};
use crate::state;
use wintux_core::input::Key;

pub fn exports() -> Vec<Export> {
    vec![
        export("CreateAcceleratorTableA", 8, create_accelerator_table as extern "stdcall" fn(_, _) -> _),
        export("DestroyAcceleratorTable", 4, destroy_accelerator_table as extern "stdcall" fn(_) -> _),
        export("LoadAcceleratorsA", 8, load_accelerators as extern "stdcall" fn(_, _) -> _),
        export("LoadStringA", 16, load_string as extern "stdcall" fn(_, _, _, _) -> _),
        export("TranslateAcceleratorA", 12, translate_accelerator as extern "stdcall" fn(_, _, _) -> _),
    ]
}

fn find(module: u32, kind: u32, name: u32) -> Result<(Address, u32), Error> {
    find_resource(module, &Name::Number(kind), &Name::Number(name)).and_then(|found| resource_data(module, found))
}

/// Copies a text, cut to `size` with its final zero, and returns its length.
pub extern "stdcall" fn load_string(module: u32, number: u32, to: Address, size: i32) -> i32 {
    // Only the lower half is used, as in Windows.
    let [low, high, ..] = number.to_le_bytes();
    let number = u16::from_le_bytes([low, high]);
    value_or(
        0,
        find(module, resources::STRING, resources::string_group(number)).and_then(|(place, group_size)| {
            const LIMIT: u32 = 0x10_0000;
            let mut group = vec![0; group_size.min(LIMIT) as usize];
            place.read(&mut group)?;
            let Some(found) = resources::string(&group, number) else { return Ok(0) };
            let room =
                usize::try_from(size).ok().and_then(|size| size.checked_sub(1)).ok_or(Error::INVALID_PARAMETER)?;
            let mut bytes = text::encode_known(&found).0;
            bytes.truncate(room);
            let length = i32::try_from(bytes.len()).map_err(|_| Error::INVALID_PARAMETER)?;
            bytes.push(0);
            to.write(&bytes)?;
            Ok(length)
        }),
    )
}

/// The table is known by its address.
extern "stdcall" fn load_accelerators(module: u32, name: Address) -> u32 {
    value_or(0, find_named(module, resources::ACCELERATOR, name).map(|(place, _)| place.0))
}

/// A resource known by a number or by a text.
pub(super) fn find_named(module: u32, kind: u32, name: Address) -> Result<(Address, u32), Error> {
    find_known(module, kind, &read_name(name)?)
}

pub(super) fn find_known(module: u32, kind: u32, name: &Name) -> Result<(Address, u32), Error> {
    find_resource(module, &Name::Number(kind), name).and_then(|found| resource_data(module, found))
}

/// A table as the ones of the resources, from a list of `ACCEL`, of 6 bytes. It stays until the program ends.
extern "stdcall" fn create_accelerator_table(from: Address, count: i32) -> u32 {
    const MOST: u32 = 32_767;
    const LAST: u8 = 0x80;
    let create = || {
        let count = u32::try_from(count).ok().filter(|count| (1..=MOST).contains(count));
        let count = count.ok_or(Error::INVALID_PARAMETER)?;
        let mut data = vec![0; (count * 6) as usize];
        from.read(&mut data)?;
        let entries = data.as_chunks::<6>().0.iter().zip(1..);
        let table: Vec<u8> = entries
            .flat_map(|(&[flags, _, key, key_high, command, command_high], number)| {
                let last = if number == count { LAST } else { 0 };
                [flags & !LAST | last, 0, key, key_high, command, command_high, 0, 0]
            })
            .collect();
        let place = state::get().heaps().take(count * 8).map_err(|_| Error::NOT_ENOUGH_MEMORY)?;
        Address(place).write(&table)?;
        Ok(place)
    };
    value_or(0, create())
}

/// The table is of the program, or is kept until it ends.
extern "stdcall" fn destroy_accelerator_table(table: u32) -> i32 {
    (table != 0).into()
}

/// Sends the command of a combination of keys, if the message has one.
extern "stdcall" fn translate_accelerator(window: u32, table: Address, message: Address) -> i32 {
    const FROM_SHORTCUT: u32 = 1 << 16;
    let Ok([_, number, code]) = message.read_numbers() else { return FALSE };
    match command(table, number, code) {
        Ok(Some(command)) => {
            send(window, WM_COMMAND, u32::from(command) | FROM_SHORTCUT, 0);
            TRUE
        }
        _ => FALSE,
    }
}

fn command(mut table: Address, number: u32, code: u32) -> Result<Option<u16>, BadAddress> {
    const ENTRY: u32 = 8;
    // Shortcuts by character would need `WM_CHAR`, which does not exist yet.
    if !matches!(number, WM_KEYDOWN | WM_SYSKEYDOWN) {
        return Ok(None);
    }
    let is_down = {
        let windows = state::get().windows();
        [Key::SHIFT, Key::CONTROL, Key::ALT].map(|key| windows.is_down(key))
    };
    loop {
        let mut entry = [0; 6];
        table.read(&mut entry)?;
        let [a, b, c, d, e, f] = entry;
        let (shortcut, is_last) = resources::shortcut([[a, b], [c, d], [e, f]].map(u16::from_le_bytes));
        let wanted = [shortcut.with_shift, shortcut.with_control, shortcut.with_alt];
        if shortcut.is_key && u32::from(shortcut.code) == code && wanted == is_down {
            return Ok(Some(shortcut.command));
        }
        if is_last {
            return Ok(None);
        }
        table = table.after(ENTRY)?;
    }
}
