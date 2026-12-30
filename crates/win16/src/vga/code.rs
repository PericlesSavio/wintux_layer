//! Runs the instructions of a program that draws on the VGA. Each access to the memory or to the ports of the screen
//! would stop the processor and cost some microseconds, thousands of times in a picture; so, after the first one, the
//! next instructions are carried out here, until one that is not known or until the program does something else.
//!
//! An instruction that cannot be done changes nothing, and the processor goes on from it.

use super::{Memory, PLANE, Registers};
use crate::cpu::ldt::{self, Kind};

/// Positions of the registers in the context of a signal.
const REGISTER: [usize; 8] = [11, 10, 9, 8, 7, 6, 5, 4]; // AX CX DX BX SP BP SI DI
const SEGMENT: [usize; 6] = [2, 15, 18, 3, 1, 0]; // ES CS SS DS FS GS
const IP: usize = 14;
const FLAGS: usize = 16;
const AX: usize = 0;
const CX: usize = 1;
const DX: usize = 2;
const BX: usize = 3;
const SP: usize = 4;
const BP: usize = 5;
const SI: usize = 6;
const DI: usize = 7;
const ES: usize = 0;
const CS: usize = 1;
const SS: usize = 2;
const DS: usize = 3;
const CARRY: u32 = 1;
const PARITY: u32 = 4;
const ADJUST: u32 = 0x10;
const ZERO: u32 = 0x40;
const SIGN: u32 = 0x80;
const BACKWARDS: u32 = 0x400;
const OVERFLOW: u32 = 0x800;
const RESULT: u32 = CARRY | PARITY | ADJUST | ZERO | SIGN | OVERFLOW;

/// Instructions without the screen after which the processor is faster, and the most in a single stop.
const QUIET: u32 = 80;
const MOST: u32 = 400_000;

#[derive(Clone, Copy)]
enum Place {
    Register(usize),
    Memory(u32),
}

pub struct Code<'a> {
    pub g: &'a mut [u32],
    pub vga: &'a mut Registers,
    pub memory: &'a Memory,
    /// Base and limit of the segments used, while their registers do not change.
    segments: [Option<(u32, u32)>; 6],
    /// Where the next byte of the instruction is.
    next: u16,
    quiet: u32,
    /// The stack counts with SP, not with ESP.
    short_stack: bool,
}

fn bits(size: u32) -> u32 {
    size * 8
}

fn cut(v: u32, size: u32) -> u32 {
    if size == 4 { v } else { v & ((1 << bits(size)) - 1) }
}

fn top(v: u32, size: u32) -> bool {
    v >> (bits(size) - 1) & 1 != 0
}

fn extend(v: u32, size: u32) -> u32 {
    match size {
        1 => v as i8 as u32,
        2 => v as i16 as u32,
        _ => v,
    }
}

fn result_flags(r: u32, size: u32) -> u32 {
    let mut f = 0;
    if r == 0 {
        f |= ZERO;
    }
    if top(r, size) {
        f |= SIGN;
    }
    if (r as u8).count_ones().is_multiple_of(2) {
        f |= PARITY;
    }
    f
}

/// ADD, OR, ADC, SBB, AND, SUB, XOR and CMP, by their numbers: the result and the flags.
fn arithmetic(op: u8, a: u32, b: u32, carry: u32, size: u32) -> (u32, u32) {
    let c = if op == 2 || op == 3 { carry as u64 } else { 0 };
    let (r, mut f) = match op {
        0 | 2 => {
            let whole = a as u64 + b as u64 + c;
            let r = cut(whole as u32, size);
            let mut f = (whole >> bits(size)) as u32 & CARRY;
            if top((a ^ r) & (b ^ r), size) {
                f |= OVERFLOW;
            }
            (r, f | (a ^ b ^ r) & ADJUST)
        }
        3 | 5 | 7 => {
            let r = cut((a as u64).wrapping_sub(b as u64 + c) as u32, size);
            let mut f = ((a as u64) < b as u64 + c) as u32;
            if top((a ^ b) & (a ^ r), size) {
                f |= OVERFLOW;
            }
            (r, f | (a ^ b ^ r) & ADJUST)
        }
        1 => (a | b, 0),
        4 => (a & b, 0),
        _ => (a ^ b, 0),
    };
    f |= result_flags(r, size);
    (r, f)
}

