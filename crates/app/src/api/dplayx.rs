//! `dplayx.dll`: DirectPlay, for games over a network. It is not available: only one computer plays.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use wintux_core::menu::Texts;

use crate::api::com::{Failure, code, count, free, new_object, refuse_interface};
use crate::api::{Export, Interface, export, user32};
use crate::call::call_game;
use crate::guest::{Address, BadAddress};
use crate::{state, window};

pub fn exports() -> Vec<Export> {
    vec![
        export("DirectPlayCreate", 12, create as extern "stdcall" fn(_, _, _) -> _),
        export("DirectPlayEnumerateA", 8, enumerate as extern "stdcall" fn(_, _) -> _),
        export("DirectPlayLobbyCreateA", 20, lobby_create as extern "stdcall" fn(_, _, _, _, _) -> _),
    ]
}

/// `DPERR_UNAVAILABLE`.
const UNAVAILABLE: u32 = 0x8877_00FA;

/// There is no way to play over a network to list: the function of the game is not called.
extern "stdcall" fn enumerate(_function: u32, _context: u32) -> u32 {
    0
}

/// The same lobby as by COM. Icewind Dale does not start a game, even for one player, without it.
extern "stdcall" fn lobby_create(_provider: u32, to: Address, _outer: u32, _data: u32, _size: u32) -> u32 {
    code(new_lobby(to))
}

/// `CLSID_DirectPlayLobby`, as it is in memory.
pub const LOBBY_CLASS: [u8; 16] = *b"\x10\xf8\xe8\x2f\xa5\xb2\xd0\x11\xa7\x87\x00\x00\xf8\x03\xab\xfc";

/// `DPERR_NOTLOBBIED`: the game was not started by a lobby.
const NOT_LOBBIED: u32 = 0x8877_042E;

/// The lobby of every version: each one only adds functions at the end of the table of the one before.
const LOBBY: Interface = Interface {
    name: "IDirectPlayLobby",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "Connect",
        "CreateAddress",
        "EnumAddress",
        "EnumAddressTypes",
        "EnumLocalApplications",
        "GetConnectionSettings",
        "ReceiveLobbyMessage",
        "RunApplication",
        "SendLobbyMessage",
        "SetConnectionSettings",
        "SetLobbyMessageEvent",
        "CreateCompoundAddress",
        "ConnectEx",
        "RegisterApplication",
        "UnregisterApplication",
        "WaitForConnectionSettings",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, lobby_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("CreateCompoundAddress", 20, create_address as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("GetConnectionSettings", 16, not_lobbied as extern "stdcall" fn(_, _, _, _) -> _),
        ]
    },
};

/// The lobbies and the objects of DirectPlay, with how many users each one has.
fn objects() -> std::sync::MutexGuard<'static, BTreeMap<u32, u32>> {
    static OBJECTS: Mutex<BTreeMap<u32, u32>> = Mutex::new(BTreeMap::new());
    OBJECTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A lobby to which the game can ask how it was started, which says that it was not by a lobby. Games such as
/// Revenant stop when they cannot have one.
pub fn new_lobby(to: Address) -> Result<(), Failure> {
    give_new(&LOBBY, to)
}

fn give_new(interface: &Interface, to: Address) -> Result<(), Failure> {
    let object = new_object(interface)?;
    objects().insert(object, 1);
    Ok(to.write_u32(object)?)
}

/// `CLSID_DirectPlay`, as it is in memory.
pub const PLAY_CLASS: [u8; 16] = *b"\x20\x6d\xeb\xd1\x23\x89\xd0\x11\x9d\x97\x00\xa0\xc9\x0a\x43\xcb";

/// DirectPlay, which games create before they offer to play over a network. Without a way to reach other computers,
/// there is nothing to find with it.
pub fn new_play(to: Address) -> Result<(), Failure> {
    give_new(&PLAY, to)
}

/// The first number of the interfaces of DirectPlay: `IUnknown`, and `IDirectPlay2`, `3` and `4`, with their `A`.
const PLAY_INTERFACES: [u32; 7] = [0, 0x2B74_F7C0, 0x9D46_0580, 0x133E_FE40, 0x133E_FE41, 0x0AB1_C530, 0x0AB1_C531];

extern "stdcall" fn play_query_interface(play: u32, id: Address, to: Address) -> u32 {
    query_interface(play, id, to, &PLAY_INTERFACES)
}

