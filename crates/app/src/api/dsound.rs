//! DirectSound: the sounds of the game, which can play together.
//!
//! The order of the functions, the structures and the constants are the ones of `dsound.h`.

use wintux_core::sound::{RATES, SILENCE, Voice, WAVE_FORMAT_SIZE, WaveFormat, is_valid_rate};

use crate::api::com::{Failure, code, count, free, new_object, query_interface, unsupported};
use crate::api::sound_3d;
use crate::api::wide::widen;
use crate::api::{Export, Interface, export};
use crate::call::call_game;
use crate::guest::Address;
use crate::sound::{self, Buffer, Notice, Primary, Sound};
use crate::state::{self, Object};

const fn of_direct_sound(code: u32) -> Failure {
    Failure(0x8878_0000 | code)
}
const INVALID_CALL: Failure = of_direct_sound(50);
const BAD_FORMAT: Failure = of_direct_sound(100);

pub fn exports() -> Vec<Export> {
    vec![
        export("DirectSoundCreate", 12, direct_sound_create as extern "stdcall" fn(_, _, _) -> _),
        export("DirectSoundCreate8", 12, direct_sound_create as extern "stdcall" fn(_, _, _) -> _),
        export("DirectSoundEnumerateW", 8, enumerate_wide as extern "stdcall" fn(_, _) -> _),
        export("DirectSoundEnumerateA", 8, enumerate as extern "stdcall" fn(_, _) -> _),
    ]
}

/// Tells the game about the only card, which is the one that Windows lists first: without a number (`GUID`), and
/// named so, with no module.
extern "stdcall" fn enumerate(callback: u32, context: u32) -> u32 {
    enumerate_as(CARD, 1, callback, context)
}

extern "stdcall" fn enumerate_wide(callback: u32, context: u32) -> u32 {
    enumerate_as(&widen(CARD), 2, callback, context)
}

const CARD: &[u8] = b"Primary Sound Driver\0";

fn enumerate_as(name: &[u8], character_size: u32, callback: u32, context: u32) -> u32 {
    let size = u32::try_from(name.len()).unwrap_or(u32::MAX);
    let Ok(place) = state::get().heaps().take(size) else { return Failure::OUT_OF_MEMORY.0 };
    let result = Address(place).write(name).map_err(Failure::from).map(|()| {
        // The module is the empty end of the name.
        call_game(callback, [0, place, place + size - character_size, context]);
    });
    state::get().heaps().give_back(place);
    code(result)
}

const DEVICE: Interface = Interface {
    name: "IDirectSound",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "CreateSoundBuffer",
        "GetCaps",
        "DuplicateSoundBuffer",
        "SetCooperativeLevel",
        "Compact",
        "GetSpeakerConfig",
        "SetSpeakerConfig",
        "Initialize",
        // Of `IDirectSound8`.
        "VerifyCertification",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, device_add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, device_release as extern "stdcall" fn(_) -> _),
            export("Initialize", 8, initialize as extern "stdcall" fn(_, _) -> _),
            export("CreateSoundBuffer", 16, create_sound_buffer as extern "stdcall" fn(_, _, _, _) -> _),
            export("Compact", 4, compact as extern "stdcall" fn(_) -> _),
            export("GetCaps", 8, get_caps as extern "stdcall" fn(_, _) -> _),
            export("DuplicateSoundBuffer", 12, duplicate_sound_buffer as extern "stdcall" fn(_, _, _) -> _),
            export("SetCooperativeLevel", 12, set_cooperative_level as extern "stdcall" fn(_, _, _) -> _),
        ]
    },
};