/// ROL, ROR, SHL, SHR and SAR, by their numbers: the result and the flags. `count` from 1 to 31.
fn shift(op: u8, a: u32, count: u32, size: u32, flags: u32) -> Option<(u32, u32)> {
    let n = bits(size);
    let turn = count % n;
    let (r, carry) = match op {
        0 => {
            let r = if turn == 0 { a } else { cut(a << turn | a >> (n - turn), size) };
            (r, r & 1 != 0)
        }
        1 => {
            let r = if turn == 0 { a } else { cut(a >> turn | a << (n - turn), size) };
            (r, top(r, size))
        }
        4 | 6 => {
            let whole = (a as u64) << count;
            (cut(whole as u32, size), whole >> n & 1 != 0)
        }
        5 => ((a as u64 >> count) as u32, a as u64 >> (count - 1) & 1 != 0),
        7 => {
            let a = extend(a, size) as i32 as i64;
            (cut((a >> count) as u32, size), a >> (count - 1) & 1 != 0)
        }
        _ => return None,
    };
    let over = match op {
        1 => top(r ^ r << 1, size),
        5 => top(a, size),
        7 => false,
        _ => top(r, size) != carry,
    };
    let kept = if op < 2 { flags & (PARITY | ADJUST | ZERO | SIGN) } else { result_flags(r, size) };
    Some((r, kept | if carry { CARRY } else { 0 } | if over { OVERFLOW } else { 0 }))
}

