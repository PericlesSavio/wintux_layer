//! What the program did lately, kept in memory at all times so that a crash report can tell how it got there:
//! the last Windows functions called, the ones that failed, and the warnings of this layer.

use crate::api;
use crate::cpu::ldt;
use crate::kernel;
use crate::program::modules;
use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write;
use std::sync::Mutex;

/// Calls kept in memory, and lines of them written in a report.
const CALLS: usize = 4096;
const CALL_LINES: usize = 200;
const NOTES: usize = 60;
const MAX_ARGS: usize = 10;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// The program called the function `id` of this layer.
    Api(u16),
    /// This layer called the program: a window procedure, a timer...
    Program,
}

#[derive(Clone, Copy)]
struct Entry {
    number: u64,
    ms: u32,
    kind: Kind,
    /// Who called (Api) or what was called (Program).
    cs: u16,
    ip: u16,
    args: [u16; MAX_ARGS],
    argc: u8,
    /// `None` while the call has not returned.
    result: Option<u32>,
}

struct Journal {
    total: u64,
    calls: VecDeque<Entry>,
    /// Failed calls and warnings: (call number, milliseconds, text).
    notes: VecDeque<(u64, u32, String)>,
}

static JOURNAL: Mutex<Journal> = Mutex::new(Journal { total: 0, calls: VecDeque::new(), notes: VecDeque::new() });

fn begin(kind: Kind, cs: u16, ip: u16, words: impl ExactSizeIterator<Item = u16>) -> u64 {
    let mut args = [0; MAX_ARGS];
    let argc = words.len().min(MAX_ARGS) as u8;
    args.iter_mut().zip(words).for_each(|(a, w)| *a = w);
    let ms = crate::gui::user::real_ms();
    let mut j = JOURNAL.lock().unwrap();
    j.total += 1;
    let number = j.total;
    if j.calls.len() == CALLS {
        j.calls.pop_front();
    }
    j.calls.push_back(Entry { number, ms, kind, cs, ip, args, argc, result: None });
    number
}

pub fn api_call(id: u16, cs: u16, ip: u16, words: impl ExactSizeIterator<Item = u16>) -> u64 {
    begin(Kind::Api(id), cs, ip, words)
}

pub fn program_call(cs: u16, ip: u16, words: &[u16]) -> u64 {
    begin(Kind::Program, cs, ip, words.iter().copied())
}

/// Records the result of a call, if it was not so long ago that it is no longer kept.
pub fn returned(number: u64, result: u32) {
    let mut j = JOURNAL.lock().unwrap();
    let first = j.calls.front().map_or(0, |e| e.number);
    let Some(e) = number.checked_sub(first).and_then(|i| j.calls.get_mut(i as usize)) else { return };
    e.result = Some(result);
    let e = *e;
    if let Kind::Api(id) = e.kind
        && failed(&api::name(id), result)
    {
        push_note(&mut j, e.number, e.ms, describe(&e));
    }
}

/// Whether the result means failure, for the functions whose failure usually brings a program down later.
fn failed(name: &str, result: u32) -> bool {
    match name.split_once('.').map_or("", |(_, n)| n) {
        "GLOBALALLOC"
        | "GLOBALREALLOC"
        | "GLOBALLOCK"
        | "LOCALALLOC"
        | "LOCALREALLOC"
        | "LOCALLOCK"
        | "FINDRESOURCE"
        | "LOADRESOURCE"
        | "LOCKRESOURCE"
        | "CREATEWINDOW"
        | "CREATEWINDOWEX"
        | "CREATEDIALOG"
        | "CREATEDIALOGPARAM"
        | "GETDC"
        | "BEGINPAINT"
        | "CREATECOMPATIBLEDC"
        | "CREATECOMPATIBLEBITMAP"
        | "CREATEBITMAP"
        | "CREATEDIBITMAP"
        | "CREATEFONT"
        | "CREATEFONTINDIRECT"
        | "CREATEPALETTE"
        | "SELECTOBJECT"
        | "LOADBITMAP"
        | "LOADCURSOR"
        | "LOADICON"
        | "LOADMENU"
        | "GETPROCADDRESS"
        | "MAKEPROCINSTANCE" => result == 0,
        "LOADLIBRARY" => result < 32,
        "_LOPEN" | "_LCREAT" | "_LREAD" | "_LWRITE" | "OPENFILE" => result as u16 == 0xFFFF,
        _ => false,
    }
}

fn push_note(j: &mut Journal, number: u64, ms: u32, text: String) {
    if j.notes.len() == NOTES {
        j.notes.pop_front();
    }
    j.notes.push_back((number, ms, text));
}

/// A warning of this layer: shown now and kept for a report.
pub fn warn(text: &str) {
    eprintln!("[win16] warning: {text}");
    let ms = crate::gui::user::real_ms();
    let mut j = JOURNAL.lock().unwrap();
    let number = j.total;
    push_note(&mut j, number, ms, format!("warning: {text}"));
}

