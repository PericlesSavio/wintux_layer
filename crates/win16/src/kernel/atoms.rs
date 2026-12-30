//! Numbers for names: global atoms, registered messages, clipboard formats and window classes share one table.

use crate::api::{Call, Impl};
use crate::gui::text::to_ansi;
use crate::kernel::{put_text, text_at};
use std::sync::Mutex;

/// Names are numbered from here; smaller atoms are just numbers.
const FIRST: u16 = 0xC000;

static NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The number of a name, the same whatever its letter case. `#123` is the number 123. 0: no more room.
pub fn add(name: &str) -> u16 {
    if let Some(n) = name.strip_prefix('#').and_then(|n| n.parse().ok()).filter(|n| (1..FIRST).contains(n)) {
        return n;
    }
    let mut all = NAMES.lock().unwrap();
    let i = all.iter().position(|n| n.eq_ignore_ascii_case(name)).unwrap_or_else(|| {
        all.push(name.to_string());
        all.len() - 1
    });
    u16::try_from(i).ok().and_then(|i| FIRST.checked_add(i)).unwrap_or(0)
}

/// The number of a name that was already added, or 0.
pub fn find(name: &str) -> u16 {
    let known = name.starts_with('#') || NAMES.lock().unwrap().iter().any(|n| n.eq_ignore_ascii_case(name));
    if known { add(name) } else { 0 }
}

pub fn name_of(atom: u16) -> Option<String> {
    match atom.checked_sub(FIRST) {
        Some(i) => NAMES.lock().unwrap().get(i as usize).cloned(),
        None => (atom != 0).then(|| format!("#{atom}")),
    }
}

/// GlobalAddAtom, RegisterWindowMessage and RegisterClipboardFormat.
fn add_name(c: &mut Call) -> u32 {
    let number = c.l(0);
    if number >> 16 == 0 { number } else { add(&text_at(c.ptr(0))) as u32 }
}

/// Atoms are kept: the program may add the same one again.
fn delete_atom(_c: &mut Call) -> u32 {
    0
}

fn get_atom_name(c: &mut Call) -> u32 {
    name_of(c.w(0)).map_or(0, |n| put_text(c.ptr(1), c.w(2) as usize, &to_ansi(&n)))
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "USER", name: "GLOBALADDATOM", sig: "p", f: add_name },
    Impl { module: "USER", name: "GLOBALDELETEATOM", sig: "w", f: delete_atom },
    Impl { module: "USER", name: "GLOBALGETATOMNAME", sig: "wpw", f: get_atom_name },
    Impl { module: "KERNEL", name: "ADDATOM", sig: "p", f: add_name },
    Impl { module: "KERNEL", name: "DELETEATOM", sig: "w", f: delete_atom },
    Impl { module: "KERNEL", name: "GETATOMNAME", sig: "wpw", f: get_atom_name },
    Impl { module: "USER", name: "REGISTERWINDOWMESSAGE", sig: "p", f: add_name },
    Impl { module: "USER", name: "REGISTERCLIPBOARDFORMAT", sig: "p", f: add_name },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_keep_their_numbers() {
        let a = add("CF_Something");
        assert!(a >= FIRST);
        assert_eq!(add("cf_something"), a);
        assert_ne!(add("another"), a);
        assert_eq!(name_of(a).as_deref(), Some("CF_Something"));
        assert_eq!((add("#32770"), name_of(32770).as_deref()), (32770, Some("#32770")));
        assert_eq!(name_of(0), None);
    }
}
