//! Registration and dispatch of the Windows 3.x APIs called by 16-bit code.
//!
//! Each imported function gets an id and a stub in the thunk segment (see `trans`). When
//! called, `dispatch` finds the handler, reads the arguments (PASCAL convention: the last argument
//! is at the lowest address) and returns the result in AX (or DX:AX).

pub mod missing;
pub mod more;
pub mod odds;
pub mod ordinals;
pub mod rare;

use crate::cpu::journal;
use crate::cpu::ldt;
use crate::cpu::trans;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// API handler: reads arguments via `Call` and returns AX (low) / DX (high).
pub type Handler = fn(&mut Call) -> u32;

pub struct Impl {
    pub module: &'static str,
    pub name: &'static str,
    /// Argument signature, left to right: `w` word, `l` dword, `p` far
    /// pointer (4 bytes; `Call::ptr` converts to linear).
    pub sig: &'static str,
    pub f: Handler,
}

struct Slot {
    module: String,
    name: String,
    ordinal: u16,
    sig: &'static str,
    f: Option<Handler>,
}

static SLOTS: Mutex<Vec<Slot>> = Mutex::new(Vec::new());

fn find(module: &str, name: &str) -> Option<&'static Impl> {
    [
        crate::kernel::IMPLS,
        crate::kernel::kernel_ext::IMPLS,
        crate::user::IMPLS,
        crate::user::user_ext::IMPLS,
        crate::user::window::IMPLS,
        crate::kernel::atoms::IMPLS,
        crate::user::text16::IMPLS,
        crate::gdi::IMPLS,
        crate::gdi::gdi_ext::IMPLS,
        crate::gdi::metafile::IMPLS,
        crate::gdi::region::IMPLS,
        crate::kernel::tasks::IMPLS,
        crate::api::more::IMPLS,
        crate::cpu::coprocessor::IMPLS,
        crate::user::dde::IMPLS,
        crate::multimedia::driver::IMPLS,
        crate::api::odds::IMPLS,
        crate::api::rare::IMPLS,
        crate::kernel::registry::IMPLS,
        crate::gdi::display::IMPLS,
        crate::program::exec::IMPLS,
        crate::multimedia::mmio::IMPLS,
        crate::kernel::version::IMPLS,
        crate::program::selfload::IMPLS,
        crate::multimedia::sound::IMPLS,
        crate::multimedia::midi::IMPLS,
        crate::multimedia::mmsystem::IMPLS,
        crate::multimedia::wavmix::IMPLS,
    ]
    .iter()
    .flat_map(|t| t.iter())
    .find(|i| i.module == module && i.name == name)
}

/// A block of zeros in the place of the memory that belongs to the machine.
fn machine_memory() -> u16 {
    static BLOCK: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
    *BLOCK.get_or_init(|| crate::kernel::global_alloc(0xFFFF).unwrap_or(0))
}

/// Absolute constants exported by ordinal (they apply as the fixup offset, selector 0).
pub fn absolute(module: &str, ordinal: u16) -> Option<u16> {
    match (module, ordinal) {
        ("KERNEL", 113) => Some(3),                       // __AHSHIFT
        ("KERNEL", 114) => Some(8),                       // __AHINCR
        ("KERNEL", 178) => Some(crate::kernel::WINFLAGS), // __WINFLAGS
        ("KERNEL", 174) => Some(crate::vga::selector()),  // __A000H
        // selectors of the memory of the machine (__0000H, __0040H, the ROM...): nothing is there
        ("KERNEL", 173 | 179 | 181..=183 | 190 | 193..=195) => Some(machine_memory()),
        _ => None,
    }
}

/// Stubs already created: (module, ordinal or name) -> offset in the thunk segment.
static STUBS: Mutex<Vec<((String, String), u16)>> = Mutex::new(Vec::new());

/// Creates (or reuses) the stub for `module.ordinal` and returns the thunk's (selector, offset). `label` names a
/// function known only by its name, which then is not implemented.
pub fn resolve_import(thunks: &mut trans::Thunks, module: &str, ordinal: u16, label: Option<&str>) -> (u16, u16) {
    if let Some(v) = absolute(module, ordinal) {
        return (0, v);
    }
    let name = match label {
        Some(l) => l.to_string(),
        None => ordinals::name_of(module, ordinal).map_or_else(|| format!("ORD{ordinal}"), str::to_string),
    };
    let key = (module.to_string(), name.clone());
    let mut stubs = STUBS.lock().unwrap();
    if let Some((_, off)) = stubs.iter().find(|(k, _)| *k == key) {
        return (thunks.sel, *off);
    }
    let imp = find(module, &name);
    let mut slots = SLOTS.lock().unwrap();
    let id = slots.len() as u16;
    slots.push(Slot { module: module.to_string(), name, ordinal, sig: imp.map_or("", |i| i.sig), f: imp.map(|i| i.f) });
    let off = thunks.add_api(id);
    stubs.push((key, off));
    (thunks.sel, off)
}

