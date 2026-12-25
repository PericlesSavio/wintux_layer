//! DirectInput, version 3 to 8: the keyboard and the mouse, which games read directly instead of by messages.
//!
//! The order of the functions, the structures and the constants are the ones of `dinput.h`.

#![deny(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::input::{Button, Changes};
use wintux_core::known;
use wintux_core::pointer::FastCursor;

use crate::api::com::{Failure, code, count, free, new_object, query_interface, refuse_interface, unsupported};
use crate::api::version;
use crate::api::wide::widen;
use crate::api::{Export, Interface, export};
use crate::call::call_game;
use crate::clock;
use crate::guest::Address;
use crate::messages::Windows;
use crate::state::{self, Object};

/// The failures that only DirectInput has.
impl Failure {
    const NOT_ACQUIRED: Self = Self(0x8007_000C);
    const INVALID_HANDLE: Self = Self(0x8007_0006);
    const DEVICE_NOT_REGISTERED: Self = Self(0x8004_0154);
}

pub fn exports() -> Vec<Export> {
    vec![
        export("DirectInputCreateA", 16, direct_input_create as extern "stdcall" fn(_, _, _, _) -> _),
        export("DirectInputCreateEx", 20, direct_input_create_ex as extern "stdcall" fn(_, _, _, _, _) -> _),
    ]
}

pub fn exports_of_8() -> Vec<Export> {
    vec![export("DirectInput8Create", 20, direct_input_8_create as extern "stdcall" fn(_, _, _, _, _) -> _)]
}

/// The one of version 8 lists the devices in another way, and has more functions, which no game has asked for.
const INPUT_8: Interface = Interface {
    name: "IDirectInput8",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "CreateDevice",
        "EnumDevices",
        "GetDeviceStatus",
        "RunControlPanel",
        "Initialize",
        "FindDevice",
        "EnumDevicesBySemantics",
        "ConfigureDevices",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, input_add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, input_release as extern "stdcall" fn(_) -> _),
            export("CreateDevice", 16, create_device as extern "stdcall" fn(_, _, _, _) -> _),
            export("EnumDevices", 20, enum_devices_of_8 as extern "stdcall" fn(_, _, _, _, _) -> _),
        ]
    },
};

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
        // Of versions 5 and 7.
        "FindDevice",
        "CreateDeviceEx",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, input_add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, input_release as extern "stdcall" fn(_) -> _),
            export("CreateDevice", 16, create_device as extern "stdcall" fn(_, _, _, _) -> _),
            export("CreateDeviceEx", 20, create_device_ex as extern "stdcall" fn(_, _, _, _, _) -> _),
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
        // Of version 7.
        "CreateEffect",
        "EnumEffects",
        "GetEffectInfo",
        "GetForceFeedbackState",
        "SendForceFeedbackCommand",
        "EnumCreatedEffectObjects",
        "Escape",
        "Poll",
        "SendDeviceData",
        // Of version 8.
        "EnumEffectsInFile",
        "WriteEffectToFile",
        "BuildActionMap",
        "SetActionMap",
        "GetImageInfo",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("Poll", 4, poll as extern "stdcall" fn(_) -> _),
            export("AddRef", 4, device_add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, device_release as extern "stdcall" fn(_) -> _),
            export("GetCapabilities", 8, get_capabilities as extern "stdcall" fn(_, _) -> _),
            export("GetProperty", 12, get_property as extern "stdcall" fn(_, _, _) -> _),
            export("SetProperty", 12, set_property as extern "stdcall" fn(_, _, _) -> _),
            export("Acquire", 4, acquire as extern "stdcall" fn(_) -> _),
            export("Unacquire", 4, unacquire as extern "stdcall" fn(_) -> _),
            export("GetDeviceData", 20, get_device_data as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("GetDeviceState", 12, get_device_state as extern "stdcall" fn(_, _, _) -> _),
            export("SetDataFormat", 8, set_data_format as extern "stdcall" fn(_, _) -> _),
            export("SetEventNotification", 8, set_event_notification as extern "stdcall" fn(_, _) -> _),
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
    /// The ones of version 8 whose texts have 16 bits.
    wide: BTreeSet<u32>,
    devices: BTreeMap<u32, Device>,
}

fn objects() -> MutexGuard<'static, Objects> {
    static OBJECTS: Mutex<Objects> =
        Mutex::new(Objects { inputs: BTreeMap::new(), wide: BTreeSet::new(), devices: BTreeMap::new() });
    OBJECTS.lock().unwrap_or_else(PoisonError::into_inner)
}

extern "stdcall" fn direct_input_create(_module: u32, _version: u32, to: Address, _outer: u32) -> u32 {
    code(new_object(&INPUT).and_then(|object| {
        objects().inputs.insert(object, 1);
        Ok(to.write_u32(object)?)
    }))
}