/// DirectPlay of every version from 2: each one only adds functions at the end of the table of the one before.
const PLAY: Interface = Interface {
    name: "IDirectPlay",
    order: &[
        "QueryInterface",
        "AddRef",
        "Release",
        "AddPlayerToGroup",
        "Close",
        "CreateGroup",
        "CreatePlayer",
        "DeletePlayerFromGroup",
        "DestroyGroup",
        "DestroyPlayer",
        "EnumGroupPlayers",
        "EnumGroups",
        "EnumPlayers",
        "EnumSessions",
        "GetCaps",
        "GetGroupData",
        "GetGroupName",
        "GetMessageCount",
        "GetPlayerAddress",
        "GetPlayerCaps",
        "GetPlayerData",
        "GetPlayerName",
        "GetSessionDesc",
        "Initialize",
        "Open",
        "Receive",
        "Send",
        "SetGroupData",
        "SetGroupName",
        "SetPlayerData",
        "SetPlayerName",
        "SetSessionDesc",
        "AddGroupToGroup",
        "CreateGroupInGroup",
        "DeleteGroupFromGroup",
        "EnumConnections",
        "EnumGroupsInGroup",
        "GetGroupConnectionSettings",
        "InitializeConnection",
        "SecureOpen",
        "SendChatMessage",
        "SetGroupConnectionSettings",
        "StartSession",
        "GetGroupFlags",
        "GetGroupParent",
        "GetPlayerAccount",
        "GetPlayerFlags",
        "GetGroupOwner",
        "SetGroupOwner",
        "SendEx",
        "GetMessageQueue",
        "CancelMessage",
        "CancelPriority",
    ],
    methods: || {
        vec![
            export("QueryInterface", 12, play_query_interface as extern "stdcall" fn(_, _, _) -> _),
            export("AddRef", 4, add_ref as extern "stdcall" fn(_) -> _),
            export("Release", 4, release as extern "stdcall" fn(_) -> _),
            export("EnumConnections", 20, enumerate_connections as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("InitializeConnection", 12, initialize_connection as extern "stdcall" fn(_, _, _) -> _),
            export("Close", 4, close as extern "stdcall" fn(_) -> _),
            export("GetPlayerAddress", 16, get_player_address as extern "stdcall" fn(_, _, _, _) -> _),
            export("CreatePlayer", 28, without_session_7 as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
            export("DestroyPlayer", 8, without_session_2 as extern "stdcall" fn(_, _) -> _),
            export("EnumPlayers", 20, without_session_5 as extern "stdcall" fn(_, _, _, _, _) -> _),
            export("EnumSessions", 24, without_session_6 as extern "stdcall" fn(_, _, _, _, _, _) -> _),
            export("GetSessionDesc", 12, without_session_3 as extern "stdcall" fn(_, _, _) -> _),
            export("Open", 12, without_session_3 as extern "stdcall" fn(_, _, _) -> _),
            export("Receive", 24, without_session_6 as extern "stdcall" fn(_, _, _, _, _, _) -> _),
            export("Send", 24, without_session_6 as extern "stdcall" fn(_, _, _, _, _, _) -> _),
            export("SetSessionDesc", 12, without_session_3 as extern "stdcall" fn(_, _, _) -> _),
            export("SendEx", 40, without_session_10 as extern "stdcall" fn(_, _, _, _, _, _, _, _, _, _) -> _),
        ]
    },
};

/// `DPERR_UNINITIALIZED`: no way to reach other computers was chosen.
const UNINITIALIZED: u32 = 0x8877_0140;

/// There are no players. BHunter asks for the address of one before it shows its menu, and goes on without it.
extern "stdcall" fn get_player_address(play: u32, _player: u32, _to: Address, _size: Address) -> u32 {
    without_session(play)
}

fn without_session(play: u32) -> u32 {
    if objects().contains_key(&play) { UNINITIALIZED } else { Failure::INVALID_PARAMETERS.0 }
}

/// Outlive sends its orders by DirectPlay even when one plays alone, and goes on when they are not sent.
extern "stdcall" fn without_session_2(play: u32, _: u32) -> u32 {
    without_session(play)
}

extern "stdcall" fn without_session_3(play: u32, _: u32, _: u32) -> u32 {
    without_session(play)
}

extern "stdcall" fn without_session_5(play: u32, _: u32, _: u32, _: u32, _: u32) -> u32 {
    without_session(play)
}

extern "stdcall" fn without_session_6(play: u32, _: u32, _: u32, _: u32, _: u32, _: u32) -> u32 {
    without_session(play)
}

extern "stdcall" fn without_session_7(play: u32, _: u32, _: u32, _: u32, _: u32, _: u32, _: u32) -> u32 {
    without_session(play)
}

extern "stdcall" fn without_session_10(
    play: u32,
    _: u32,
    _: u32,
    _: u32,
    _: u32,
    _: u32,
    _: u32,
    _: u32,
    _: u32,
    _: u32,
) -> u32 {
    without_session(play)
}

/// No session was opened, so there is none to leave.
extern "stdcall" fn close(play: u32) -> u32 {
    if objects().contains_key(&play) { 0 } else { Failure::INVALID_PARAMETERS.0 }
}

/// The one of TCP/IP, as it is in memory.
const TCP_IP: [u8; 16] = *b"\xe0\x5e\xe9\x36\x77\x85\xcf\x11\x96\x0c\x00\x80\xc7\x53\x4e\x82";
const TCP_IP_NAME: &[u8] = b"Internet TCP/IP Connection For DirectPlay\0";

/// Tells the game about TCP/IP, which every Windows has: Revenant uses the first connection without looking whether
/// there is one. It is refused when the game chooses it.
extern "stdcall" fn enumerate_connections(play: u32, _game: Address, function: u32, context: u32, flags: u32) -> u32 {
    /// Only the ones between lobbies, of which there are none.
    const OF_LOBBIES: u32 = 2;
    if !objects().contains_key(&play) {
        return Failure::INVALID_PARAMETERS.0;
    }
    if flags == OF_LOBBIES { 0 } else { code(tell_connection(function, context)) }
}

fn tell_connection(function: u32, context: u32) -> Result<(), Failure> {
    const NAME_SIZE: u32 = 16;
    let length = |data: &[u8]| u32::try_from(data.len()).unwrap_or(u32::MAX);
    let part = |kind: [u8; 16], data: &[u8]| [&kind[..], &length(data).to_le_bytes(), data].concat();
    let provider = part(SERVICE_PROVIDER, &TCP_IP);
    let total = PART_HEADER + 4 + length(&provider);
    let address = [part(TOTAL_SIZE, &total.to_le_bytes()), provider].concat();
    // The number of the connection, its address, its `DPNAME` and the text of it.
    let place = state::get().heaps().take(16 + total + NAME_SIZE + length(TCP_IP_NAME))?;
    let connection = place + 16;
    let name = connection + total;
    let text = name + NAME_SIZE;
    let names = [NAME_SIZE, 0, text, text].map(u32::to_le_bytes).concat();
    let written = Address(place).write(&[&TCP_IP[..], &address, &names, TCP_IP_NAME].concat());
    if written.is_ok() {
        call_game(function, [place, connection, total, name, 0, context]);
    }
    state::get().heaps().give_back(place);
    Ok(written?)
}

/// `DPERR_BUFFERTOOSMALL`.
const BUFFER_TOO_SMALL: u32 = 0x8877_001E;

/// `DPAID_TotalSize` and `DPAID_ServiceProvider`, the parts of an address that we read or write ourselves.
const TOTAL_SIZE: [u8; 16] = *b"\x60\xf5\x18\x13\x2c\x91\xd0\x11\x9d\xaa\x00\xa0\xc9\x0a\x43\xcb";
const SERVICE_PROVIDER: [u8; 16] = *b"\xc0\x16\xd9\x07\xaf\xe0\xcf\x11\x9c\x4e\x00\xa0\xc9\x05\x42\x5e";
/// Each part starts with what it is, in 16 bytes, and its size.
const PART_HEADER: u32 = 20;
/// An address is a few names and numbers; a larger one is a mistake.
const LARGEST_ADDRESS: usize = 0x1_0000;

/// Joins the parts of an address: first the size of all, then the ones of the game.
extern "stdcall" fn create_address(_lobby: u32, parts: Address, count: u32, to: Address, size: Address) -> u32 {
    code(join_address(parts, count).map_err(Failure::from).and_then(|address| {
        let length = u32::try_from(address.len()).unwrap_or(u32::MAX);
        let given = size.read_u32()?;
        size.write_u32(length)?;
        if to == Address(0) || given < length {
            return Err(Failure(BUFFER_TOO_SMALL));
        }
        Ok(to.write(&address)?)
    }))
}

fn join_address(parts: Address, count: u32) -> Result<Vec<u8>, BadAddress> {
    let mut address = [&TOTAL_SIZE[..], &4u32.to_le_bytes(), &[0; 4]].concat();
    for index in 0..count {
        let part = parts.after(index.checked_mul(24).ok_or(BadAddress)?)?;
        let mut kind = [0; 16];
        part.read(&mut kind)?;
        let [size, data] = part.after(16)?.read_numbers()?;
        if size as usize > LARGEST_ADDRESS || address.len() > LARGEST_ADDRESS {
            return Err(BadAddress);
        }
        let mut bytes = vec![0; size as usize];
        Address(data).read(&mut bytes)?;
        address.extend_from_slice(&kind);
        address.extend_from_slice(&size.to_le_bytes());
        address.extend_from_slice(&bytes);
    }
    let total = u32::try_from(address.len()).map_err(|_| BadAddress)?;
    let place = PART_HEADER as usize;
    address[place..place + 4].copy_from_slice(&total.to_le_bytes());
    Ok(address)
}

/// Only the connection to nobody, with a provider that is all zeros, exists: with it a game is played alone.
extern "stdcall" fn initialize_connection(play: u32, address: Address, _flags: u32) -> u32 {
    if !objects().contains_key(&play) {
        return Failure::INVALID_PARAMETERS.0;
    }
    match provider(address) {
        Ok(Some([0, 0, 0, 0])) => 0,
        Ok(_) => {
            tell_no_network();
            UNAVAILABLE
        }
        Err(BadAddress) => Failure::INVALID_PARAMETERS.0,
    }
}

/// The user chose to play with others. Without this, the game only does nothing. It is told once for each choice:
/// Revenant tries twice in a row.
fn tell_no_network() {
    const SAME_CHOICE: Duration = Duration::from_secs(1);
    static TOLD: Mutex<Option<Instant>> = Mutex::new(None);
    let told = || TOLD.lock().unwrap_or_else(PoisonError::into_inner);
    let last = *told();
    if last.is_none_or(|last| last.elapsed() > SAME_CHOICE) {
        let texts = Texts::of(&window::language());
        user32::tell_user(texts.multiplayer, texts.no_network);
    }
    // From when the user closed it.
    *told() = Some(Instant::now());
}

/// How an address made by `create_address` says that the other computers are reached.
fn provider(address: Address) -> Result<Option<[u32; 4]>, BadAddress> {
    let total = address.after(PART_HEADER)?.read_u32()?;
    let mut at = 0;
    while at < total {
        let part = address.after(at)?;
        let mut kind = [0; 16];
        part.read(&mut kind)?;
        let data = part.after(PART_HEADER)?;
        if kind == SERVICE_PROVIDER {
            return data.read_numbers().map(Some);
        }
        let size = part.after(16)?.read_u32()?;
        at = size.checked_add(PART_HEADER).and_then(|size| at.checked_add(size)).ok_or(BadAddress)?;
    }
    Ok(None)
}

/// The first number of the interfaces of the lobby: `IUnknown`, and `IDirectPlayLobby`, `2` and `3`, with their `A`.
const LOBBY_INTERFACES: [u32; 7] = [0, 0xAF46_5C71, 0x26C6_6A70, 0x0194_C220, 0x1BB4_AF80, 0x2DB7_2490, 0x2DB7_2491];

extern "stdcall" fn lobby_query_interface(lobby: u32, id: Address, to: Address) -> u32 {
    query_interface(lobby, id, to, &LOBBY_INTERFACES)
}

/// Gives the same object for the interfaces that it has, which differ by their first number.
fn query_interface(object: u32, id: Address, to: Address, interfaces: &[u32]) -> u32 {
    let mut bytes = [0; 16];
    code(id.read(&mut bytes).map_err(Failure::from).and_then(|()| {
        let first = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        if !interfaces.contains(&first) {
            to.write_u32(0)?;
            return Err(refuse_interface(&bytes));
        }
        add_ref(object);
        Ok(to.write_u32(object)?)
    }))
}

extern "stdcall" fn add_ref(lobby: u32) -> u32 {
    count(objects().get_mut(&lobby), true)
}

extern "stdcall" fn release(lobby: u32) -> u32 {
    let mut lobbies = objects();
    let left = count(lobbies.get_mut(&lobby), false);
    if left == 0 && lobbies.remove(&lobby).is_some() {
        free(lobby);
    }
    left
}

/// How the game was started by a lobby: it was not.
extern "stdcall" fn not_lobbied(_lobby: u32, _application: u32, _to: Address, _size: Address) -> u32 {
    NOT_LOBBIED
}

/// No way to play over a network.
extern "stdcall" fn create(_provider: u32, to: Address, _outer: u32) -> u32 {
    // Nothing else to do if it cannot be written.
    let _ = to.write_u32(0);
    UNAVAILABLE
}
