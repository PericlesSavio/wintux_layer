//! Crash reports: when the program (or this layer) stops because of an error, writes what is known about it to a
//! file in `~/.local/state`, in the folder of `host::name`, and to the standard error output.

use crate::cpu::journal;
use crate::cpu::ldt;
use crate::cpu::trans;
use std::ffi::c_void;
use std::fmt::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// musl's `struct sigaction` on i386.
#[repr(C)]
pub(super) struct SigAction {
    pub(super) handler: extern "C" fn(i32, *const u8, *const u32),
    pub(super) mask: [u32; 32],
    pub(super) flags: i32,
    pub(super) restorer: usize,
}

#[repr(C)]
struct StackT {
    sp: *mut c_void,
    flags: i32,
    size: usize,
}

unsafe extern "C" {
    pub(super) fn sigaction(sig: i32, act: *const SigAction, old: *mut c_void) -> i32;
    fn sigaltstack(ss: *const StackT, old: *mut StackT) -> i32;
    fn mmap(addr: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut c_void;
    fn alarm(seconds: u32) -> u32;
    fn sigprocmask(how: i32, set: *const [u32; 32], old: *mut [u32; 32]) -> i32;
    fn time(t: *mut i64) -> i64;
    fn localtime_r(t: *const i64, tm: *mut [i32; 16]) -> *mut c_void;
}

pub(super) const SA_ONSTACK: i32 = 0x0800_0000;
pub(super) const SA_SIGINFO: i32 = 4;
pub(super) const SA_RESTART: i32 = 0x1000_0000;
const SIGUSR1: i32 = 10;

/// Path of the program, for the report.
static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// Registers of the 16-bit code when it stopped.
#[derive(Clone, Copy)]
pub struct Position {
    pub cs: u16,
    pub ip: u16,
    pub ss: u16,
    pub sp: u16,
    pub bp: u16,
}

fn word(sel: u16, off: u16) -> Option<u16> {
    let seg = ldt::lookup(sel)?;
    ((off as u32) < seg.limit)
        .then(|| unsafe { std::ptr::read_unaligned((seg.base + off as u32) as usize as *const u16) })
}

fn dump(sel: u16, off: u16, len: u16) -> String {
    let limit = ldt::lookup(sel).map_or(0, |s| s.limit);
    let base = ldt::linear(sel, 0).unwrap_or(0);
    let bytes = (off as u32..off as u32 + len as u32).take_while(|o| *o <= limit && base != 0);
    bytes.map(|o| format!("{:02x}", unsafe { *((base + o) as usize as *const u8) })).collect::<Vec<_>>().join(" ")
}

/// The code around the error, the stack and the functions of the program that were running.
fn program_state(p: &Position) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "\nstopped at {}", journal::place(p.cs, p.ip));
    let _ = writeln!(o, "  code before: {}", dump(p.cs, p.ip.saturating_sub(32), p.ip.min(32)));
    let _ = writeln!(o, "  code here:   {}", dump(p.cs, p.ip, 16));
    let _ = writeln!(o, "  stack at {:04x}:{:04x}: {}", p.ss, p.sp, dump(p.ss, p.sp, 64));
    if let Some((used, size)) = crate::stack_use(p.sp) {
        let _ = writeln!(
            o,
            "  stack in use: {used} of {size} bytes{}",
            if used < 0 || used > size as i32 { " - STACK OVERFLOW" } else { "" }
        );
    }
    let _ =
        writeln!(o, "\ncalled from (innermost first; the words after each one are its arguments, the last one first):");
    let (mut cs, mut bp) = (p.cs, p.bp);
    for _ in 0..40 {
        // [bp] = the caller's bp, odd in far functions; then the return address and the arguments
        let (Some(saved), Some(ip)) = (word(p.ss, bp), word(p.ss, bp.wrapping_add(2))) else { break };
        let far = saved & 1 != 0;
        if far {
            let Some(c) = word(p.ss, bp.wrapping_add(4)) else { break };
            cs = c;
        }
        if trans::is_thunk(cs) {
            let _ = writeln!(o, "  {} (window procedure or other function called by Windows)", super::name());
            break;
        }
        if ldt::lookup(cs).is_none_or(|s| s.kind != ldt::Kind::Code16) {
            break;
        }
        let args = bp.wrapping_add(if far { 6 } else { 4 });
        let words: Vec<String> =
            (0..6).filter_map(|i| word(p.ss, args.wrapping_add(i * 2))).map(|w| format!("{w:04x}")).collect();
        let _ = writeln!(o, "  {}  [bp={bp:04x}] {}", journal::place(cs, ip), words.join(" "));
        let next = saved & !1;
        if next <= bp {
            break; // the stack grows down: a caller is always above
        }
        bp = next;
    }
    o
}

