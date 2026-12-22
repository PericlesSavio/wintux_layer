//! DirectInput, version 3 to 5: the keyboard and the mouse, which games read directly instead of by messages.
//!
//! The order of the functions, the structures and the constants are the ones of `dinput.h`.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::input::Button;

use crate::api::com::{Failure, code, count, free, new_object, query_interface, unsupported};
use crate::api::{Export, Interface, export};
use crate::call::call_game;
use crate::guest::Address;
use crate::state;

/// The failures that only DirectInput has.
impl Failure {
    const NOT_ACQUIRED: Self = Self(0x8007_000C);
    const DEVICE_NOT_REGISTERED: Self = Self(0x8004_0154);
}

pub fn exports() -> Vec<Export> {
    vec![export("DirectInputCreateA", 16, direct_input_create as extern "stdcall" fn(_, _, _, _) -> _)]
}

const INPUT: Interface = Interface {
    name: "IDirectInput",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "CreateDevice",
        "EnumDevices",
        "GetDeviceStatus",
        "RunControlPanel",
        "Initialize",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, input_add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, input_release as extern "stdcall" fn(_) -> _),
            export("CreateDevice", 16, create_device as extern "stdcall" fn(_, _, _, _) -> _),
            export("EnumDevices", 20, enum_devices as extern "stdcall" fn(_, _, _, _, _) -> _),
        ]
    },
};

const DEVICE: Interface = Interface {
    name: "IDirectInputDevice",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetCapabilities",
        "EnumObjects",
        "GetProperty",
        "SetProperty",
        "Acquire",
        "Unacquire",
        "GetDeviceState",
        "GetDeviceData",
        "SetDataFormat",
        "SetEventNotification",
        "SetCooperativeLevel",
        "GetObjectInfo",
        "GetDeviceInfo",
        "RunControlPanel",
        "Initialize",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, device_add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, device_release as extern "stdcall" fn(_) -> _),
            export("SetProperty", 12, set_property as extern "stdcall" fn(_, _, _) -> _),
            export("Acquire", 4, acquire as extern "stdcall" fn(_) -> _),
            export("Unacquire", 4, unacquire as extern "stdcall" fn(_) -> _),
            export("GetDeviceData", 20, get_device_data as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("GetDeviceState", 12, get_device_state as extern "stdcall" fn(_, _, _) -> _),
            export("SetDataFormat", 8, set_data_format as extern "stdcall" fn(_, _) -> _),
            export("SetCooperativeLevel", 12, set_cooperative_level as extern "stdcall" fn(_, _, _) -> _),
        ]
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Keyboard,
    Mouse,
}

struct Device {
    kind: Kind,
    users: u32,
    /// How many bytes the game reads in each state, as its format says.
    size: Option<u32>,
    /// How many changes are kept for `GetDeviceData`.
    buffer_size: u32,
    /// The last change of the keys that the game has read.
    seen: u32,
    is_acquired: bool,
}

/// The objects of DirectInput: the ones that create devices, with their users, and the devices.
#[derive(Default)]
struct Objects {
    inputs: BTreeMap<u32, u32>,
    devices: BTreeMap<u32, Device>,
}

fn objects() -> MutexGuard<'static, Objects> {
    static OBJECTS: Mutex<Objects> = Mutex::new(Objects { inputs: BTreeMap::new(), devices: BTreeMap::new() });
    OBJECTS.lock().unwrap_or_else(PoisonError::into_inner)
}

extern "stdcall" fn direct_input_create(_module: u32, _version: u32, to: Address, _outer: u32) -> u32 {
    code(new_object(&INPUT).and_then(|object| {
        objects().inputs.insert(object, 1);
        Ok(to.write_u32(object)?)
    }))
}

extern "stdcall" fn input_add_ref(input: u32) -> u32 {
    count(objects().inputs.get_mut(&input), true)
}

extern "stdcall" fn input_release(input: u32) -> u32 {
    let mut objects = objects();
    let left = count(objects.inputs.get_mut(&input), false);
    if left == 0 && objects.inputs.remove(&input).is_some() {
        free(input);
    }
    left
}

/// `GUID_SysKeyboard` and `GUID_SysMouse`, as they are in memory: they differ only in their first byte.
const KEYBOARD_ID: [u8; 16] = *b"\x61\x2b\x1d\x6f\xa0\xd5\xcf\x11\xbf\xc7\x44\x45\x53\x54\x00\x00";
const MOUSE_ID: [u8; 16] = *b"\x60\x2b\x1d\x6f\xa0\xd5\xcf\x11\xbf\xc7\x44\x45\x53\x54\x00\x00";