/// The functions called that are not implemented, and how many times each.
static MISSING: Mutex<BTreeMap<String, u32>> = Mutex::new(BTreeMap::new());

/// The program called a function that is not implemented, and goes on with zero for an answer.
pub fn missing(name: &str) {
    let first = {
        let mut all = MISSING.lock().unwrap();
        let times = all.entry(name.to_string()).or_insert(0);
        *times += 1;
        *times == 1
    };
    if first {
        warn(&format!("{name} is not implemented: the answer was zero, and what comes next may be wrong"));
    }
}

/// Last time the program freed each selector: (#call, code selector, offset).
static FREED: Mutex<BTreeMap<u16, (u64, u16, u16)>> = Mutex::new(BTreeMap::new());

/// The call being made frees the global block `sel`.
pub fn block_freed(sel: u16) {
    let last = JOURNAL.lock().unwrap().calls.back().map(|e| (e.number, e.cs, e.ip));
    if let Some(call) = last {
        FREED.lock().unwrap().insert(sel, call);
    }
}

/// What is known of a selector: whether it is in use, and who freed it last.
pub fn selector_history(sel: u16) -> String {
    let now = match (crate::cpu::ldt::lookup(sel), crate::kernel::global_info(sel)) {
        (_, Some((_, size))) => format!("global block of {size} bytes"),
        (Some(s), None) => format!("in use, {} bytes", s.size()),
        (None, _) => "not in use".into(),
    };
    match FREED.lock().unwrap().get(&sel) {
        Some(&(call, cs, ip)) => format!("{now}; last freed in call #{call}, from {}", place(cs, ip)),
        None => now,
    }
}

/// `CIV seg 12:0e25 (01bf)` for an address in the code or data of a module; the plain address for others.
pub fn place(sel: u16, off: u16) -> String {
    match modules::segment_of(sel) {
        Some((module, seg)) => format!("{module} seg {seg}:{off:04x} ({sel:04x})"),
        None => format!("{sel:04x}:{off:04x}"),
    }
}

fn describe(e: &Entry) -> String {
    let args: Vec<String> = e.args[..e.argc as usize].iter().map(|w| format!("{w:04x}")).collect();
    let at = place(e.cs, e.ip);
    let result = e.result.map_or("(did not return)".to_string(), |r| format!("{:04x}:{:04x}", r >> 16, r as u16));
    match e.kind {
        Kind::Api(id) => format!("{}({}) = {result}  from {at}", api::name(id), args.join(" ")),
        Kind::Program => format!("--> program {at} ({}) = {result}", args.join(" ")),
    }
}

/// The part of a crash report about the 16-bit program.
pub fn report() -> String {
    let j = JOURNAL.lock().unwrap();
    let mut o = String::new();
    let (selectors, (blocks, bytes)) = (ldt::usage(), kernel::global_usage());
    let _ = writeln!(
        o,
        "\nmemory: {} of {} selectors in use; {blocks} global blocks, {} KiB",
        selectors,
        ldt::MAX,
        bytes / 1024
    );
    let _ = writeln!(o, "selectors: {}", ldt::activity());
    let _ = writeln!(o, "running for {:.1} s, {} calls", crate::gui::user::real_ms() as f64 / 1000.0, j.total);
    let missing = MISSING.lock().unwrap();
    if !missing.is_empty() {
        let names: Vec<String> = missing.iter().map(|(name, times)| format!("{name} ({times})")).collect();
        let _ = writeln!(o, "\nnot implemented, answered with zero (times): {}", names.join(", "));
    }
    let _ = writeln!(o, "\nlast failed calls and warnings (oldest first; #call, seconds):");
    for (number, ms, text) in &j.notes {
        let _ = writeln!(o, "  #{number} {:.3} {text}", *ms as f64 / 1000.0);
    }
    // repeated calls (message loops, busy waits) take a single line
    let mut lines: Vec<(&Entry, u32)> = Vec::new();
    for e in j.calls.iter().rev() {
        if let Some((last, n)) = lines.last_mut()
            && last.kind == e.kind
            && (last.cs, last.ip) == (e.cs, e.ip)
        {
            *n += 1;
            continue;
        }
        if lines.len() == CALL_LINES {
            break;
        }
        lines.push((e, 1));
    }
    let _ = writeln!(
        o,
        "\nlast calls (oldest first; #call, seconds; arguments as words of the stack, the last one first):"
    );
    for (e, n) in lines.iter().rev() {
        let times = if *n > 1 { format!("  [{n} times]") } else { String::new() };
        let _ = writeln!(o, "  #{} {:.3} {}{times}", e.number, e.ms as f64 / 1000.0, describe(e));
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_are_told_from_results() {
        assert!(failed("KERNEL.GLOBALALLOC", 0));
        assert!(!failed("KERNEL.GLOBALALLOC", 0x1BF));
        assert!(failed("KERNEL._LOPEN", 0xFFFF));
        assert!(!failed("KERNEL.GLOBALFREE", 0));
    }
}
