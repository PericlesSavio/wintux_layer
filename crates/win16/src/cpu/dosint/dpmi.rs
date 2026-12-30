//! DPMI (INT 31h): memory and selectors asked for directly. The libraries of 32-bit code made with the Watcom compiler
//! (Win386) work with it: one large block and segments of 4 GiB over it.

use super::Regs;
use crate::cpu::ldt::{self, Kind};
use std::sync::Mutex;

const UNSUPPORTED: u16 = 0x8001;
const NO_SELECTORS: u16 = 0x8011;
const NO_MEMORY: u16 = 0x8013;
const INVALID_SELECTOR: u16 = 0x8022;
const INVALID_HANDLE: u16 = 0x8023;

/// Nothing else is in the 64 KiB before a block. The programs of Watcom take it as the start of their memory and count all
/// the addresses from there: one right before it would become a small negative number, which they take for a plain value.
const APART: u32 = 0x1_0000;

/// `u32::MAX` when there is no memory.
fn new_block(size: u32) -> u32 {
    let Some(whole) = size.max(1).checked_add(APART) else { return u32::MAX };
    match crate::cpu::trans::map_rwx(whole as usize) as usize as u32 {
        u32::MAX => u32::MAX,
        at => at + APART,
    }
}

fn free_block(at: u32, size: u32) {
    crate::kernel::unmap(at - APART, size.max(1) + APART);
}

/// Blocks in use: address, which is also the handle, and size.
static BLOCKS: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

/// Procedures the program gave to interrupts (BL, then CX:DX). They are only remembered: no interrupt of the machine
/// ever happens here.
static VECTORS: Mutex<[(u16, u16); 256]> = Mutex::new([(0, 0); 256]);

fn join(high: u16, low: u16) -> u32 {
    (high as u32) << 16 | low as u32
}

pub fn handle(r: &mut Regs) {
    r.set_carry(false);
    if let Err(code) = function(r) {
        r.fail(code);
    }
}