fn timestamp() -> [i32; 6] {
    let mut tm = [0; 16];
    unsafe {
        let t = time(std::ptr::null_mut());
        localtime_r(&t, &mut tm);
    }
    [tm[5] + 1900, tm[4] + 1, tm[3], tm[2], tm[1], tm[0]]
}

fn folder() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("XDG_STATE_HOME").or_else(|| var("HOME").map(|h| h.join(".local/state"))).map(|d| d.join(super::name()))
}

/// Writes the report. In capture mode (`--shot`) it goes only to the standard error output.
pub fn report(reason: &str, details: &str, position: Option<Position>) {
    // if the error happened with a lock held, the report would wait for it forever
    unsafe { alarm(5) };
    let [y, mo, d, h, mi, s] = timestamp();
    let program = PROGRAM.get().cloned().unwrap_or_default();
    let mut text = format!(
        "{} {} - {y}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}\nprogram: {}\nerror: {reason}\n{details}",
        super::name(),
        env!("CARGO_PKG_VERSION"),
        program.display()
    );
    eprintln!("\n{text}");
    if let Some(p) = position {
        let state = program_state(&p);
        eprintln!("{state}");
        text += &state;
    }
    let journal = journal::report();
    if crate::gui::user::shot_mode() {
        eprintln!("{journal}");
        return;
    }
    text += &journal;
    let Some(dir) = folder() else { return };
    let name = program.file_stem().map_or("program".into(), |n| n.to_string_lossy().into_owned());
    let file = dir.join(format!("{name}-{y}{mo:02}{d:02}-{h:02}{mi:02}{s:02}.txt"));
    match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, text)) {
        Ok(()) => eprintln!("{}: report saved to {}", super::name(), file.display()),
        Err(e) => eprintln!("{}: {}: {e}", super::name(), file.display()),
    }
}

/// Instructions that only the machine's owner may run, such as the ones of ports: besides the VGA there are no
/// devices, so nothing is written and everything read is ones. Returns the length of the instruction, if it is one of them.
fn machine_instruction(op: u8, next: u8, g: &mut [u32]) -> Option<u32> {
    let (op, wide, prefix) = if op == 0x66 { (next, true, 1) } else { (op, false, 0) };
    match op {
        0xE4 if matches!(next, 0x40..=0x42) => {
            // the counters of the clock go down without stopping, and programs wait for them
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            g[11] = g[11] & !0xFF | COUNTER.fetch_sub(7, Ordering::Relaxed) & 0xFF;
        }
        0xE4 | 0xEC => g[11] |= 0xFF,
        0xE5 | 0xED => g[11] |= if wide { u32::MAX } else { 0xFFFF },
        0xE6 | 0xE7 | 0xEE | 0xEF | 0xFA | 0xFB => {}
        0x6E | 0x6F => {
            // OUTS goes on to the next byte. SimFarm runs one by mistake: its disc has a wrong bit in the code, and
            // Windows does not mind
            const BACKWARDS: u32 = 0x400;
            let size: u16 = if op == 0x6E { 1 } else { 2 << prefix };
            let step = if g[16] & BACKWARDS != 0 { size.wrapping_neg() } else { size };
            g[5] = g[5] & 0xFFFF_0000 | (g[5] as u16).wrapping_add(step) as u32;
        }
        _ => return None,
    }
    Some(prefix + if matches!(op, 0xE4..=0xE7) { 2 } else { 1 })
}

