//! `quartz.dll`: DirectShow, by which games play films and compressed music. It plays MP3, and
//! the sound of films. For anything else, the game is told that the file cannot be played, so that it goes on without
//! it.

#![deny(unsafe_code)]

use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

use wintux_core::film::Film;
use wintux_core::mp3::Decoder;
use wintux_core::path::WindowsPath;
use wintux_core::sound::{SILENCE, Speed};

use crate::api::com::{Failure, code, count, free, new_object, refuse_interface, unsupported};
use crate::api::kernel32::files::locate_existing;
use crate::api::{Interface, export};
use crate::graph::{Graph, Music};
use crate::guest::Address;
use crate::music::Notice;
use crate::{sound, state, thread};

/// `CLSID_FilterGraph`, as it is in memory.
pub const GRAPH_CLASS: [u8; 16] = *b"\xb3\xeb\x36\xe4\x4f\x52\xce\x11\x9f\x53\x00\x20\xaf\x0b\xa7\x70";

/// `VFW_E_CANNOT_RENDER`: nothing knows how to play the file.
const CANNOT_RENDER: Failure = Failure(0x8004_0218);

/// Gives the game an interface of a graph.
fn give_new(id: Address, graph: impl FnOnce() -> u32, to: Address) -> Result<(), Failure> {
    let mut bytes = [0; 16];
    id.read(&mut bytes)?;
    let object = new_object(interface(bytes).ok_or_else(|| refuse_interface(&bytes))?)?;
    let graph = graph();
    state::get().graphs().objects.insert(object, (1, graph));
    Ok(to.write_u32(object)?)
}

/// The interface with this number (IID). They differ by their first part, and by the rest from other ones.
fn interface(id: [u8; 16]) -> Option<&'static Interface> {
    const REST: [u8; 12] = *b"\xd4\x0a\xce\x11\xb0\x3a\x00\x20\xaf\x0b\xa7\x70";
    const UNKNOWN: [u8; 16] = *b"\0\0\0\0\0\0\0\0\xc0\0\0\0\0\0\0\x46";
    const SEEKING_ID: [u8; 16] = *b"\x80\x38\xb7\x36\xc8\xc2\xcf\x11\x8b\x46\x00\x80\x5f\x6c\xef\x60";
    match u32::from_le_bytes([id[0], id[1], id[2], id[3]]) {
        _ if id == UNKNOWN => Some(&BUILDER),
        _ if id == SEEKING_ID => Some(&SEEKING),
        _ if id[4..] != REST => None,
        // `IFilterGraph` is the start of `IGraphBuilder`.
        0x56A8_689F | 0x56A8_68A9 => Some(&BUILDER),
        0x56A8_68B1 => Some(&CONTROL),
        0x56A8_68B2 => Some(&POSITION),
        0x56A8_68B3 => Some(&AUDIO),
        0x56A8_68B4 => Some(&WINDOW),
        0x56A8_68B5 => Some(&VIDEO),
        0x56A8_68B6 | 0x56A8_68C0 => Some(&EVENTS),
        _ => None,
    }
}

/// Something that plays files, with the interface that the game asks for.
pub fn new_graph(id: Address, to: Address) -> Result<(), Failure> {
    give_new(id, || state::get().graphs().add(), to)
}

/// Uses the graph of an object.
fn with_graph<T>(object: u32, action: impl FnOnce(&mut Graph) -> Result<T, Failure>) -> Result<T, Failure> {
    state::get().graphs().of(object).map_or(Err(Failure::INVALID_PARAMETERS), action)
}

extern "stdcall" fn query_interface(object: u32, id: Address, to: Address) -> u32 {
    let graph = state::get().graphs().objects.get(&object).map(|&(_, graph)| graph);
    let give = || {
        to.write_u32(0)?;
        let graph = graph.ok_or(Failure::INVALID_PARAMETERS)?;
        give_new(id, || graph, to)
    };
    code(give())
}

