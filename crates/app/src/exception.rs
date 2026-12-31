//! Exceptions: faults of the processor and what the game raises by itself, delivered to the handlers of the game.
//!
//! Everything goes through one place, the signal handler. It is the only one that sees all the registers of the game,
//! and the only one that can change them all at once. Three of our functions fault on purpose to reach it:
//! `RaiseException`, `RtlUnwind` and `resume`. The signal handler only copies registers. The work is done by
//! `after_signal`, a normal function on the stack of the game, which may be abandoned at any call to the game: it must
//! not hold a lock nor own memory.
//!
//! The rules are in Microsoft's documentation of structured exception handling and in Matt Pietrek's "A Crash Course on
//! the Depths of Win32 Structured Exception Handling" (1997).

use std::arch::naked_asm;
use std::cell::Cell;
use std::ffi::c_void;
use std::io;
use std::sync::atomic::{AtomicU32, Ordering};

use wintux_core::exception::{self, Trap, code};

use crate::call::call_game;
use crate::fixes;
use crate::guest::{self, Address, BadAddress};
use crate::linux;
use crate::report;
use crate::state;
use crate::teb;

/// The registers in a signal of Linux, from `asm/sigcontext.h`.
#[repr(C)]
struct Registers {
    gs: u32,
    fs: u32,
    es: u32,
    ds: u32,
    edi: u32,
    esi: u32,
    ebp: u32,
    esp: u32,
    ebx: u32,
    edx: u32,
    ecx: u32,
    eax: u32,
    trap: u32,
    error: u32,
    eip: u32,
    cs: u32,
    flags: u32,
    esp_at_signal: u32,
    ss: u32,
    float: *mut [u32; FLOAT_WORDS],
    old_mask: u32,
    fault_address: u32,
}
/// Words before the registers in `ucontext_t`: flags, link and the signal stack.
const WORDS_BEFORE_REGISTERS: usize = 5;
/// The state of the FPU, the same in Linux and in Windows: control, status and tags, where it was, eight registers.
const FLOAT_WORDS: usize = 27;

// The structure `CONTEXT` of Windows, in words.
const CONTEXT_WORDS: usize = 179;
const FLOAT: usize = 7;
const SEGMENTS: usize = 35;
const EDI: usize = 39;
const ESI: usize = 40;
const EBX: usize = 41;
const EDX: usize = 42;
const ECX: usize = 43;
const EAX: usize = 44;
const EBP: usize = 45;
const EIP: usize = 46;
const CS: usize = 47;
const FLAGS: usize = 48;
const ESP: usize = 49;
const SS: usize = 50;
/// `CONTEXT_CONTROL`, `CONTEXT_INTEGER` and `CONTEXT_SEGMENTS`.
const HAS_REGISTERS: u32 = 0x1_0007;
const HAS_FLOAT: u32 = 0x1_0008;

// The structure `EXCEPTION_RECORD`, in words.
const RECORD_WORDS: usize = 20;
const RECORD_CODE: u32 = 0;
const RECORD_FLAGS: u32 = 4;
const RECORD_ADDRESS: u32 = 12;
const MAX_PARAMETERS: u32 = 15;

const NONCONTINUABLE: u32 = 1;
const UNWINDING: u32 = 2;
const EXIT_UNWIND: u32 = 4;
const UNWIND_CODE: u32 = 0xC000_0027;

// What a handler of the game answers.
const CONTINUE_EXECUTION: u32 = 0;
const CONTINUE_SEARCH: u32 = 1;
const COLLIDED_UNWIND: u32 = 3;

/// What stays on the stack of the game while its handlers run.
#[repr(C)]
struct Pending {
    record: [u32; RECORD_WORDS],
    context: [u32; CONTEXT_WORDS],
}
const PENDING_SIZE: u32 = 4 * 199;
const _: () = assert!(size_of::<Pending>() == PENDING_SIZE as usize);
/// Stack that must remain for our own functions and for the handlers.
const ROOM: u32 = 0x4000;

/// The filter of `SetUnhandledExceptionFilter`.
static FILTER: AtomicU32 = AtomicU32::new(0);

/// Starts to receive the faults of the processor.
pub fn install() -> io::Result<()> {
    // SAFETY: `on_signal` only copies registers.
    unsafe { linux::handle_faults(on_signal) }
}