/// Programs made to run with or without a coprocessor have interrupts 34h to 3Dh in the place of its instructions:
/// a WAIT and the first byte of the instruction, with a prefix of segment in 3Ch, or a WAIT alone in 3Dh.
unsafe fn restore_coprocessor(at: u32) {
    const WAIT: u8 = 0x9B;
    const NOP: u8 = 0x90;
    let code = unsafe { std::slice::from_raw_parts_mut(at as usize as *mut u8, 3) };
    match code[1] {
        0x3D => code[..2].copy_from_slice(&[NOP, WAIT]),
        0x3C => {
            let segment = [0x3E, 0x36, 0x2E, 0x26][(code[2] >> 6) as usize]; // DS, SS, CS, ES
            code.copy_from_slice(&[WAIT, segment, 0xD8 | code[2] & 7]);
        }
        n => code[..2].copy_from_slice(&[WAIT, 0xD8 + (n - 0x34)]),
    }
}

/// MOV ES or DS, register, with 40h: the data of the BIOS, that programs of Windows 3.0 read to see the keyboard and
/// the clock.
fn load_bios_segment(operands: u8, g: &mut [u32]) -> bool {
    static DATA: OnceLock<Option<(u32, u16)>> = OnceLock::new();
    const REGISTERS: [usize; 8] = [11, 10, 9, 8, 7, 6, 5, 4]; // AX CX DX BX SP BP SI DI
    let target = match operands >> 3 {
        0b11000 => 2, // ES
        0b11011 => 3, // DS
        _ => return false,
    };
    if g[REGISTERS[operands as usize & 7]] & 0xFFFF != 0x40 {
        return false;
    }
    let data = DATA.get_or_init(|| {
        let at = trans::map_rwx(4096) as usize as u32;
        ldt::alloc(at, 0xFFF, ldt::Kind::Data16).ok().map(|sel| (at, sel))
    });
    let Some((at, sel)) = *data else { return false };
    let ticks = (crate::gui::user::now_ms() as u64 * 182 / 10_000) as u32;
    unsafe {
        *((at + 0x1A) as usize as *mut [u16; 2]) = [0x1E, 0x1E]; // no keys waiting
        *((at + 0x6C) as usize as *mut u32) = ticks;
    }
    g[target] = sel as u32;
    true
}

/// Trap number of the exceptions of the coprocessor.
const COPROCESSOR: u32 = 16;