extern "stdcall" fn add_ref(object: u32) -> u32 {
    count(state::get().graphs().objects.get_mut(&object).map(|(users, _)| users), true)
}

extern "stdcall" fn release(object: u32) -> u32 {
    let mut graphs = state::get().graphs();
    let left = count(graphs.objects.get_mut(&object).map(|(users, _)| users), false);
    if left == 0 && graphs.objects.remove(&object).is_some() {
        graphs.clean();
        drop(graphs);
        free(object);
    }
    left
}

const BUILDER: Interface = Interface {
    name: "IGraphBuilder",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "AddFilter",
        "RemoveFilter",
        "EnumFilters",
        "FindFilterByName",
        "ConnectDirect",
        "Reconnect",
        "Disconnect",
        "SetDefaultSyncSource",
        "Connect",
        "Render",
        "RenderFile",
        "AddSourceFilter",
        "SetLogFile",
        "Abort",
        "ShouldOperationContinue",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("RenderFile", 12, render_file as extern "stdcall" fn(_, _, _) -> _),
            export("Abort", 4, abort as extern "stdcall" fn(_) -> _),
        ]
    },
};

/// The name of the file has characters of 16 bits.
extern "stdcall" fn render_file(graph: u32, name: Address, _plan: Address) -> u32 {
    let render = || {
        let name = name.read_wide_text()?;
        let path = WindowsPath::parse(&name, &state::get().current_folder()).map_err(|_| CANNOT_RENDER)?;
        let data = locate_existing(&path).ok().and_then(|item| item.read().ok());
        let film = data.as_ref().filter(|data| data.starts_with(b"RIFF")).cloned().and_then(Film::new);
        if film.as_ref().is_some_and(|film| !film.has_picture()) {
            unsupported(&format!("DirectShow, the picture of {name}"));
        }
        let music = film
            .map(|film| Music::Film(Box::new(film)))
            .or_else(|| data.and_then(Decoder::new).map(|music| Music::Mp3(Box::new(music))));
        let Some(music) = music else {
            unsupported(&format!("DirectShow, to play {name}"));
            return Err(CANNOT_RENDER);
        };
        with_graph(graph, |graph| {
            graph.music = Some(music);
            Ok(())
        })?;
        sound::start();
        Ok(())
    };
    code(render())
}

/// Files are prepared at once, so there is nothing to give up.
extern "stdcall" fn abort(_graph: u32) -> u32 {
    0
}

const CONTROL: Interface = Interface {
    name: "IMediaControl",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetTypeInfoCount",
        "GetTypeInfo",
        "GetIDsOfNames",
        "Invoke",
        "Run",
        "Pause",
        "Stop",
        "GetState",
        "RenderFile",
        "AddSourceFilter",
        "get_FilterCollection",
        "get_RegFilterCollection",
        "StopWhenReady",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("Run", 4, run as extern "stdcall" fn(_) -> _),
            export("Pause", 4, pause as extern "stdcall" fn(_) -> _),
            export("Stop", 4, stop as extern "stdcall" fn(_) -> _),
        ]
    },
};

/// The end of the music, if the game was not told, is forgotten when it starts or stops.
extern "stdcall" fn run(object: u32) -> u32 {
    code(with_graph(object, |graph| {
        (graph.is_playing, graph.has_ended) = (graph.music.is_some(), false);
        Ok(())
    }))
}

extern "stdcall" fn pause(object: u32) -> u32 {
    code(with_graph(object, |graph| {
        graph.is_playing = false;
        Ok(())
    }))
}

/// Stays where it is.
extern "stdcall" fn stop(object: u32) -> u32 {
    code(with_graph(object, |graph| {
        (graph.is_playing, graph.has_ended) = (false, false);
        Ok(())
    }))
}