// The numbers after the instruction keep the functions different, so they never share an address.

/// `RaiseException(code, flags, parameter_count, parameters)`.
#[unsafe(naked)]
pub extern "stdcall" fn raise_exception(_code: u32, _flags: u32, _count: u32, _parameters: Address) {
    naked_asm!("ud2", ".byte 1")
}

/// Stops for a debugger, which here does not exist: the program receives a breakpoint, as with `RaiseException`.
#[unsafe(naked)]
pub extern "stdcall" fn debug_break() {
    naked_asm!("push 0", "push 0", "push 0", "push 0x80000003", "call {raise}", "ret", raise = sym raise_exception)
}

/// `RtlUnwind(target_frame, target_address, record, result)`.
#[unsafe(naked)]
pub extern "stdcall" fn rtl_unwind(_frame: u32, _address: u32, _record: Address, _result: u32) {
    naked_asm!("ud2", ".byte 2")
}

/// Continues the game with the registers of a `CONTEXT`.
#[unsafe(naked)]
extern "C" fn resume(_context: Address) -> ! {
    naked_asm!("ud2", ".byte 3")
}

fn address_of(function: *const ()) -> u32 {
    u32::try_from(function.addr()).unwrap_or_default()
}

unsafe extern "C" {
    static __executable_start: u8;
    static etext: u8;
}

/// Whether a signal stopped a thread in the code of the game, and not in ours nor in Linux.
pub fn is_in_game(context: *mut c_void) -> bool {
    /// Windows gives programs the addresses below this one; Linux has its own code above.
    const GAME_END: u32 = 0x8000_0000;
    // SAFETY: Linux gives a `ucontext_t`, where the registers are in this place, and it is ours until we return.
    let registers = unsafe { &*context.cast::<u32>().add(WORDS_BEFORE_REGISTERS).cast::<Registers>() };
    registers.fs & 0xFFFF == teb::game_selector() && registers.eip < GAME_END && !is_ours(registers.eip)
}

fn is_ours(instruction: u32) -> bool {
    let instruction = instruction as usize;
    (&raw const __executable_start).addr() <= instruction && instruction < (&raw const etext).addr()
}

extern "C" fn on_signal(_signal: i32, _information: *const c_void, context: *mut c_void) {
    const ALIGNMENT_CHECK: u32 = 17;
    const ALIGNMENT_FLAG: u32 = 0x4_0000;
    // SAFETY: Linux gives a `ucontext_t`, where the registers are in this place, and it is ours until we return.
    let registers = unsafe { &mut *context.cast::<u32>().add(WORDS_BEFORE_REGISTERS).cast::<Registers>() };
    if registers.trap == ALIGNMENT_CHECK && registers.flags & ALIGNMENT_FLAG != 0 {
        // Some games turn the flag on to tell a 486 from a 386, and leave it. Windows never checks the alignment, and
        // Linux does: without the flag, the same instruction runs again.
        registers.flags &= !ALIGNMENT_FLAG;
        return;
    }
    if let Some(instruction) = guest::recovery(registers.eip) {
        registers.eip = instruction;
        return;
    }
    if registers.fs & 0xFFFF != teb::game_selector() {
        // Not a thread of the game.
        redirect(registers, registers.esp - 0x100, our_failure, [registers.eip, registers.fault_address]);
        return;
    }
    if let Some(instruction) = fixes::continue_at(registers.eip, registers.ebx) {
        registers.eip = instruction;
        return;
    }
    if registers.eip == address_of(resume as *const ()) {
        // SAFETY: `resume` only receives the address of a whole CONTEXT, after its return address.
        let context = unsafe {
            let argument = std::ptr::with_exposed_provenance::<u32>(registers.esp as usize + 4);
            &*std::ptr::with_exposed_provenance::<[u32; CONTEXT_WORDS]>(argument.read() as usize)
        };
        restore(registers, context);
        return;
    }
    let (top, bottom) = (teb::get(teb::STACK_BASE), teb::get(teb::STACK_LIMIT));
    let place = registers.esp.wrapping_sub(PENDING_SIZE + 16) & !15;
    if registers.esp > top || registers.esp < bottom || place < bottom + ROOM {
        keep_stack(registers, bottom, top);
        // The game ends here, so its stack can be used again from the top.
        redirect(registers, top - 0x100, stack_failure, [registers.eip, registers.esp]);
        return;
    }
    let is_request = [raise_exception as *const (), rtl_unwind as *const ()].map(address_of).contains(&registers.eip);
    if is_ours(registers.eip) && !is_request {
        redirect(registers, place, our_failure, [registers.eip, registers.fault_address]);
        return;
    }
    let pending = Pending { record: [0; RECORD_WORDS], context: capture(registers) };
    // SAFETY: there is room, checked above, below everything that the game has on its stack.
    unsafe { std::ptr::with_exposed_provenance_mut::<Pending>(place as usize).write(describe(registers, pending)) };
    redirect(registers, place - 16, after_signal, [registers.eip, place]);
}