/// Only the keyboard and the mouse of the system. Joysticks are not there, as in Windows without one.
extern "stdcall" fn create_device(_input: u32, id: Address, to: Address, _outer: u32) -> u32 {
    let mut bytes = [0; 16];
    code(id.read(&mut bytes).and_then(|()| to.write_u32(0)).map_err(Failure::from).and_then(|()| {
        let kind = match bytes {
            KEYBOARD_ID => Kind::Keyboard,
            MOUSE_ID => Kind::Mouse,
            _ => {
                let name: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                unsupported(&format!("input device {name}"));
                return Err(Failure::DEVICE_NOT_REGISTERED);
            }
        };
        let object = new_object(&DEVICE)?;
        objects()
            .devices
            .insert(object, Device { kind, users: 1, size: None, buffer_size: 0, seen: 0, is_acquired: false });
        Ok(to.write_u32(object)?)
    }))
}

/// `DIDEVICEINSTANCEA` of DirectX 5: its size, the two numbers of the device, its kind, two names and two more numbers.
const DEVICE_INSTANCE: u32 = 580;

/// Tells the game about the keyboard and the mouse, the only devices, if they are of the kind that it asks for.
extern "stdcall" fn enum_devices(_input: u32, kind: u32, callback: u32, context: u32, _flags: u32) -> u32 {
    const ALL: u32 = 0;
    const MOUSE: u32 = 2;
    const KEYBOARD: u32 = 3;
    const GO_ON: u32 = 1;
    let devices = [(MOUSE_ID, MOUSE | 1 << 8, "Mouse"), (KEYBOARD_ID, KEYBOARD | 4 << 8, "Keyboard")];
    let wanted = devices.iter().filter(|device| kind & 0xFF == ALL || kind & 0xFF == device.1 & 0xFF);
    let Ok(place) = state::get().heaps().take(DEVICE_INSTANCE) else { return Failure::OUT_OF_MEMORY.0 };
    let place = Address(place);
    let mut result = Ok(());
    for &(id, kind, name) in wanted {
        result = describe_device(place, id, kind, name);
        if result.is_err() || call_game(callback, [place.0, context]) != GO_ON {
            break;
        }
    }
    state::get().heaps().give_back(place.0);
    code(result)
}

fn describe_device(place: Address, id: [u8; 16], kind: u32, name: &str) -> Result<(), Failure> {
    place.clear(DEVICE_INSTANCE)?;
    place.write_u32(DEVICE_INSTANCE)?;
    place.after(4)?.write(&id)?;
    place.after(20)?.write(&id)?;
    place.after(36)?.write_u32(kind)?;
    for at in [40, 300] {
        place.after(at)?.write(name.as_bytes())?;
    }
    Ok(())
}

fn with_device<T>(device: u32, action: impl FnOnce(&mut Device) -> Result<T, Failure>) -> Result<T, Failure> {
    objects().devices.get_mut(&device).ok_or(Failure::INVALID_PARAMETERS).and_then(action)
}

extern "stdcall" fn device_add_ref(device: u32) -> u32 {
    count(objects().devices.get_mut(&device).map(|device| &mut device.users), true)
}

extern "stdcall" fn device_release(device: u32) -> u32 {
    let mut objects = objects();
    let left = count(objects.devices.get_mut(&device).map(|device| &mut device.users), false);
    if left == 0 && objects.devices.remove(&device).is_some() {
        free(device);
    }
    left
}

/// `DIDATAFORMAT`: only the size of the state matters, because the formats of games are the usual ones.
extern "stdcall" fn set_data_format(device: u32, format: Address) -> u32 {
    code(format.read_numbers::<4>().map_err(Failure::from).and_then(|[_, _, _, size]| {
        with_device(device, |device| {
            let known = match device.kind {
                Kind::Keyboard => size == KEYS,
                Kind::Mouse => size == MOUSE_STATE,
            };
            if !known {
                return Err(unsupported(&format!("input format of {size} bytes")));
            }
            device.size = Some(size);
            Ok(())
        })
    }))
}

/// `SetProperty(device, property, DIPROPDWORD)`. A property is a small number in place of the address of a GUID, and
/// the value comes after a header of 16 bytes.
extern "stdcall" fn set_property(device: u32, property: u32, value: Address) -> u32 {
    const BUFFER_SIZE: u32 = 1;
    const AXIS_MODE: u32 = 2;
    const RELATIVE: u32 = 1;
    code(value.read_numbers::<5>().map_err(Failure::from).and_then(|[.., value]| {
        with_device(device, |device| match (property, device.kind) {
            (BUFFER_SIZE, _) => {
                device.buffer_size = value;
                Ok(())
            }
            // The mouse only tells how far it went.
            (AXIS_MODE, Kind::Mouse) if value == RELATIVE => Ok(()),
            _ => Err(unsupported(&format!("input property {property}, with {value}"))),
        })
    }))
}