const SEEKING: Interface = Interface {
    name: "IMediaSeeking",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetCapabilities",
        "CheckCapabilities",
        "IsFormatSupported",
        "QueryPreferredFormat",
        "GetTimeFormat",
        "IsUsingTimeFormat",
        "SetTimeFormat",
        "GetDuration",
        "GetStopPosition",
        "GetCurrentPosition",
        "ConvertTimeFormat",
        "SetPositions",
        "GetPositions",
        "GetAvailable",
        "SetRate",
        "GetRate",
        "GetPreroll",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("SetTimeFormat", 8, set_time_format as extern "stdcall" fn(_, _) -> _),
            export("SetPositions", 20, set_positions as extern "stdcall" fn(_, _, _, _, _) -> _),
        ]
    },
};

/// Positions may be counted in many ways, and the start, which is the only one accepted, is zero in all of them.
extern "stdcall" fn set_time_format(_object: u32, _format: Address) -> u32 {
    0
}

/// Only to the start, which is where games go.
extern "stdcall" fn set_positions(object: u32, now: Address, now_kind: u32, _end: Address, end_kind: u32) -> u32 {
    /// How each position is given: not at all, or from the start of the file.
    const KINDS: u32 = 3;
    const FROM_START: u32 = 1;
    let set = || {
        let mut place = [0; 8];
        match (now_kind & KINDS, end_kind & KINDS) {
            (0, 0) => return Ok(()),
            (FROM_START, 0) => now.read(&mut place)?,
            _ => return Err(unsupported("DirectShow, to play between two places")),
        }
        if place != [0; 8] {
            return Err(unsupported("DirectShow, to play from the middle"));
        }
        rewind(object)
    };
    code(set())
}

const POSITION: Interface = Interface {
    name: "IMediaPosition",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetTypeInfoCount",
        "GetTypeInfo",
        "GetIDsOfNames",
        "Invoke",
        "get_Duration",
        "put_CurrentPosition",
        "get_CurrentPosition",
        "get_StopTime",
        "put_StopTime",
        "get_PrerollTime",
        "put_PrerollTime",
        "put_Rate",
        "get_Rate",
        "CanSeekForward",
        "CanSeekBackward",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("put_CurrentPosition", 12, put_position as extern "stdcall" fn(_, _) -> _),
            export("put_Rate", 12, put_rate as extern "stdcall" fn(_, _) -> _),
            export("get_Rate", 8, get_rate as extern "stdcall" fn(_, _) -> _),
        ]
    },
};

/// Goes back to the start, the only place known.
fn rewind(object: u32) -> Result<(), Failure> {
    with_graph(object, |graph| {
        graph.music.as_mut().ok_or(Failure::UNSUPPORTED)?.rewind();
        Ok(())
    })
}

/// In seconds.
extern "stdcall" fn put_position(object: u32, seconds: f64) -> u32 {
    let is_start = seconds.abs() < f64::EPSILON;
    code(if is_start { rewind(object) } else { Err(unsupported("DirectShow, to play from the middle")) })
}

/// How fast the music plays: 1 is as usual.
extern "stdcall" fn put_rate(object: u32, rate: f64) -> u32 {
    code(with_graph(object, |graph| {
        let speed = Speed::new(rate).ok_or(Failure::INVALID_PARAMETERS)?;
        graph.speed = ((rate - 1.0).abs() > f64::EPSILON).then_some(speed);
        Ok(())
    }))
}

extern "stdcall" fn get_rate(object: u32, to: Address) -> u32 {
    code(with_graph(object, |graph| Ok(to.write(&graph.speed.as_ref().map_or(1.0, Speed::rate).to_le_bytes())?)))
}

const AUDIO: Interface = Interface {
    name: "IBasicAudio",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetTypeInfoCount",
        "GetTypeInfo",
        "GetIDsOfNames",
        "Invoke",
        "put_Volume",
        "get_Volume",
        "put_Balance",
        "get_Balance",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("put_Volume", 8, put_volume as extern "stdcall" fn(_, _) -> _),
            export("get_Volume", 8, get_volume as extern "stdcall" fn(_, _) -> _),
            export("put_Balance", 8, put_balance as extern "stdcall" fn(_, _) -> _),
            export("get_Balance", 8, get_balance as extern "stdcall" fn(_, _) -> _),
        ]
    },
};