/// `IID_IDirectInputA`, `IID_IDirectInput2A` and `IID_IDirectInput7A`, as they are in memory: one object is all of them.
const INPUT_IDS: [[u8; 16]; 3] = [
    *b"\x60\x13\x52\x89\x8a\xaa\xcf\x11\xbf\xc7\x44\x45\x53\x54\x00\x00",
    *b"\x62\xe6\x44\x59\x8a\xaa\xcf\x11\xbf\xc7\x44\x45\x53\x54\x00\x00",
    *b"\x84\xb6\x4c\x9a\x6d\x23\xd3\x11\x8e\x9d\x00\xc0\x4f\x68\x44\xae",
];

extern "stdcall" fn direct_input_create_ex(module: u32, version: u32, id: Address, to: Address, outer: u32) -> u32 {
    let mut bytes = [0; 16];
    let read = id.read(&mut bytes).and_then(|()| to.write_u32(0)).map_err(Failure::from);
    match read.and_then(|()| if INPUT_IDS.contains(&bytes) { Ok(()) } else { Err(refuse_interface(&bytes)) }) {
        Ok(()) => direct_input_create(module, version, to, outer),
        Err(failure) => failure.0,
    }
}

/// `IID_IDirectInput8A`, as it is in memory. The one for texts of 16 bits differs only in its first byte, which is one
/// more.
const INPUT_8_ID: [u8; 16] = *b"\x30\x80\x79\xbf\x3a\x48\xa2\x4d\xaa\x99\x5d\x64\xed\x36\x97\x00";

extern "stdcall" fn direct_input_8_create(_module: u32, _version: u32, id: Address, to: Address, _outer: u32) -> u32 {
    let mut bytes = [0; 16];
    code(id.read(&mut bytes).and_then(|()| to.write_u32(0)).map_err(Failure::from).and_then(|()| {
        let is_wide = bytes[0] == INPUT_8_ID[0] + 1;
        if bytes[1..] != INPUT_8_ID[1..] || !(is_wide || bytes[0] == INPUT_8_ID[0]) {
            return Err(refuse_interface(&bytes));
        }
        let object = new_object(&INPUT_8)?;
        let mut objects = objects();
        objects.inputs.insert(object, 1);
        if is_wide {
            objects.wide.insert(object);
        }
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
        objects.wide.remove(&input);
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
        if kind == Kind::Mouse && version::product_name().is_some_and(|name| known::has_fast_cursor(&name)) {
            state::get().windows().fast_cursor = Some(FastCursor::default());
        }
        let object = new_object(&DEVICE)?;
        objects()
            .devices
            .insert(object, Device { kind, users: 1, size: None, buffer_size: 0, seen: 0, is_acquired: false });
        Ok(to.write_u32(object)?)
    }))
}

/// Every version of a device is the same object, so which one the game asks for makes no difference.
extern "stdcall" fn create_device_ex(input: u32, id: Address, _interface: Address, to: Address, outer: u32) -> u32 {
    create_device(input, id, to, outer)
}

/// `DIDEVICEINSTANCEA` of DirectX 5: its size, the two numbers of the device, its kind, two names and two more numbers.
const DEVICE_INSTANCE: u32 = 580;

/// The kinds of the devices, with what they look like: any mouse, and the keyboard of 101 keys.
const MOUSE_KIND: u32 = 2 | 1 << 8;
const KEYBOARD_KIND: u32 = 3 | 4 << 8;

