//! DDEML.DLL: conversations between programs. There is only one program here, so everything works but nobody answers. The
//! exception is the Program Manager, to which installers ask for an icon: it accepts everything and does nothing.

use super::api::{Call, Impl};
use super::kernel::{put_text, text_at};
use super::user::wr32;
use crate::gui::user as user32;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Texts that got a handle, which is the position plus 1.
static TEXTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn zero(_c: &mut Call) -> u32 {
    0
}

fn one(_c: &mut Call) -> u32 {
    1
}

/// DisplayDib(information, bits, flags): the screen in 320x200. Without a picture, the program takes the screen to draw
/// by itself, or gives it back. To show a picture is not offered, so the programs use their window.
fn display_dib(c: &mut Call) -> u32 {
    const BEGIN: u16 = 0x8000;
    const END: u16 = 0x4000;
    const NOT_SUPPORTED: u32 = 1;
    let done = match c.w(2) & (BEGIN | END) {
        BEGIN if c.ptr(0) == 0 => super::vga::set_active(true),
        END => super::vga::set_active(false),
        _ => false,
    };
    if done { 0 } else { NOT_SUPPORTED }
}

/// DdeInitialize(instance, callback, commands, 0): 0 is success.
fn initialize(c: &mut Call) -> u32 {
    if c.ptr(0) != 0 {
        unsafe { wr32(c.ptr(0), 1) };
    }
    0
}

/// Whether the last try to talk found the Program Manager.
static HEARD: AtomicBool = AtomicBool::new(false);

/// The only error there is: nobody to talk to.
fn last_error(_c: &mut Call) -> u32 {
    const NO_CONVERSATION: u32 = 0x400A;
    if HEARD.load(Ordering::Relaxed) { 0 } else { NO_CONVERSATION }
}

/// DdeConnect(instance, service, topic, context): the number of the conversation.
fn connect(c: &mut Call) -> u32 {
    let all = TEXTS.lock().unwrap();
    let service = all.get((c.l(1) as usize).wrapping_sub(1));
    let heard = service.is_some_and(|name| name.eq_ignore_ascii_case("PROGMAN"));
    HEARD.store(heard, Ordering::Relaxed);
    heard as u32
}

/// DdeClientTransaction(data, size, conversation, item, format, kind, wait, result): only orders are accepted.
fn transaction(c: &mut Call) -> u32 {
    const EXECUTE: u16 = 0x4050;
    (c.l(2) != 0 && c.w(5) == EXECUTE) as u32
}

/// DdeCreateStringHandle(instance, text, code page). Texts are the same without regard to case.
fn create_string(c: &mut Call) -> u32 {
    if c.ptr(1) == 0 {
        return 0;
    }
    let (text, mut all) = (text_at(c.ptr(1)), TEXTS.lock().unwrap());
    let at = all.iter().position(|t| t.eq_ignore_ascii_case(&text)).unwrap_or_else(|| {
        all.push(text);
        all.len() - 1
    });
    at as u32 + 1
}

/// DdeQueryString(instance, handle, buffer, size, code page): the length.
fn query_string(c: &mut Call) -> u32 {
    let all = TEXTS.lock().unwrap();
    let Some(text) = all.get((c.l(1) as usize).wrapping_sub(1)) else { return 0 };
    if c.ptr(2) != 0 {
        put_text(c.ptr(2), c.l(3) as usize, &crate::gui::text::to_ansi(text));
    }
    text.chars().count() as u32
}

/// The window of the Program Manager, for those who talk to it with messages: it is the desktop.
const MANAGER: u16 = 1;