extern "C" fn on_fault(sig: i32, info: *const u8, uctx: *const u32) {
    // i386 ucontext: uc_flags, uc_link, uc_stack (3 words), then gregs[19]:
    // GS FS ES DS EDI ESI EBP ESP EBX EDX ECX EAX TRAPNO ERR EIP CS EFL UESP SS
    let g = unsafe { std::slice::from_raw_parts_mut(uctx.add(5) as *mut u32, 19) };
    let (cs, ip) = (g[15] as u16, g[14] as u16);
    let in_program = cs & 4 != 0;
    if in_program {
        trans::restore_gs();
    }
    // INT n in Win16 code (LDT selector) -> SIGSEGV: emulates the service and resumes after the instruction.
    if sig == 11
        && in_program
        && let Some(lin) = ldt::lookup(cs).map(|s| s.base.wrapping_add(g[14]))
    {
        let (op, n) = unsafe { (*(lin as usize as *const u8), *((lin + 1) as usize as *const u8)) };
        let is_port = matches!(if op == 0x66 { n } else { op }, 0xEC..=0xEF) && crate::vga::is_port(g[9] as u16);
        if (is_port || crate::vga::is_screen(unsafe { *(info.add(12) as *const u32) })) && crate::vga::run(g) {
            return;
        }
        if let Some(length) = machine_instruction(op, n, g) {
            g[14] = g[14].wrapping_add(length);
            return;
        }
        if op == 0x8E && load_bios_segment(n, g) {
            g[14] = g[14].wrapping_add(2);
            return;
        }
        if op == 0xCD && (0x34..=0x3D).contains(&n) {
            unsafe { restore_coprocessor(lin) };
            return; // runs again, now as the real instruction
        }
        if op == 0xCD {
            crate::cpu::dosint::handle(n, &mut crate::cpu::dosint::Regs(g));
            g[14] = g[14].wrapping_add(2);
            return;
        }
    }
    if sig == 8 && in_program && g[12] == COPROCESSOR {
        // the usual answer of the coprocessor (infinity, not a number...) instead of an error
        let fpu = unsafe { *uctx.add(5 + 19) } as usize as *mut u32;
        if !fpu.is_null() {
            unsafe {
                *fpu |= 0x3F; // control word: no exceptions
                *fpu.add(1) &= !0x80FF; // status word: none waiting
            }
            return;
        }
    }
    let what = match sig {
        4 => "invalid instruction",
        SIGUSR1 => "none, report requested",
        8 => "division by zero or overflow",
        _ => "invalid memory access",
    };
    let fault = unsafe { *(info.add(12) as *const u32) };
    let mut details = format!(
        "  signal {sig}, address {fault:08x}, trap {}, code {:x}\n  EAX={:08x} EBX={:08x} ECX={:08x} EDX={:08x} ESI={:08x} EDI={:08x}\n  EBP={:08x} ESP={:08x} CS:EIP={cs:04x}:{:08x} SS={:04x} DS={:04x} ES={:04x} FS={:04x} GS={:04x}\n",
        g[12], g[13], g[11], g[8], g[10], g[9], g[5], g[4], g[6], g[7], g[14], g[18], g[3], g[2], g[1], g[0]
    );
    if in_program {
        for (name, sel) in [("DS", g[3] as u16), ("ES", g[2] as u16)] {
            let _ = writeln!(details, "  {name} {sel:04x}: {}", journal::selector_history(sel));
        }
    }
    let position = if in_program {
        Some(Position { cs, ip, ss: g[18] as u16, sp: g[7] as u16, bp: g[6] as u16 })
    } else {
        // this layer's own code: the addresses on the stack tell the functions (`nm`, `addr2line`)
        let sp = g[17] as usize;
        if sp > 0x10000 {
            let words: Vec<String> = (0..64)
                .map(|i| format!("{:08x}", unsafe { std::ptr::read_unaligned((sp + i * 4) as *const u32) }))
                .collect();
            let _ = writeln!(details, "  stack of {}: {}", super::name(), words.join(" "));
        }
        trans::program_position()
    };
    report(&format!("{what} in {}", if in_program { "the program" } else { super::name() }), &details, position);
    super::tell_end(crate::FAILED);
    std::process::exit(crate::FAILED as i32);
}

/// `kill -USR1`: a report of a program that is still running but seems stuck. The signal only takes note, because the
/// program may be anywhere; the report is written at its next call to Windows.
static WANTED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_request(sig: i32, info: *const u8, uctx: *const u32) {
    let is_in_program = unsafe { *uctx.add(5 + 15) } & 4 != 0; // CS
    if is_in_program && crate::gui::user::shot_mode() {
        return on_fault(sig, info, uctx); // it may be in a loop that never calls Windows
    }
    WANTED.store(true, Ordering::Relaxed);
}

pub fn report_if_requested() {
    if WANTED.load(Ordering::Relaxed) {
        WANTED.store(false, Ordering::Relaxed);
        report("none, report requested with SIGUSR1", "", trans::program_position());
        crate::gui::user::save_late_shot();
        finished();
    }
}

