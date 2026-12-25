//! `dplayx.dll`: DirectPlay, for games over a network. It is not available: only one computer plays.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use crate::api::com::{Failure, code, count, free, new_object, refuse_interface};
use crate::api::{Export, Interface, export};
use crate::guest::Address;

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

/// No lobby, from which games are started over a network.
extern "stdcall" fn lobby_create(_provider: u32, to: Address, _outer: u32, _data: u32, _size: u32) -> u32 {
    if to != Address(0) {
        // Nothing else to do if it cannot be written.
        let _ = to.write_u32(0);
    }
    UNAVAILABLE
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

/// There is no way to reach another computer: the function of the game is not called.
extern "stdcall" fn enumerate_connections(
    _play: u32,
    _game: Address,
    _function: u32,
    _context: u32,
    _flags: u32,
) -> u32 {
    0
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

/// No way to play over a network: the same answer as for the lobby.
extern "stdcall" fn create(_provider: u32, to: Address, outer: u32) -> u32 {
    lobby_create(0, to, outer, 0, 0)
}
