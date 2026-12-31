//! What only the programs that came with Windows itself ask of `msvcrt.dll`: they leave to it how a program starts and
//! ends, and the `__try` of C.

use std::arch::naked_asm;
use std::sync::OnceLock;

use wintux_core::{command_line, text};

use super::{NULL, acos, is_of_kind, itoa};
use crate::api::crtdll::read_text;
use crate::api::msvcr120::{calloc, exit};
use crate::api::{Export, export_c, export_data};
use crate::exception;
use crate::guest::{Address, BadAddress};
use crate::{report, state};

pub fn exports() -> Vec<Export> {
    vec![
        export_c("_CIacos", ci_acos as extern "C" fn()),
        export_c("_XcptFilter", filter_of_program as extern "C" fn(_, _) -> _),
        export_c("__getmainargs", get_main_arguments as extern "C" fn(_, _, _, _, _) -> _),
        export_c("__p__commode", commit_mode as extern "C" fn() -> _),
        export_c("__p__fmode", file_mode as extern "C" fn() -> _),
        export_c("__set_app_type", set_kind_of_program as extern "C" fn(_)),
        export_data("_acmdln", place_of_line()),
        export_c("_c_exit", stay as extern "C" fn()),
        export_c("_cexit", stay as extern "C" fn()),
        export_c("_except_handler3", except_handler as extern "C" fn(_, _, _, _) -> _),
        export_c("_exit", exit as extern "C" fn(_)),
        export_c("_ltoa", itoa as extern "C" fn(_, _, _) -> _),
        export_c("_purecall", missing_method as extern "C" fn()),
        export_c("isalnum", is_letter_or_digit as extern "C" fn(_) -> _),
        export_c("isdigit", is_digit as extern "C" fn(_) -> _),
        export_c("isspace", is_space as extern "C" fn(_) -> _),
        export_c("wcscpy", copy_wide as extern "C" fn(_, _) -> _),
    ]
}

/// `acos` for a value that is already in the FPU.
#[unsafe(naked)]
extern "C" fn ci_acos() {
    naked_asm!(
        "sub esp, 8",
        "fstp qword ptr [esp]",
        "call {acos}",
        "add esp, 8",
        "ret",
        acos = sym acos,
    );
}

/// Whether it has a window or a console makes no difference here.
extern "C" fn set_kind_of_program(_kind: u32) {}

/// The library is to end, and the program goes on: there is nothing to end.
extern "C" fn stay() {}

/// A method of C++ that no class made.
extern "C" fn missing_method() {
    const FAILED: u32 = 255;
    report::fail("the program called a method that does not exist (pure virtual call)");
    report::end(FAILED)
}

/// Where the program finds the address of its command line, which `__getmainargs` writes there.
fn place_of_line() -> u32 {
    static PLACE: OnceLock<u32> = OnceLock::new();
    // With `--check` no program runs, and only the names matter.
    *PLACE.get_or_init(|| if state::try_get().is_some() { calloc(1, 4).0 } else { 0 })
}

/// A number of the library that the program may change: zero, as here nothing depends on it.
extern "C" fn commit_mode() -> Address {
    static PLACE: OnceLock<u32> = OnceLock::new();
    Address(*PLACE.get_or_init(|| calloc(1, 4).0))
}

/// The same, for how the files open when `fopen` does not say it: as text.
extern "C" fn file_mode() -> Address {
    static PLACE: OnceLock<u32> = OnceLock::new();
    Address(*PLACE.get_or_init(|| calloc(1, 4).0))
}

/// Gives the program the arguments of its command line, split. The names with `*` stay as they are, and there are no
/// variables of the environment, which `getenv` has.
extern "C" fn get_main_arguments(
    count: Address,
    arguments: Address,
    environment: Address,
    _expands: i32,
    _start: Address,
) -> i32 {
    const FAILED: i32 = -1;
    if give_arguments(count, arguments, environment).is_ok() { 0 } else { FAILED }
}

fn give_arguments(count: Address, arguments: Address, environment: Address) -> Result<(), BadAddress> {
    let line = state::get().program.command_line.get().copied().unwrap_or(NULL);
    Address(place_of_line()).write_u32(line.0)?;
    let split = command_line::split(&text::decode(&read_text(line).ok_or(BadAddress)?));
    let texts: Vec<Vec<u8>> = split.iter().map(|argument| [text::encode_known(argument).0, vec![0]].concat()).collect();
    // The addresses, with a null at the end, and then the texts.
    let length = |size: usize| u32::try_from(size).map_err(|_| BadAddress);
    let mut size = length(4 * texts.len() + 4)?;
    let list = calloc(1, size + length(texts.iter().map(Vec::len).sum())?);
    for (index, text) in (0..).zip(&texts) {
        let place = list.after(size)?;
        place.write(text)?;
        list.after(4 * index)?.write_u32(place.0)?;
        size += length(text.len())?;
    }
    count.write_u32(length(texts.len())?)?;
    arguments.write_u32(list.0)?;
    environment.write_u32(calloc(1, 4).0)
}

/// What a program does with an error that it did not expect, around all of it: the same as Windows does.
extern "C" fn filter_of_program(_code: u32, pointers: Address) -> i32 {
    exception::unhandled(pointers)
}

