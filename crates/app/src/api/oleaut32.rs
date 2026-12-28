//! `oleaut32.dll`: the texts and the values that objects of different languages give to each other.

#![deny(unsafe_code)]

use crate::api::com::{Failure, code, unsupported};
use crate::api::{Export, export};
use crate::guest::{Address, BadAddress};
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("SysAllocString", 4, sys_alloc_string as extern "stdcall" fn(_) -> _),
        export("SysAllocStringByteLen", 8, sys_alloc_string_byte_len as extern "stdcall" fn(_, _) -> _),
        export("SysAllocStringLen", 8, sys_alloc_string_len as extern "stdcall" fn(_, _) -> _),
        export("SysFreeString", 4, sys_free_string as extern "stdcall" fn(_)),
        export("SysReAllocStringLen", 12, sys_realloc_string_len as extern "stdcall" fn(_, _, _) -> _),
        export("SysStringLen", 4, sys_string_len as extern "stdcall" fn(_) -> _),
        export("VariantClear", 4, variant_clear as extern "stdcall" fn(_) -> _),
        export("VariantInit", 4, variant_init as extern "stdcall" fn(_)),
    ]
}

/// The functions that programs know by their number.
pub const fn name_of_ordinal(number: u16) -> Option<&'static str> {
    match number {
        2 => Some("SysAllocString"),
        4 => Some("SysAllocStringLen"),
        5 => Some("SysReAllocStringLen"),
        6 => Some("SysFreeString"),
        7 => Some("SysStringLen"),
        8 => Some("VariantInit"),
        9 => Some("VariantClear"),
        150 => Some("SysAllocStringByteLen"),
        _ => None,
    }
}

/// Makes a text (`BSTR`) with this many bytes, copied from somewhere when it is given. Its size comes before it, and
/// a zero after it. Returns zero when it cannot.
fn new_text(from: Address, size: u32) -> u32 {
    let make = || {
        let Some(needed) = size.checked_add(6) else { return Err(Failure::OUT_OF_MEMORY) };
        let block = Address(state::get().heaps().take(needed)?);
        block.clear(needed)?;
        block.write_u32(size)?;
        let text = block.after(4)?;
        if from != Address(0) {
            let mut bytes = vec![0; size as usize];
            from.read(&mut bytes)?;
            text.write(&bytes)?;
        }
        Ok(text.0)
    };
    make().unwrap_or(0)
}

extern "stdcall" fn sys_alloc_string(from: Address) -> u32 {
    if from == Address(0) {
        return 0;
    }
    let units = from.read_wide_text().map_or(0, |text| text.encode_utf16().count());
    new_text(from, u32::try_from(units * 2).unwrap_or(0))
}

extern "stdcall" fn sys_alloc_string_len(from: Address, units: u32) -> u32 {
    units.checked_mul(2).map_or(0, |size| new_text(from, size))
}

/// Puts a new text in the place of another one, which may be part of it.
extern "stdcall" fn sys_realloc_string_len(place: Address, from: Address, units: u32) -> i32 {
    let new = sys_alloc_string_len(from, units);
    let Some(old) = place.read_u32().ok().filter(|_| new != 0) else { return 0 };
    sys_free_string(old);
    place.write_u32(new).is_ok().into()
}

extern "stdcall" fn sys_alloc_string_byte_len(from: Address, size: u32) -> u32 {
    new_text(from, size)
}

extern "stdcall" fn sys_free_string(text: u32) {
    if let Some(block) = text.checked_sub(4) {
        state::get().heaps().give_back(block);
    }
}

extern "stdcall" fn sys_string_len(text: u32) -> u32 {
    text.checked_sub(4).and_then(|block| Address(block).read_u32().ok()).map_or(0, |size| size / 2)
}

/// `VARIANT`: its kind, in two bytes, six that are not used, and eight for the value.
const VARIANT_SIZE: u32 = 16;

extern "stdcall" fn variant_init(variant: Address) {
    let _ = variant.clear(VARIANT_SIZE);
}

/// Frees what a value holds, and leaves it empty.
extern "stdcall" fn variant_clear(variant: Address) -> u32 {
    /// The kinds up to this one are numbers, except the three below.
    const LAST_NUMBER: u16 = 23;
    const TEXT: u16 = 8;
    const OBJECTS: [u16; 2] = [9, 13];
    let read = || {
        let mut kind = [0; 2];
        variant.read(&mut kind)?;
        Ok::<_, BadAddress>((u16::from_le_bytes(kind), variant.after(8)?.read_u32()?))
    };
    code(read().map_err(Failure::from).and_then(|(kind, value)| {
        match kind {
            TEXT => sys_free_string(value),
            _ if OBJECTS.contains(&kind) && value == 0 => {}
            _ if OBJECTS.contains(&kind) || kind > LAST_NUMBER => {
                return Err(unsupported(&format!("oleaut32.dll: VariantClear of the kind {kind}")));
            }
            _ => {}
        }
        Ok(variant.clear(VARIANT_SIZE)?)
    }))
}
