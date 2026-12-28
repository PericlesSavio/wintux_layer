//! Exceptions, handled in the two ways that compilers use: fixing and continuing, or leaving to another place.

#![no_std]
#![no_main]

mod windows;
use core::arch::{asm, global_asm};
use core::ptr::{null, read_volatile, write_volatile};
use windows::*;

const CONTINUE_EXECUTION: u32 = 0;
const CONTINUE_SEARCH: u32 = 1;

// Positions in CONTEXT, in words.
const CONTROL: usize = 7;
const STATUS: usize = 8;
const EBX: usize = 41;
const EAX: usize = 44;
const EIP: usize = 46;

/// What the last handler saw.
static mut SEEN: [u32; 7] = [0; 7];
static mut UNWOUND: u32 = 0;

fn seen(index: usize) -> u32 {
    // SAFETY: a single thread uses it.
    unsafe { read_volatile((&raw const SEEN).cast::<u32>().add(index)) }
}

type Handler = unsafe extern "C" fn(*mut u32, u32, *mut u32, u32) -> u32;

// `guarded(function, handler)` calls the function with the handler registered, and returns what it returns.
// `catching(function, argument)` does the same with a handler that, for any exception, unwinds the stack and makes
// `catching` return the code of the exception, as `__try { } __except (1) { }` does. EBX, ESI and EDI must survive.
global_asm!(
    ".globl _guarded",
    "_guarded:",
    "push ebp",
    "mov ebp, esp",
    "push [ebp + 12]",
    "push fs:[0]",
    "mov fs:[0], esp",
    "call [ebp + 8]",
    "pop fs:[0]",
    "leave",
    "ret",
    ".globl _catching",
    "_catching:",
    "push ebp",
    "mov ebp, esp",
    "push ebx",
    "push esi",
    "push edi",
    "push ebp",
    "lea eax, [_catcher]",
    "push eax",
    "push fs:[0]",
    "mov fs:[0], esp",
    "push [ebp + 12]",
    "call [ebp + 8]",
    "_caught:",
    "mov esp, fs:[0]",
    "pop fs:[0]",
    "lea esp, [ebp - 12]",
    "pop edi",
    "pop esi",
    "pop ebx",
    "pop ebp",
    "ret",
    // The handler. It ignores the calls made during an unwind.
    "_catcher:",
    "mov eax, [esp + 4]",
    "test dword ptr [eax + 4], 6",
    "jz 2f",
    "mov eax, 1",
    "ret",
    "2:",
    "mov ebx, [eax]",
    "mov esi, [esp + 8]",
    "push 0x1234",
    "push eax",
    "lea ecx, [_unwound]",
    "push ecx",
    "push esi",
    "call _unwind",
    "_unwound:",
    "cmp eax, 0x1234",
    "jne 4f",
    "mov eax, ebx",
    "mov ebp, [esi + 8]",
    "jmp _caught",
    "4:",
    "ud2",
);

unsafe extern "C" {
    fn guarded(function: extern "C" fn(), handler: Handler);
    fn catching(function: extern "C" fn(u32), argument: u32) -> u32;
}

global_asm!(".globl _unwind", "_unwind:", "jmp dword ptr [_unwind_address]");

#[unsafe(no_mangle)]
static mut unwind_address: usize = 0;

unsafe fn remember(record: *mut u32) {
    for (index, word) in [0, 1, 3, 4, 5, 6, 7].into_iter().enumerate() {
        // SAFETY: the record has 20 words and SEEN has 7.
        unsafe { (&raw mut SEEN).cast::<u32>().add(index).write_volatile(*record.add(word)) };
    }
}

/// Continues after the instruction, of `EBX` bytes, with 77 in EAX.
unsafe extern "C" fn skip(record: *mut u32, frame: u32, context: *mut u32, _: u32) -> u32 {
    // SAFETY: Windows gives both structures.
    unsafe {
        // Repeats a pending float exception, if there is one: the handler must be able to use the FPU.
        asm!("fwait");
        remember(record);
        // The C++ library changes what the newest frame has after it, which must not be the one of this handler.
        let newest: *const u32;
        asm!("mov {}, fs:[0]", out(reg) newest);
        check("frame of the system", newest.addr() < frame as usize && *newest == frame);
        check("address of the exception", *context.add(EIP) == seen(2));
        *context.add(EIP) += *context.add(EBX);
        *context.add(EAX) = 77;
        // No float exception stays pending, and none is wanted.
        *context.add(STATUS) &= !0x80FF;
        *context.add(CONTROL) |= 0x3F;
    }
    CONTINUE_EXECUTION
}