/// Copies the registers into a CONTEXT.
fn capture(registers: &mut Registers) -> [u32; CONTEXT_WORDS] {
    let mut context = [0; CONTEXT_WORDS];
    context[0] = HAS_REGISTERS;
    context[SEGMENTS..SEGMENTS + 4].copy_from_slice(&[registers.gs, registers.fs, registers.es, registers.ds]);
    context[EDI] = registers.edi;
    context[ESI] = registers.esi;
    context[EBX] = registers.ebx;
    context[EDX] = registers.edx;
    context[ECX] = registers.ecx;
    context[EAX] = registers.eax;
    context[EBP] = registers.ebp;
    context[EIP] = registers.eip;
    context[CS] = registers.cs;
    context[FLAGS] = registers.flags;
    context[ESP] = registers.esp;
    context[SS] = registers.ss;
    // SAFETY: when not null, it points to the state of the FPU in the same signal.
    if let Some(float) = unsafe { registers.float.as_mut() } {
        const STATUS_EXCEPTIONS: u32 = 0x80FF;
        context[0] |= HAS_FLOAT;
        context[FLOAT..FLOAT + FLOAT_WORDS].copy_from_slice(float);
        // The FPU repeats a pending exception at the next instruction, which would be in the handler.
        float[1] &= !STATUS_EXCEPTIONS;
    }
    context
}

/// Fills the record of a fault. For our own functions, `after_signal` does it.
fn describe(registers: &Registers, mut pending: Pending) -> Pending {
    const BREAKPOINT_TRAP: u32 = 3;
    // Linux tells the instruction after the breakpoint, and Windows the breakpoint itself.
    if registers.trap == BREAKPOINT_TRAP {
        pending.context[EIP] = pending.context[EIP].wrapping_sub(1);
    }
    let trap = Trap {
        number: registers.trap,
        error: registers.error,
        address: registers.fault_address,
        float_control: pending.context[FLOAT],
        float_status: pending.context[FLOAT + 1],
    };
    let exception = trap.describe();
    pending.record[0] = exception.code;
    pending.record[3] = pending.context[EIP];
    if let Some((is_write, address)) = exception.access {
        pending.record[4..7].copy_from_slice(&[2, u32::from(is_write), address]);
    }
    pending
}

/// Copies back what the CONTEXT says that it has. The segments stay: `gs` belongs to musl.
fn restore(registers: &mut Registers, context: &[u32; CONTEXT_WORDS]) {
    registers.edi = context[EDI];
    registers.esi = context[ESI];
    registers.ebx = context[EBX];
    registers.edx = context[EDX];
    registers.ecx = context[ECX];
    registers.eax = context[EAX];
    registers.ebp = context[EBP];
    registers.eip = context[EIP];
    registers.flags = context[FLAGS];
    registers.esp = context[ESP];
    // SAFETY: as in `capture`.
    if let Some(float) = unsafe { registers.float.as_mut() }
        && context[0] & HAS_FLOAT == HAS_FLOAT
    {
        float.copy_from_slice(&context[FLOAT..FLOAT + FLOAT_WORDS]);
    }
}

/// Makes the thread continue in one of our functions, as if it had been called.
fn redirect(registers: &mut Registers, stack: u32, function: extern "C" fn(u32, u32) -> !, arguments: [u32; 2]) {
    /// Single step and direction: a program may leave them on, and compiled code expects them off.
    const UNWANTED_FLAGS: u32 = 0x500;
    // SAFETY: the callers give free space in a stack that is in use.
    unsafe { std::ptr::with_exposed_provenance_mut::<[u32; 3]>(stack as usize).write([0, arguments[0], arguments[1]]) };
    registers.esp = stack;
    registers.eip = address_of(function as *const ());
    registers.flags &= !UNWANTED_FLAGS;
}

