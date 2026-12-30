//! The clock of the multimedia events for a program that computes without calling Windows: some wait in a loop for a
//! number that the procedure of their event changes. The timer counts only the time in which the program is running, so
//! nothing happens to the ones that wait inside Windows.

use super::crash::{SA_ONSTACK, SA_RESTART, SA_SIGINFO, SigAction, sigaction};
use crate::cpu::trans;

unsafe extern "C" {
    fn setitimer(which: i32, new: *const [i32; 4], old: *mut [i32; 4]) -> i32;
}

const ITIMER_VIRTUAL: i32 = 1;
const SIGVTALRM: i32 = 26;
const PERIOD_US: i32 = 4000;

extern "C" fn on_ring(_sig: i32, _info: *const u8, uctx: *const u32) {
    // SAFETY: the registers in the context of the signal.
    let g = unsafe { std::slice::from_raw_parts_mut(uctx.add(5) as *mut u32, 19) };
    let cs = g[15] as u16;
    if !trans::interrupt(g) && cs & 4 != 0 && !trans::is_thunk(cs) {
        // 32-bit code of the program, as in Smacker, which cannot be interrupted: no lock is held in there
        trans::restore_gs();
        crate::multimedia::mmsystem::mark_ended();
    }
}

/// `api`: the function that tells the events.
pub fn start(api: (u16, u16)) {
    trans::prepare_interrupt(&mut crate::rt().thunks, api);
    let act = SigAction { handler: on_ring, mask: [0; 32], flags: SA_SIGINFO | SA_ONSTACK | SA_RESTART, restorer: 0 };
    unsafe { sigaction(SIGVTALRM, &act, std::ptr::null_mut()) };
    set(PERIOD_US);
}

pub fn stop() {
    set(0);
}

fn set(period: i32) {
    unsafe { setitimer(ITIMER_VIRTUAL, &[0, period, 0, period], std::ptr::null_mut()) };
}