/// Tells the game about the keyboard and the mouse, the only devices, if they are of the kind that it asks for.
extern "stdcall" fn enum_devices(_input: u32, kind: u32, callback: u32, context: u32, _flags: u32) -> u32 {
    const ALL: u32 = 0;
    const GO_ON: u32 = 1;
    let devices = [(MOUSE_ID, MOUSE_KIND, "Mouse"), (KEYBOARD_ID, KEYBOARD_KIND, "Keyboard")];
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

/// `EnumDevices` of version 8, which asks for a class of devices or for a kind, with other numbers. The one of the
/// class that is neither a keyboard, a mouse nor a joystick is empty.
extern "stdcall" fn enum_devices_of_8(input: u32, wanted: u32, callback: u32, context: u32, _flags: u32) -> u32 {
    /// `DIDEVICEINSTANCEW`: as the one of texts of a byte, with longer characters in its two names.
    const WIDE_INSTANCE: u32 = 1100;
    const NAME_SIZE: u32 = 260;
    const GO_ON: u32 = 1;
    const ALL: u32 = 0;
    const POINTERS: u32 = 2;
    const KEYBOARDS: u32 = 3;
    const MOUSE: u32 = 0x112;
    const KEYBOARD: u32 = 0x413;
    let is_wide = objects().wide.contains(&input);
    let (size, character_size) = if is_wide { (WIDE_INSTANCE, 2) } else { (DEVICE_INSTANCE, 1) };
    let devices = [(MOUSE_ID, POINTERS, MOUSE, "Mouse"), (KEYBOARD_ID, KEYBOARDS, KEYBOARD, "Keyboard")];
    let is_wanted = |class: u32, kind: u32| [ALL, class, kind & 0xFF].contains(&(wanted & 0xFF));
    let Ok(place) = state::get().heaps().take(size) else { return Failure::OUT_OF_MEMORY.0 };
    let place = Address(place);
    let describe = |id: [u8; 16], kind: u32, name: &str| -> Result<(), Failure> {
        place.clear(size)?;
        place.write_u32(size)?;
        place.after(4)?.write(&id)?;
        place.after(20)?.write(&id)?;
        place.after(36)?.write_u32(kind)?;
        let name = if is_wide { widen(name.as_bytes()) } else { name.as_bytes().to_vec() };
        for at in [40, 40 + NAME_SIZE * character_size] {
            place.after(at)?.write(&name)?;
        }
        Ok(())
    };
    let mut result = Ok(());
    for (id, _, kind, name) in devices.into_iter().filter(|device| is_wanted(device.1, device.2)) {
        result = describe(id, kind, name);
        if result.is_err() || call_game(callback, [place.0, context]) != GO_ON {
            break;
        }
    }
    state::get().heaps().give_back(place.0);
    code(result)
}

/// The keyboard and the mouse tell their changes by themselves (`DI_NOEFFECT`).
extern "stdcall" fn poll(_device: u32) -> u32 {
    1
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
                Kind::Mouse => size == MOUSE_STATE || size == LONG_MOUSE_STATE,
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

/// `GetProperty`, with the same names and header. The part of the device is told by its place in what the game reads.
extern "stdcall" fn get_property(device: u32, property: u32, to: Address) -> u32 {
    const BUFFER_SIZE: u32 = 1;
    const AXIS_MODE: u32 = 2;
    const GRANULARITY: u32 = 3;
    const RELATIVE: u32 = 1;
    const BY_PLACE: u32 = 1;
    const WHEEL: u32 = 8;
    /// How much each step of the wheel counts.
    const STEP: u32 = 120;
    code(to.read_numbers::<4>().map_err(Failure::from).and_then(|[.., part, how]| {
        let value = with_device(device, |device| match (property, device.kind) {
            (BUFFER_SIZE, _) => Ok(device.buffer_size),
            (AXIS_MODE, Kind::Mouse) => Ok(RELATIVE),
            (GRANULARITY, Kind::Mouse) => Ok(if (part, how) == (WHEEL, BY_PLACE) { STEP } else { 1 }),
            _ => Err(unsupported(&format!("input property {property}, asked"))),
        })?;
        Ok(to.after(16)?.write_u32(value)?)
    }))
}

/// `DIDEVCAPS`, of DirectX 3 or 5: that it is there, its kind, and how many axes, buttons and hats it has. The rest is
/// for the ones that push back.
extern "stdcall" fn get_capabilities(device: u32, to: Address) -> u32 {
    const SIZE: u32 = 44;
    const OLD_SIZE: u32 = 24;
    const IS_THERE: u32 = 1;
    code(with_device(device, |device| Ok(device.kind)).and_then(|kind| {
        let size = to.read_u32()?;
        if size != SIZE && size != OLD_SIZE {
            return Err(Failure::INVALID_PARAMETERS);
        }
        let [kind, axes, buttons] = match kind {
            Kind::Keyboard => [KEYBOARD_KIND, 0, 101],
            Kind::Mouse => [MOUSE_KIND, 2, 3],
        };
        to.clear(size)?;
        Ok(to.write_numbers(&[size, IS_THERE, kind, axes, buttons, 0])?)
    }))
}

/// The game may have the keyboard alone, or with other programs: here there are no others.
extern "stdcall" fn set_cooperative_level(device: u32, _window: u32, _flags: u32) -> u32 {
    code(with_device(device, |_| Ok(())))
}

/// The event to set when the device changes, or none.
extern "stdcall" fn set_event_notification(device: u32, event: u32) -> u32 {
    let find = || {
        if event == 0 {
            return Ok(None);
        }
        let object = state::get().objects().get(event);
        match object {
            Some(Object::Event(event)) => Ok(Some(event)),
            _ => Err(Failure::INVALID_HANDLE),
        }
    };
    code(find().and_then(|event| {
        let kind = with_device(device, |device| Ok(device.kind))?;
        let mut windows = state::get().windows();
        match kind {
            Kind::Keyboard => windows.key_event = event,
            Kind::Mouse => windows.mouse_event = event,
        }
        Ok(())
    }))
}

/// Nothing changes for a device that the game already has: some ask again all the time.
extern "stdcall" fn acquire(device: u32) -> u32 {
    const ALREADY_ACQUIRED: Failure = Failure(1);
    code(with_device(device, |device| {
        device.size.ok_or(Failure::INVALID_PARAMETERS)?;
        if device.is_acquired {
            return Err(ALREADY_ACQUIRED);
        }
        device.is_acquired = true;
        // The changes only count from now.
        device.seen = changes_of(&mut state::get().windows(), device.kind).skip();
        // The mouse only counts from now.
        if device.kind == Kind::Mouse {
            state::get().windows().acquire_mouse(clock::milliseconds());
        }
        Ok(())
    }))
}

extern "stdcall" fn unacquire(device: u32) -> u32 {
    code(with_device(device, |device| {
        if std::mem::take(&mut device.is_acquired) && device.kind == Kind::Mouse {
            state::get().windows().leave_mouse(clock::milliseconds());
        }
        Ok(())
    }))
}

/// A byte for each key, by its scan code, with 0x80 added for the keys that came later.
const KEYS: u32 = 256;
/// `DIMOUSESTATE`: how far it went on each axis and the wheel, and four buttons.
const MOUSE_STATE: u32 = 16;
/// `DIMOUSESTATE2`, with eight buttons.
const LONG_MOUSE_STATE: u32 = 20;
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
            let mut state = match kind {
                Kind::Keyboard => keyboard_state(),
                Kind::Mouse => mouse_state(),
            };
            state.resize(size as usize, 0);
            Ok(to.write(&state)?)
        }),
    )
}