unsafe extern "C" fn ignore(record: *mut u32, _: u32, _: *mut u32, _: u32) -> u32 {
    // SAFETY: Windows gives the record.
    unsafe {
        if *record.add(1) & 2 != 0 {
            write_volatile(&raw mut UNWOUND, read_volatile(&raw const UNWOUND) + 1);
        }
    }
    CONTINUE_SEARCH
}

/// Unwinds to its own frame and then does not handle the exception, as the handlers of Delphi that raise it again.
unsafe extern "C" fn pass_after_unwinding(record: *mut u32, frame: u32, _: *mut u32, _: u32) -> u32 {
    // SAFETY: Windows gives the record and the frame, which is still in the stack.
    unsafe {
        if *record.add(1) & 6 == 0 {
            RtlUnwind(frame, 0, record, 0);
            // The exception itself is not an unwind for the handlers that come next.
            *record.add(1) &= !6;
        }
    }
    CONTINUE_SEARCH
}

extern "C" fn write_and_pass(address: u32) {
    extern "C" fn inner() {
        extern "C" fn innermost() {
            write_to(0x30);
        }
        // SAFETY: the handler has the right type.
        unsafe { guarded(innermost, ignore) };
    }
    check("argument of the second", address == 6);
    // SAFETY: the handler has the right type.
    unsafe { guarded(inner, pass_after_unwinding) };
}

/// Runs one instruction that fails, with its size in EBX, and checks that the rest of the registers survived.
macro_rules! failing {
    ($name:literal, $size:literal, $eax:expr, $ecx:expr, $($code:literal),+) => {{
        extern "C" fn body() {
            let (mut eax, mut ecx, mut edx): (u32, u32, u32) = ($eax, $ecx, 0);
            let kept: u32;
            // SAFETY: the handler skips the instruction.
            unsafe {
                asm!(
                    "push ebx", "push esi", "mov ebx, {size}", "mov esi, 0x5151", "std",
                    $($code,)+
                    "pushfd", "cld", "pop edi", "and edi, 0x400", "add edi, esi", "add edi, ebx",
                    "pop esi", "pop ebx",
                    size = const $size, out("edi") kept,
                    inout("eax") eax, inout("ecx") ecx, inout("edx") edx,
                );
            }
            check(concat!($name, ": registers"), kept == 0x400 + 0x5151 + $size && eax == 77);
            check(concat!($name, ": others"), ecx == $ecx && edx == 0);
        }
        guarded(body, skip);
        seen(0)
    }};
}

extern "C" fn write_to(address: u32) {
    // SAFETY: none: it fails on purpose.
    unsafe { asm!("mov dword ptr [{0:e}], 1", in(reg) address) };
}

extern "C" fn write_with_handlers(address: u32) {
    extern "C" fn inner() {
        extern "C" fn innermost() {
            write_to(0x30);
        }
        // SAFETY: the handler has the right type.
        unsafe { guarded(innermost, ignore) };
    }
    check("argument", address == 5);
    // SAFETY: the handler has the right type.
    unsafe { guarded(inner, ignore) };
}

extern "C" fn raise(code: u32) {
    // SAFETY: the parameters are three valid numbers.
    unsafe { RaiseException(code, 0, 3, [11, 22, 33].as_ptr()) };
}

extern "C" fn raise_final(code: u32) {
    // SAFETY: there are no parameters.
    unsafe { RaiseException(code, 1, 0, null()) };
}

extern "C" fn catch_inside(code: u32) {
    // SAFETY: the function takes a number.
    let caught = unsafe { catching(raise, code + 1) };
    check("inner handler", caught == code + 1);
    raise(code);
}

extern "C" fn call_nothing(_: u32) {
    // SAFETY: none: it fails on purpose.
    unsafe { asm!("xor eax, eax", "call eax", out("eax") _, clobber_abi("C")) };
}

extern "C" fn return_from_raise() {
    unsafe extern "C" fn accept(record: *mut u32, _: u32, _: *mut u32, _: u32) -> u32 {
        // SAFETY: Windows gives the record.
        unsafe { remember(record) };
        CONTINUE_EXECUTION
    }
    extern "C" fn body() {
        raise(0xE000_0001);
    }
    // SAFETY: the handler has the right type.
    unsafe { guarded(body, accept) };
}