/// `MODULE.FUNCTION` of a stub.
pub fn name(id: u16) -> String {
    SLOTS.lock().unwrap().get(id as usize).map_or_else(String::new, |s| format!("{}.{}", s.module, s.name))
}

/// Whether this layer implements the function.
pub fn exists(module: &str, ordinal: u16) -> bool {
    let name = ordinals::name_of(module, ordinal).map_or_else(|| format!("ORD{ordinal}"), str::to_string);
    find(module, &name).is_some()
}

/// List of (module.name, implemented?) for everything the program imports — diagnostics.
pub fn report() -> Vec<(String, bool)> {
    SLOTS.lock().unwrap().iter().map(|s| (format!("{}.{}({})", s.module, s.name, s.ordinal), s.f.is_some())).collect()
}

/// Arguments and registers of a call in progress.
pub struct Call {
    frame: *mut u8,
    sig: &'static str,
    /// Carry flag on return.
    carry: bool,
    /// Where the stack of the program ends up, when it is not after the arguments.
    stack_to: Option<u16>,
    /// Another stack to go on with: segment and offset, and BP there.
    other_stack: Option<(u16, u16, u16)>,
}

fn size_of(c: char) -> usize {
    if c == 'w' { 2 } else { 4 }
}

impl Call {
    fn rd16(&self, o: usize) -> u16 {
        unsafe { std::ptr::read_unaligned(self.frame.add(o) as *const u16) }
    }
    fn rd32(&self, o: usize) -> u32 {
        unsafe { std::ptr::read_unaligned(self.frame.add(o) as *const u32) }
    }
    fn wr32(&mut self, o: usize, v: u32) {
        unsafe { std::ptr::write_unaligned(self.frame.add(o) as *mut u32, v) }
    }

    /// Offset (in the frame) of argument `i` (0 = leftmost).
    fn arg_off(&self, i: usize) -> usize {
        trans::FRAME_ARGS + self.sig.chars().skip(i + 1).map(size_of).sum::<usize>()
    }

    /// Argument bytes (what `retf N` discards).
    pub fn argn(&self) -> u32 {
        self.sig.chars().map(size_of).sum::<usize>() as u32
    }

    /// 16-bit argument.
    pub fn w(&self, i: usize) -> u16 {
        self.rd16(self.arg_off(i))
    }

    /// Signed 16-bit argument.
    pub fn s(&self, i: usize) -> i16 {
        self.w(i) as i16
    }

    /// Raw 32-bit argument (dword or far pointer as `seg:off`).
    pub fn l(&self, i: usize) -> u32 {
        self.rd32(self.arg_off(i))
    }

    /// Word at byte `o` of the arguments, for the functions that take a variable number of them (cdecl).
    pub fn vararg(&self, o: usize) -> u16 {
        self.rd16(trans::FRAME_ARGS + o)
    }

    /// Far pointer -> linear address (0 if null or invalid selector).
    pub fn ptr(&self, i: usize) -> u32 {
        far_to_linear(self.l(i))
    }

    /// Value of a saved register (e.g. BX in an API that takes arguments in registers).
    pub fn reg(&self, o: usize) -> u16 {
        self.rd16(o)
    }
    pub fn set_ecx(&mut self, v: u16) {
        self.wr32(trans::FRAME_ECX, v as u32)
    }
    /// Clears the high half of ECX, which the 386 code of Windows does not keep either. Romance of the Three Kingdoms IV
    /// leaves a position there, and then copies with all of ECX as the count, after it asks for memory.
    pub fn clear_high_ecx(&mut self) {
        self.set_ecx(self.reg(trans::FRAME_ECX));
    }
    pub fn set_ebx(&mut self, v: u16) {
        self.wr32(trans::FRAME_EBX, v as u32)
    }
    pub fn set_esi(&mut self, v: u16) {
        self.wr32(trans::FRAME_ESI, v as u32)
    }
    pub fn set_edi(&mut self, v: u16) {
        self.wr32(trans::FRAME_EDI, v as u32)
    }
    /// Data segment of the caller.
    pub fn ds(&self) -> u16 {
        self.rd16(trans::FRAME_DS)
    }