fn changes_of(windows: &mut Windows, kind: Kind) -> &mut Changes {
    match kind {
        Kind::Keyboard => &mut windows.key_changes,
        Kind::Mouse => &mut windows.mouse_changes,
    }
}

/// `GetDeviceData(device, object_size, to, count, flags)`: the changes of the device since the last time, each one as a
/// `DIDEVICEOBJECTDATA`. Without a place for them, as many are thrown away; `count` says how many there were.
extern "stdcall" fn get_device_data(device: u32, object_size: u32, to: Address, count: Address, flags: u32) -> u32 {
    const OBJECT_SIZE: u32 = 16;
    /// Of version 8, with a number that the program gave to the key or button.
    const LONG_OBJECT_SIZE: u32 = 20;
    const PEEK: u32 = 1;
    const BUFFER_OVERFLOW: u32 = 1;
    const NOT_BUFFERED: Failure = Failure(0x8004_0207);
    let result = count.read_u32().map_err(Failure::from).and_then(|wanted| {
        let (seen, room, kind) = with_device(device, |device| {
            if !device.is_acquired {
                return Err(Failure::NOT_ACQUIRED);
            }
            if device.buffer_size == 0 {
                return Err(NOT_BUFFERED);
            }
            if ![OBJECT_SIZE, LONG_OBJECT_SIZE].contains(&object_size) {
                return Err(Failure::INVALID_PARAMETERS);
            }
            Ok((device.seen, device.buffer_size, device.kind))
        })?;
        if kind == Kind::Mouse {
            state::get().windows().before_mouse_changes(clock::milliseconds());
        }
        let as_size = |number: u32| usize::try_from(number).unwrap_or(usize::MAX);
        let read = changes_of(&mut state::get().windows(), kind).read(seen, as_size(room), as_size(wanted));
        if to != Address(0) {
            for (index, change) in (0..).zip(&read.changes) {
                to.after(index * object_size)?.write_numbers(&[
                    change.place.into(),
                    change.data,
                    change.time,
                    change.sequence,
                ])?;
            }
        }
        count.write_u32(u32::try_from(read.changes.len()).unwrap_or(u32::MAX))?;
        if flags & PEEK == 0 {
            changes_of(&mut state::get().windows(), kind).take_until(read.seen);
            if kind == Kind::Mouse {
                state::get().windows().after_mouse_changes(clock::milliseconds());
            }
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
    let [x, y] = windows.take_motion(clock::milliseconds());
    let mut state = [x, y, 0].iter().flat_map(|axis| axis.to_le_bytes()).collect::<Vec<u8>>();
    let is_down = |button| windows.buttons_down().contains(&button);
    state.extend([Button::Left, Button::Right, Button::Middle].map(|button| if is_down(button) { DOWN } else { 0 }));
    state.push(0);
    state
}