const BUFFER: Interface = Interface {
    name: "IDirectSoundBuffer",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetCaps",
        "GetCurrentPosition",
        "GetFormat",
        "GetVolume",
        "GetPan",
        "GetFrequency",
        "GetStatus",
        "Initialize",
        "Lock",
        "Play",
        "SetCurrentPosition",
        "SetFormat",
        "SetVolume",
        "SetPan",
        "SetFrequency",
        "Stop",
        "Unlock",
        "Restore",
        // Of `IDirectSoundBuffer8`.
        "SetFX",
        "AcquireResources",
        "GetObjectInPath",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_buffer_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, buffer_add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, buffer_release as extern "stdcall" fn(_) -> _),
            export("GetCaps", 8, get_buffer_caps as extern "stdcall" fn(_, _) -> _),
            export("GetVolume", 8, get_volume as extern "stdcall" fn(_, _) -> _),
            export("GetPan", 8, get_pan as extern "stdcall" fn(_, _) -> _),
            export("Restore", 4, restore as extern "stdcall" fn(_) -> _),
            export("GetCurrentPosition", 12, get_current_position as extern "stdcall" fn(_, _, _) -> _),
            export("GetFrequency", 8, get_frequency as extern "stdcall" fn(_, _) -> _),
            export("GetFormat", 16, get_format as extern "stdcall" fn(_, _, _, _) -> _),
            export("GetStatus", 8, get_status as extern "stdcall" fn(_, _) -> _),
            export("Lock", 32, lock as extern "stdcall" fn(_, _, _, _, _, _, _, _) -> _),
            export("Play", 16, play as extern "stdcall" fn(_, _, _, _) -> _),
            export("SetCurrentPosition", 8, set_current_position as extern "stdcall" fn(_, _) -> _),
            export("SetFormat", 8, set_format as extern "stdcall" fn(_, _) -> _),
            export("SetVolume", 8, set_volume as extern "stdcall" fn(_, _) -> _),
            export("SetPan", 8, set_pan as extern "stdcall" fn(_, _) -> _),
            export("SetFrequency", 8, set_frequency as extern "stdcall" fn(_, _) -> _),
            export("Stop", 4, stop as extern "stdcall" fn(_) -> _),
            export("Unlock", 20, unlock as extern "stdcall" fn(_, _, _, _, _) -> _),
        ]
    },
};

const NOTIFIER: Interface = Interface {
    name: "IDirectSoundNotify",
    order: &["QueryInterface", "AddRef", "Release", "SetNotificationPositions"],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, notifier_add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, notifier_release as extern "stdcall" fn(_) -> _),
            export("SetNotificationPositions", 12, set_notices as extern "stdcall" fn(_, _, _) -> _),
        ]
    },
};

/// The card to use makes no difference: there is one output.
extern "stdcall" fn direct_sound_create(_card: Address, to: Address, _outer: u32) -> u32 {
    code(new_device(to))
}

/// `CLSID_DirectSound`, as it is in memory, for the games that create it by COM.
pub const CLASS: [u8; 16] = *b"\x46\xd9\xd4\x47\xe8\x62\xcf\x11\x93\xbc\x44\x45\x53\x54\x00\x00";

pub fn new_device(to: Address) -> Result<(), Failure> {
    let object = new_object(&DEVICE)?;
    state::get().sound().devices.insert(object, 1);
    sound::start();
    Ok(to.write_u32(object)?)
}

/// What COM creates has to choose its card before it is used. There is only one.
extern "stdcall" fn initialize(_device: u32, _card: Address) -> u32 {
    0
}

extern "stdcall" fn device_add_ref(device: u32) -> u32 {
    count(state::get().sound().devices.get_mut(&device), true)
}

extern "stdcall" fn device_release(device: u32) -> u32 {
    let mut sound = state::get().sound();
    let left = count(sound.devices.get_mut(&device), false);
    if left == 0 && sound.devices.remove(&device).is_some() {
        free(device);
    }
    left
}

/// `DSCAPS`: buffers of 8 and 16 bits, mono and stereo, at any rate, all of them mixed by us. No hardware: the rest is
/// zero.
extern "stdcall" fn get_caps(_device: u32, to: Address) -> u32 {
    const SIZE: u32 = 96;
    const ALL_FORMATS: u32 = 0x0F;
    const CONTINUOUS_RATE: u32 = 0x10;
    const ALL_SECONDARY_FORMATS: u32 = 0x0F00;
    let describe = || {
        if to == Address(0) || to.read_u32()? != SIZE {
            return Err(Failure::INVALID_PARAMETERS);
        }
        let mut caps = [0; SIZE as usize / 4];
        caps[..4].copy_from_slice(&[
            SIZE,
            ALL_FORMATS | CONTINUOUS_RATE | ALL_SECONDARY_FORMATS,
            *RATES.start(),
            *RATES.end(),
        ]);
        Ok(to.write_numbers(&caps)?)
    };
    code(describe())
}

