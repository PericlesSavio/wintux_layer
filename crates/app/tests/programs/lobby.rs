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

#[link(name = "ddraw", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DirectDrawCreateEx(driver: u32, to: *mut Object, interface: *const [u8; 16], outer: u32) -> u32;
}

#[link(name = "dinput", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DirectInputCreateEx(module: u32, version: u32, interface: *const [u8; 16], to: *mut Object, outer: u32) -> u32;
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
/// `CLSID_DirectDraw` and `IID_IDirectDraw7`.
const DRAW_CLASS: [u8; 16] = *b"\xe0\x0e\xb7\xd7\x40\x43\xcf\x11\xb0\x63\x00\x20\xaf\xc2\xcd\x35";
const DRAW_7: [u8; 16] = *b"\xc0\x5e\xe6\x15\x9c\x3b\xd2\x11\xb9\x2f\x00\x60\x97\x97\xea\x5b";
const SURFACE_7: [u8; 16] = *b"\x80\x5a\x67\x06\x9b\x3b\xd2\x11\xb9\x2f\x00\x60\x97\x97\xea\x5b";
const CREATE_SURFACE: usize = 6;
const INITIALIZE_DRAW: usize = 18;
const TEST_COOPERATIVE_LEVEL: usize = 26;
/// `IID_IDirectInput7A` and `GUID_SysMouse`.
const INPUT_7: [u8; 16] = *b"\x84\xb6\x4c\x9a\x6d\x23\xd3\x11\x8e\x9d\x00\xc0\x4f\x68\x44\xae";
const MOUSE: [u8; 16] = *b"\x60\x2b\x1d\x6f\xa0\xd5\xcf\x11\xbf\xc7\x44\x45\x53\x54\x00\x00";
const CREATE_DEVICE_EX: usize = 9;
const SEND_EX: usize = 49;
const INITIALIZE_SOUND: usize = 10;
const ENUMERATE_CONNECTIONS: usize = 35;
const CLOSE: usize = 4;
const CREATE_ADDRESS: usize = 14;
const INITIALIZE_CONNECTION: usize = 38;
/// `DPAID_ServiceProvider`, and the one of TCP/IP.
const SERVICE_PROVIDER: [u32; 4] = [0x07D9_16C0, 0x11CF_E0AF, 0xA000_4E9C, 0x5E42_05C9];
const TCP_IP: [u32; 4] = [0x36E9_5EE0, 0x11CF_8577, 0x8000_0C96, 0x824E_53C7];
const BUFFER_TOO_SMALL: u32 = 0x8877_001E;
const UNAVAILABLE: u32 = 0x8877_00FA;
const GET_PLAYER_ADDRESS: usize = 18;
const QUERY_INTERFACE: usize = 0;
const RELEASE: usize = 2;
const GET_CONNECTION_SETTINGS: usize = 8;
const NOT_LOBBIED: u32 = 0x8877_042E;
const UNINITIALIZED: u32 = 0x8877_0140;
const NO_INTERFACE: u32 = 0x8000_4002;
const NOT_REGISTERED: u32 = 0x8004_0154;

/// The only one is TCP/IP, with its address and its name.
extern "stdcall" fn connection(
    service: *const [u32; 4],
    address: *const [u32; 15],
    size: u32,
    name: *const [u32; 4],
    flags: u32,
    context: u32,
) -> i32 {
    // SAFETY: the three are valid during the call.
    unsafe {
        let (address, name) = (*address, *name);
        check("TCP/IP", *service == TCP_IP && flags == 0 && context == 77);
        check("its address", size == 60 && address[5] == 60 && address[11..] == TCP_IP);
        check("its name", name[0] == 16 && *(name[2] as *const [u8; 8]) == *b"Internet");
        CONNECTIONS += 1;
    }
    1
}

