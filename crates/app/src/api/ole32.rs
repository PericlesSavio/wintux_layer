//! `ole32.dll`: COM, by which programs ask Windows for its objects by number. Only DirectDraw, DirectPlay, its
//! lobby, DirectSound, and the graphs and films of DirectShow are registered.

#![deny(unsafe_code)]

use wintux_core::uuid;

use crate::api::com::{Failure, code, unsupported};
use crate::api::{Export, amstream, ddraw, dplayx, dsound, export, quartz, rpcrt4, shell_link};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("CLSIDFromProgID", 8, class_from_name as extern "stdcall" fn(_, _) -> _),
        export("CLSIDFromString", 8, class_from_text as extern "stdcall" fn(_, _) -> _),
        export("IIDFromString", 8, interface_from_text as extern "stdcall" fn(_, _) -> _),
        export("CoGetClassObject", 20, co_get_class_object as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("CoCreateGuid", 4, rpcrt4::uuid_create as extern "stdcall" fn(_) -> _),
        export("CoCreateInstance", 20, co_create_instance as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("CoFreeUnusedLibraries", 0, co_uninitialize as extern "stdcall" fn()),
        export("CoTaskMemAlloc", 4, co_task_mem_alloc as extern "stdcall" fn(_) -> _),
        export("CoTaskMemFree", 4, co_task_mem_free as extern "stdcall" fn(_)),
        export("CoInitialize", 4, co_initialize as extern "stdcall" fn(_) -> _),
        export("OleInitialize", 4, co_initialize as extern "stdcall" fn(_) -> _),
        export("CoDisconnectObject", 8, disconnect as extern "stdcall" fn(_, _) -> _),
        export("StringFromCLSID", 8, text_of_class as extern "stdcall" fn(_, _) -> _),
        export("StringFromGUID2", 12, write_class as extern "stdcall" fn(_, _, _) -> _),
        export("OleUninitialize", 0, co_uninitialize as extern "stdcall" fn()),
        export("CoUninitialize", 0, co_uninitialize as extern "stdcall" fn()),
    ]
}

/// The thread can use COM. Nothing needs to be prepared.
extern "stdcall" fn co_initialize(_reserved: u32) -> u32 {
    0
}

extern "stdcall" fn co_uninitialize() {}

/// Memory that a program and the objects of COM give to each other.
extern "stdcall" fn co_task_mem_alloc(size: u32) -> u32 {
    state::get().heaps().take(size).unwrap_or(0)
}

extern "stdcall" fn co_task_mem_free(place: u32) {
    if place != 0 {
        state::get().heaps().give_back(place);
    }
}

/// `REGDB_E_CLASSNOTREG`: as in a Windows where it was never installed.
const CLASS_NOT_REGISTERED: Failure = Failure(0x8004_0154);

/// `CO_E_CLASSSTRING`: the text does not name a class.
const NOT_A_CLASS: Failure = Failure(0x8004_01F3);

/// `CO_E_IIDSTRING`: the text does not name an interface.
const NOT_AN_INTERFACE: Failure = Failure(0x8004_01F4);

/// The number of a class, written between braces.
extern "stdcall" fn class_from_text(text: Address, to: Address) -> u32 {
    code(read_number(text, to, NOT_A_CLASS))
}

/// The number of an interface, written as the one of a class.
extern "stdcall" fn interface_from_text(text: Address, to: Address) -> u32 {
    code(read_number(text, to, NOT_AN_INTERFACE))
}

fn read_number(text: Address, to: Address, wrong: Failure) -> Result<(), Failure> {
    let text = text.read_wide_text()?;
    let inside = text.strip_prefix('{').and_then(|text| text.strip_suffix('}'));
    Ok(to.write(&inside.and_then(uuid::parse).ok_or(wrong)?)?)
}

/// The number of a class by its name, such as `MediaPlayer.MediaPlayer`: none has one here.
extern "stdcall" fn class_from_name(name: Address, _to: Address) -> u32 {
    code(name.read_wide_text().map_err(Failure::from).and_then(|name| {
        state::get().report.add_not_found(format!("ole32.dll: the class {name}"));
        Err(NOT_A_CLASS)
    }))
}

/// What makes the objects of a class. Ours are only made by `CoCreateInstance`.
extern "stdcall" fn co_get_class_object(
    class: Address,
    _context: u32,
    _server: u32,
    _interface: Address,
    to: Address,
) -> u32 {
    let mut id = [0; 16];
    code(class.read(&mut id).and_then(|()| to.write_u32(0)).map_err(Failure::from).and_then(|()| {
        state::get().report.add_not_found(format!("ole32.dll: the class {}", uuid::write(&id)));
        Err(CLASS_NOT_REGISTERED)
    }))
}

extern "stdcall" fn co_create_instance(
    class: Address,
    _outer: u32,
    _context: u32,
    interface: Address,
    to: Address,
) -> u32 {
    let mut id = [0; 16];
    code(class.read(&mut id).and_then(|()| to.write_u32(0)).map_err(Failure::from).and_then(|()| {
        match id {
            dplayx::LOBBY_CLASS => return dplayx::new_lobby(to),
            shell_link::CLASS => return shell_link::give(interface, to),
            dplayx::PLAY_CLASS => return dplayx::new_play(to),
            ddraw::CLASS | ddraw::CLASS7 => return ddraw::new_draw(interface, to),
            dsound::CLASS => return dsound::new_device(to),
            amstream::FILM_CLASS => return amstream::new_film(to),
            quartz::GRAPH_CLASS => return quartz::new_graph(interface, to),
            _ => {}
        }
        let name: String = id.iter().map(|byte| format!("{byte:02x}")).collect();
        unsupported(&format!("COM class {name}"));
        Err(CLASS_NOT_REGISTERED)
    }))
}

/// No other program uses the objects.
extern "stdcall" fn disconnect(_object: u32, _reserved: u32) -> u32 {
    0
}

/// The number of a class between braces, with its zero.
fn wide_name(class: Address) -> Result<Vec<u8>, Failure> {
    let mut id = [0; 16];
    class.read(&mut id)?;
    Ok(format!("{{{}}}\0", uuid::write(&id).to_uppercase()).encode_utf16().flat_map(u16::to_le_bytes).collect())
}

/// In memory that the program gives back with `CoTaskMemFree`.
extern "stdcall" fn text_of_class(class: Address, to: Address) -> u32 {
    code(wide_name(class).and_then(|name| {
        let block = state::get().heaps().take(u32::try_from(name.len()).unwrap_or(0))?;
        Address(block).write(&name)?;
        Ok(to.write_u32(block)?)
    }))
}

/// Returns how many characters it wrote, with the zero.
extern "stdcall" fn write_class(class: Address, to: Address, size: u32) -> u32 {
    let Ok(name) = wide_name(class) else { return 0 };
    let count = u32::try_from(name.len() / 2).unwrap_or(0);
    if size >= count && to.write(&name).is_ok() { count } else { 0 }
}