/// Says how much the game may change the output, which here is only ours. A game cannot write what goes to the speakers
/// by itself, as with some sound cards in Windows: it uses a buffer then.
extern "stdcall" fn set_cooperative_level(_device: u32, _window: u32, level: u32) -> u32 {
    /// `DSSCL_WRITEPRIMARY`.
    const WRITES_PRIMARY: u32 = 4;
    if level == WRITES_PRIMARY {
        return unsupported("DirectSound, to write in the primary buffer").0;
    }
    0
}

fn read_format(from: Address) -> Result<WaveFormat, Failure> {
    let mut bytes = [0; WAVE_FORMAT_SIZE - 2];
    from.read(&mut bytes)?;
    WaveFormat::from_bytes(&bytes).ok_or_else(|| {
        unsupported(&format!("sound with the format {bytes:02x?}"));
        BAD_FORMAT
    })
}

extern "stdcall" fn create_sound_buffer(_device: u32, description: Address, to: Address, _outer: u32) -> u32 {
    const PRIMARY: u32 = 0x01;
    // The limits of `dsound.h`.
    const SIZES: std::ops::RangeInclusive<u32> = 4..=0x0FFF_FFFF;
    code(description.read_numbers().map_err(Failure::from).and_then(|[_, flags, size, _, format]| {
        let object = if flags & PRIMARY != 0 {
            primary()?
        } else {
            let format = read_format(Address(format))?;
            if !SIZES.contains(&size) {
                return Err(Failure::INVALID_PARAMETERS);
            }
            let object = new_object(&BUFFER)?;
            let memory = state::get().heaps().take(size)?;
            Address(memory).write(&vec![format.silence(); size as usize])?;
            let buffer = Buffer { users: 1, flags, memory, size, voice: Voice::new(format, size), notices: Vec::new() };
            state::get().sound().buffers.insert(object, buffer);
            object
        };
        Ok(to.write_u32(object)?)
    }))
}

/// Every program that asks for the primary buffer receives the same one.
fn primary() -> Result<u32, Failure> {
    if let Some(primary) = &mut state::get().sound().primary {
        primary.users += 1;
        return Ok(primary.object);
    }
    let object = new_object(&BUFFER)?;
    state::get().sound().primary = Some(Primary { object, users: 1, format: WaveFormat::DEFAULT, volume: 0 });
    Ok(object)
}

extern "stdcall" fn duplicate_sound_buffer(_device: u32, original: u32, to: Address) -> u32 {
    code(new_object(&BUFFER).and_then(|object| {
        let mut sound = state::get().sound();
        let original = sound.buffers.get(&original).ok_or(INVALID_CALL)?;
        let mut voice = original.voice.clone();
        voice.is_playing = false;
        voice.go_to(0);
        let copy = Buffer {
            users: 1,
            flags: original.flags,
            memory: original.memory,
            size: original.size,
            voice,
            notices: Vec::new(),
        };
        sound.buffers.insert(object, copy);
        Ok(to.write_u32(object)?)
    }))
}

impl Sound {
    /// Who uses this object, be it the primary buffer or not.
    fn users(&mut self, object: u32) -> Option<&mut u32> {
        match &mut self.primary {
            Some(primary) if primary.object == object => Some(&mut primary.users),
            _ => self.buffers.get_mut(&object).map(|buffer| &mut buffer.users),
        }
    }

    fn is_primary(&self, object: u32) -> bool {
        self.primary.as_ref().is_some_and(|primary| primary.object == object)
    }
}

extern "stdcall" fn buffer_add_ref(buffer: u32) -> u32 {
    count(state::get().sound().users(buffer), true)
}

