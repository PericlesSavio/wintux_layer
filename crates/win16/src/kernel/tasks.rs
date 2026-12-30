//! KERNEL.EXE: jumps between functions (Catch and Throw) and what is only about real memory, which here does nothing.
//! And the devices of USER.EXE that do not exist: serial ports.

use crate::api::{Call, Impl, far, one, pack, same, zero};
use crate::cpu::ldt;
use crate::kernel::{global_alloc, global_free, global_info, put_text};
use crate::user::{rdu16, wr16};
use std::sync::Mutex;

// ---- Catch and Throw ------------------------------------------------------------------------

/// Catch(CATCHBUF): keeps the place of the program and answers 0. CATCHBUF has 9 words.
fn catch(c: &mut Call) -> u32 {
    let (p, place) = (c.ptr(0), c.place());
    if p != 0 {
        (0..).zip(place).for_each(|(i, v)| unsafe { wr16(p + i * 2, v) });
    }
    0
}

/// Throw(CATCHBUF, answer): goes back to the place where Catch was called, which answers again.
fn throw(c: &mut Call) -> u32 {
    let (p, answer) = (c.ptr(0), c.w(1) as u32);
    if p != 0 {
        crate::multimedia::mmsystem::abandoned();
        c.jump(std::array::from_fn(|i| unsafe { rdu16(p + i as u32 * 2) }));
    }
    answer
}

/// SwitchStackTo(segment, top, end)
fn switch_stack_to(c: &mut Call) -> u32 {
    let (ss, top) = (c.w(0), c.w(1));
    c.switch_stack(ss, top);
    0
}

fn switch_stack_back(c: &mut Call) -> u32 {
    c.switch_stack_back();
    0
}

// ---- memory ---------------------------------------------------------------------------------

fn global_wire(c: &mut Call) -> u32 {
    far(c.w(0), 0)
}

/// The blocks of GlobalDosAlloc.
static GIVEN: Mutex<Vec<u16>> = Mutex::new(Vec::new());

/// The program freed a global block, which may be one of those.
pub(crate) fn block_freed(sel: u16) {
    GIVEN.lock().unwrap().retain(|given| *given != sel);
}

/// GlobalDosAlloc: there is no memory of MS-DOS, so the segment is the selector itself. It does run out, as programs use
/// all of it on purpose to have their next block elsewhere.
fn global_dos_alloc(c: &mut Call) -> u32 {
    const ALL: u32 = 512 * 1024;
    let mut given = GIVEN.lock().unwrap();
    let used: u32 = given.iter().filter_map(|sel| global_info(*sel)).map(|b| b.1).sum();
    if c.l(0) > ALL - used.min(ALL) {
        return 0;
    }
    global_alloc(c.l(0)).map_or(0, |sel| {
        given.push(sel);
        pack(sel, sel)
    })
}

fn global_dos_free(c: &mut Call) -> u32 {
    if global_free(c.w(0)) { 0 } else { c.w(0) as u32 }
}

fn get_selector_base(c: &mut Call) -> u32 {
    ldt::lookup(c.w(0)).map_or(0, |s| s.base)
}

/// lstrcpyn(to, from, size)
fn lstrcpyn(c: &mut Call) -> u32 {
    if c.ptr(1) != 0 {
        let text = unsafe { std::ffi::CStr::from_ptr(c.ptr(1) as usize as *const i8) }.to_bytes().to_vec();
        put_text(c.ptr(0), c.w(2) as usize, &text);
    }
    c.l(0)
}

// ---- serial ports ---------------------------------------------------------------------------

fn open_comm(_c: &mut Call) -> u32 {
    const IE_HARDWARE: i16 = -10;
    IE_HARDWARE as u16 as u32
}

fn no_port(_c: &mut Call) -> u32 {
    0xFFFF
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "KERNEL", name: "SWITCHSTACKTO", sig: "www", f: switch_stack_to },
    Impl { module: "KERNEL", name: "SWITCHSTACKBACK", sig: "", f: switch_stack_back },
    Impl { module: "KERNEL", name: "CATCH", sig: "p", f: catch },
    Impl { module: "KERNEL", name: "THROW", sig: "pw", f: throw },
    Impl { module: "KERNEL", name: "YIELD", sig: "", f: one },
    Impl { module: "KERNEL", name: "ISWINOLDAPTASK", sig: "w", f: zero },
    Impl { module: "KERNEL", name: "NETBIOSCALL", sig: "", f: zero },
    Impl { module: "KERNEL", name: "FREEMODULE", sig: "w", f: zero },
    Impl { module: "KERNEL", name: "SETHANDLECOUNT", sig: "w", f: same },
    Impl { module: "KERNEL", name: "GETSELECTORBASE", sig: "w", f: get_selector_base },
    Impl { module: "KERNEL", name: "LSTRCPYN", sig: "ppw", f: lstrcpyn },
    // blocks never move nor go to the disk
    Impl { module: "KERNEL", name: "GLOBALFIX", sig: "w", f: zero },
    Impl { module: "KERNEL", name: "GLOBALUNFIX", sig: "w", f: zero },
    Impl { module: "KERNEL", name: "GLOBALPAGELOCK", sig: "w", f: one },
    Impl { module: "KERNEL", name: "GLOBALPAGEUNLOCK", sig: "w", f: zero },
    Impl { module: "KERNEL", name: "GLOBALWIRE", sig: "w", f: global_wire },
    Impl { module: "KERNEL", name: "GLOBALUNWIRE", sig: "w", f: one },
    Impl { module: "KERNEL", name: "GLOBALLRUNEWEST", sig: "w", f: same },
    Impl { module: "KERNEL", name: "GLOBALDOSALLOC", sig: "l", f: global_dos_alloc },
    Impl { module: "KERNEL", name: "GLOBALDOSFREE", sig: "w", f: global_dos_free },
    Impl { module: "USER", name: "OPENCOMM", sig: "pww", f: open_comm },
    Impl { module: "USER", name: "CLOSECOMM", sig: "w", f: no_port },
    Impl { module: "USER", name: "SETCOMMSTATE", sig: "p", f: no_port },
    Impl { module: "USER", name: "GETCOMMSTATE", sig: "wp", f: no_port },
    Impl { module: "USER", name: "GETCOMMERROR", sig: "wp", f: no_port },
    Impl { module: "USER", name: "READCOMM", sig: "wpw", f: zero },
    Impl { module: "USER", name: "ESCAPECOMMFUNCTION", sig: "ww", f: no_port },
    Impl { module: "USER", name: "WRITECOMM", sig: "wpw", f: zero },
    Impl { module: "USER", name: "FLUSHCOMM", sig: "ww", f: no_port },
    Impl { module: "USER", name: "GETCOMMEVENTMASK", sig: "ww", f: zero },
];