/// The game may have the keyboard alone, or with other programs: here there are no others.
extern "stdcall" fn set_cooperative_level(device: u32, _window: u32, _flags: u32) -> u32 {
    code(with_device(device, |_| Ok(())))
}

extern "stdcall" fn acquire(device: u32) -> u32 {
    code(with_device(device, |device| {
        device.size.ok_or(Failure::INVALID_PARAMETERS)?;
        device.is_acquired = true;
        // The changes only count from now.
        device.seen = state::get().windows().key_changes.last();
        // The mouse only counts from now.
        if device.kind == Kind::Mouse {
            state::get().windows().motion = (0, 0);
        }
        Ok(())
    }))
}

extern "stdcall" fn unacquire(device: u32) -> u32 {
    code(with_device(device, |device| {
        device.is_acquired = false;
        Ok(())
    }))
}

/// A byte for each key, by its scan code, with 0x80 added for the keys that came later.
const KEYS: u32 = 256;
/// `DIMOUSESTATE`: how far it went on each axis and the wheel, and four buttons.
const MOUSE_STATE: u32 = 16;
const DOWN: u8 = 0x80;

extern "stdcall" fn get_device_state(device: u32, size: u32, to: Address) -> u32 {
    code(
        with_device(device, |device| {
            if !device.is_acquired {
                return Err(Failure::NOT_ACQUIRED);
            }
            if device.size != Some(size) {
                return Err(Failure::INVALID_PARAMETERS);
            }
            Ok(device.kind)
        })
        .and_then(|kind| {
            let state = match kind {
                Kind::Keyboard => keyboard_state(),
                Kind::Mouse => mouse_state(),
            };
            Ok(to.write(&state)?)
        }),
    )
}

/// `GetDeviceData(device, object_size, to, count, flags)`: the changes of the keys since the last time, each one as a
/// `DIDEVICEOBJECTDATA`. Without a place for them, as many are thrown away; `count` says how many there were.
extern "stdcall" fn get_device_data(device: u32, object_size: u32, to: Address, count: Address, flags: u32) -> u32 {
    const OBJECT_SIZE: u32 = 16;
    const PEEK: u32 = 1;
    const BUFFER_OVERFLOW: u32 = 1;
    const NOT_BUFFERED: Failure = Failure(0x8004_0207);
    let result = count.read_u32().map_err(Failure::from).and_then(|wanted| {
        let (seen, room) = with_device(device, |device| {
            if !device.is_acquired {
                return Err(Failure::NOT_ACQUIRED);
            }
            if device.buffer_size == 0 {
                return Err(NOT_BUFFERED);
            }
            if device.kind != Kind::Keyboard {
                return Err(unsupported("changes of the mouse, as a list"));
            }
            if object_size != OBJECT_SIZE {
                return Err(Failure::INVALID_PARAMETERS);
            }
            Ok((device.seen, device.buffer_size))
        })?;
        let as_size = |number: u32| usize::try_from(number).unwrap_or(usize::MAX);
        let read = state::get().windows().key_changes.read(seen, as_size(room), as_size(wanted));
        if to != Address(0) {
            for (index, change) in (0..).zip(&read.changes) {
                let data = u32::from(if change.is_down { DOWN } else { 0 });
                to.after(index * OBJECT_SIZE)?.write_numbers(&[
                    change.place.into(),
                    data,
                    change.time,
                    change.sequence,
                ])?;
            }
        }
        count.write_u32(u32::try_from(read.changes.len()).unwrap_or(u32::MAX))?;
        if flags & PEEK == 0 {
            with_device(device, |device| {
                device.seen = read.seen;
                Ok(())
            })?;
        }
        Ok(if read.overflowed { BUFFER_OVERFLOW } else { 0 })
    });
    result.unwrap_or_else(|Failure(code)| code)
}

fn keyboard_state() -> Vec<u8> {
    let mut state = vec![0; KEYS as usize];
    for key in state::get().windows().keys_down() {
        let number = usize::from(key.scan) | if key.is_extended { 0x80 } else { 0 };
        state[number] = DOWN;
    }
    state
}

/// What the mouse did since it was last asked.
fn mouse_state() -> Vec<u8> {
    let mut windows = state::get().windows();
    let (x, y) = std::mem::take(&mut windows.motion);
    let mut state = [x, y, 0].iter().flat_map(|axis| axis.to_le_bytes()).collect::<Vec<u8>>();
    let is_down = |button| windows.buttons_down().contains(&button);
    state.extend([Button::Left, Button::Right, Button::Middle].map(|button| if is_down(button) { DOWN } else { 0 }));
    state.push(0);
    state
}