/// The buffer is the same one in DirectSound 8, with more functions at the end.
extern "stdcall" fn query_buffer_interface(buffer: u32, id: Address, to: Address) -> u32 {
    /// `IID_IDirectSoundBuffer8`, as it is in memory.
    const BUFFER_8: [u8; 16] = *b"\x49\xa4\x25\x68\x24\x75\x82\x4d\x92\x0f\x50\xe3\x6a\xb3\xab\x1e";
    /// `IID_IDirectSoundNotify`.
    const NOTIFIER_ID: [u8; 16] = *b"\x83\x07\x21\xb0\xcd\x89\xd0\x11\xaf\x08\x00\xa0\xc9\x25\xcd\x16";
    let mut bytes = [0; 16];
    let is_read = id.read(&mut bytes).is_ok();
    if is_read && bytes == NOTIFIER_ID {
        return code(new_notifier(buffer, to));
    }
    if is_read && [sound_3d::LISTENER_ID, sound_3d::PLACE_ID].contains(&bytes) {
        return code(sound_3d::new(bytes, to));
    }
    if is_read && bytes == BUFFER_8 && to.write_u32(buffer).is_ok() {
        buffer_add_ref(buffer);
        return 0;
    }
    query_interface(buffer, id, to)
}

/// It is apart from its buffer only for us: for the game, the buffer lives while it does.
fn new_notifier(buffer: u32, to: Address) -> Result<(), Failure> {
    to.write_u32(0)?;
    if !state::get().sound().buffers.contains_key(&buffer) {
        return Err(Failure::NO_INTERFACE);
    }
    let object = new_object(&NOTIFIER)?;
    state::get().sound().notifiers.insert(object, (1, buffer));
    buffer_add_ref(buffer);
    Ok(to.write_u32(object)?)
}

extern "stdcall" fn notifier_add_ref(notifier: u32) -> u32 {
    count(state::get().sound().notifiers.get_mut(&notifier).map(|(users, _)| users), true)
}

extern "stdcall" fn notifier_release(notifier: u32) -> u32 {
    let mut sound = state::get().sound();
    let left = count(sound.notifiers.get_mut(&notifier).map(|(users, _)| users), false);
    let removed = if left == 0 { sound.notifiers.remove(&notifier) } else { None };
    drop(sound);
    if let Some((_, buffer)) = removed {
        free(notifier);
        buffer_release(buffer);
    }
    left
}

/// Each `DSBPOSITIONNOTIFY` has a place and an event. They take the place of the ones of before.
extern "stdcall" fn set_notices(notifier: u32, count: u32, from: Address) -> u32 {
    /// `DSBPN_OFFSETSTOP`.
    const STOP: u32 = u32::MAX;
    /// `DSBNOTIFICATIONS_MAX`.
    const MOST: u32 = 100_000;
    const SIZE: u32 = 8;
    if count > MOST {
        return Failure::INVALID_PARAMETERS.0;
    }
    let read = |index| {
        let [place, event] = from.after(index * SIZE)?.read_numbers()?;
        let object = state::get().objects().get(event);
        let Some(Object::Event(event)) = object else { return Err(Failure::INVALID_PARAMETERS) };
        Ok(Notice { place: (place != STOP).then_some(place), event })
    };
    code((0..count).map(read).collect::<Result<Vec<_>, _>>().and_then(|notices| {
        let mut sound = state::get().sound();
        let (_, buffer) = *sound.notifiers.get(&notifier).ok_or(Failure::INVALID_PARAMETERS)?;
        let buffer = sound.buffers.get_mut(&buffer).ok_or(Failure::INVALID_PARAMETERS)?;
        if notices.iter().any(|notice| notice.place.is_some_and(|place| place >= buffer.size)) {
            return Err(Failure::INVALID_PARAMETERS);
        }
        buffer.notices = notices;
        Ok(())
    }))
}

extern "stdcall" fn buffer_release(buffer: u32) -> u32 {
    let mut sound = state::get().sound();
    let left = count(sound.users(buffer), false);
    if left > 0 {
        return left;
    }
    if sound.is_primary(buffer) {
        sound.primary = None;
        free(buffer);
    } else if let Some(removed) = sound.buffers.remove(&buffer) {
        free(buffer);
        if sound.buffers.values().all(|other| other.memory != removed.memory) {
            free(removed.memory);
        }
    }
    0
}