/// A message of a conversation, to the Program Manager or to all windows. Says whether it was one.
pub(super) fn message(to: u16, message: u16, from: u16, value: u32) -> bool {
    const INITIATE: u16 = 0x3E0;
    const TERMINATE: u16 = 0x3E1;
    const ACK: u32 = 0x3E4;
    const EXECUTE: u16 = 0x3E8;
    const DONE: u32 = 0x8000;
    let (low, high) = (value as u16, value & 0xFFFF_0000);
    match (to, message) {
        (0xFFFF, INITIATE) => {
            // no name is for anyone who hears
            if low == 0 || super::atoms::name_of(low).is_some_and(|name| name.eq_ignore_ascii_case("PROGMAN")) {
                user32::send(from as u32, ACK, MANAGER as u32, value);
            }
        }
        (MANAGER, TERMINATE) => drop(user32::post_message(from as u32, TERMINATE as u32, MANAGER as u32, 0)),
        (MANAGER, EXECUTE) => drop(user32::post_message(from as u32, ACK, MANAGER as u32, high | DONE)),
        _ => return false,
    }
    true
}

fn compare_strings(c: &mut Call) -> u32 {
    c.l(0).cmp(&c.l(1)) as i32 as u32
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "DDEML", name: "DDEINITIALIZE", sig: "plll", f: initialize },
    Impl { module: "DDEML", name: "DDEUNINITIALIZE", sig: "l", f: one },
    Impl { module: "DDEML", name: "DDECONNECTLIST", sig: "llllp", f: zero },
    Impl { module: "DDEML", name: "DDEQUERYNEXTSERVER", sig: "ll", f: zero },
    Impl { module: "DDEML", name: "DDEDISCONNECTLIST", sig: "l", f: one },
    Impl { module: "DDEML", name: "DDECONNECT", sig: "lllp", f: connect },
    Impl { module: "DDEML", name: "DDEDISCONNECT", sig: "l", f: one },
    Impl { module: "DDEML", name: "DDEQUERYCONVINFO", sig: "llp", f: zero },
    Impl { module: "DDEML", name: "DDESETUSERHANDLE", sig: "lll", f: zero },
    Impl { module: "DDEML", name: "DDECLIENTTRANSACTION", sig: "llllwwlp", f: transaction },
    Impl { module: "DDEML", name: "DDEABANDONTRANSACTION", sig: "lll", f: one },
    Impl { module: "DDEML", name: "DDEPOSTADVISE", sig: "lll", f: one },
    Impl { module: "DDEML", name: "DDECREATEDATAHANDLE", sig: "lplllww", f: one },
    Impl { module: "DDEML", name: "DDEADDDATA", sig: "lpll", f: zero },
    Impl { module: "DDEML", name: "DDEGETDATA", sig: "lpll", f: zero },
    Impl { module: "DDEML", name: "DDEACCESSDATA", sig: "lp", f: zero },
    Impl { module: "DDEML", name: "DDEUNACCESSDATA", sig: "l", f: zero },
    Impl { module: "DDEML", name: "DDEFREEDATAHANDLE", sig: "l", f: one },
    Impl { module: "DDEML", name: "DDEGETLASTERROR", sig: "l", f: last_error },
    Impl { module: "DDEML", name: "DDECREATESTRINGHANDLE", sig: "lpw", f: create_string },
    Impl { module: "DDEML", name: "DDEFREESTRINGHANDLE", sig: "ll", f: one },
    Impl { module: "DDEML", name: "DDEQUERYSTRING", sig: "llplw", f: query_string },
    Impl { module: "DDEML", name: "DDEKEEPSTRINGHANDLE", sig: "ll", f: one },
    Impl { module: "DDEML", name: "DDEENABLECALLBACK", sig: "llw", f: one },
    Impl { module: "DDEML", name: "DDENAMESERVICE", sig: "lllw", f: one },
    Impl { module: "DDEML", name: "DDECMPSTRINGHANDLES", sig: "ll", f: compare_strings },
    Impl { module: "DDEML", name: "DDERECONNECT", sig: "l", f: zero },
    Impl { module: "DISPDIB", name: "DISPLAYDIB", sig: "ppw", f: display_dib },
    Impl { module: "DISPDIB", name: "DISPLAYDIBEX", sig: "pwwpw", f: one },
];