/// The game damaged its own stack or its list of handlers, and nothing can be delivered.
struct Damaged;

impl From<BadAddress> for Damaged {
    fn from(_: BadAddress) -> Self {
        Self
    }
}

/// Receives every exception, in the stack of the game. `pending` is the address of a `Pending`.
extern "C" fn after_signal(instruction: u32, pending: u32) -> ! {
    let record = Address(pending);
    let context = Address(pending + 4 * 20);
    let result = if instruction == address_of(raise_exception as *const ()) {
        raise(record, context)
    } else if instruction == address_of(rtl_unwind as *const ()) {
        unwind(record, context)
    } else {
        deliver(record, context)
    };
    match result {
        Ok(()) => resume(context),
        Err(Damaged) => stack_failure(instruction, pending),
    }
}

fn field(context: Address, index: usize) -> Result<Address, BadAddress> {
    context.after(u32::try_from(index * 4).map_err(|_| BadAddress)?)
}

/// Reads the four arguments of a function that faulted on its first instruction, and changes the context to be
/// the one after its return.
fn return_from_call(context: Address) -> Result<(u32, [u32; 4]), BadAddress> {
    let esp = field(context, ESP)?.read_u32()?;
    let mut values = [0; 5];
    for (offset, value) in (0..).step_by(4).zip(&mut values) {
        *value = Address(esp).after(offset)?.read_u32()?;
    }
    let [caller, arguments @ ..] = values;
    field(context, EIP)?.write_u32(caller)?;
    field(context, ESP)?.write_u32(esp + 20)?;
    Ok((caller, arguments))
}

fn raise(record: Address, context: Address) -> Result<(), Damaged> {
    let (caller, [code, flags, count, parameters]) = return_from_call(context)?;
    let count = if parameters == 0 { 0 } else { count.min(MAX_PARAMETERS) };
    for (offset, value) in
        [(RECORD_CODE, code), (RECORD_FLAGS, flags & NONCONTINUABLE), (8, 0), (RECORD_ADDRESS, caller)]
    {
        record.after(offset)?.write_u32(value)?;
    }
    record.after(16)?.write_u32(count)?;
    for index in 0..count {
        let value = Address(parameters).after(index * 4)?.read_u32()?;
        record.after(20 + index * 4)?.write_u32(value)?;
    }
    deliver(record, context)
}

thread_local! {
    /// The record and the context of the exception that the handlers are being asked about.
    static DELIVERED: Cell<Option<(Address, Address)>> = const { Cell::new(None) };
}

/// Offers the exception to each handler, from the newest. Returns when the game must continue.
fn deliver(record: Address, context: Address) -> Result<(), Damaged> {
    let outer = DELIVERED.replace(Some((record, context)));
    let mut frame = teb::get(teb::HANDLERS);
    while frame != teb::NO_HANDLER {
        let (next, handler) = read_frame(frame)?;
        match call_handler(handler, record, frame, context).0 {
            CONTINUE_EXECUTION => {
                DELIVERED.set(outer);
                add_handled(record, None);
                return check_continuable(record);
            }
            CONTINUE_SEARCH => frame = next,
            _ => return Err(Damaged),
        }
    }
    let mut pointers = [record.0, context.0];
    let pointers = Address(address_of((&raw mut pointers).cast()));
    match unhandled(pointers) {
        CONTINUE_GAME => {
            DELIVERED.set(outer);
            check_continuable(record)
        }
        _ => report::end(record.after(RECORD_CODE)?.read_u32()?),
    }
}

fn check_continuable(record: Address) -> Result<(), Damaged> {
    let flags = record.after(RECORD_FLAGS)?.read_u32()?;
    if flags & NONCONTINUABLE == 0 { Ok(()) } else { Err(Damaged) }
}

/// Reads a frame of the list: the next one and the handler. All of them must be in the stack.
fn read_frame(frame: u32) -> Result<(u32, u32), Damaged> {
    let stack = teb::get(teb::STACK_LIMIT)..teb::get(teb::STACK_BASE) - 7;
    if !frame.is_multiple_of(4) || !stack.contains(&frame) {
        return Err(Damaged);
    }
    let next = Address(frame).read_u32()?;
    // The list goes from the newest frame to the oldest; anything else could never end.
    if next <= frame {
        return Err(Damaged);
    }
    Ok((next, Address(frame).after(4)?.read_u32()?))
}