/// Uses a buffer that is not the primary one, which has no sound of its own.
fn with_buffer(buffer: u32, method: &str, action: impl FnOnce(&mut Buffer) -> Result<(), Failure>) -> u32 {
    let mut sound = state::get().sound();
    let is_primary = sound.is_primary(buffer);
    code(match sound.buffers.get_mut(&buffer) {
        Some(buffer) => action(buffer),
        None if is_primary => Err(unsupported(&format!("IDirectSoundBuffer: {method}, on the primary buffer"))),
        None => Err(Failure::INVALID_PARAMETERS),
    })
}

/// `DSBCAPS`: what the game asked, the size, and that it takes no time to send it to a card, as it is in the memory of
/// the program.
extern "stdcall" fn get_buffer_caps(buffer: u32, to: Address) -> u32 {
    const SIZE: u32 = 20;
    /// `DSBCAPS_LOCSOFTWARE`.
    const IN_MEMORY: u32 = 0x08;
    with_buffer(buffer, "GetCaps", |buffer| {
        if to.read_u32()? < SIZE {
            return Err(Failure::INVALID_PARAMETERS);
        }
        Ok(to.after(4)?.write_numbers(&[buffer.flags | IN_MEMORY, buffer.size, 0, 0])?)
    })
}

/// The memory of a sound is never lost.
extern "stdcall" fn restore(_buffer: u32) -> u32 {
    0
}

/// How far ahead of the sound the game should write.
const AHEAD: u32 = 10;

fn write_unless_null(to: Address, value: u32) -> Result<(), Failure> {
    if to == Address(0) { Ok(()) } else { Ok(to.write_u32(value)?) }
}

extern "stdcall" fn get_current_position(buffer: u32, playing: Address, writing: Address) -> u32 {
    with_buffer(buffer, "GetCurrentPosition", |buffer| {
        let voice = &buffer.voice;
        write_unless_null(playing, voice.position())?;
        let ahead = if voice.is_playing { voice.position_after(AHEAD) } else { voice.position() };
        write_unless_null(writing, ahead)
    })
}

/// Copies as much of the format as fits.
extern "stdcall" fn get_format(buffer: u32, to: Address, size: u32, written: Address) -> u32 {
    let format = {
        let sound = state::get().sound();
        let primary = sound.primary.as_ref().filter(|primary| primary.object == buffer).map(|primary| primary.format);
        primary.or_else(|| sound.buffers.get(&buffer).map(|buffer| buffer.voice.format))
    };
    code(format.ok_or(Failure::INVALID_PARAMETERS).and_then(|format| {
        let bytes = format.to_bytes();
        let kept = if to == Address(0) { bytes.len() } else { bytes.len().min(size as usize) };
        if to != Address(0) {
            to.write(&bytes[..kept])?;
        }
        write_unless_null(written, u32::try_from(kept).unwrap_or(0))
    }))
}

extern "stdcall" fn get_status(buffer: u32, to: Address) -> u32 {
    const PLAYING: u32 = 0x01;
    const LOOPING: u32 = 0x04;
    with_buffer(buffer, "GetStatus", |buffer| {
        Ok(to.write_u32(match (buffer.voice.is_playing, buffer.voice.is_looping) {
            (false, _) => 0,
            (true, false) => PLAYING,
            (true, true) => PLAYING | LOOPING,
        })?)
    })
}

/// Gives the memory of a part of the sound. The part may go past the end, and then continues at the start.
extern "stdcall" fn lock(
    buffer: u32,
    offset: u32,
    size: u32,
    first: Address,
    first_size: Address,
    second: Address,
    second_size: Address,
    flags: u32,
) -> u32 {
    const FROM_WRITE_POSITION: u32 = 0x01;
    const ENTIRE: u32 = 0x02;
    with_buffer(buffer, "Lock", |buffer| {
        let offset = if flags & FROM_WRITE_POSITION == 0 { offset } else { buffer.voice.position_after(AHEAD) };
        let size = if flags & ENTIRE == 0 { size } else { buffer.size };
        if offset >= buffer.size || size == 0 || size > buffer.size {
            return Err(Failure::INVALID_PARAMETERS);
        }
        let until_end = size.min(buffer.size - offset);
        first.write_u32(buffer.memory + offset)?;
        first_size.write_u32(until_end)?;
        let left = size - until_end;
        write_unless_null(second, if left == 0 { 0 } else { buffer.memory })?;
        write_unless_null(second_size, left)
    })
}

