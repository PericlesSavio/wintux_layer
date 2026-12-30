//! Programs that load themselves: compressed ones, whose first segment has the code that expands the others. Windows
//! loads only that one and calls it with the header of the program in memory, where it leaves the segments it made.

use crate::api::{self, Call, Impl, far};
use crate::cpu::ldt::{self, Kind};
use crate::cpu::trans::{self, Regs, map_rwx};
use crate::kernel::kernel_ext;
use crate::kernel::{global_alloc, global_info};
use crate::program::modules;
use crate::program::ne::Import;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU16, Ordering};

// Places of the header of an NE program
const ENTRIES: usize = 0x04;
const ENTRIES_SIZE: usize = 0x06;
const FILE_INFO: usize = 0x0A;
const DATA_SEGMENT: usize = 0x0E;
const HEAP: usize = 0x10;
const STACK: usize = 0x12;
const SEGMENTS: usize = 0x1C;
const MODULES: usize = 0x1E;
const SEGMENT_TABLE: usize = 0x22;
const MODULE_TABLE: usize = 0x28;
const NAMES: usize = 0x2A;

/// Bytes of a segment in the table in memory: the four words of the file and the handle.
const IN_MEMORY: usize = 10;
const ALLOCATED: u16 = 2;
const LOADED: u16 = 4;

/// The header of the program being loaded (0 = none) and the segment and offset of each of its functions.
static HEADER: AtomicU16 = AtomicU16::new(0);
static FUNCTIONS: Mutex<Vec<Option<(u8, u16)>>> = Mutex::new(Vec::new());

/// Whether a program is loading itself: it links to the functions of the system through GetProcAddress.
pub fn busy() -> bool {
    HEADER.load(Ordering::Relaxed) != 0
}

/// The selector of a block. The loaders count on both being different, as in Windows: the handle is the even one.
pub fn selector(handle: u16) -> u16 {
    if busy() && handle & 7 == 6 { handle | 1 } else { handle }
}

struct Header {
    sel: u16,
    base: u32,
}

impl Header {
    fn word(&self, at: usize) -> u16 {
        // SAFETY: inside the block of the header, whose size comes from its own tables.
        unsafe { ((self.base as usize + at) as *const u16).read_unaligned() }
    }

    fn segment(&self, number: usize) -> [u16; IN_MEMORY / 2] {
        let at = self.word(SEGMENT_TABLE) as usize + (number - 1) * IN_MEMORY;
        std::array::from_fn(|i| self.word(at + i * 2))
    }
}

/// The header as it is in memory: the table of segments has their handles and the one of modules too.
fn header_in_memory(path: &str, data: &[u8], first: u16) -> Result<Header, String> {
    let bad = || "truncated NE".to_string();
    let start = data.get(0x3C..0x40).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or_else(bad)?;
    let file = data.get(start..).ok_or_else(bad)?;
    let word = |at: usize| file.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(bad);
    let tables = word(ENTRIES)? as usize + word(ENTRIES_SIZE)? as usize;
    let mut out = file.get(..tables).ok_or_else(bad)?.to_vec();
    let put = |out: &mut Vec<u8>, at: usize, v: u16| {
        if let Some(to) = out.get_mut(at..at + 2) {
            to.copy_from_slice(&v.to_le_bytes());
        }
    };
    for i in 0..word(MODULES)? as usize {
        let at = word(MODULE_TABLE)? as usize + i * 2;
        let name_at = word(NAMES)? as usize + word(at)? as usize;
        let size = *file.get(name_at).ok_or_else(bad)? as usize;
        let name = String::from_utf8_lossy(file.get(name_at + 1..name_at + 1 + size).ok_or_else(bad)?).into_owned();
        put(&mut out, at, modules::load_library(&name));
    }
    let table = out.len();
    for i in 0..word(SEGMENTS)? as usize {
        let at = word(SEGMENT_TABLE)? as usize + i * 8;
        let flags = word(at + 4)? | if i == 0 { ALLOCATED | LOADED } else { 0 };
        let handle = if i == 0 { first & !1 } else { 0 };
        for v in [word(at)?, word(at + 2)?, flags, word(at + 6)?, handle] {
            out.extend(v.to_le_bytes());
        }
    }
    put(&mut out, SEGMENT_TABLE, table as u16);
    // OFSTRUCT: size, kind of disk, error, date and time, and the path
    let info = out.len();
    out.extend([8 + path.len() as u8, 1, 0, 0, 0, 0, 0, 0]);
    out.extend(path.bytes());
    out.push(0);
    put(&mut out, FILE_INFO, info as u16);
    if out.len() > 0xFFFF {
        return Err("the header of the program is too large".into());
    }
    let sel = global_alloc(out.len() as u32).ok_or("out of memory")?;
    let (base, _) = global_info(sel).ok_or("out of memory")?;
    // SAFETY: the block was allocated with this size.
    unsafe { std::ptr::copy_nonoverlapping(out.as_ptr(), base as usize as *mut u8, out.len()) };
    Ok(Header { sel, base })
}