/// Changes or reads something of the sound. Without a file, there is none.
fn with_sound(object: u32, action: impl FnOnce(&mut Graph) -> Result<(), Failure>) -> u32 {
    code(with_graph(object, |graph| if graph.music.is_some() { action(graph) } else { Err(Failure::UNSUPPORTED) }))
}

/// Puts a value in its place, if it is one of the possible ones.
fn change(place: &mut i32, value: i32, possible: RangeInclusive<i32>) -> Result<(), Failure> {
    if !possible.contains(&value) {
        return Err(Failure::INVALID_PARAMETERS);
    }
    *place = value;
    Ok(())
}

extern "stdcall" fn put_volume(object: u32, volume: i32) -> u32 {
    with_sound(object, |graph| change(&mut graph.volume, volume, SILENCE..=0))
}

extern "stdcall" fn get_volume(object: u32, to: Address) -> u32 {
    with_sound(object, |graph| Ok(to.write_u32(graph.volume.cast_unsigned())?))
}

extern "stdcall" fn put_balance(object: u32, balance: i32) -> u32 {
    with_sound(object, |graph| change(&mut graph.balance, balance, SILENCE..=-SILENCE))
}

extern "stdcall" fn get_balance(object: u32, to: Address) -> u32 {
    with_sound(object, |graph| Ok(to.write_u32(graph.balance.cast_unsigned())?))
}

const EVENTS: Interface = Interface {
    name: "IMediaEvent",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetTypeInfoCount",
        "GetTypeInfo",
        "GetIDsOfNames",
        "Invoke",
        "GetEventHandle",
        "GetEvent",
        "WaitForCompletion",
        "CancelDefaultHandling",
        "RestoreDefaultHandling",
        "FreeEventParams",
        "SetNotifyWindow",
        "SetNotifyFlags",
        "GetNotifyFlags",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("GetEvent", 20, get_event as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("FreeEventParams", 16, free_event as extern "stdcall" fn(_, _, _, _) -> _),
            export("SetNotifyWindow", 16, set_notify_window as extern "stdcall" fn(_, _, _, _) -> _),
        ]
    },
};

/// The only event is the end of the music. Waits for it as long as the game says, in milliseconds.
extern "stdcall" fn get_event(object: u32, event: Address, first: Address, second: Address, wait: u32) -> u32 {
    /// `EC_COMPLETE`.
    const COMPLETE: u32 = 1;
    /// `E_ABORT`: no event came in the time given to wait.
    const NO_EVENT: Failure = Failure(0x8000_4004);
    const FOREVER: u32 = u32::MAX;
    const STEP: Duration = Duration::from_millis(5);
    let start = Instant::now();
    let limit = (wait != FOREVER).then(|| Duration::from_millis(wait.into()));
    let get = || {
        while !with_graph(object, |graph| Ok(std::mem::take(&mut graph.has_ended)))? {
            if limit.is_some_and(|limit| start.elapsed() >= limit) {
                return Err(NO_EVENT);
            }
            thread::waiting(|| std::thread::sleep(STEP));
        }
        event.write_u32(COMPLETE)?;
        first.write_u32(0)?;
        Ok(second.write_u32(0)?)
    };
    code(get())
}

/// The events have nothing to free.
extern "stdcall" fn free_event(_object: u32, _event: u32, _first: u32, _second: u32) -> u32 {
    0
}

/// The window hears of each event by a message, which carries a number of the game. Without a window, no more.
extern "stdcall" fn set_notify_window(object: u32, window: u32, number: u32, second: u32) -> u32 {
    code(with_graph(object, |graph| {
        graph.notice = (window != 0).then_some(Notice { window, number, first: 0, second });
        Ok(())
    }))
}