/// The game wrote straight to the memory that is played.
extern "stdcall" fn unlock(buffer: u32, _first: u32, _first_size: u32, _second: u32, _second_size: u32) -> u32 {
    with_buffer(buffer, "Unlock", |_| Ok(()))
}

extern "stdcall" fn play(buffer: u32, _reserved: u32, _priority: u32, flags: u32) -> u32 {
    const LOOPING: u32 = 0x01;
    if state::get().sound().is_primary(buffer) {
        // It is always playing.
        return 0;
    }
    with_buffer(buffer, "Play", |buffer| {
        buffer.voice.is_playing = true;
        buffer.voice.is_looping = flags & LOOPING != 0;
        Ok(())
    })
}

extern "stdcall" fn stop(buffer: u32) -> u32 {
    if state::get().sound().is_primary(buffer) {
        return 0;
    }
    with_buffer(buffer, "Stop", |buffer| {
        if std::mem::take(&mut buffer.voice.is_playing) {
            buffer.tell_stop();
        }
        Ok(())
    })
}

/// The memory of the sounds is never in pieces.
extern "stdcall" fn compact(_device: u32) -> u32 {
    0
}

extern "stdcall" fn set_current_position(buffer: u32, position: u32) -> u32 {
    with_buffer(buffer, "SetCurrentPosition", |buffer| {
        if position >= buffer.size {
            return Err(Failure::INVALID_PARAMETERS);
        }
        buffer.voice.go_to(position);
        Ok(())
    })
}

/// Only the primary buffer can change its format.
extern "stdcall" fn set_format(buffer: u32, format: Address) -> u32 {
    code(read_format(format).and_then(|format| match &mut state::get().sound().primary {
        Some(primary) if primary.object == buffer => {
            primary.format = format;
            Ok(())
        }
        _ => Err(INVALID_CALL),
    }))
}

/// The volume of the primary buffer is the one of all the sounds together.
extern "stdcall" fn set_volume(buffer: u32, volume: i32) -> u32 {
    if !(SILENCE..=0).contains(&volume) {
        return Failure::INVALID_PARAMETERS.0;
    }
    if let Some(primary) = state::get().sound().primary.as_mut().filter(|primary| primary.object == buffer) {
        primary.volume = volume;
        return 0;
    }
    with_buffer(buffer, "SetVolume", |buffer| {
        buffer.voice.volume = volume;
        Ok(())
    })
}

extern "stdcall" fn get_volume(buffer: u32, to: Address) -> u32 {
    let sound = state::get().sound();
    let volume = sound.primary.as_ref().filter(|primary| primary.object == buffer).map(|primary| primary.volume);
    let volume = volume.or_else(|| sound.buffers.get(&buffer).map(|buffer| buffer.voice.volume));
    drop(sound);
    code(volume.ok_or(Failure::INVALID_PARAMETERS).and_then(|volume| Ok(to.write_u32(volume.cast_unsigned())?)))
}

extern "stdcall" fn get_pan(buffer: u32, to: Address) -> u32 {
    with_buffer(buffer, "GetPan", |buffer| Ok(to.write_u32(buffer.voice.pan.cast_unsigned())?))
}

extern "stdcall" fn set_pan(buffer: u32, pan: i32) -> u32 {
    with_buffer(buffer, "SetPan", |buffer| {
        if !(SILENCE..=-SILENCE).contains(&pan) {
            return Err(Failure::INVALID_PARAMETERS);
        }
        buffer.voice.pan = pan;
        Ok(())
    })
}

extern "stdcall" fn get_frequency(buffer: u32, to: Address) -> u32 {
    with_buffer(buffer, "GetFrequency", |buffer| Ok(to.write_u32(buffer.voice.frequency)?))
}

/// Zero goes back to the frequency of the format.
extern "stdcall" fn set_frequency(buffer: u32, frequency: u32) -> u32 {
    with_buffer(buffer, "SetFrequency", |buffer| {
        if frequency != 0 && !is_valid_rate(frequency) {
            return Err(Failure::INVALID_PARAMETERS);
        }
        buffer.voice.frequency = if frequency == 0 { buffer.voice.format.rate } else { frequency };
        Ok(())
    })
}
