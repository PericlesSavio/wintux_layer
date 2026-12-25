//! `wsock32.dll`: the network, which is down. Programs may prepare it and convert addresses, and no socket is made.

#![deny(unsafe_code)]

use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("getpeername", 12, fail_with_3 as extern "stdcall" fn(_, _, _) -> _),
        export("WSACancelBlockingCall", 0, cancel_call as extern "stdcall" fn() -> _),
        export("WSAAsyncSelect", 16, fail_with_4 as extern "stdcall" fn(_, _, _, _) -> _),
        export("WSACleanup", 0, clean_up as extern "stdcall" fn() -> _),
        export("WSAGetLastError", 0, get_last_error as extern "stdcall" fn() -> _),
        export("WSASetLastError", 4, set_last_error as extern "stdcall" fn(_)),
        export("WSAStartup", 8, start_up as extern "stdcall" fn(_, _) -> _),
        export("__WSAFDIsSet", 8, is_in_set as extern "stdcall" fn(_, _) -> _),
        export("accept", 12, fail_with_3 as extern "stdcall" fn(_, _, _) -> _),
        export("bind", 12, fail_with_3 as extern "stdcall" fn(_, _, _) -> _),
        export("closesocket", 4, fail_with_1 as extern "stdcall" fn(_) -> _),
        export("connect", 12, fail_with_3 as extern "stdcall" fn(_, _, _) -> _),
        export("gethostbyname", 4, get_host_by_name as extern "stdcall" fn(_) -> _),
        export("gethostname", 8, get_host_name as extern "stdcall" fn(_, _) -> _),
        export("getsockname", 12, fail_with_3 as extern "stdcall" fn(_, _, _) -> _),
        export("getsockopt", 20, fail_with_5 as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("htonl", 4, swap_4 as extern "stdcall" fn(_) -> _),
        export("htons", 4, swap_2 as extern "stdcall" fn(_) -> _),
        export("inet_addr", 4, read_address as extern "stdcall" fn(_) -> _),
        export("inet_ntoa", 4, write_address as extern "stdcall" fn(_) -> _),
        export("ioctlsocket", 12, fail_with_3 as extern "stdcall" fn(_, _, _) -> _),
        export("listen", 8, fail_with_2 as extern "stdcall" fn(_, _) -> _),
        export("ntohl", 4, swap_4 as extern "stdcall" fn(_) -> _),
        export("ntohs", 4, swap_2 as extern "stdcall" fn(_) -> _),
        export("recv", 16, fail_with_4 as extern "stdcall" fn(_, _, _, _) -> _),
        export("recvfrom", 24, fail_with_6 as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("select", 20, fail_with_5 as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("send", 16, fail_with_4 as extern "stdcall" fn(_, _, _, _) -> _),
        export("sendto", 24, fail_with_6 as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("setsockopt", 20, fail_with_5 as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("shutdown", 8, fail_with_2 as extern "stdcall" fn(_, _) -> _),
        export("socket", 12, new_socket as extern "stdcall" fn(_, _, _) -> _),
    ]
}

/// Programs are linked to the numbers of these functions, not to their names.
pub const fn name_of_ordinal(number: u16) -> Option<&'static str> {
    Some(match number {
        1 => "accept",
        2 => "bind",
        3 => "closesocket",
        4 => "connect",
        5 => "getpeername",
        6 => "getsockname",
        7 => "getsockopt",
        8 => "htonl",
        9 => "htons",
        10 => "inet_addr",
        11 => "inet_ntoa",
        12 => "ioctlsocket",
        13 => "listen",
        14 => "ntohl",
        15 => "ntohs",
        16 => "recv",
        17 => "recvfrom",
        18 => "select",
        19 => "send",
        20 => "sendto",
        21 => "setsockopt",
        22 => "shutdown",
        23 => "socket",
        52 => "gethostbyname",
        57 => "gethostname",
        101 => "WSAAsyncSelect",
        111 => "WSAGetLastError",
        112 => "WSASetLastError",
        113 => "WSACancelBlockingCall",
        115 => "WSAStartup",
        116 => "WSACleanup",
        151 => "__WSAFDIsSet",
        _ => return None,
    })
}

/// Whether a socket is in a `fd_set`, which has how many there are and then each one.
extern "stdcall" fn is_in_set(socket: u32, set: Address) -> i32 {
    const MOST: u32 = 64;
    let read = |index: u32| set.after(4 + index * 4).and_then(Address::read_u32);
    let count = set.read_u32().unwrap_or(0).min(MOST);
    (0..count).any(|index| read(index) == Ok(socket)).into()
}

const WSAEFAULT: u32 = 10014;
/// The socket is not one.
const WSAENOTSOCK: u32 = 10038;
const WSAENETDOWN: u32 = 10050;
const WSAHOST_NOT_FOUND: u32 = 11001;
/// `INVALID_SOCKET` and `SOCKET_ERROR`.
const FAILED: u32 = u32::MAX;

/// The last error of the network, apart from the one of the rest of Windows. It is one for all the threads.
static LAST_ERROR: AtomicU32 = AtomicU32::new(0);

fn fail(error: u32) -> u32 {
    LAST_ERROR.store(error, Ordering::Relaxed);
    FAILED
}

extern "stdcall" fn get_last_error() -> u32 {
    LAST_ERROR.load(Ordering::Relaxed)
}

extern "stdcall" fn set_last_error(error: u32) {
    LAST_ERROR.store(error, Ordering::Relaxed);
}

/// Writes `WSADATA`: the version 1.1, twice, and then two texts and three numbers, which stay empty.
extern "stdcall" fn start_up(_version: u32, to: Address) -> u32 {
    const SIZE: usize = 400;
    let mut data = [0; SIZE];
    data[..4].copy_from_slice(&[1, 1, 1, 1]);
    if to.write(&data).is_ok() { 0 } else { WSAEFAULT }
}

extern "stdcall" fn clean_up() -> i32 {
    0
}

extern "stdcall" fn new_socket(_family: u32, _kind: u32, _protocol: u32) -> u32 {
    state::get().report.add_not_found("wsock32.dll: socket, as the network is down".to_owned());
    fail(WSAENETDOWN)
}

// What works with a socket, which nobody has.

extern "stdcall" fn fail_with_1(_: u32) -> u32 {
    fail(WSAENOTSOCK)
}

extern "stdcall" fn fail_with_2(_: u32, _: u32) -> u32 {
    fail(WSAENOTSOCK)
}

extern "stdcall" fn fail_with_3(_: u32, _: u32, _: u32) -> u32 {
    fail(WSAENOTSOCK)
}

extern "stdcall" fn fail_with_4(_: u32, _: u32, _: u32, _: u32) -> u32 {
    fail(WSAENOTSOCK)
}

extern "stdcall" fn fail_with_5(_: u32, _: u32, _: u32, _: u32, _: u32) -> u32 {
    fail(WSAENOTSOCK)
}

extern "stdcall" fn fail_with_6(_: u32, _: u32, _: u32, _: u32, _: u32, _: u32) -> u32 {
    fail(WSAENOTSOCK)
}

/// The numbers of the network have their highest byte first.
extern "stdcall" fn swap_4(number: u32) -> u32 {
    number.swap_bytes()
}

extern "stdcall" fn swap_2(number: u32) -> u32 {
    (number & 0xFFFF).swap_bytes() >> 16
}

/// An address such as `127.0.0.1`, as a number of the network. Windows also takes shorter ones, which are not written.
extern "stdcall" fn read_address(text: Address) -> u32 {
    let text = text.read_text(64).ok().flatten();
    let address = text.and_then(|text| String::from_utf8(text).ok()?.parse::<Ipv4Addr>().ok());
    address.map_or(FAILED, |address| u32::from_le_bytes(address.octets()))
}

/// The text is in a place that the next call uses again.
extern "stdcall" fn write_address(address: u32) -> u32 {
    const SIZE: u32 = 16;
    static PLACE: AtomicU32 = AtomicU32::new(0);
    let mut place = PLACE.load(Ordering::Relaxed);
    if place == 0 {
        let Ok(taken) = state::get().heaps().take(SIZE) else { return 0 };
        place = taken;
        PLACE.store(place, Ordering::Relaxed);
    }
    let text = format!("{}\0", Ipv4Addr::from(address.to_le_bytes()));
    if Address(place).write(text.as_bytes()).is_ok() { place } else { 0 }
}

/// No computer is found, not even this one.
extern "stdcall" fn get_host_by_name(_name: Address) -> u32 {
    fail(WSAHOST_NOT_FOUND);
    0
}

/// The name of this computer is not told: `localhost`.
extern "stdcall" fn get_host_name(to: Address, size: u32) -> u32 {
    const NAME: &[u8] = b"localhost\0";
    if usize::try_from(size).is_ok_and(|size| size >= NAME.len()) && to.write(NAME).is_ok() {
        0
    } else {
        fail(WSAEFAULT)
    }
}

/// `WSAEINVAL`: no call is waiting.
extern "stdcall" fn cancel_call() -> u32 {
    fail(10022)
}