/// The handler of our own frames, which wants no exception.
extern "C" fn pass_on(_record: u32, _frame: u32, _context: u32, _other: u32) -> u32 {
    CONTINUE_SEARCH
}

/// Returns the answer of the handler and the frame that it may have written.
fn call_handler(handler: u32, record: Address, frame: u32, context: Address) -> (u32, u32) {
    let mut other_frame = 0u32;
    let other = address_of((&raw mut other_frame).cast());
    // As in Windows, the newest frame is one of the system, and not one of the game: the C++ library changes the next
    // one of whatever it finds there.
    let handlers = teb::get(teb::HANDLERS);
    let mut link = [handlers, address_of(pass_on as *const ())];
    teb::set(teb::HANDLERS, address_of((&raw mut link).cast()));
    let answer = call_game(handler, [record.0, frame, context.0, other]);
    // As in Windows, the list goes on after the newest frame that is there now. A handler of Delphi that raises the same
    // exception again answers from the frame that it unwound to: the ones before it are done, and must not run again.
    let newest = teb::get(teb::HANDLERS);
    let next = if newest == teb::NO_HANDLER { None } else { Address(newest).read_u32().ok() };
    teb::set(teb::HANDLERS, next.unwrap_or(handlers));
    // SAFETY: the variable is alive; the game wrote it through its address.
    (answer, unsafe { (&raw const other_frame).read_volatile() })
}

/// Tells the handlers that their functions are being abandoned, up to the frame of the one that will continue.
fn unwind(own_record: Address, context: Address) -> Result<(), Damaged> {
    let (caller, [target, _, given_record, result]) = return_from_call(context)?;
    field(context, EAX)?.write_u32(result)?;
    // This is the end of the search: a handler wants the exception. The `__except` of C gives no record, and neither
    // does `longjmp`, which comes with no exception.
    // One that is below in the stack is over: its handler left in some other way.
    let delivered = DELIVERED.take().filter(|(record, _)| record.0 > own_record.0);
    if given_record != 0 {
        add_handled(Address(given_record), delivered.map(|(_, context)| context));
    } else if let Some((record, context)) = delivered {
        add_handled(record, Some(context));
    }
    let record = if given_record == 0 {
        own_record.write(&[0; 4 * RECORD_WORDS])?;
        own_record.after(RECORD_CODE)?.write_u32(UNWIND_CODE)?;
        own_record.after(RECORD_ADDRESS)?.write_u32(caller)?;
        own_record
    } else {
        Address(given_record)
    };
    let flags = record.after(RECORD_FLAGS)?;
    let exit = if target == 0 { EXIT_UNWIND } else { 0 };
    flags.write_u32(flags.read_u32()? | UNWINDING | exit)?;

    let mut frame = teb::get(teb::HANDLERS);
    while frame != teb::NO_HANDLER && frame != target {
        if target != 0 && target < frame {
            return Err(Damaged);
        }
        let (mut next, handler) = read_frame(frame)?;
        match call_handler(handler, record, frame, context) {
            (CONTINUE_SEARCH, _) => {}
            // The handler was itself in the middle of an unwind, which had already reached this other frame.
            (COLLIDED_UNWIND, other) if other >= frame => next = read_frame(other)?.0,
            _ => return Err(Damaged),
        }
        teb::set(teb::HANDLERS, next);
        frame = next;
    }
    Ok(())
}

/// Answer of a filter: continue the game where it was.
const CONTINUE_GAME: i32 = -1;
/// Answer of a filter: end the game.
const EXECUTE_HANDLER: i32 = 1;

/// `SetUnhandledExceptionFilter`: returns the previous one.
pub fn set_filter(filter: u32) -> u32 {
    FILTER.swap(filter, Ordering::Relaxed)
}