    /// Leaves something in the first `size` bytes of the stack that the program did not use yet. Windows uses the stack of
    /// the program while it starts, so it is never clean there.
    pub fn use_stack(&mut self, size: u16) {
        const LEFT: u16 = 1;
        let words = (size.min(trans::frame_offset(self.frame) as u16) / 2) as usize;
        (1..=words).for_each(|i| unsafe { std::ptr::write_unaligned((self.frame as *mut u16).sub(i), LEFT) });
    }

    /// Where the program will be after this call: IP, CS, SP, BP, SI, DI, DS and the stack of this layer (2 words).
    pub fn place(&self) -> [u16; 9] {
        use trans::*;
        let sp = frame_offset(self.frame) as u16 + (FRAME_ARGS as u32 + self.argn()) as u16;
        let host = host_stack();
        let saved = |o: usize| self.rd16(o);
        let (ip, cs) = (saved(FRAME_ID + 2), saved(FRAME_ID + 4));
        let (bp, si, di) = (saved(FRAME_EBP), saved(FRAME_ESI), saved(FRAME_EDI));
        [ip, cs, sp, bp, si, di, saved(FRAME_DS), host as u16, (host >> 16) as u16]
    }

    /// Makes this call return to another place, that of an outer function: what was running since then is forgotten,
    /// also in this layer.
    pub fn jump(&mut self, [ip, cs, sp, bp, si, di, ds, host0, host1]: [u16; 9]) {
        use trans::*;
        let new = [(FRAME_EBP, bp), (FRAME_ESI, si), (FRAME_EDI, di), (FRAME_DS, ds)];
        new.iter().for_each(|&(o, v)| self.wr32(o, v as u32));
        self.wr32(FRAME_ID + 2, ip as u32 | (cs as u32) << 16);
        self.stack_to = Some(sp);
        // the place is always in the first stack of the program
        if let Some((ss, ..)) = std::mem::take(&mut *OLD_STACKS.lock().unwrap()).first() {
            self.other_stack = Some((*ss, sp, bp));
        }
        let host = host0 as u32 | (host1 as u32) << 16;
        set_host_stack(host);
        crate::user::message::abandoned(host);
    }

    /// SwitchStackTo: goes on with a stack that ends at `ss:top`, where the locals of the caller are copied to.
    pub fn switch_stack(&mut self, ss: u16, top: u16) {
        use trans::*;
        let stack = &crate::rt().stack;
        let sp = frame_offset(self.frame) as u16 + (FRAME_ARGS as u32 + self.argn()) as u16;
        let bp = self.rd16(FRAME_EBP);
        let size = bp.checked_sub(sp).filter(|n| *n < 0x1000).unwrap_or(0);
        let Some(new) = ldt::lookup(ss).filter(|s| (top as u32) <= s.size() && top > size + 0x100) else {
            crate::cpu::journal::warn(&format!("SwitchStackTo: {ss:04x}:{top:04x} is not a stack"));
            return;
        };
        OLD_STACKS.lock().unwrap().push((stack.ss.get(), sp, bp));
        // SAFETY: both ends are inside their stacks.
        unsafe {
            let to = (new.base + (top - size) as u32) as usize as *mut u8;
            std::ptr::copy(frame_ptr(sp as u32), to, size as usize);
        }
        self.other_stack = Some((ss, top - size, top));
    }

    /// SwitchStackBack: goes on with the stack of before `switch_stack`.
    pub fn switch_stack_back(&mut self) {
        self.other_stack = OLD_STACKS.lock().unwrap().pop();
    }

    /// Runs a software interrupt with the registers of the caller; returns DX:AX.
    pub fn interrupt(&mut self, int: u8) -> u32 {
        use trans::*;
        // where `dosint::Regs` keeps ES, DS, EDI, ESI, EBX, EDX, ECX and EAX
        const KEPT: [(usize, usize); 8] = [
            (2, FRAME_ES),
            (3, FRAME_DS),
            (4, FRAME_EDI),
            (5, FRAME_ESI),
            (8, FRAME_EBX),
            (9, FRAME_EDX),
            (10, FRAME_ECX),
            (11, FRAME_EAX),
        ];
        const FLAGS: usize = 16;
        let mut r = [0u32; 19];
        KEPT.iter().for_each(|&(i, o)| r[i] = self.rd32(o));
        crate::cpu::dosint::handle(int, &mut crate::cpu::dosint::Regs(&mut r));
        KEPT.iter().for_each(|&(i, o)| self.wr32(o, r[i]));
        self.carry = r[FLAGS] & 1 != 0;
        r[11] & 0xFFFF | r[9] << 16
    }