/// The window of a film, which is shown over the screen while it plays.
const WINDOW: Interface = Interface {
    name: "IVideoWindow",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetTypeInfoCount",
        "GetTypeInfo",
        "GetIDsOfNames",
        "Invoke",
        "put_Caption",
        "get_Caption",
        "put_WindowStyle",
        "get_WindowStyle",
        "put_WindowStyleEx",
        "get_WindowStyleEx",
        "put_AutoShow",
        "get_AutoShow",
        "put_WindowState",
        "get_WindowState",
        "put_BackgroundPalette",
        "get_BackgroundPalette",
        "put_Visible",
        "get_Visible",
        "put_Left",
        "get_Left",
        "put_Width",
        "get_Width",
        "put_Top",
        "get_Top",
        "put_Height",
        "get_Height",
        "put_Owner",
        "get_Owner",
        "put_MessageDrain",
        "get_MessageDrain",
        "get_BorderColor",
        "put_BorderColor",
        "get_FullScreenMode",
        "put_FullScreenMode",
        "SetWindowForeground",
        "NotifyOwnerMessage",
        "SetWindowPosition",
        "GetWindowPosition",
        "GetMinIdealImageSize",
        "GetMaxIdealImageSize",
        "GetRestorePosition",
        "HideCursor",
        "IsCursorHidden",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("put_WindowStyle", 8, put_style as extern "stdcall" fn(_, _) -> _),
            export("put_Owner", 8, put_owner as extern "stdcall" fn(_, _) -> _),
            export("get_Owner", 8, get_owner as extern "stdcall" fn(_, _) -> _),
            export("SetWindowPosition", 20, put_place as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("GetWindowPosition", 20, get_place as extern "stdcall" fn(_, _, _, _, _) -> _),
        ]
    },
};

/// Uses the graph of an object that has a film.
fn with_film<T>(object: u32, action: impl FnOnce(&mut Graph, [u32; 2]) -> Result<T, Failure>) -> Result<T, Failure> {
    with_graph(object, |graph| match &graph.music {
        Some(Music::Film(film)) => {
            let size = film.size;
            action(graph, size)
        }
        _ => Err(Failure::NO_INTERFACE),
    })
}

extern "stdcall" fn put_style(object: u32, _style: u32) -> u32 {
    code(with_film(object, |_, _| Ok(())))
}

extern "stdcall" fn put_owner(object: u32, owner: u32) -> u32 {
    code(with_film(object, |graph, _| {
        graph.owner = owner;
        Ok(())
    }))
}

extern "stdcall" fn get_owner(object: u32, to: Address) -> u32 {
    code(with_film(object, |graph, _| Ok(to.write_u32(graph.owner)?)))
}

extern "stdcall" fn put_place(object: u32, left: u32, top: u32, width: u32, height: u32) -> u32 {
    code(with_film(object, |graph, _| {
        graph.place = [left, top, width, height];
        Ok(())
    }))
}

extern "stdcall" fn get_place(object: u32, left: Address, top: Address, width: Address, height: Address) -> u32 {
    code(with_film(object, |graph, _| {
        for (to, value) in [left, top, width, height].into_iter().zip(graph.place) {
            to.write_u32(value)?;
        }
        Ok(())
    }))
}

const VIDEO: Interface = Interface {
    name: "IBasicVideo",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "GetTypeInfoCount",
        "GetTypeInfo",
        "GetIDsOfNames",
        "Invoke",
        "get_AvgTimePerFrame",
        "get_BitRate",
        "get_BitErrorRate",
        "get_VideoWidth",
        "get_VideoHeight",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("get_VideoWidth", 8, get_width as extern "stdcall" fn(_, _) -> _),
            export("get_VideoHeight", 8, get_height as extern "stdcall" fn(_, _) -> _),
        ]
    },
};

extern "stdcall" fn get_width(object: u32, to: Address) -> u32 {
    code(with_film(object, |_, [width, _]| Ok(to.write_u32(width)?)))
}

extern "stdcall" fn get_height(object: u32, to: Address) -> u32 {
    code(with_film(object, |_, [_, height]| Ok(to.write_u32(height)?)))
}