/// What to do when no handler wants an exception: asks the filter of the game or, without one, explains it to the user.
pub fn unhandled(pointers: Address) -> i32 {
    let filter = FILTER.load(Ordering::Relaxed);
    if filter != 0 {
        let answer = call_game(filter, [pointers.0]).cast_signed();
        if answer != 0 {
            return answer;
        }
    }
    if let Ok(trace) = trace_of(pointers) {
        report::add_trace(trace);
    }
    match pointers.read_u32().and_then(|record| explain(Address(record))) {
        Ok(text) => report::fail(&format!("the program failed: {text}")),
        Err(BadAddress) => report::fail("the program failed, and did not say why"),
    }
    EXECUTE_HANDLER
}

/// Keeps for the report an error that the program handled: the one that ends it later may come from there. With the
/// context, a use of invalid memory is told as the errors that end a program are, because the program abandoned what
/// it was doing.
fn add_handled(record: Address, context: Option<Address>) {
    let Ok(text) = explain(record) else { return };
    let report = &state::get().report;
    report.add_handled(&text);
    let is_access = record.after(RECORD_CODE).and_then(Address::read_u32) == Ok(code::ACCESS_VIOLATION);
    let Some(context) = context.filter(|_| is_access) else { return };
    if let Ok(instruction) = field(context, EIP).and_then(Address::read_u32)
        && report.is_first_hidden(instruction)
    {
        let mut pointers = [record.0, context.0];
        if let Ok(trace) = trace_of(Address(address_of((&raw mut pointers).cast()))) {
            report.add_hidden(text, trace);
        }
    }
}

fn explain(record: Address) -> Result<String, BadAddress> {
    let code = record.after(RECORD_CODE)?.read_u32()?;
    let address = record.after(RECORD_ADDRESS)?.read_u32()?;
    let mut text = format!("{} ({code:#010x}) at {address:#010x}", exception::name(code));
    if code == code::ACCESS_VIOLATION {
        let kind = if record.after(20)?.read_u32()? == 0 { "reading" } else { "writing" };
        text += &format!(", {kind} {:#010x}", record.after(24)?.read_u32()?);
    }
    Ok(text)
}

/// What the stack had when it was found damaged, which is read after it is in use again: 64 KiB.
static STACK: [AtomicU32; 0x4000] = [const { AtomicU32::new(0) }; 0x4000];
/// `eip`, `esp`, `ebp`, `eax`, `ebx`, `ecx`, `edx`, `esi` and `edi` at that moment.
static REGISTERS: [AtomicU32; 9] = [const { AtomicU32::new(0) }; 9];

/// Copies the last part of the stack, from inside of the signal. It is where the game was, even when `esp` is wrong.
fn keep_stack(registers: &Registers, bottom: u32, top: u32) {
    let start = top.saturating_sub(4 * 0x4000).max(bottom);
    for (word, address) in STACK.iter().zip((start..top).step_by(4)) {
        // SAFETY: between its limits the stack is always there, and its words are aligned.
        word.store(unsafe { std::ptr::with_exposed_provenance::<u32>(address as usize).read() }, Ordering::Relaxed);
    }
    let values = [
        registers.eip,
        registers.esp,
        registers.ebp,
        registers.eax,
        registers.ebx,
        registers.ecx,
        registers.edx,
        registers.esi,
        registers.edi,
    ];
    for (place, value) in REGISTERS.iter().zip(values) {
        place.store(value, Ordering::Relaxed);
    }
}

/// Whether a call ends right before this address, as with the ones that a function returns to.
fn is_after_call(address: u32) -> bool {
    let Some(start) = address.checked_sub(7).filter(|start| *start >= 0x1_0000) else { return false };
    let mut bytes = [0; 7];
    if is_ours(address) || Address(start).read(&mut bytes).is_err() {
        return false;
    }
    // `call` to a place, or to what a register or the memory has: `ff /2`, with from two to seven bytes.
    let is_indirect = |at: usize, seconds: &dyn Fn(u8) -> bool| bytes[at] == 0xFF && seconds(bytes[at + 1]);
    bytes[2] == 0xE8
        || is_indirect(5, &|second| matches!(second, 0xD0..=0xD7 | 0x10..=0x13 | 0x16 | 0x17))
        || is_indirect(4, &|second| matches!(second, 0x50..=0x57))
        || is_indirect(3, &|second| second == 0x54)
        || is_indirect(1, &|second| matches!(second, 0x15 | 0x90..=0x97))
        || is_indirect(0, &|second| second == 0x94)
}

/// Of the addresses that a function may return to, how many are told.
const MOST_CALLERS: usize = 100;

