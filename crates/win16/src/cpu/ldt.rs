//! LDT descriptors (modify_ldt): 16-bit segments for Win16 code and data.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::c_long;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

unsafe extern "C" {
    fn syscall(num: c_long, ...) -> c_long;
}

const SYS_MODIFY_LDT: c_long = 123; // i386

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Code16,
    /// 32-bit code: some programs turn their own drawing routines into it.
    Code32,
    Data16,
    /// Data whose use as a stack counts with 32 bits.
    Data32,
}

impl Kind {
    fn is_data(self) -> bool {
        matches!(self, Kind::Data16 | Kind::Data32)
    }

    fn is_32(self) -> bool {
        matches!(self, Kind::Code32 | Kind::Data32)
    }
}

/// Kind of the segment with these bytes 5 and 6 of a descriptor.
pub fn kind_of(access: u8, more: u8) -> Kind {
    match (access & 8 != 0, more & 0x40 != 0) {
        (true, true) => Kind::Code32,
        (true, false) => Kind::Code16,
        (false, true) => Kind::Data32,
        (false, false) => Kind::Data16,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Seg {
    pub base: u32,
    pub limit: u32,
    pub kind: Kind,
}

impl Seg {
    /// Its length, which only does not fit when it is all the memory.
    pub fn size(&self) -> u32 {
        self.limit.saturating_add(1)
    }
}

/// Layout of Linux `struct user_desc` (16 bytes).
#[repr(C)]
struct UserDesc {
    entry_number: u32,
    base_addr: u32,
    limit: u32,
    flags: u32,
}

/// The selectors in use, each with what the kernel has in its entry.
static TABLE: Mutex<BTreeMap<u16, Seg>> = Mutex::new(BTreeMap::new());
/// First entry never used; entry 0 stays reserved (Win16 "null" selector).
static NEXT: Mutex<u32> = Mutex::new(1);
/// Freed entries, for reuse; the one freed first comes first.
static FREE: Mutex<VecDeque<u32>> = Mutex::new(VecDeque::new());

/// How many of the entries freed last are not reused yet.
const QUARANTINE: usize = 256;

/// Calls of `modify_ldt`, the ones that were not needed, and the highest entry written.
static WRITES: AtomicU32 = AtomicU32::new(0);
static AVOIDED: AtomicU32 = AtomicU32::new(0);
static HIGHEST: AtomicU32 = AtomicU32::new(0);

/// The kernel is not told of the segments: enough to load a program and to read it, but not to run it. The tests are
/// always so, except the ones that run 16-bit code, which are only run when they are asked for: see `with_kernel`.
static IS_PRETENDED: AtomicBool = AtomicBool::new(cfg!(test));

/// From now on `modify_ldt` is never called. No 16-bit code can run in this process.
pub fn pretend() {
    IS_PRETENDED.store(true, Ordering::Relaxed);
}

/// For the tests that run 16-bit code.
#[cfg(test)]
pub fn with_kernel() {
    IS_PRETENDED.store(false, Ordering::Relaxed);
}

/// LDT selector (RPL 3) of an entry.
fn selector(entry: u32) -> u16 {
    ((entry << 3) | 7) as u16
}

/// The first of `count` consecutive entries to use, given the freed ones, in the order in which they were freed, and the
/// first one never used. Freed entries come before new ones, which keeps the LDT small, and the one freed the longest
/// ago comes first. The last ones freed wait until there is nothing else: a program that uses memory it has freed is
/// more likely to stop there than to damage another block.
fn choose(free: &VecDeque<u32>, next: u32, count: u32) -> Option<u32> {
    let among = |usable: usize| {
        if count == 1 {
            return free.iter().take(usable).next().copied();
        }
        let all: BTreeSet<u32> = free.iter().take(usable).copied().collect();
        free.iter().take(usable).copied().find(|first| (1..count).all(|i| all.contains(&(first + i))))
    };
    among(free.len().saturating_sub(QUARANTINE))
        .or_else(|| (next + count <= MAX).then_some(next))
        .or_else(|| among(free.len()))
}

/// Reserves `count` consecutive entries.
fn reserve(count: u32) -> Option<u32> {
    let mut next = NEXT.lock().unwrap();
    let mut free = FREE.lock().unwrap();
    let first = choose(&free, *next, count)?;
    if first == *next {
        *next += count;
    } else {
        free.retain(|e| !(first..first + count).contains(e));
    }
    Some(first)
}

/// Creates a 16-bit segment over [base, base + limit]; returns the selector.
pub fn alloc(base: u32, limit: u32, kind: Kind) -> Result<u16, String> {
    let entry = reserve(1).ok_or("no selectors left")?;
    write_entry(entry, base, limit, kind)?;
    Ok(selector(entry))
}

/// The segment of a selector in use.
pub fn lookup(sel: u16) -> Option<Seg> {
    TABLE.lock().unwrap().get(&sel).copied()
}

/// Linear address of a far pointer `sel:off`.
pub fn linear(sel: u16, off: u16) -> Option<u32> {
    lookup(sel).map(|s| s.base.wrapping_add(off as u32))
}

/// Allocates `size` bytes starting at `base` as a run of consecutive selectors, 64 KiB apart
/// ("huge" pointers: the next selector is the previous + 8, the `__AHINCR`). Returns the first.
pub fn alloc_run(base: u32, size: u32, kind: Kind) -> Result<u16, String> {
    let chunks = size.max(1).div_ceil(0x1_0000);
    let first_entry = reserve(chunks).ok_or("no selectors left")?;
    for i in 0..chunks {
        let chunk_base = base.wrapping_add(i * 0x1_0000);
        // each selector reaches the end of the block, which is what 32-bit code relies on
        write_entry(first_entry + i, chunk_base, size.max(1) - i * 0x1_0000 - 1, kind)?;
    }
    Ok(selector(first_entry))
}

/// `count` consecutive selectors still without memory; returns the first.
pub fn alloc_empty(count: u16) -> Result<u16, String> {
    let count = count.max(1) as u32;
    let first = reserve(count).ok_or("no selectors left")?;
    for entry in first..first + count {
        write_entry(entry, 0, 0, Kind::Data16)?;
    }
    Ok(selector(first))
}

/// The memory of the machine below 1 MiB, that programs reach with selectors of their own: the area of the BIOS, the
/// screen. Here it is only zeros, with the clock of the BIOS, for which some programs wait: ticks of 55 ms at 0040:006C.
fn machine_memory() -> u32 {
    static AT: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *AT.get_or_init(|| {
        let base = crate::cpu::trans::map_rwx(0x11_0000) as usize as u32;
        let clock = (base + 0x46C) as usize;
        std::thread::spawn(move || {
            let mut ticks = 0u32;
            loop {
                ticks = ticks.wrapping_add(1);
                std::thread::sleep(std::time::Duration::from_millis(55));
                // SAFETY: inside the area above, which lasts as long as the process.
                unsafe { (clock as *mut u32).write_volatile(ticks) };
            }
        });
        base
    })
}

/// The limit as the processor keeps it, in 20 bits: from 1 MiB on it counts pages, not bytes.
fn kept_limit(limit: u32) -> (u32, bool) {
    if limit > 0xF_FFFF { (limit >> 12, true) } else { (limit, false) }
}

fn write_entry(entry: u32, base: u32, limit: u32, kind: Kind) -> Result<(), String> {
    // selectors with no memory yet start at 0 too, and so do those of all the memory (4 GiB)
    let is_machine = (1..0x10_0000).contains(&base) && limit <= 0xFFFF;
    let base = if is_machine { machine_memory() + base } else { base };
    let segment = Seg { base, limit, kind };
    // a freed selector is not in the table, so it is always written when it is used again
    if lookup(selector(entry)) == Some(segment) {
        AVOIDED.fetch_add(1, Ordering::Relaxed);
        return Ok(());
    }
    let contents = if kind.is_data() { 0 } else { 2 };
    let flags = kind.is_32() as u32 | (contents << 1) | (1 << 6);
    let (kept, pages) = kept_limit(limit);
    let flags = flags | (pages as u32) << 4;
    let mut d = UserDesc { entry_number: entry, base_addr: base, limit: kept, flags };
    if !IS_PRETENDED.load(Ordering::Relaxed) {
        WRITES.fetch_add(1, Ordering::Relaxed);
        let r = unsafe {
            syscall(SYS_MODIFY_LDT, 1 as c_long, &mut d as *mut UserDesc, std::mem::size_of::<UserDesc>() as c_long)
        };
        if r != 0 {
            return Err(format!("modify_ldt failed ({r}) at entry {entry}"));
        }
    }
    HIGHEST.fetch_max(entry, Ordering::Relaxed);
    TABLE.lock().unwrap().insert(selector(entry), segment);
    Ok(())
}

/// Repoints a selector in use (GlobalReAlloc of a block that moved).
pub fn update(sel: u16, base: u32, limit: u32) -> Result<(), String> {
    let kind = lookup(sel).map_or(Kind::Data16, |s| s.kind);
    redefine(sel, base, limit, kind)
}

/// Changes a selector in use entirely. A freed one stays free: written again, it would have two owners when it is reused.
pub fn redefine(sel: u16, base: u32, limit: u32, kind: Kind) -> Result<(), String> {
    if lookup(sel).is_none() {
        return Err(format!("selector {sel:04x} is not in use"));
    }
    write_entry((sel as u32) >> 3, base, limit, kind)
}

/// The 8 bytes of a selector's descriptor, as the processor keeps them.
pub fn descriptor(sel: u16) -> Option<[u8; 8]> {
    let s = lookup(sel)?;
    let (kept, pages) = kept_limit(s.limit);
    let (b, l) = (s.base.to_le_bytes(), kept.to_le_bytes());
    let access = if s.kind.is_data() { 0xF3 } else { 0xFB }; // present, for programs, accessed
    let big = if s.kind.is_32() { 0x40 } else { 0 };
    Some([l[0], l[1], b[0], b[1], b[2], access, l[2] & 0xF | big | (pages as u8) << 7, b[3]])
}

pub fn set_descriptor(sel: u16, d: [u8; 8]) -> Result<(), String> {
    let base = u32::from_le_bytes([d[2], d[3], d[4], d[7]]);
    let mut limit = u32::from_le_bytes([d[0], d[1], d[6] & 0xF, 0]);
    if d[6] & 0x80 != 0 {
        limit = limit << 12 | 0xFFF;
    }
    redefine(sel, base, limit, kind_of(d[5], d[6]))
}

/// Returns a selector to the free list (the old descriptor is overwritten when it is reused).
pub fn release(sel: u16) {
    if std::env::var_os("WIN16_NO_LDT_REUSE").is_some() {
        return;
    }
    if TABLE.lock().unwrap().remove(&sel).is_some() {
        FREE.lock().unwrap().push_back((sel as u32) >> 3);
    }
}

/// Frees a run of `chunks` consecutive selectors (freed global block).
pub fn release_run(sel: u16, chunks: u32) {
    for i in 0..chunks {
        release(sel.wrapping_add((i * 8) as u16));
    }
}

/// Entries of the LDT, a limit of the processor.
pub const MAX: u32 = 8192;

/// Selectors in use.
pub fn usage() -> usize {
    TABLE.lock().unwrap().len()
}

/// What was asked of the kernel so far, for a report.
pub fn activity() -> String {
    let [writes, avoided, highest] = [&WRITES, &AVOIDED, &HIGHEST].map(|n| n.load(Ordering::Relaxed));
    format!("{writes} calls of modify_ldt, {avoided} avoided; highest entry {highest}")
}

/// These tests do not reach the kernel: they only choose numbers.
#[cfg(test)]
mod choice {
    use super::*;

    /// The entries of these ranges, freed in this order, and as many others as the quarantine holds after them.
    fn freed(ranges: &[std::ops::Range<u32>]) -> VecDeque<u32> {
        let quarantine = 1000..1000 + QUARANTINE as u32;
        ranges.iter().cloned().chain([quarantine]).flatten().collect()
    }

    #[test]
    fn the_entry_freed_first_is_reused_first() {
        let mut free = freed(&[30..31, 10..11, 20..21]);
        for expected in [30, 10, 20] {
            assert_eq!(choose(&free, 2000, 1), Some(expected));
            free.pop_front();
        }
        assert_eq!(choose(&free, 2000, 1), Some(2000));
    }

    #[test]
    fn the_last_ones_freed_wait() {
        assert_eq!(choose(&VecDeque::new(), 1, 1), Some(1));
        let mut free: VecDeque<u32> = (1..=QUARANTINE as u32).collect();
        assert_eq!(choose(&free, 500, 1), Some(500));
        free.push_back(400);
        assert_eq!(choose(&free, 500, 1), Some(1));
    }

    #[test]
    fn runs_are_consecutive_and_out_of_the_quarantine() {
        // in any order, but with no holes
        let free = freed(&[50..52, 72..73, 70..71, 71..72, 90..95]);
        assert_eq!(choose(&free, 2000, 2), Some(50));
        assert_eq!(choose(&free, 2000, 3), Some(70));
        assert_eq!(choose(&free, 2000, 5), Some(90));
        assert_eq!(choose(&free, 2000, 6), Some(2000));
        // 999 is free, but the ones after it wait
        assert_eq!(choose(&freed(&[995..996, 999..1000]), 2000, 2), Some(2000));
    }

    #[test]
    fn a_full_table_takes_from_the_quarantine() {
        let free: VecDeque<u32> = [40, 7, 8, 9].into();
        assert_eq!(choose(&free, MAX - 1, 1), Some(MAX - 1));
        assert_eq!(choose(&free, MAX, 1), Some(40));
        assert_eq!(choose(&free, MAX - 1, 3), Some(7));
        assert_eq!(choose(&free, MAX, 4), None);
        assert_eq!(choose(&VecDeque::new(), MAX, 1), None);
    }

    /// A program that makes and frees one block after another, with some that it keeps.
    #[test]
    fn the_table_stays_small() {
        let (mut free, mut next) = (VecDeque::new(), 1);
        for i in 0..20_000 {
            let count = if i % 50 == 0 { 3 } else { 1 };
            let first = choose(&free, next, count).unwrap();
            if first == next {
                next += count;
            } else {
                free.retain(|e| !(first..first + count).contains(e));
            }
            if i >= 100 {
                free.extend(first..first + count);
            }
        }
        assert!(next < 512, "{next} entries");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptors_round_trip() {
        let sel = alloc(0x1234_5000, 0x10_E35F, Kind::Code16).unwrap();
        let mut d = descriptor(sel).unwrap();
        assert_eq!((d[6] & 0x80, d[5] & 8), (0x80, 8)); // counted in pages, code
        d[6] |= 0x40;
        set_descriptor(sel, d).unwrap();
        let s = lookup(sel).unwrap();
        assert_eq!((s.base, s.limit, s.kind), (0x1234_5000, 0x10_EFFF, Kind::Code32));
        release(sel);
    }

    #[test]
    fn each_selector_of_a_block_reaches_its_end() {
        let sel = alloc_run(0x10_0000, 0x2_8000, Kind::Data16).unwrap();
        let limits: Vec<u32> = (0..3).map(|i| lookup(sel + i * 8).unwrap().limit).collect();
        assert_eq!(limits, [0x2_7FFF, 0x1_7FFF, 0x7FFF]);
        release_run(sel, 3);
    }

    #[test]
    fn the_clock_of_the_bios_is_seen_and_moves() {
        let sel = alloc(0x46C, 3, Kind::Data16).unwrap();
        let clock = lookup(sel).unwrap().base as usize as *const u32;
        let read = || unsafe { clock.read_volatile() };
        let before = read();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(read() > before);
        release(sel);
    }
}