static mut CONNECTIONS: u32 = 0;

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
            77 => u32, 0 => u32);
        check("one connection", listed == 0 && CONNECTIONS == 1);
        let asked = call!(play, GET_PLAYER_ADDRESS, 0 => u32, null_mut() => *mut u8, &mut size => *mut u32);
        check("no player", asked == UNINITIALIZED);
        let sent = call!(play, SEND_EX, 0 => u32, 0 => u32, 0x600 => u32, 0 => u32, 0 => u32, 0 => u32, 1000 => u32,
            0 => u32, 0 => u32);
        check("nowhere to send", sent == UNINITIALIZED);
        let mut lobby: Object = null_mut();
        check("lobby again", CoCreateInstance(&LOBBY, 0, 1, &LOBBY_A, &mut lobby) == 0);
        // Alone, and over TCP/IP, which does not exist.
        for (provider, answer) in [([0; 4], 0), (TCP_IP, UNAVAILABLE)] {
            let mut part = [0; 6];
            part[..4].copy_from_slice(&SERVICE_PROVIDER);
            part[4..].copy_from_slice(&[16, (&raw const provider) as u32]);
            let (mut address, mut size) = ([0u32; 15], 0u32);
            let asked = call!(lobby, CREATE_ADDRESS, &part => *const [u32; 6], 1 => u32, null_mut() => *mut [u32; 15],
                &mut size => *mut u32);
            check("size of the address", asked == BUFFER_TOO_SMALL && size == 60);
            let made = call!(lobby, CREATE_ADDRESS, &part => *const [u32; 6], 1 => u32, &mut address => *mut [u32; 15],
                &mut size => *mut u32);
            check("address", made == 0 && address[5] == 60 && address[6] == SERVICE_PROVIDER[0] && address[10] == 16);
            let chosen = call!(play, INITIALIZE_CONNECTION, &address => *const [u32; 15], 0 => u32);
            check("only alone", chosen == answer);
        }
        check("lobby released", call!(lobby, RELEASE) == 0);
        check("closed", call!(play, CLOSE) == 0);
        check("play released", call!(play, RELEASE) == 0);
        let mut sound: Object = null_mut();
        check("sound", CoCreateInstance(&SOUND, 0, 1, &SOUND_1, &mut sound) == 0 && !sound.is_null());
        check("its card", call!(sound, INITIALIZE_SOUND, null() => *const u8) == 0);
        check("sound released", call!(sound, RELEASE) == 0);

        let mut draw: Object = null_mut();
        check("draw", CoCreateInstance(&DRAW_CLASS, 0, 1, &DRAW_7, &mut draw) == 0 && !draw.is_null());
        check("its display", call!(draw, INITIALIZE_DRAW, null() => *const u8) == 0);
        check("in use", call!(draw, TEST_COOPERATIVE_LEVEL) == 0);
        // Of 4 by 4 pixels, out of the screen.
        let mut description = [0u32; 31];
        description[..4].copy_from_slice(&[124, 7, 4, 4]);
        description[26] = 0x40;
        let mut surface: Object = null_mut();
        let made = call!(draw, CREATE_SURFACE, &description => *const [u32; 31], &mut surface => *mut Object, 0 => u32);
        check("surface", made == 0);
        let mut same: Object = null_mut();
        let asked = call!(surface, QUERY_INTERFACE, &SURFACE_7 => *const [u8; 16], &mut same => *mut Object);
        check("of version 7", asked == 0 && same == surface);
        check("surface released", call!(surface, RELEASE) == 1 && call!(surface, RELEASE) == 0);
        check("draw released", call!(draw, RELEASE) == 0);
        check("without COM", DirectDrawCreateEx(0, &mut draw, &DRAW_7, 0) == 0 && call!(draw, RELEASE) == 0);

        let (mut input, mut mouse): (Object, Object) = (null_mut(), null_mut());
        check("input", DirectInputCreateEx(0, 0x700, &INPUT_7, &mut input, 0) == 0);
        let made = call!(input, CREATE_DEVICE_EX, &MOUSE => *const [u8; 16], &INPUT_7 => *const [u8; 16],
            &mut mouse => *mut Object, 0 => u32);
        check("mouse", made == 0 && !mouse.is_null());
        check("input released", call!(mouse, RELEASE) == 0 && call!(input, RELEASE) == 0);
        check("no such input", DirectInputCreateEx(0, 0x700, &DRAW_7, &mut input, 0) == NO_INTERFACE);

        let mut nothing: Object = null_mut();
        check("not registered", CoCreateInstance(&DRAW, 0, 1, &LOBBY_A, &mut nothing) == NOT_REGISTERED);
    }
    print(b"ok");
    finish(0)
}