// The `__try` of C, as in "A Crash Course on the Depths of Win32 Structured Exception Handling" (Matt Pietrek, 1997).
// Each function has one frame in the list of handlers, with the list of its `__try` and the number of the one that it is
// in. The parts of a function that are called from here count on `ebp`, which is right after the frame.

/// In the frame of a function: the list of its `__try`, and the current one.
const TRIES_AT: u32 = 8;
const LEVEL_AT: u32 = 12;
const EBP_AT: u32 = 16;
const OUTSIDE: u32 = u32::MAX;

/// One `__try`: the one around it, the condition of its `__except`, or zero in a `__finally`, and its other part.
fn read_try(frame: Address, level: u32) -> Result<[u32; 3], BadAddress> {
    let tries = Address(frame.after(TRIES_AT)?.read_u32()?);
    tries.after(level.checked_mul(12).ok_or(BadAddress)?)?.read_numbers()
}

/// Calls a part of a function of the program, with the `ebp` of that function.
#[unsafe(naked)]
extern "C" fn call_part(_part: u32, _ebp: u32) -> i32 {
    naked_asm!(
        "push ebp",
        "push ebx",
        "push esi",
        "push edi",
        "mov eax, [esp + 20]",
        "mov ebp, [esp + 24]",
        "call eax",
        "cld",
        "pop edi",
        "pop esi",
        "pop ebx",
        "pop ebp",
        "ret",
    )
}

/// Goes on in an `__except`, which takes its `esp` from its own function: all that is after it in the stack is over.
#[unsafe(naked)]
extern "C" fn go_to_part(_part: u32, _ebp: u32) -> ! {
    naked_asm!("mov eax, [esp + 4]", "mov ebp, [esp + 8]", "jmp eax")
}

/// Runs each `__finally` that a function leaves, up to one `__try`.
fn leave_tries(frame: Address, until: u32) -> Result<(), BadAddress> {
    let level_at = frame.after(LEVEL_AT)?;
    loop {
        let level = level_at.read_u32()?;
        if level == OUTSIDE || level == until {
            return Ok(());
        }
        let [around, condition, part] = read_try(frame, level)?;
        // Before the call, so that an error there does not run it again.
        level_at.write_u32(around)?;
        if condition == 0 {
            call_part(part, frame.after(EBP_AT)?.0);
        }
    }
}

/// Asks each `__except` of a function, from the inner one, if it wants the exception.
extern "C" fn except_handler(record: Address, frame: Address, context: Address, _other: u32) -> u32 {
    const CONTINUE_SEARCH: u32 = 1;
    // A damaged frame wants nothing.
    offer(record, frame, context).unwrap_or(CONTINUE_SEARCH)
}

fn offer(record: Address, frame: Address, context: Address) -> Result<u32, BadAddress> {
    const CONTINUE_EXECUTION: u32 = 0;
    const CONTINUE_SEARCH: u32 = 1;
    /// `EXCEPTION_UNWINDING` and `EXCEPTION_EXIT_UNWIND`.
    const LEAVING: u32 = 6;
    if record.after(4)?.read_u32()? & LEAVING != 0 {
        leave_tries(frame, OUTSIDE)?;
        return Ok(CONTINUE_SEARCH);
    }
    let ebp = frame.after(EBP_AT)?.0;
    // The condition finds the exception by this address, which the function keeps right before its frame.
    let pointers = [record.0, context.0];
    let pointers_at = u32::try_from((&raw const pointers).expose_provenance()).map_err(|_| BadAddress)?;
    Address(frame.0.wrapping_sub(4)).write_u32(pointers_at)?;
    let mut level = frame.after(LEVEL_AT)?.read_u32()?;
    while level != OUTSIDE {
        let [around, condition, part] = read_try(frame, level)?;
        let answer = if condition == 0 { 0 } else { call_part(condition, ebp) };
        if answer < 0 {
            return Ok(CONTINUE_EXECUTION);
        }
        if answer > 0 {
            // The functions that this one called are over, and then what it did inside of this `__try`.
            exception::rtl_unwind(frame.0, 0, record, 0);
            leave_tries(frame, level)?;
            frame.after(LEVEL_AT)?.write_u32(around)?;
            go_to_part(part, ebp);
        }
        level = around;
    }
    Ok(CONTINUE_SEARCH)
}

// The kinds of characters are the ones of `_isctype`.

extern "C" fn is_letter_or_digit(character: i32) -> u32 {
    is_of_kind(character, 0x07)
}

extern "C" fn is_digit(character: i32) -> u32 {
    is_of_kind(character, 0x04)
}

extern "C" fn is_space(character: i32) -> u32 {
    is_of_kind(character, 0x08)
}

/// Copies a text of 16-bit characters, with its end.
extern "C" fn copy_wide(to: Address, from: Address) -> Address {
    let mut at = 0;
    loop {
        let mut unit = [0; 2];
        let copy = from.after(at).and_then(|from| from.read(&mut unit)).and_then(|()| to.after(at)?.write(&unit));
        if copy.is_err() || unit == [0; 2] {
            return to;
        }
        at += 2;
    }
}