fn function(r: &mut Regs) -> Result<(), u16> {
    let segment = |r: &Regs| ldt::lookup(r.bx()).ok_or(INVALID_SELECTOR);
    let change = |r: &Regs, base, limit, kind| ldt::redefine(r.bx(), base, limit, kind).map_err(|_| INVALID_SELECTOR);
    match r.ax() {
        0x0000 => {
            let first = ldt::alloc_empty(r.cx()).map_err(|_| NO_SELECTORS)?;
            r.set_ax(first);
        }
        0x0001 => {
            segment(r)?;
            ldt::release(r.bx());
        }
        0x0003 => r.set_ax(8), // from one selector to the next
        0x0006 => {
            let base = segment(r)?.base;
            r.set_cx((base >> 16) as u16);
            r.set_dx(base as u16);
        }
        0x0007 => {
            let s = segment(r)?;
            change(r, join(r.cx(), r.dx()), s.limit, s.kind)?;
        }
        0x0008 => {
            let s = segment(r)?;
            change(r, s.base, join(r.cx(), r.dx()), s.kind)?;
        }
        0x0009 => {
            let s = segment(r)?;
            let (access, more) = (r.cx() as u8, (r.cx() >> 8) as u8);
            change(r, s.base, s.limit, ldt::kind_of(access, more))?;
        }
        0x000A => {
            let s = segment(r)?;
            let alias = ldt::alloc(s.base, s.limit, Kind::Data16).map_err(|_| NO_SELECTORS)?;
            r.set_ax(alias);
        }
        0x000B | 0x000C => {
            // the 8 bytes of a descriptor, at ES:DI
            let at = ldt::linear(r.0[2] as u16, r.0[4] as u16).ok_or(INVALID_SELECTOR)? as usize as *mut [u8; 8];
            // SAFETY: memory of the program, as it asked.
            unsafe {
                if r.ax() == 0x000B {
                    at.write_unaligned(ldt::descriptor(r.bx()).ok_or(INVALID_SELECTOR)?);
                } else {
                    ldt::set_descriptor(r.bx(), at.read_unaligned()).map_err(|_| INVALID_SELECTOR)?;
                }
            }
        }
        0x0204 => {
            let (sel, off) = VECTORS.lock().unwrap()[r.bx() as usize & 0xFF];
            r.set_cx(sel);
            r.set_dx(off);
        }
        0x0205 => {
            if r.cx() != 0 && ldt::lookup(r.cx()).is_none() {
                return Err(INVALID_SELECTOR); // 0 is what 0204h says of those never given, so it may come back
            }
            VECTORS.lock().unwrap()[r.bx() as usize & 0xFF] = (r.cx(), r.dx());
        }
        0x0400 => {
            r.set_ax(0x005A); // version 0.90
            r.set_bx(0x0005); // 32-bit programs, virtual memory
            r.set_cx(0x0004); // a 486
            r.set_dx(0x0870); // interrupts of the two controllers
        }
        0x0500 => {
            // free memory, at ES:DI: the largest block and, in pages, what else it could be
            const FREE: u32 = 16 * 1024 * 1024;
            const PAGES: u32 = FREE / 4096;
            let at = ldt::linear(r.0[2] as u16, r.0[4] as u16).ok_or(INVALID_SELECTOR)? as usize as *mut [u32; 12];
            let all = [FREE, PAGES, PAGES, PAGES, PAGES, PAGES, PAGES, PAGES, PAGES, u32::MAX, u32::MAX, u32::MAX];
            // SAFETY: memory of the program, as it asked.
            unsafe { at.write_unaligned(all) };
        }
        0x0604 => {
            r.set_bx(0); // the size of a page
            r.set_cx(4096);
        }
        0x0501 => {
            let size = join(r.bx(), r.cx());
            let at = new_block(size);
            if size == 0 || at == u32::MAX {
                return Err(NO_MEMORY);
            }
            BLOCKS.lock().unwrap().push((at, size));
            let (high, low) = ((at >> 16) as u16, at as u16);
            r.set_bx(high);
            r.set_cx(low);
            r.0[5] = r.0[5] & 0xFFFF_0000 | high as u32; // SI
            r.0[4] = r.0[4] & 0xFFFF_0000 | low as u32; // DI
        }
        0x0503 => {
            // another size, which may be at another address
            let (at, size) = (join(r.0[5] as u16, r.0[4] as u16), join(r.bx(), r.cx()));
            let mut blocks = BLOCKS.lock().unwrap();
            let block = blocks.iter_mut().find(|b| b.0 == at).ok_or(INVALID_HANDLE)?;
            if size == 0 {
                return Err(NO_MEMORY);
            }
            let new = new_block(size);
            if new == u32::MAX {
                return Err(NO_MEMORY);
            }
            // SAFETY: both blocks have at least this size.
            unsafe {
                let kept = block.1.min(size) as usize;
                std::ptr::copy_nonoverlapping(at as usize as *const u8, new as usize as *mut u8, kept);
            }
            free_block(block.0, block.1);
            *block = (new, size);
            let (high, low) = ((new >> 16) as u16, new as u16);
            r.set_bx(high);
            r.set_cx(low);
            r.0[5] = r.0[5] & 0xFFFF_0000 | high as u32; // SI
            r.0[4] = r.0[4] & 0xFFFF_0000 | low as u32; // DI
        }
        0x0502 => {
            let at = join(r.0[5] as u16, r.0[4] as u16);
            let mut blocks = BLOCKS.lock().unwrap();
            let i = blocks.iter().position(|b| b.0 == at).ok_or(INVALID_HANDLE)?;
            let (at, size) = blocks.swap_remove(i);
            free_block(at, size);
        }
        0x0300 if matches!(r.bx() as u8, 0x21 | 0x2F) => {
            // an interrupt as if from real mode, with its registers in a structure at ES:DI; the segments are selectors,
            // as those of GlobalDosAlloc
            const CARRY: u32 = 1;
            let at = ldt::linear(r.0[2] as u16, r.0[4] as u16).ok_or(INVALID_SELECTOR)?;
            // where each register is there, and in the context of a signal
            const FIELDS: [(usize, usize); 7] = [(0, 4), (1, 5), (2, 6), (4, 8), (5, 9), (6, 10), (7, 11)];
            let fields = at as usize as *mut u32;
            let flags = (at + 32) as usize as *mut u16;
            let segments = [(17, 2), (18, 3)]; // ES and DS, in words
            let mut g = [0u32; 19];
            // SAFETY: the program gives a structure of 50 bytes.
            unsafe {
                FIELDS.iter().for_each(|(there, here)| g[*here] = fields.add(*there).read_unaligned());
                let words = at as usize as *mut u16;
                segments.iter().for_each(|(there, here)| g[*here] = words.add(*there).read_unaligned() as u32);
                super::handle(r.bx() as u8, &mut Regs(&mut g));
                segments.iter().for_each(|(there, here)| words.add(*there).write_unaligned(g[*here] as u16));
                FIELDS.iter().for_each(|(there, here)| fields.add(*there).write_unaligned(g[*here]));
                let old = flags.read_unaligned();
                flags.write_unaligned(old & !(CARRY as u16) | (g[16] & CARRY) as u16);
            }
        }
        _ => {
            crate::cpu::journal::warn(&format!("DPMI function {:04X}h does not exist", r.ax()));
            return Err(UNSUPPORTED);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARRY: u32 = 1;

    /// AX, BX, CX, DX, and SI:DI together; returns them after the call.
    fn call(ax: u16, bx: u16, cx: u16, dx: u16, handle: u32) -> Result<[u32; 5], u16> {
        let mut g = [0u32; 19];
        (g[11], g[8], g[10], g[9]) = (ax as u32, bx as u32, cx as u32, dx as u32);
        (g[5], g[4]) = (handle >> 16, handle & 0xFFFF);
        super::handle(&mut Regs(&mut g));
        if g[16] & CARRY != 0 { Err(g[11] as u16) } else { Ok([g[11], g[8], g[10], g[9], g[5] << 16 | g[4]]) }
    }

    #[test]
    fn a_segment_of_4_gib_over_a_block() {
        let [_, high, low, _, handle] = call(0x0501, 2, 0, 0, 0).unwrap();
        let base = high << 16 | low;
        unsafe { ((base + 0x1_FFFF) as usize as *mut u8).write(7) };
        // what comes right before the block is not of anything else
        unsafe { ((base - APART) as usize as *mut u8).write(1) };
        let sel = call(0, 0, 2, 0, 0).unwrap()[0] as u16;
        call(7, sel, high as u16, low as u16, 0).unwrap();
        call(8, sel, 0xFFFF, 0xFFFF, 0).unwrap();
        call(9, sel, 0xC093, 0, 0).unwrap();
        let s = ldt::lookup(sel).unwrap();
        assert_eq!((s.base, s.limit, s.kind), (base, u32::MAX, Kind::Data32));
        let read = call(6, sel, 0, 0, 0).unwrap();
        assert_eq!((read[2], read[3]), (high, low));
        call(1, sel, 0, 0, 0).unwrap();
        call(1, sel + 8, 0, 0, 0).unwrap();
        assert_eq!(call(6, sel, 0, 0, 0), Err(INVALID_SELECTOR));
        let [_, high, low, _, handle] = call(0x0503, 3, 0, 0, handle).unwrap();
        assert_eq!(unsafe { (((high << 16 | low) + 0x1_FFFF) as usize as *const u8).read() }, 7);
        call(0x0502, 0, 0, 0, handle).unwrap();
        assert_eq!(call(0x0502, 0, 0, 0, handle), Err(INVALID_HANDLE));
    }

    #[test]
    fn a_vector_given_is_the_one_told() {
        let sel = ldt::alloc(0x1000, 0xFF, Kind::Data16).unwrap();
        call(0x0205, 0x61, sel, 0x1234, 0).unwrap();
        let r = call(0x0204, 0x61, 0, 0, 0).unwrap();
        assert_eq!((r[2], r[3]), (sel as u32, 0x1234));
        call(0x0205, 0x61, 0, 0, 0).unwrap();
        assert_eq!(call(0x0205, 0x61, 7, 0, 0), Err(INVALID_SELECTOR));
        ldt::release(sel);
    }

    #[test]
    fn pages_have_4_kib() {
        let r = call(0x0604, 1, 1, 0, 0).unwrap();
        assert_eq!((r[1], r[2]), (0, 4096));
    }
}