impl<'a> Code<'a> {
    pub fn new(g: &'a mut [u32], vga: &'a mut Registers, memory: &'a Memory) -> Code<'a> {
        Code { g, vga, memory, segments: [None; 6], next: 0, quiet: 0, short_stack: false }
    }

    /// Runs from where the program is. `false`: not even the first instruction could be done.
    pub fn run(&mut self) -> bool {
        if ldt::lookup(self.g[SEGMENT[CS]] as u16).is_none_or(|s| s.kind != Kind::Code16) {
            return false;
        }
        self.short_stack = ldt::lookup(self.g[SEGMENT[SS]] as u16).is_some_and(|s| s.kind == Kind::Data16);
        let mut done = 0;
        while self.quiet < QUIET && done < MOST {
            self.next = self.g[IP] as u16;
            if self.step().is_none() {
                break;
            }
            self.g[IP] = self.next as u32;
            self.quiet += 1;
            done += 1;
        }
        done > 0
    }

    // ---- registers and memory ----

    fn get(&self, n: usize, size: u32) -> u32 {
        if size == 1 && n > 3 { self.g[REGISTER[n - 4]] >> 8 & 0xFF } else { cut(self.g[REGISTER[n]], size) }
    }

    fn set(&mut self, n: usize, size: u32, v: u32) {
        let (at, mask, shift) = match size {
            1 if n > 3 => (n - 4, 0xFF00, 8),
            1 => (n, 0xFF, 0),
            2 => (n, 0xFFFF, 0),
            _ => (n, u32::MAX, 0),
        };
        let r = &mut self.g[REGISTER[at]];
        *r = *r & !mask | v << shift & mask;
    }

    fn word(&self, n: usize) -> u16 {
        self.g[REGISTER[n]] as u16
    }

    fn segment(&mut self, n: usize) -> Option<(u32, u32)> {
        if self.segments[n].is_none() {
            self.segments[n] = ldt::lookup(self.g[SEGMENT[n]] as u16).map(|s| (s.base, s.limit));
        }
        self.segments[n]
    }

    fn load_segment(&mut self, n: usize, v: u32) -> Option<()> {
        let s = ldt::lookup(v as u16)?;
        self.g[SEGMENT[n]] = v & 0xFFFF;
        self.segments[n] = Some((s.base, s.limit));
        Some(())
    }

    fn linear(&mut self, segment: usize, offset: u16, size: u32) -> Option<u32> {
        let (base, limit) = self.segment(segment)?;
        (offset as u32 + size - 1 <= limit).then(|| base.wrapping_add(offset as u32))
    }

    fn on_screen(&self, at: u32) -> Option<usize> {
        let place = (at as usize).wrapping_sub(self.memory.window);
        (place < PLANE).then_some(place)
    }

    fn load(&mut self, at: u32, size: u32) -> u32 {
        if let Some(place) = self.on_screen(at) {
            self.quiet = 0;
            let bytes = (0..size).rev();
            return bytes.fold(0, |v, i| v << 8 | self.vga.byte(self.memory, place + i as usize) as u32);
        }
        // SAFETY: inside a segment of the program.
        unsafe {
            match size {
                1 => *(at as usize as *const u8) as u32,
                2 => (at as usize as *const u16).read_unaligned() as u32,
                _ => (at as usize as *const u32).read_unaligned(),
            }
        }
    }

    fn store(&mut self, at: u32, size: u32, v: u32) {
        if let Some(place) = self.on_screen(at) {
            self.quiet = 0;
            for i in 0..size {
                self.vga.set_byte(self.memory, place + i as usize, (v >> bits(i)) as u8);
            }
            return;
        }
        // SAFETY: as above.
        unsafe {
            match size {
                1 => *(at as usize as *mut u8) = v as u8,
                2 => (at as usize as *mut u16).write_unaligned(v as u16),
                _ => (at as usize as *mut u32).write_unaligned(v),
            }
        }
    }

    fn read(&mut self, p: Place, size: u32) -> u32 {
        match p {
            Place::Register(n) => self.get(n, size),
            Place::Memory(at) => self.load(at, size),
        }
    }

    fn write(&mut self, p: Place, size: u32, v: u32) {
        match p {
            Place::Register(n) => self.set(n, size, v),
            Place::Memory(at) => self.store(at, size, v),
        }
    }

    // ---- parts of the instruction ----

    fn immediate(&mut self, size: u32) -> Option<u32> {
        let at = self.linear(CS, self.next, size)?;
        self.next = self.next.wrapping_add(size as u16);
        Some(self.load(at, size))
    }

    fn signed_byte(&mut self) -> Option<u32> {
        Some(extend(self.immediate(1)?, 1))
    }

    /// The offset in memory of an operand and its segment.
    fn address(&mut self, modrm: u8, prefix: Option<usize>) -> Option<(usize, u16)> {
        let (mode, rm) = (modrm >> 6, modrm & 7);
        let (bx, bp, si, di) = (self.word(BX), self.word(BP), self.word(SI), self.word(DI));
        let (mut at, mut segment) = match rm {
            0 => (bx.wrapping_add(si), DS),
            1 => (bx.wrapping_add(di), DS),
            2 => (bp.wrapping_add(si), SS),
            3 => (bp.wrapping_add(di), SS),
            4 => (si, DS),
            5 => (di, DS),
            6 => (bp, SS),
            _ => (bx, DS),
        };
        match mode {
            0 if rm == 6 => (at, segment) = (self.immediate(2)? as u16, DS),
            1 => at = at.wrapping_add(self.signed_byte()? as u16),
            2 => at = at.wrapping_add(self.immediate(2)? as u16),
            _ => {}
        }
        Some((prefix.unwrap_or(segment), at))
    }

    fn operand(&mut self, modrm: u8, prefix: Option<usize>, size: u32) -> Option<Place> {
        if modrm >> 6 == 3 {
            return Some(Place::Register((modrm & 7) as usize));
        }
        let (segment, at) = self.address(modrm, prefix)?;
        self.linear(segment, at, size).map(Place::Memory)
    }

    fn set_flags(&mut self, which: u32, flags: u32) {
        self.g[FLAGS] = self.g[FLAGS] & !which | flags & which;
    }

    fn condition(&self, n: u8) -> bool {
        let f = self.g[FLAGS];
        let on = |bit| f & bit != 0;
        let yes = match n >> 1 & 7 {
            0 => on(OVERFLOW),
            1 => on(CARRY),
            2 => on(ZERO),
            3 => on(CARRY | ZERO),
            4 => on(SIGN),
            5 => on(PARITY),
            6 => on(SIGN) != on(OVERFLOW),
            _ => on(ZERO) || on(SIGN) != on(OVERFLOW),
        };
        yes != (n & 1 != 0)
    }

    fn jump(&mut self, by: u32, when: bool) {
        if when {
            self.next = self.next.wrapping_add(by as u16);
        }
    }

    fn push(&mut self, v: u32, size: u32) -> Option<()> {
        if !self.short_stack {
            return None;
        }
        let sp = self.word(SP).wrapping_sub(size as u16);
        let at = self.linear(SS, sp, size)?;
        self.store(at, size, v);
        self.set(SP, 2, sp as u32);
        Some(())
    }

    /// The value on the stack, which `popped` takes away once it was used.
    fn peek(&mut self, size: u32) -> Option<u32> {
        if !self.short_stack {
            return None;
        }
        let at = self.linear(SS, self.word(SP), size)?;
        Some(self.load(at, size))
    }

    fn popped(&mut self, size: u32) {
        let sp = self.word(SP).wrapping_add(size as u16);
        self.set(SP, 2, sp as u32);
    }

    /// MOVS, STOS and LODS.
    fn string(&mut self, op: u8, size: u32, prefix: Option<usize>, repeated: bool) -> Option<()> {
        let step = if self.g[FLAGS] & BACKWARDS != 0 { size.wrapping_neg() } else { size };
        let (reads, writes) = (op != 0xAA, op != 0xAC);
        let times = if repeated { self.word(CX) as u32 } else { 1 };
        for _ in 0..times {
            let from = if reads { self.linear(prefix.unwrap_or(DS), self.word(SI), size)? } else { 0 };
            let to = if writes { self.linear(ES, self.word(DI), size)? } else { 0 };
            let v = if reads { self.load(from, size) } else { self.get(AX, size) };
            if writes {
                self.store(to, size, v);
                self.set(DI, 2, (self.word(DI) as u32).wrapping_add(step));
            } else {
                self.set(AX, size, v);
            }
            if reads {
                self.set(SI, 2, (self.word(SI) as u32).wrapping_add(step));
            }
            if repeated {
                self.set(CX, 2, (self.word(CX) as u32).wrapping_sub(1));
            }
        }
        Some(())
    }

    fn port(&mut self, output: bool, size: u32) -> Option<()> {
        let port = self.word(DX);
        if !super::is_port(port) {
            return None;
        }
        self.quiet = 0;
        if output {
            for i in 0..size {
                self.vga.output(port + i as u16, (self.get(AX, 4) >> bits(i)) as u8);
            }
        } else {
            let v = (0..size).rev().fold(0, |v, i| v << 8 | self.vga.input(port + i as u16) as u32);
            self.set(AX, size, v);
        }
        Some(())
    }

    /// One instruction. `None`: it is not known, or its memory is not there, and nothing changed.
    fn step(&mut self) -> Option<()> {
        let (mut wide, mut repeated, mut prefix) = (2, false, None);
        let op = loop {
            match self.immediate(1)? as u8 {
                0x66 => wide = 4,
                0xF3 => repeated = true,
                0x26 => prefix = Some(ES),
                0x2E => prefix = Some(CS),
                0x36 => prefix = Some(SS),
                0x3E => prefix = Some(DS),
                0x64 => prefix = Some(4),
                0x65 => prefix = Some(5),
                op => break op,
            }
        };
        let size = if op & 1 == 0 { 1 } else { wide };
        if repeated && !matches!(op, 0xA4 | 0xA5 | 0xAA..=0xAD) {
            return None;
        }
        let carry = self.g[FLAGS] & CARRY;
        match op {
            0x00..=0x3F if op & 7 < 6 => {
                let what = op >> 3;
                let (to, a, b) = match op & 7 {
                    n @ 0..=3 => {
                        let modrm = self.immediate(1)? as u8;
                        let r = Place::Register((modrm >> 3 & 7) as usize);
                        let rm = self.operand(modrm, prefix, size)?;
                        let (to, from) = if n < 2 { (rm, r) } else { (r, rm) };
                        (to, self.read(to, size), self.read(from, size))
                    }
                    _ => (Place::Register(AX), self.get(AX, size), self.immediate(size)?),
                };
                let (r, f) = arithmetic(what, a, b, carry, size);
                if what != 7 {
                    self.write(to, size, r);
                }
                self.set_flags(RESULT, f);
            }
            0x06 | 0x0E | 0x16 | 0x1E => self.push(self.g[SEGMENT[(op >> 3) as usize]] & 0xFFFF, wide)?,
            0x07 | 0x1F => {
                let v = self.peek(wide)?;
                self.load_segment((op >> 3) as usize, v)?;
                self.popped(wide);
            }
            0x0F => return self.second_table(prefix, wide),
            0x40..=0x4F => {
                let (n, what) = ((op & 7) as usize, if op < 0x48 { 0 } else { 5 });
                let (r, f) = arithmetic(what, self.get(n, wide), 1, 0, wide);
                self.set(n, wide, r);
                self.set_flags(RESULT & !CARRY, f);
            }
            0x50..=0x57 => self.push(self.get((op & 7) as usize, wide), wide)?,
            0x58..=0x5F => {
                let v = self.peek(wide)?;
                self.popped(wide);
                self.set((op & 7) as usize, wide, v);
            }
            0x68 => {
                let v = self.immediate(wide)?;
                self.push(v, wide)?;
            }
            0x6A => {
                let v = self.signed_byte()?;
                self.push(v, wide)?;
            }
            0x70..=0x7F => {
                let by = self.signed_byte()?;
                self.jump(by, self.condition(op));
            }
            0x80 | 0x81 | 0x83 => {
                let modrm = self.immediate(1)? as u8;
                let p = self.operand(modrm, prefix, size)?;
                let b = if op == 0x83 { cut(self.signed_byte()?, size) } else { self.immediate(size)? };
                let a = self.read(p, size);
                let what = modrm >> 3 & 7;
                let (r, f) = arithmetic(what, a, b, carry, size);
                if what != 7 {
                    self.write(p, size, r);
                }
                self.set_flags(RESULT, f);
            }
            0x84..=0x8B => {
                let modrm = self.immediate(1)? as u8;
                let r = Place::Register((modrm >> 3 & 7) as usize);
                let rm = self.operand(modrm, prefix, size)?;
                match op {
                    0x84 | 0x85 => {
                        let (_, f) = arithmetic(4, self.read(r, size), self.read(rm, size), 0, size);
                        self.set_flags(RESULT, f);
                    }
                    0x86 | 0x87 => {
                        let (a, b) = (self.read(r, size), self.read(rm, size));
                        self.write(rm, size, a);
                        self.write(r, size, b);
                    }
                    0x88 | 0x89 => {
                        let v = self.read(r, size);
                        self.write(rm, size, v);
                    }
                    _ => {
                        let v = self.read(rm, size);
                        self.write(r, size, v);
                    }
                }
            }
            0x8C | 0x8E => {
                let modrm = self.immediate(1)? as u8;
                let n = (modrm >> 3 & 7) as usize;
                if n > 5 || op == 0x8E && (n == CS || n == SS) {
                    return None;
                }
                let is_register = modrm >> 6 == 3;
                let p = self.operand(modrm, prefix, 2)?;
                if op == 0x8E {
                    let v = self.read(p, 2);
                    self.load_segment(n, v)?;
                } else {
                    self.write(p, if is_register { wide } else { 2 }, self.g[SEGMENT[n]] & 0xFFFF);
                }
            }
            0x8D => {
                let modrm = self.immediate(1)? as u8;
                if modrm >> 6 == 3 {
                    return None;
                }
                let (_, at) = self.address(modrm, prefix)?;
                self.set((modrm >> 3 & 7) as usize, wide, at as u32);
            }
            0x90..=0x97 => {
                let n = (op & 7) as usize;
                let (a, b) = (self.get(AX, wide), self.get(n, wide));
                self.set(AX, wide, b);
                self.set(n, wide, a);
            }
            0x98 => self.set(AX, wide, extend(self.get(AX, wide / 2), wide / 2)),
            0x99 => {
                let sign = if top(self.get(AX, wide), wide) { u32::MAX } else { 0 };
                self.set(DX, wide, sign);
            }
            0xA0..=0xA3 => {
                let offset = self.immediate(2)? as u16;
                let p = Place::Memory(self.linear(prefix.unwrap_or(DS), offset, size)?);
                if op < 0xA2 {
                    let v = self.read(p, size);
                    self.set(AX, size, v);
                } else {
                    self.write(p, size, self.get(AX, size));
                }
            }
            0xA8 | 0xA9 => {
                let b = self.immediate(size)?;
                let (_, f) = arithmetic(4, self.get(AX, size), b, 0, size);
                self.set_flags(RESULT, f);
            }
            0xA4 | 0xA5 | 0xAA..=0xAD => self.string(op & 0xFE, size, prefix, repeated)?,
            0xB0..=0xBF => {
                let size = if op < 0xB8 { 1 } else { wide };
                let v = self.immediate(size)?;
                self.set((op & 7) as usize, size, v);
            }
            0xC0 | 0xC1 | 0xD0..=0xD3 => {
                let modrm = self.immediate(1)? as u8;
                let p = self.operand(modrm, prefix, size)?;
                let count = match op {
                    0xC0 | 0xC1 => self.immediate(1)?,
                    0xD0 | 0xD1 => 1,
                    _ => self.get(CX, 1),
                } & 31;
                if count != 0 {
                    let a = self.read(p, size);
                    let (r, f) = shift(modrm >> 3 & 7, a, count, size, self.g[FLAGS])?;
                    self.write(p, size, r);
                    self.set_flags(RESULT, f);
                }
            }
            0xC4 | 0xC5 => {
                let modrm = self.immediate(1)? as u8;
                let Place::Memory(at) = self.operand(modrm, prefix, wide + 2)? else { return None };
                let (offset, segment) = (self.load(at, wide), self.load(at + wide, 2));
                self.load_segment(if op == 0xC4 { ES } else { DS }, segment)?;
                self.set((modrm >> 3 & 7) as usize, wide, offset);
            }
            0xC6 | 0xC7 => {
                let modrm = self.immediate(1)? as u8;
                let p = self.operand(modrm, prefix, size)?;
                let v = self.immediate(size)?;
                self.write(p, size, v);
            }
            0xD7 => {
                let offset = self.word(BX).wrapping_add(self.get(AX, 1) as u16);
                let at = self.linear(prefix.unwrap_or(DS), offset, 1)?;
                let v = self.load(at, 1);
                self.set(AX, 1, v);
            }
            0xE0..=0xE2 => {
                let by = self.signed_byte()?;
                let left = self.word(CX).wrapping_sub(1);
                self.set(CX, 2, left as u32);
                let zero = self.g[FLAGS] & ZERO != 0;
                self.jump(by, left != 0 && (op == 0xE2 || zero == (op == 0xE1)));
            }
            0xE3 => {
                let by = self.signed_byte()?;
                self.jump(by, self.word(CX) == 0);
            }
            0xE9 if wide == 2 => {
                let by = self.immediate(2)?;
                self.jump(by, true);
            }
            0xEB => {
                let by = self.signed_byte()?;
                self.jump(by, true);
            }
            0xEC..=0xEF => self.port(op > 0xED, size)?,
            0xF6 | 0xF7 => {
                let modrm = self.immediate(1)? as u8;
                let p = self.operand(modrm, prefix, size)?;
                match modrm >> 3 & 7 {
                    0 => {
                        let b = self.immediate(size)?;
                        let (_, f) = arithmetic(4, self.read(p, size), b, 0, size);
                        self.set_flags(RESULT, f);
                    }
                    2 => {
                        let v = self.read(p, size);
                        self.write(p, size, cut(!v, size));
                    }
                    3 => {
                        let (r, f) = arithmetic(5, 0, self.read(p, size), 0, size);
                        self.write(p, size, r);
                        self.set_flags(RESULT, f);
                    }
                    4 => {
                        let whole = self.get(AX, size) as u64 * self.read(p, size) as u64;
                        let high = (whole >> bits(size)) as u32;
                        if size == 1 {
                            self.set(AX, 2, whole as u32);
                        } else {
                            self.set(AX, size, whole as u32);
                            self.set(DX, size, high);
                        }
                        self.set_flags(CARRY | OVERFLOW, if high != 0 { CARRY | OVERFLOW } else { 0 });
                    }
                    _ => return None,
                }
            }
            0xFA | 0xFB => {} // interrupts are not of the program
            0xFC => self.set_flags(BACKWARDS, 0),
            0xFD => self.set_flags(BACKWARDS, BACKWARDS),
            0xFE | 0xFF => {
                let modrm = self.immediate(1)? as u8;
                let what = modrm >> 3 & 7;
                if !(what < 2 || what == 6 && op == 0xFF) {
                    return None;
                }
                let p = self.operand(modrm, prefix, size)?;
                let a = self.read(p, size);
                if what == 6 {
                    return self.push(a, size);
                }
                let (r, f) = arithmetic(what * 5, a, 1, 0, size);
                self.write(p, size, r);
                self.set_flags(RESULT & !CARRY, f);
            }
            _ => return None,
        }
        Some(())
    }

    /// The instructions that begin with 0Fh.
    fn second_table(&mut self, prefix: Option<usize>, wide: u32) -> Option<()> {
        let op = self.immediate(1)? as u8;
        match op {
            0x80..=0x8F if wide == 2 => {
                let by = self.immediate(2)?;
                self.jump(by, self.condition(op));
            }
            0xB6 | 0xB7 | 0xBE | 0xBF => {
                let size = 1 + (op & 1) as u32;
                let modrm = self.immediate(1)? as u8;
                let p = self.operand(modrm, prefix, size)?;
                let v = self.read(p, size);
                self.set((modrm >> 3 & 7) as usize, wide, if op < 0xB8 { v } else { extend(v, size) });
            }
            _ => return None,
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::arch::asm;

    /// The same operation by the processor.
    macro_rules! native {
        ($op:literal, $a:expr, $b:expr, $carry:expr, $kind:ident, $size:literal) => {{
            let (mut a, flags): (u32, u32) = ($a, 0);
            let mut flags = flags;
            // SAFETY: only registers and the flags.
            unsafe {
                asm!(
                    "shr {f:e}, 1", concat!($op, " {a", $size, "}, {b", $size, "}"), "pushfd", "pop {f:e}",
                    a = inout($kind) a, b = in($kind) $b, f = inout(reg) $carry => flags,
                );
            }
            (a, flags)
        }};
    }

    #[test]
    fn arithmetic_is_the_one_of_the_processor() {
        const VALUES: [u32; 12] =
            [0, 1, 0x0F, 0x10, 0x7F, 0x80, 0xFF, 0x7FFF, 0x8000, 0xFFFF, 0x7FFF_FFFF, 0x8000_0000];
        let check = |op: u8, a: u32, b: u32, carry: u32, size: u32, (r, f): (u32, u32)| {
            let (mine, flags) = arithmetic(op, cut(a, size), cut(b, size), carry, size);
            // the processor does not define this flag for the logical ones
            let compared = if matches!(op, 1 | 4 | 6) { RESULT & !ADJUST } else { RESULT };
            let expected = if op == 7 { mine } else { cut(r, size) };
            let what = format!("{op} {a:x} {b:x} carry {carry} size {size}");
            assert_eq!((mine, flags & compared), (expected, f & compared), "{what}");
        };
        for a in VALUES {
            for b in VALUES {
                for c in [0, 1] {
                    macro_rules! all {
                        ($n:literal, $op:literal) => {
                            check($n, a, b, c, 2, native!($op, a, b, c, reg, ":x"));
                            check($n, a, b, c, 4, native!($op, a, b, c, reg, ":e"));
                            check($n, a, b, c, 1, native!($op, a, b, c, reg_abcd, ":l"));
                        };
                    }
                    all!(0, "add");
                    all!(1, "or");
                    all!(2, "adc");
                    all!(3, "sbb");
                    all!(4, "and");
                    all!(5, "sub");
                    all!(6, "xor");
                    all!(7, "cmp");
                }
            }
        }
    }

    #[test]
    fn shifts_are_the_ones_of_the_processor() {
        for a in [1u32, 0x55, 0x80, 0xC3, 0x8001, 0x7FFE, 0x8000_0001] {
            for count in 1..32u32 {
                macro_rules! one {
                    ($n:literal, $op:literal, $kind:ident, $s:literal, $size:literal) => {{
                        let (mut r, mut f) = (a, 0u32);
                        // SAFETY: only registers and the flags.
                        unsafe {
                            asm!("xor {f:e}, {f:e}", concat!($op, " {r", $s, "}, cl"), "pushfd", "pop {f:e}",
                                r = inout($kind) r, f = inout(reg) f, in("ecx") count);
                        }
                        let (mine, flags) = shift($n, cut(a, $size), count, $size, 0).unwrap();
                        assert_eq!(mine, cut(r, $size), "{} {a:x} {count} {}", $op, $size);
                        let mut compared = if $n < 2 { CARRY } else { CARRY | PARITY | ZERO | SIGN };
                        if count == 1 {
                            compared |= OVERFLOW;
                        }
                        if $n < 7 && $n > 1 && count > bits($size) {
                            compared &= !CARRY; // not defined
                        }
                        assert_eq!(flags & compared, f & compared, "{} {a:x} {count} {}", $op, $size);
                    }};
                }
                macro_rules! all {
                    ($n:literal, $op:literal) => {
                        one!($n, $op, reg_abcd, ":l", 1);
                        one!($n, $op, reg, ":x", 2);
                        one!($n, $op, reg, ":e", 4);
                    };
                }
                all!(0, "rol");
                all!(1, "ror");
                all!(4, "shl");
                all!(5, "shr");
                all!(7, "sar");
            }
        }
    }
}