/// Runs the loader of the program or library in `path`, whose first segment is `first`. Returns the selector and the size of every
/// segment. The runtime must be ready, with a stack to call it.
pub fn boot(path: &str, data: &[u8], first: u16, functions: &[Option<(u8, u16)>]) -> Result<Vec<(u16, u32)>, String> {
    let header = header_in_memory(path, data, first)?;
    let code = ldt::lookup(first).ok_or("program without segments")?.base;
    let own = |label: &str| {
        let (sel, off) = api::resolve_import(&mut crate::rt().thunks, "KERNEL", 0, Some(label));
        far(sel, off)
    };
    // SELFLOADHEADER, at the start of the segment
    let field = |at: u32| (code + at) as usize as *mut u32;
    // SAFETY: the first segment has at least this header.
    let (boot_app, load_segment) = unsafe {
        field(0x10).write_unaligned(own("MYALLOC"));
        field(0x14).write_unaligned(own("ENTRYADDRPROC"));
        field(0x24).write_unaligned(own("FARSETOWNER"));
        (field(0x04).read_unaligned(), field(0x08).read_unaligned())
    };
    let file = kernel_ext::open_file(path, false, 0);
    if file == 0xFFFF {
        return Err("the program cannot be read again".into());
    }
    let file = file as u16;
    *FUNCTIONS.lock().unwrap() = functions.to_vec();
    HEADER.store(header.sel, Ordering::Relaxed);
    let call = |f: u32, args: &[u16]| {
        let r = crate::rt();
        trans::call16_regs(&r.thunks, &r.stack, (f >> 16) as u16, f as u16, r.stack.ss.get(), args, Regs::default()).0
    };
    let count = header.word(SEGMENTS) as usize;
    let started = call(boot_app, &[header.sel, file]);
    if started != 0 {
        for i in 2..=count {
            if header.segment(i)[2] & LOADED == 0 {
                call(load_segment, &[header.sel, file, i as u16]);
            }
        }
    }
    HEADER.store(0, Ordering::Relaxed);
    kernel_ext::dos_close(file);
    if started == 0 {
        return Err("the program is compressed and could not load itself".into());
    }
    let own_data = header.word(DATA_SEGMENT) as usize;
    (1..=count)
        .map(|i| {
            let [_, _, _, least, handle] = header.segment(i);
            let handle = handle | 1;
            if i == own_data {
                return data_segment(handle, least, header.word(STACK) as u32 + header.word(HEAP) as u32);
            }
            Ok((handle, ldt::lookup(handle).map_or(0, |s| s.size())))
        })
        .collect()
}

/// The data segment of the program also has its stack and its local heap, which grows up to 64 KiB.
fn data_segment(sel: u16, least: u16, more: u32) -> Result<(u16, u32), String> {
    let old = ldt::lookup(sel).ok_or("the program did not load its data segment")?;
    let new = map_rwx(0x1_0000);
    if new as isize == -1 {
        return Err("segment mmap failed".into());
    }
    let size = old.size().min(0x1_0000);
    // SAFETY: both segments have this size.
    unsafe { std::ptr::copy_nonoverlapping(old.base as usize as *const u8, new, size as usize) };
    ldt::redefine(sel, new as usize as u32, 0xFFFF, Kind::Data16)?;
    crate::kernel::block_became_segment(sel);
    let least = if least == 0 { 0x1_0000 } else { least as u32 };
    Ok((sel, (least + more).min(0x1_0000)))
}

// ---- what the loader asks from Windows ------------------------------------------------------

/// MyAlloc(flags of the segment, size, shift): the handle and the selector.
fn my_alloc(c: &mut Call) -> u32 {
    let size = (c.w(1) as u32) << (c.w(2) as u32).min(16);
    let Some(sel) = global_alloc(size.max(16)) else { return 0 };
    let is_code = c.w(0) & 1 == 0;
    if is_code && let Some(s) = ldt::lookup(sel) {
        let _ = ldt::redefine(sel, s.base, s.limit, Kind::Code16);
    }
    let handle = sel & !1;
    if size == 0 { far(handle, 0) } else { far(sel, handle) }
}

/// EntryAddrProc(module, number): the address of a function of the program or of a library.
fn entry_address(c: &mut Call) -> u32 {
    let sel = HEADER.load(Ordering::Relaxed);
    if c.w(0) != sel {
        return modules::proc_address(c.w(0), Import::Ordinal(c.w(1)));
    }
    let Some((base, _)) = global_info(sel) else { return 0 };
    let entry = FUNCTIONS.lock().unwrap().get((c.w(1) as usize).wrapping_sub(1)).copied().flatten();
    let Some((number, off)) = entry else { return 0 };
    let header = Header { sel, base };
    if number == 0 || number as u16 > header.word(SEGMENTS) {
        return 0;
    }
    far(header.segment(number as usize)[4] | 1, off)
}

/// PatchCodeHandle(segment): the functions of a program get its data segment from who calls them, so nothing changes.
fn patch_code(_c: &mut Call) -> u32 {
    0
}

/// FarSetOwner(block, owner): all the memory belongs to the only program there is.
fn set_owner(_c: &mut Call) -> u32 {
    1
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "KERNEL", name: "MYALLOC", sig: "www", f: my_alloc },
    Impl { module: "KERNEL", name: "ENTRYADDRPROC", sig: "ww", f: entry_address },
    Impl { module: "KERNEL", name: "FARSETOWNER", sig: "ww", f: set_owner },
    Impl { module: "KERNEL", name: "PATCHCODEHANDLE", sig: "w", f: patch_code },
];
