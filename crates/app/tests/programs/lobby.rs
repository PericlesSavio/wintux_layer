//! Asks COM for the lobby of DirectPlay and how it was started, as Revenant does before anything else.

#![no_std]
#![no_main]

mod windows;
use core::mem::transmute;
use core::ptr::{null, null_mut};
use windows::*;

#[link(name = "ole32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CoInitialize(reserved: u32) -> u32;
    fn CoCreateInstance(
        class: *const [u8; 16],
        outer: u32,
        context: u32,
        interface: *const [u8; 16],
        to: *mut Object,
    ) -> u32;
}

type Object = *const *const [u32; 53];

macro_rules! call {
    ($object:expr, $position:expr $(, $argument:expr => $kind:ty)*) => {{
        let object: Object = $object;
        let function = transmute::<u32, extern "stdcall" fn(Object $(, $kind)*) -> u32>((**object)[$position]);
        function(object $(, $argument)*)
    }};
}

const LOBBY: [u8; 16] = *b"\x10\xf8\xe8\x2f\xa5\xb2\xd0\x11\xa7\x87\x00\x00\xf8\x03\xab\xfc";
/// `IID_IDirectPlayLobbyA` and `IID_IDirectPlayLobby2A`.
const LOBBY_A: [u8; 16] = *b"\x70\x6a\xc6\x26\x67\xb3\xcf\x11\xa0\x24\x00\xaa\x00\x61\x57\xac";
const LOBBY_2A: [u8; 16] = *b"\x80\xaf\xb4\x1b\x03\xa3\xd0\x11\x9c\x4f\x00\xa0\xc9\x05\x42\x5e";
/// Some other one.
const DRAW: [u8; 16] = *b"\x80\x5a\x6c\x6c\x7a\x3e\xcf\x11\x9c\xbb\x00\x80\x5f\x5e\x5b\xb0";
/// `CLSID_DirectPlay` and `IID_IDirectPlay4A`.
const PLAY: [u8; 16] = *b"\x20\x6d\xeb\xd1\x23\x89\xd0\x11\x9d\x97\x00\xa0\xc9\x0a\x43\xcb";
const PLAY_4A: [u8; 16] = *b"\x31\xc5\xb1\x0a\x5e\x3e\xd1\x11\xa7\xa6\x00\x00\xf8\x03\xab\xfc";
/// `CLSID_DirectSound` and `IID_IDirectSound`.
const SOUND: [u8; 16] = *b"\x46\xd9\xd4\x47\xe8\x62\xcf\x11\x93\xbc\x44\x45\x53\x54\x00\x00";
const SOUND_1: [u8; 16] = *b"\x83\xfa\x9a\x27\x81\x49\xce\x11\xa5\x21\x00\x20\xaf\x0b\xe5\x60";
const INITIALIZE_SOUND: usize = 10;
const ENUMERATE_CONNECTIONS: usize = 35;
const CLOSE: usize = 4;
const GET_PLAYER_ADDRESS: usize = 18;
const QUERY_INTERFACE: usize = 0;
const RELEASE: usize = 2;
const GET_CONNECTION_SETTINGS: usize = 8;
const NOT_LOBBIED: u32 = 0x8877_042E;
const UNINITIALIZED: u32 = 0x8877_0140;
const NO_INTERFACE: u32 = 0x8000_4002;
const NOT_REGISTERED: u32 = 0x8004_0154;

/// There is none to tell.
extern "stdcall" fn connection(
    _service: u32,
    _address: u32,
    _size: u32,
    _name: u32,
    _flags: u32,
    _context: u32,
) -> i32 {
    print(b"a connection");
    finish(1)
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during the call that receives it, and the lobby while it is used.
    unsafe {
        check("initialize", CoInitialize(0) == 0);
        let mut lobby: Object = null_mut();
        check("lobby", CoCreateInstance(&LOBBY, 0, 1, &LOBBY_A, &mut lobby) == 0 && !lobby.is_null());
        let mut size = 0u32;
        let asked = call!(lobby, GET_CONNECTION_SETTINGS, 0 => u32, null_mut() => *mut u8, &mut size => *mut u32);
        check("not by a lobby", asked == NOT_LOBBIED);
        let mut second: Object = null_mut();
        check(
            "version 2",
            call!(lobby, QUERY_INTERFACE, &LOBBY_2A => *const [u8; 16], &mut second => *mut Object) == 0,
        );
        check("same", second == lobby);
        let mut other: Object = lobby;
        let refused = call!(lobby, QUERY_INTERFACE, &DRAW => *const [u8; 16], &mut other => *mut Object);
        check("other", refused == NO_INTERFACE && other.is_null());
        check("released once", call!(lobby, RELEASE) == 1);
        check("released", call!(lobby, RELEASE) == 0);
        let mut play: Object = null_mut();
        check("play", CoCreateInstance(&PLAY, 0, 1, &PLAY_4A, &mut play) == 0 && !play.is_null());
        let listed = call!(play, ENUMERATE_CONNECTIONS, null() => *const u8, connection as *const () as u32 => u32,
            0 => u32, 0 => u32);
        check("no connections", listed == 0);
        let asked = call!(play, GET_PLAYER_ADDRESS, 0 => u32, null_mut() => *mut u8, &mut size => *mut u32);
        check("no player", asked == UNINITIALIZED);
        check("closed", call!(play, CLOSE) == 0);
        check("play released", call!(play, RELEASE) == 0);
        let mut sound: Object = null_mut();
        check("sound", CoCreateInstance(&SOUND, 0, 1, &SOUND_1, &mut sound) == 0 && !sound.is_null());
        check("its card", call!(sound, INITIALIZE_SOUND, null() => *const u8) == 0);
        check("sound released", call!(sound, RELEASE) == 0);
        let mut nothing: Object = null_mut();
        check("not registered", CoCreateInstance(&DRAW, 0, 1, &LOBBY_A, &mut nothing) == NOT_REGISTERED);
    }
    print(b"ok");
    finish(0)
}