/// The registers of an exception, and the addresses that a function may return to, from the newest.
fn trace_of(pointers: Address) -> Result<Vec<String>, BadAddress> {
    let context = Address(pointers.after(4)?.read_u32()?);
    let register = |word: usize| context.after(4 * u32::try_from(word).map_err(|_| BadAddress)?)?.read_u32();
    let esp = register(ESP)?;
    let values = [
        register(EIP)?,
        esp,
        register(EBP)?,
        register(EAX)?,
        register(EBX)?,
        register(ECX)?,
        register(EDX)?,
        register(ESI)?,
        register(EDI)?,
    ];
    let top = teb::get(teb::STACK_BASE).min(esp.saturating_add(0x1_0000));
    let words =
        (esp..top).step_by(4).map_while(|address| Some(((address - esp) as usize, Address(address).read_u32().ok()?)));
    let callers: Vec<_> = words.filter_map(caller).take(MOST_CALLERS).collect();
    Ok(told(values, &callers))
}

/// What a word of the stack tells, when a function may return to it.
fn caller((at, word): (usize, u32)) -> Option<(usize, u32)> {
    is_after_call(word).then_some((at, word))
}

/// The registers and each address of the kept stack that a function may return to, from the newest.
fn trace() -> Vec<String> {
    let values @ [eip, esp, ..] = REGISTERS.each_ref().map(|place| place.load(Ordering::Relaxed));
    // The stack was only kept if it was the one found damaged, and not the list of handlers.
    if [eip, esp] == [0, 0] {
        return Vec::new();
    }
    let words = STACK.iter().enumerate().map(|(at, word)| (at * 4, word.load(Ordering::Relaxed)));
    let mut callers: Vec<_> = words.filter_map(caller).collect();
    callers.drain(..callers.len().saturating_sub(MOST_CALLERS));
    told(values, &callers)
}

fn told(values: [u32; 9], callers: &[(usize, u32)]) -> Vec<String> {
    const NAMES: [&str; 9] = ["eip", "esp", "ebp", "eax", "ebx", "ecx", "edx", "esi", "edi"];
    let places = report::attempt(|| state::get().try_modules()).map(|modules| modules.places()).unwrap_or_default();
    let registers = NAMES.iter().zip(values);
    let mut lines =
        vec![registers.clone().map(|(name, value)| format!("{name} {value:08x}")).collect::<Vec<_>>().join("  ")];
    lines.extend(callers.iter().map(|(at, word)| format!("+{at:04x}: {word:08x}{}", places.tell(*word))));
    for (name, value) in registers {
        // The code before the instruction is also told, and more of the stack.
        let (start, size) = match *name {
            "eip" => (value.saturating_sub(0x20), 0x40),
            "esp" => (value, 0x100),
            _ => (value, 0x40),
        };
        let memory = memory_at(start & !3, size);
        if !memory.is_empty() {
            lines.push(format!("Memory at {name}:{}", places.tell(value)));
            lines.extend(memory);
        }
    }
    lines
}

/// The memory of the game, 16 bytes in each line, as numbers and as text. It ends where there is no memory.
fn memory_at(start: u32, size: u32) -> Vec<String> {
    let line = |at: u32| {
        let address = Address(start).after(at).ok()?;
        let mut bytes = [0; 16];
        address.read(&mut bytes).ok()?;
        let (words, _) = bytes.as_chunks::<4>();
        let words: Vec<String> = words.iter().map(|word| format!("{:08x}", u32::from_le_bytes(*word))).collect();
        let text: String =
            bytes.iter().map(|&byte| if matches!(byte, 0x20..=0x7E) { char::from(byte) } else { '.' }).collect();
        Some(format!("  {:08x}: {}  {text}", address.0, words.join(" ")))
    };
    (0..size).step_by(16).map_while(line).collect()
}

extern "C" fn stack_failure(instruction: u32, stack: u32) -> ! {
    report::add_trace(trace());
    report::fail(&format!(
        "the program failed at {instruction:#010x}: its stack is full or damaged (at {stack:#010x})"
    ));
    report::end(1)
}

extern "C" fn our_failure(instruction: u32, address: u32) -> ! {
    report::fail(&format!("internal error at {instruction:#010x}, using the address {address:#010x}"));
    report::end(1)
}