    pub fn set_es(&mut self, v: u16) {
        self.wr32(trans::FRAME_ES, v as u32)
    }
}

/// `seg:off` (dword with the offset in the low part) -> linear; 0 if null or unknown selector.
pub fn far_to_linear(p: u32) -> u32 {
    let (off, sel) = (p as u16, (p >> 16) as u16);
    if sel == 0 {
        return 0;
    }
    match ldt::lookup(sel) {
        Some(seg) if (off as u32) <= seg.limit => seg.base.wrapping_add(off as u32),
        Some(seg) => {
            journal::warn(&format!("far pointer {sel:04x}:{off:04x} beyond the segment limit ({:#x})", seg.limit));
            0
        }
        None => {
            journal::warn(&format!("far pointer {sel:04x}:{off:04x} with unknown selector"));
            0
        }
    }
}

/// DX:AX, with which the functions answer: AX is the low part.
pub fn pack(ax: u16, dx: u16) -> u32 {
    ax as u32 | (dx as u32) << 16
}

// Functions that do nothing, with the answer that programs expect from them.
pub(super) fn zero(_c: &mut Call) -> u32 {
    0
}

pub(super) fn one(_c: &mut Call) -> u32 {
    1
}

pub(super) fn minus_one(_c: &mut Call) -> u32 {
    u32::MAX
}

/// The first argument, a word.
pub(super) fn same(c: &mut Call) -> u32 {
    c.w(0) as u32
}

/// Packs selector and offset into a far pointer.
pub fn far(sel: u16, off: u16) -> u32 {
    ((sel as u32) << 16) | off as u32
}

/// `WIN16_CALLS=1` prints all the calls, and the name of a function those from the first call of it.
fn trace_on(name: &str) -> bool {
    static STARTED: AtomicBool = AtomicBool::new(false);
    let Some(from) = std::env::var_os("WIN16_CALLS") else { return false };
    if from == "1" || from == name {
        STARTED.store(true, Ordering::Relaxed);
    }
    STARTED.load(Ordering::Relaxed)
}

/// Stacks left by SwitchStackTo: SS, SP and BP.
static OLD_STACKS: Mutex<Vec<(u16, u16, u16)>> = Mutex::new(Vec::new());