extern "stdcall" fn fail_in_thread(_: u32) -> u32 {
    // SAFETY: the function takes a number.
    unsafe { catching(write_to, 0x40) }
}

extern "stdcall" fn filter(pointers: *const [*mut u32; 2]) -> i32 {
    // SAFETY: Windows gives both structures.
    unsafe {
        let [record, _] = *pointers;
        check("code in the filter", *record == 0xE000_0009);
    }
    print(b"ok");
    finish(3)
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: the failures are expected and handled.
    unsafe {
        unwind_address = RtlUnwind as *const () as usize;

        // The flag of alignment checks, left on as some games do, changes nothing, in the game or in Windows.
        let bytes = [1u8, 2, 3, 4, 5, 6, 7, 8];
        let read: u32;
        asm!("pushfd", "or dword ptr [esp], 0x40000", "popfd", "mov {read}, [{at}]", at = in(reg) bytes.as_ptr().add(1),
            read = out(reg) read);
        let mut folder = [0u8; 300];
        let written = GetCurrentDirectoryA(299, folder.as_mut_ptr().add(1));
        check("alignment is never checked", read == 0x0504_0302 && written > 2 && folder[2] == b':');
        check("read", failing!("read", 2, 0x20, 0, "mov eax, [eax]") == 0xC000_0005);
        check("details of the read", seen(3) == 2 && seen(4) == 0 && seen(5) == 0x20);
        check("write", failing!("write", 2, 0x24, 5, "mov [eax], ecx") == 0xC000_0005);
        check("details of the write", seen(4) == 1 && seen(5) == 0x24);
        check("division", failing!("division", 2, 9, 0, "div ecx") == 0xC000_0094);
        check("illegal", failing!("illegal", 2, 0, 0, "ud2") == 0xC000_001D);
        check("breakpoint", failing!("breakpoint", 1, 0, 0, "int3") == 0x8000_0003);
        check("privileged", failing!("privileged", 1, 0, 0, "hlt") == 0xC000_0005 && seen(5) == u32::MAX);
        let mut wants_divide = 0x27Bu32;
        asm!("fninit", "fldcw [{0:e}]", "fld1", "fldz", "fdivp st(1), st", in(reg) &raw mut wants_divide);
        check("float", failing!("float", 1, 0, 0, "fwait") == 0xC000_008E);
        asm!("fninit");

        check("leave a function", catching(write_to, 0x28) == 0xC000_0005);
        check("no handler was called for that", read_volatile(&raw const UNWOUND) == 0);
        check("leave three functions", catching(write_with_handlers, 5) == 0xC000_0005);
        check("both handlers were told", read_volatile(&raw const UNWOUND) == 2);
        check("leave after another unwind", catching(write_and_pass, 6) == 0xC000_0005);
        check("the first handler was told once", read_volatile(&raw const UNWOUND) == 3);
        check("call to nothing", catching(call_nothing, 0) == 0xC000_0005);
        check("raise", catching(raise, 0xE06D_7363) == 0xE06D_7363);
        check("raise that cannot continue", catching(raise_final, 0xE000_0002) == 0xE000_0002);
        check("handler inside handler", catching(catch_inside, 0xE000_0003) == 0xE000_0003);
        return_from_raise();
        check("parameters", seen(0) == 0xE000_0001 && seen(3) == 3 && [seen(4), seen(5), seen(6)] == [11, 22, 33]);
        for _ in 0..10_000 {
            check("many times", catching(raise, 0xE000_0004) == 0xE000_0004);
        }

        let thread = CreateThread(0, 0, fail_in_thread, 0, 0, core::ptr::null_mut());
        let mut code = 0;
        WaitForSingleObject(thread, u32::MAX);
        check("in another thread", GetExitCodeThread(thread, &mut code) != 0 && code == 0xC000_0005);

        check("first filter", SetUnhandledExceptionFilter(Some(filter)) == 0);
        check("list as it was", {
            let list: u32;
            asm!("mov {0:e}, fs:[0]", out(reg) list);
            list == u32::MAX
        });
        RaiseException(0xE000_0009, 0, 0, null());
    }
    finish(1)
}