/// After the report of a program that goes on.
pub fn finished() {
    unsafe { alarm(0) };
}

/// A program may end inside the handler of a signal, where that signal is blocked: DOS calls are signals here. Another
/// program in the same process would get it blocked too, and would stop at its first DOS call.
pub fn unblock_signals() {
    const SIG_SETMASK: i32 = 2;
    unsafe { sigprocmask(SIG_SETMASK, &[0; 32], std::ptr::null_mut()) };
}

pub fn install(program: PathBuf) {
    let _ = PROGRAM.set(program);
    std::panic::set_hook(Box::new(|info| report(&format!("{} {info}", super::name()), "", trans::program_position())));
    // Alternate stack: Win16 code runs with a 16-bit SS, where the kernel cannot build the
    // signal frame on the normal stack.
    // mmap (outside the program's heap): the heap may become read-only in debug mode
    let size = 256 * 1024;
    let sp = unsafe { mmap(std::ptr::null_mut(), size, 3, 0x22, -1, 0) };
    let st = StackT { sp, flags: 0, size };
    unsafe { sigaltstack(&st, std::ptr::null_mut()) };
    let act = SigAction { handler: on_fault, mask: [0; 32], flags: SA_SIGINFO | SA_ONSTACK, restorer: 0 };
    for sig in [11, 4, 7, 8] {
        // SIGSEGV, SIGILL, SIGBUS, SIGFPE
        unsafe { sigaction(sig, &act, std::ptr::null_mut()) };
    }
    let act =
        SigAction { handler: on_request, mask: [0; 32], flags: SA_SIGINFO | SA_ONSTACK | SA_RESTART, restorer: 0 };
    unsafe { sigaction(SIGUSR1, &act, std::ptr::null_mut()) };
}

#[cfg(test)]
mod tests {
    #[test]
    fn next_program_gets_no_blocked_signals() {
        const SIG_BLOCK: i32 = 0;
        let (mut segv, mut now) = ([0u32; 32], [0u32; 32]);
        segv[0] = 1 << (11 - 1);
        let mut read = || {
            unsafe { super::sigprocmask(SIG_BLOCK, std::ptr::null(), &mut now) };
            now[0] & segv[0] != 0
        };
        unsafe { super::sigprocmask(SIG_BLOCK, &segv, std::ptr::null_mut()) };
        assert!(read());
        super::unblock_signals();
        assert!(!read());
    }

    #[test]
    fn writing_a_string_to_a_port_only_moves_forward_or_back() {
        for (code, flags, length, si) in [
            ([0x6E, 0x06], 0, 1, 0x1234_0000), // it does not leave the low half of ESI
            ([0x6F, 0x06], 0, 1, 0x1234_0001),
            ([0x66, 0x6F], 0, 2, 0x1234_0003),
            ([0x6E, 0x06], 0x400, 1, 0x1234_FFFE),
        ] {
            let mut g = [0u32; 19];
            (g[5], g[16]) = (0x1234_FFFF, flags);
            assert_eq!(super::machine_instruction(code[0], code[1], &mut g), Some(length));
            assert_eq!(g[5], si);
            assert!(g.iter().enumerate().all(|(at, &v)| v == 0 || at == 5 || at == 16));
        }
    }

    #[test]
    fn interrupts_of_the_coprocessor_become_instructions() {
        for (before, after) in [
            ([0xCD, 0x35, 0x06], [0x9B, 0xD9, 0x06]),
            ([0xCD, 0x3D, 0x8B], [0x90, 0x9B, 0x8B]),
            ([0xCD, 0x3C, 0xDD], [0x9B, 0x26, 0xDD]),
        ] {
            let mut code: [u8; 3] = before;
            unsafe { super::restore_coprocessor(code.as_mut_ptr() as usize as u32) };
            assert_eq!(code, after);
        }
    }
}