/// How many calls the program made.
pub static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Called by the assembly (`w16_api_entry`) when 16-bit code invokes an API.
pub extern "C" fn dispatch(sp16: u32) {
    CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    trans::follow_stack(&crate::rt().stack);
    // Nested calls (callbacks to 16-bit code) must stay below this call's frame.
    crate::rt().stack.cur_sp.set((sp16 - 16) & !1);
    let frame = trans::frame_ptr(sp16);
    let id = unsafe { std::ptr::read_unaligned(frame.add(trans::FRAME_ID) as *const u16) } as usize;
    let (module, name, ordinal, sig, f) = {
        let s = SLOTS.lock().unwrap();
        let sl = &s[id];
        (sl.module.clone(), sl.name.clone(), sl.ordinal, sl.sig, sl.f)
    };
    let mut call = Call { frame, sig, carry: false, stack_to: None, other_stack: None };
    if trace_on(&name) {
        let words: Vec<String> =
            (0..sig.len().max(1) * 2).map(|k| format!("{:04x}", call.rd16(trans::FRAME_ARGS + k * 2))).collect();
        let head: Vec<String> = (0..4).map(|k| format!("{:04x}", call.rd16(trans::FRAME_ID + k * 2))).collect();
        eprintln!(
            "[win16] {module}.{name}({ordinal}) id/ip/cs=[{}] args(stack)=[{}] sp16={sp16:#x}",
            head.join(" "),
            words.join(" ")
        );
    }
    let missing = if f.is_none() { crate::api::missing::arguments(&module, ordinal, &name) } else { None };
    let argc = match (&f, missing) {
        (Some(_), _) => call.argn() as usize / 2,
        (None, Some(bytes)) => bytes as usize / 2,
        (None, None) => 6,
    };
    let number = journal::api_call(
        id as u16,
        call.rd16(trans::FRAME_ID + 4),
        call.rd16(trans::FRAME_ID + 2),
        (0..argc).map(|k| call.rd16(trans::FRAME_ARGS + k * 2)),
    );
    if let Some(bytes) = missing {
        crate::host::crash::report_if_requested();
        journal::missing(&format!("{module}.{name}"));
        journal::returned(number, 0);
        unsafe {
            std::ptr::write_unaligned(frame.add(trans::FRAME_EAX) as *mut u16, 0);
            std::ptr::write_unaligned(frame.add(trans::FRAME_EDX) as *mut u16, 0);
        }
        return trans::set_return(bytes as u32, false);
    }
    let Some(f) = f else {
        crate::host::crash::report(
            &format!("UNIMPLEMENTED API: {module}.{name} (ordinal {ordinal})"),
            "",
            trans::program_position(),
        );
        crate::host::exit(3);
    };
    crate::host::crash::report_if_requested();
    let r = f(&mut call);
    crate::gdi::metafile::record(&name, &call);
    journal::returned(number, r);
    if trace_on(&name) {
        eprintln!("[win16]   -> dx:ax = {:04x}:{:04x}", r >> 16, r as u16);
    }
    if std::env::var_os("WIN16_VALIDATE").is_some() {
        crate::kernel::validate();
    }
    unsafe {
        std::ptr::write_unaligned(frame.add(trans::FRAME_EAX) as *mut u16, r as u16);
        std::ptr::write_unaligned(frame.add(trans::FRAME_EDX) as *mut u16, (r >> 16) as u16);
    }
    if let Some((ss, sp, bp)) = call.other_stack
        && let Some(segment) = ldt::lookup(ss)
    {
        call.wr32(trans::FRAME_EBP, bp as u32);
        let sp = sp.wrapping_sub(trans::FRAME_ARGS as u16);
        // SAFETY: the stack has room below the place where the program goes on.
        unsafe {
            std::ptr::copy(frame, (segment.base + sp as u32) as usize as *mut u8, trans::FRAME_ARGS);
        }
        trans::change_stack(&crate::rt().stack, ss, segment.base, sp);
        return trans::set_return(0, call.carry);
    }
    let discard = match call.stack_to {
        Some(sp) => sp.wrapping_sub(sp16 as u16 + trans::FRAME_ARGS as u16) as u32,
        None => call.argn(),
    };
    trans::set_return(discard, call.carry);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::ldt::Kind;

    /// Runs 16-bit code: Catch, then a function that throws, which must make Catch answer again. The function is called
    /// by the program itself, and then by Windows for the program.
    #[test]
    #[ignore = "runs 16-bit code on this computer"]
    fn throw_returns_from_catch_again_and_stacks_change() {
        ldt::with_kernel();
        trans::init(dispatch);
        let mut thunks = trans::Thunks::new().unwrap();
        let mut import = |module, ordinal| {
            let (sel, at) = resolve_import(&mut thunks, module, ordinal, None);
            [&[0x9A][..], &at.to_le_bytes(), &sel.to_le_bytes()].concat() // call far
        };
        let (catch, throw) = (import("KERNEL", 55), import("KERNEL", 56));
        let call_window_proc = import("USER", 122);
        let version = import("KERNEL", 3);
        let missing = import("USER", 501); // WNetOpenJob, with 14 bytes of arguments
        let (to, back) = (import("KERNEL", 108), import("KERNEL", 109));
        let buffer = [0x16, 0x68, 0x00, 0x01]; // push ss; push 0100h
        // sub sp, 20h; xor bp, bp; Throw(buffer, 7)
        let thrower = [&[0x83, 0xEC, 0x20, 0x31, 0xED][..], &buffer, &[0x6A, 0x07], &throw].concat();

        let data = trans::map_rwx(0x1_0000) as usize as u32;
        let ds = ldt::alloc(data, 0xFFFF, Kind::Data16).unwrap();
        trans::set_stack_base(data);
        let stack =
            trans::Stack16 { ss: ds.into(), base: data.into(), top: 0xFFF0, size: 0xFFF0, cur_sp: 0xFFF0.into() };
        crate::set_runtime(thunks, stack);
        crate::kernel::set_process(crate::kernel::Process {
            dgroup_sel: ds,
            dgroup_base: data,
            psp_sel: 0,
            exe_name: String::new(),
            stack_size: 0,
            env_sel: 0,
        });
        let rt = crate::rt();

        let direct = vec![0xE8, 0x06, 0x00]; // call +6, over the end of the main function
        // CallWindowProc(cs:0200h, 0, 0, 0, 0)
        let nested = [&[0x0E, 0x68, 0x00, 0x02][..], &[0x6A, 0x00].repeat(5), &call_window_proc].concat();
        for way in [direct, nested] {
            let mut code = vec![0x55, 0x89, 0xE5, 0xBE, 0x34, 0x12]; // push bp; mov bp, sp; mov si, 1234h
            code.extend(buffer);
            code.extend(&catch);
            code.extend([0x85, 0xC0, 0x75, 2 + way.len() as u8]); // test ax, ax; jnz over the next two
            code.extend([0x31, 0xF6]); // xor si, si
            code.extend(way);
            code.extend([0x01, 0xF0, 0x89, 0xEC, 0x5D, 0xCB]); // add ax, si; mov sp, bp; pop bp; retf
            code.extend(&thrower);
            code.resize(0x200, 0x90);
            code.extend(&thrower);

            let text = trans::map_rwx(4096);
            unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), text, code.len()) };
            let cs = ldt::alloc(text as usize as u32, 4095, Kind::Code16).unwrap();
            for _ in 0..3 {
                let (ax, _) = trans::call16(&rt.thunks, &rt.stack, cs, 0, ds, &[]);
                assert_eq!(ax, 0x1234 + 7);
                assert_eq!(rt.stack.cur_sp.get(), 0xFFF0);
            }
        }

        // the other stack has a copy of the local variable, and changing it does not change that of the first one
        let other = ldt::alloc(trans::map_rwx(0x1000) as usize as u32, 0xFFF, Kind::Data16).unwrap();
        let mut code = vec![0x55, 0x89, 0xE5, 0x68, 0x34, 0x12, 0x68]; // push bp; mov bp, sp; push 1234h; push other
        code.extend(other.to_le_bytes());
        code.extend([0x68, 0x00, 0x0F, 0x6A, 0x00]); // push 0F00h; push 0
        code.extend(&to);
        code.extend([0x8B, 0x76, 0xFE, 0xC7, 0x46, 0xFE, 0x05, 0x00]); // mov si, [bp-2]; mov word [bp-2], 5
        code.extend([0x8C, 0xD7]); // mov di, ss
        code.extend(&back);
        code.extend([0x89, 0xF0, 0x03, 0x46, 0xFE, 0x89, 0xFA, 0xC9, 0xCB]); // mov ax, si; add ax, [bp-2]; mov dx, di; leave; retf
        let text = trans::map_rwx(4096);
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), text, code.len()) };
        let cs = ldt::alloc(text as usize as u32, 4095, Kind::Code16).unwrap();
        assert_eq!(trans::call16(&rt.thunks, &rt.stack, cs, 0, ds, &[]), (0x2468, other));
        assert_eq!((rt.stack.ss.get(), rt.stack.cur_sp.get()), (ds, 0xFFF0));

        // a library that changes the stack by itself: mov di, ss; mov si, sp; mov ax, other; mov ss, ax; mov sp, 0F00h
        let mut code = vec![0x8C, 0xD7, 0x89, 0xE6, 0xB8];
        code.extend(other.to_le_bytes());
        code.extend([0x8E, 0xD0, 0xBC, 0x00, 0x0F]);
        code.extend(&version);
        code.extend([0x8C, 0xD2, 0x8E, 0xD7, 0x89, 0xF4, 0xCB]); // mov dx, ss; mov ss, di; mov sp, si; retf
        let text = trans::map_rwx(4096);
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), text, code.len()) };
        let cs = ldt::alloc(text as usize as u32, 4095, Kind::Code16).unwrap();
        assert_eq!(trans::call16(&rt.thunks, &rt.stack, cs, 0, ds, &[]), (0x0A03, other));
        assert_eq!((rt.stack.ss.get(), rt.stack.cur_sp.get()), (ds, 0xFFF0));

        // a function that is not implemented answers zero and takes its arguments from the stack
        let mut code = vec![0x89, 0xE6]; // mov si, sp
        code.extend([0x6A, 0x01].repeat(7)); // push 1, seven times
        code.extend(&missing);
        code.extend([0x29, 0xE6, 0x01, 0xF0, 0xCB]); // sub si, sp; add ax, si; retf
        let text = trans::map_rwx(4096);
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), text, code.len()) };
        let cs = ldt::alloc(text as usize as u32, 4095, Kind::Code16).unwrap();
        assert_eq!(trans::call16(&rt.thunks, &rt.stack, cs, 0, ds, &[]), (0, 0));
        assert!(journal::report().contains("USER.WNETOPENJOB (1)"));
    }
}
