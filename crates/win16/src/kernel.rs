//! Windows 3.x KERNEL.EXE: task startup, global/local memory, modules and files.

pub mod atoms;
pub mod kernel_ext;
pub mod registry;
pub mod tasks;
pub mod version;

use crate::api::{Call, Impl, pack, zero};
use crate::cpu::ldt::{self, Kind};
use crate::cpu::trans::map_rwx;
use crate::gui::text::to_ansi;
use crate::host::files;
use crate::program::selfload;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::Mutex;

unsafe extern "C" {
    fn munmap(addr: *mut c_void, len: usize) -> i32;
}

/// Data of the running Win16 process.
pub struct Process {
    pub dgroup_sel: u16,
    pub dgroup_base: u32,
    pub psp_sel: u16,
    pub exe_name: String,
    pub stack_size: u16,
    pub env_sel: u16,
}

static PROCESS: Mutex<Option<Process>> = Mutex::new(None);

pub fn set_process(p: Process) {
    *PROCESS.lock().unwrap() = Some(p);
}

pub fn with_process<R>(f: impl FnOnce(&Process) -> R) -> R {
    f(PROCESS.lock().unwrap().as_ref().expect("Win16 process not initialized"))
}

// ---- global memory -----------------------------------------------------------------------

struct Block {
    base: u32,
    size: u32,
    chunks: u32,
}

static BLOCKS: Mutex<BTreeMap<u16, Block>> = Mutex::new(BTreeMap::new());

/// Windows gives global memory in pieces of 32 bytes, and tells programs the size of what it gave: the heap of
/// Visual Basic 1 needs an even number.
fn global_round(size: u32) -> u32 {
    size.max(1).checked_next_multiple_of(32).unwrap_or(size)
}

/// Allocates a zeroed global block; the "handle" is the selector (blocks > 64 KiB use a run of selectors).
pub fn global_alloc(size: u32) -> Option<u16> {
    let size = global_round(size);
    let mem = map_rwx((size as usize).div_ceil(4096) * 4096);
    if mem as isize == -1 {
        return None;
    }
    let base = mem as usize as u32;
    // Windows 3.1 rounded global blocks up to 16-byte paragraphs: the selector limit includes the slack
    // (programs read one byte past the end, e.g. sum/copy loops).
    let limit_size = size.checked_add(15).map_or(size, |v| v & !15);
    let Ok(sel) = ldt::alloc_run(base, limit_size, Kind::Data16) else {
        unmap(base, size);
        return None;
    };
    BLOCKS.lock().unwrap().insert(sel, Block { base, size, chunks: limit_size.div_ceil(0x1_0000) });
    Some(sel)
}

/// Releases memory of `map_rwx`, together with its guard page.
pub(super) fn unmap(base: u32, size: u32) {
    unsafe { munmap(base as usize as *mut c_void, (size.max(1) as usize).div_ceil(4096) * 4096 + 4096) };
}

pub fn global_info(sel: u16) -> Option<(u32, u32)> {
    BLOCKS.lock().unwrap().get(&sel).map(|b| (b.base, b.size))
}

/// The selector of a block stops being one: it is a segment of the program, which has its memory from now on.
pub fn block_became_segment(sel: u16) {
    if let Some(b) = BLOCKS.lock().unwrap().remove(&sel) {
        unmap(b.base, b.size);
    }
}

/// Number of global blocks and their total size.
pub fn global_usage() -> (usize, u64) {
    let b = BLOCKS.lock().unwrap();
    (b.len(), b.values().map(|b| b.size as u64).sum())
}

pub fn global_free(sel: u16) -> bool {
    let Some(b) = BLOCKS.lock().unwrap().remove(&sel) else { return false };
    crate::kernel::kernel_ext::block_freed(sel);
    crate::kernel::tasks::block_freed(sel);
    LOCAL.lock().unwrap().remove(&b.base);
    ldt::release_run(sel, b.chunks);
    if std::env::var_os("WIN16_NO_MUNMAP").is_some() {
        return true;
    }
    unmap(b.base, b.size);
    true
}

// ---- local heap (inside DGROUP) ----------------------------------------------------------

/// Each data segment can have its own: the program's, those of its DLLs and global blocks.
struct LocalHeap {
    /// (offset, size, in use)
    blocks: Vec<(u16, u16, bool)>,
    /// Handles of the moveable blocks and where each block is. A handle is the address of a word in the segment with
    /// the address of the block: programs, such as the ones in Visual Basic, read it without calling LocalLock.
    handles: BTreeMap<u16, u16>,
    /// Handles without a block.
    spare: Vec<u16>,
}

/// The address of a block, given by its handle or by the address itself.
fn local_address(base: u32, h: u16) -> u16 {
    LOCAL.lock().unwrap().get(&base).and_then(|heap| heap.handles.get(&h).copied()).unwrap_or(h)
}

/// Makes a handle for a block; 0 if there is no room.
fn local_handle_of(base: u32, address: u16) -> u16 {
    const EACH: u16 = 8;
    if LOCAL.lock().unwrap().get(&base).is_some_and(|h| h.spare.is_empty()) {
        let table = local_alloc(base, EACH * 4 + 2, true);
        if table == 0 {
            return 0;
        }
        // as in Windows, a handle is never a multiple of 4, and a block always is
        let new = (0..EACH).rev().map(|i| table + 2 + i * 4);
        LOCAL.lock().unwrap().get_mut(&base).unwrap().spare.extend(new);
    }
    let mut all = LOCAL.lock().unwrap();
    let Some((heap, h)) = all.get_mut(&base).and_then(|heap| heap.spare.pop().map(|h| (heap, h))) else { return 0 };
    heap.handles.insert(h, address);
    unsafe { std::ptr::write_unaligned((base + h as u32) as usize as *mut [u16; 2], [address, 0]) };
    h
}

/// Gives more room to a heap that goes up to the end of a global block, as Windows does.
fn grow_heap(sel: u16, need: u16) -> bool {
    const MOST: u32 = 0xFFF0;
    let Some((base, size)) = global_info(sel).filter(|b| b.1 < MOST) else { return false };
    let end = LOCAL.lock().unwrap().get(&base).and_then(|h| h.blocks.last().map(|b| b.0 as u32 + b.1 as u32));
    let Some(end) = end.filter(|end| end + 32 >= size) else { return false };
    let new = (size + (need as u32 + 256).max(4096)).min(MOST);
    if global_realloc(sel, new) == 0 {
        return false;
    }
    let Some((base, _)) = global_info(sel) else { return false };
    let mut all = LOCAL.lock().unwrap();
    let Some(heap) = all.get_mut(&base) else { return false };
    let more = (new - end) as u16 & !3;
    match heap.blocks.last_mut() {
        Some(last) if !last.2 => last.1 += more,
        _ => heap.blocks.push((end as u16, more, false)),
    }
    true
}

/// By linear address of the segment.
static LOCAL: Mutex<BTreeMap<u32, LocalHeap>> = Mutex::new(BTreeMap::new());

/// Segment whose heap a call uses: the one in DS or, if it has none, the program's.
fn local_base(c: &Call) -> u32 {
    local_base_in(c, &LOCAL.lock().unwrap())
}

fn local_base_in(c: &Call, all: &BTreeMap<u32, LocalHeap>) -> u32 {
    let ds = ldt::lookup(c.ds()).map_or(0, |s| s.base);
    if all.contains_key(&ds) { ds } else { with_process(|p| p.dgroup_base) }
}

fn local_alloc(base: u32, bytes: u16, zero: bool) -> u16 {
    let mut g = LOCAL.lock().unwrap();
    let Some(h) = g.get_mut(&base) else { return 0 };
    let Some(need) = bytes.max(1).checked_next_multiple_of(4) else { return 0 };
    // first free block that fits
    if let Some(i) = h.blocks.iter().position(|b| !b.2 && b.1 >= need) {
        let (off, size, _) = h.blocks[i];
        if size > need + 8 {
            h.blocks[i] = (off, need, true);
            h.blocks.insert(i + 1, (off + need, size - need, false));
        } else {
            h.blocks[i].2 = true;
        }
        if zero {
            unsafe { std::ptr::write_bytes((base + off as u32) as usize as *mut u8, 0, need as usize) };
        }
        return off;
    }
    0
}

fn local_free(base: u32, off: u16) -> bool {
    let mut g = LOCAL.lock().unwrap();
    let Some(h) = g.get_mut(&base) else { return false };
    let Some(i) = h.blocks.iter().position(|b| b.0 == off && b.2) else { return false };
    h.blocks[i].2 = false;
    // merges free neighbors
    let mut k = 0;
    while k + 1 < h.blocks.len() {
        if !h.blocks[k].2 && !h.blocks[k + 1].2 {
            h.blocks[k].1 += h.blocks[k + 1].1;
            h.blocks.remove(k + 1);
        } else {
            k += 1;
        }
    }
    true
}

/// How many blocks the heap of a segment has, with the free ones.
pub(super) fn local_blocks(sel: u16) -> Option<usize> {
    let base = ldt::lookup(sel)?.base;
    LOCAL.lock().unwrap().get(&base).map(|h| h.blocks.len())
}

fn local_size(base: u32, off: u16) -> u16 {
    LOCAL.lock().unwrap().get(&base).and_then(|h| h.blocks.iter().find(|b| b.0 == off && b.2).map(|b| b.1)).unwrap_or(0)
}

// ---- handlers -----------------------------------------------------------------------------

const LMEM_ZEROINIT: u16 = 0x40;
const LMEM_MOVEABLE: u16 = 2;

/// INITTASK: returns ES:BX = command line (in the PSP), CX = stack limit, DX = nCmdShow,
/// SI = hPrevInstance, DI = hInstance; AX != 0 indicates success.
fn init_task(c: &mut Call) -> u32 {
    with_process(|p| {
        // SimCity turns its music off if a variable that it never sets is 0
        c.use_stack((p.stack_size / 2).min(0x400));
        c.set_es(p.psp_sel);
        c.set_ebx(0x81);
        c.set_ecx(p.stack_size);
        c.set_esi(0);
        c.set_edi(p.dgroup_sel);
    });
    pack(1, 1) // AX = 1, DX = SW_SHOWNORMAL
}

fn wait_event(_c: &mut Call) -> u32 {
    0
}

fn get_version(_c: &mut Call) -> u32 {
    // Windows 3.10 and DOS 5.0: games installed in DOSBox keep the version that it tells, and look at it again
    pack(0x0A03, 0x0500)
}

/// The local heap Windows creates when it loads a program, from `start` to the end of DGROUP.
/// Programs may replace it by calling LocalInit.
pub fn init_local_heap(base: u32, start: u16) {
    new_local_heap(base, start, 0xFFFE);
}

fn new_local_heap(base: u32, start: u16, end: u16) {
    let start = (start.max(16) + 3) & !3; // 0 is no block, and Windows keeps its own data in the first 16 bytes
    let heap = LocalHeap {
        blocks: vec![(start, end.saturating_sub(start), false)],
        handles: BTreeMap::new(),
        spare: Vec::new(),
    };
    LOCAL.lock().unwrap().insert(base, heap);
}

/// LocalInit(segment, start, end). With start 0, `end` is the size of a heap at the end of the segment.
fn local_init(c: &mut Call) -> u32 {
    let (seg, start, end) = (if c.w(0) == 0 { c.ds() } else { c.w(0) }, c.w(1), c.w(2));
    let Some(s) = ldt::lookup(seg) else { return 0 };
    let program = with_process(|p| p.dgroup_base);
    let used =
        crate::program::modules::with(seg, |m| m.ne.segs.iter().find(|x| x.sel == seg).map(|x| x.size)).flatten();
    let (start, end) = match (start, end) {
        (0, size) => {
            let whole = used.or(global_info(seg).map(|b| b.1)).unwrap_or(s.limit).min(0xFFFE);
            // the data segment of a module has room to grow
            let last = if used.is_some() { s.limit.min(0xFFFE) } else { whole };
            (whole.saturating_sub(size as u32) as u16, last as u16)
        }
        (start, 0) => (start, 0xFFFE),
        both => both,
    };
    if s.base == program && LOCAL.lock().unwrap().contains_key(&program) && c.w(1) == 0 {
        return 1; // it has the one made when it was loaded
    }
    new_local_heap(s.base, start, end);
    1
}

/// Allocates in the heap of a call, which may have to grow (and then it moves).
fn local_alloc_grow(c: &Call, bytes: u16, zero: bool) -> u16 {
    match local_alloc(local_base(c), bytes, zero) {
        0 if grow_heap(c.ds(), bytes) => local_alloc(local_base(c), bytes, zero),
        address => address,
    }
}

fn local_alloc_h(c: &mut Call) -> u32 {
    let address = local_alloc_grow(c, c.w(1), c.w(0) & LMEM_ZEROINIT != 0);
    if address == 0 || c.w(0) & LMEM_MOVEABLE == 0 {
        return address as u32;
    }
    let mut h = local_handle_of(local_base(c), address);
    if h == 0 && grow_heap(c.ds(), 64) {
        h = local_handle_of(local_base(c), address);
    }
    if h == 0 {
        local_free(local_base(c), address);
    }
    h as u32
}

fn local_realloc_h(c: &mut Call) -> u32 {
    let (handle, bytes) = (c.w(0), c.w(1));
    if handle == 0 {
        return local_alloc_grow(c, bytes, true) as u32;
    }
    let h = local_address(local_base(c), handle);
    let old = local_size(local_base(c), h);
    if bytes <= old {
        return handle as u32;
    }
    let n = local_alloc_grow(c, bytes, true);
    let base = local_base(c);
    if n != 0 {
        unsafe {
            std::ptr::copy_nonoverlapping(
                (base + h as u32) as usize as *const u8,
                (base + n as u32) as usize as *mut u8,
                old as usize,
            )
        };
        local_free(base, h);
    }
    if n != 0 && h != handle {
        // the block moved, and its handle is the same
        if let Some(heap) = LOCAL.lock().unwrap().get_mut(&base) {
            heap.handles.insert(handle, n);
        }
        unsafe { std::ptr::write_unaligned((base + handle as u32) as usize as *mut u16, n) };
        return handle as u32;
    }
    n as u32
}

fn local_free_h(c: &mut Call) -> u32 {
    let (base, h) = (local_base(c), c.w(0));
    let address = local_address(base, h);
    if address != h
        && let Some(heap) = LOCAL.lock().unwrap().get_mut(&base)
    {
        heap.handles.remove(&h);
        heap.spare.push(h);
    }
    if local_free(base, address) { 0 } else { h as u32 }
}

fn local_lock(c: &mut Call) -> u32 {
    local_address(local_base(c), c.w(0)) as u32
}

/// LocalHandle: from the address of a block to its handle.
fn local_handle(c: &mut Call) -> u32 {
    let all = LOCAL.lock().unwrap();
    let found = all.get(&local_base_in(c, &all)).and_then(|h| h.handles.iter().find(|p| *p.1 == c.w(0)).map(|p| *p.0));
    found.unwrap_or(c.w(0)) as u32
}

fn local_size_h(c: &mut Call) -> u32 {
    let base = local_base(c);
    local_size(base, local_address(base, c.w(0))) as u32
}

/// The bytes of the heap: all of them, or only the free ones.
fn local_bytes(c: &Call, free: bool) -> u32 {
    let all = LOCAL.lock().unwrap();
    let blocks = all.get(&local_base_in(c, &all)).map_or(&[][..], |h| &h.blocks);
    blocks.iter().filter(|b| !free || !b.2).map(|b| b.1 as u32).sum()
}

fn local_count_free(c: &mut Call) -> u32 {
    local_bytes(c, true)
}

fn local_heap_size(c: &mut Call) -> u32 {
    local_bytes(c, false)
}

/// GetHeapSpaces: the free bytes of the heap in a segment, and all of its bytes above them. A module without a heap of
/// its own here, such as those of the system, has an empty one of 64 KB.
fn heap_spaces(base: Option<u32>) -> u32 {
    let all = LOCAL.lock().unwrap();
    let Some(heap) = base.and_then(|b| all.get(&b)) else { return 0xFFFF_FFFF };
    let bytes = |free: bool| heap.blocks.iter().filter(|b| !free || !b.2).map(|b| b.1 as u32).sum::<u32>().min(0xFFFF);
    bytes(false) << 16 | bytes(true)
}

fn get_heap_spaces(c: &mut Call) -> u32 {
    heap_spaces(ldt::lookup(c.w(0)).map(|s| s.base)) // the handle of a module is the selector of its data
}

/// LocalCompact and LocalShrink: the size of the largest free block, or of the heap.
fn local_compact(c: &mut Call) -> u32 {
    let base = local_base(c);
    let all = LOCAL.lock().unwrap();
    all.get(&base).map_or(0, |h| h.blocks.iter().filter(|b| !b.2).map(|b| b.1).max().unwrap_or(0) as u32)
}

fn local_shrink(c: &mut Call) -> u32 {
    let base = ldt::lookup(c.w(0)).map_or_else(|| local_base(c), |s| s.base);
    LOCAL.lock().unwrap().get(&base).map_or(0, |h| h.blocks.iter().map(|b| b.1 as u32).sum())
}

fn global_alloc_h(c: &mut Call) -> u32 {
    const GMEM_MOVEABLE: u16 = 2;
    c.clear_high_ecx();
    let is_even = selfload::busy() && c.w(0) & GMEM_MOVEABLE != 0;
    global_alloc(c.l(1)).map_or(0, |s| (if is_even { s & !1 } else { s }) as u32)
}

fn global_realloc_h(c: &mut Call) -> u32 {
    const GMEM_MODIFY: u16 = 0x80;
    if c.w(2) & GMEM_MODIFY != 0 {
        return c.w(0) as u32; // only changes the attributes; the size is ignored
    }
    let sel = selfload::selector(c.w(0));
    let new = global_realloc(sel, c.l(1));
    if new == sel as u32 { c.w(0) as u32 } else { new }
}

fn global_realloc(h: u16, size: u32) -> u32 {
    let Some((base, old)) = global_info(h) else {
        // the data segment of a program (Visual Basic) already has all the room it can have
        let fits = ldt::lookup(h).is_some_and(|s| size <= s.size());
        return if fits { h as u32 } else { 0 };
    };
    let size = global_round(size);
    if size > u32::MAX - 0x1_0000 {
        return 0; // no room for the roundings below
    }
    let (rsize, rold) = ((size + 15) & !15, (old + 15) & !15); // limits rounded to paragraphs
    let (chunks, had) = (rsize.div_ceil(0x1_0000).max(1), rold.div_ceil(0x1_0000).max(1));
    if chunks > had {
        // It needs more selectors in a row: returns a new block (the handle changes).
        let Some(n) = global_alloc(size) else { return 0 };
        let (nb, _) = global_info(n).unwrap();
        unsafe {
            std::ptr::copy_nonoverlapping(base as usize as *const u8, nb as usize as *mut u8, old.min(size) as usize)
        };
        global_free(h);
        crate::cpu::journal::warn(&format!("GlobalReAlloc changed selector ({h:#x} -> {n:#x})"));
        return n as u32;
    }
    let mem = map_rwx((size.max(1) as usize).div_ceil(4096) * 4096);
    if mem as isize == -1 {
        return 0;
    }
    unsafe { std::ptr::copy_nonoverlapping(base as usize as *const u8, mem, old.min(size) as usize) };
    let nbase = mem as usize as u32;
    for i in 0..chunks {
        let len = rsize.saturating_sub(i * 0x1_0000);
        let _ = ldt::update(h.wrapping_add((i * 8) as u16), nbase + i * 0x1_0000, len.max(1) - 1);
    }
    // a smaller block stays where it is, as programs keep addresses inside it (Comet Busters!)
    ldt::release_run(h.wrapping_add((chunks * 8) as u16), had - chunks);
    unmap(base, old);
    let mut heaps = LOCAL.lock().unwrap();
    if let Some(heap) = heaps.remove(&base) {
        heaps.insert(nbase, heap);
    }
    BLOCKS.lock().unwrap().insert(h, Block { base: nbase, size, chunks: rsize.div_ceil(0x1_0000) });
    h as u32
}

fn global_free_h(c: &mut Call) -> u32 {
    let h = selfload::selector(c.w(0));
    if global_free(h) {
        crate::cpu::journal::block_freed(h);
        return 0; // success
    }
    if h != 0 {
        crate::cpu::journal::warn(&format!("GlobalFree({h:04x}): there is no such block"));
    }
    h as u32
}

fn global_lock(c: &mut Call) -> u32 {
    c.clear_high_ecx();
    let h = selfload::selector(c.w(0));
    // the data segment of a program is a block as well, that it may lock (QuickTime)
    let is_block = global_info(h).is_some() || crate::program::modules::is_data_segment(h);
    if is_block { pack(0, h) } else { 0 } // DX:AX = selector:0
}

fn global_size(c: &mut Call) -> u32 {
    let h = selfload::selector(c.w(0));
    global_info(h).map(|b| b.1).or_else(|| ldt::lookup(h).map(|s| s.size())).unwrap_or(0)
}

fn global_handle(c: &mut Call) -> u32 {
    // LOWORD = handle, HIWORD = selector; 0 for a freed one, which programs check before freeing again
    let sel = selfload::selector(c.w(0));
    if ldt::lookup(sel).is_some() { pack(c.w(0), sel) } else { 0 }
}

fn global_compact(_c: &mut Call) -> u32 {
    0x0100_0000 // 16 MiB free (the value is only informative)
}

fn get_free_space(_c: &mut Call) -> u32 {
    0x0100_0000
}

fn lock_segment(_c: &mut Call) -> u32 {
    with_process(|p| p.dgroup_sel as u32)
}

/// The processor and the mode of Windows, for GetWinFlags and `__WINFLAGS`.
pub(super) const WINFLAGS: u16 = 0x0429;

fn get_win_flags(_c: &mut Call) -> u32 {
    WINFLAGS as u32
}

fn get_module_file_name(c: &mut Call) -> u32 {
    let (buf, size) = (c.ptr(1), c.w(2) as usize);
    let dll = crate::program::modules::with(c.w(0), |m| m.ne.is_dll.then(|| m.path.clone())).flatten();
    let name = dll.unwrap_or_else(|| with_process(|p| files::beside_program(&p.exe_name)));
    // the startup code of some compilers expects the segment of the buffer in DX
    pack(put_text(buf, size, &to_ansi(&name)) as u16, (c.l(1) >> 16) as u16)
}

fn make_proc_instance(c: &mut Call) -> u32 {
    c.l(0) // the procedure is called with the correct DS, so the far ptr itself serves as the "instance"
}

fn free_proc_instance(_c: &mut Call) -> u32 {
    0
}

fn get_dos_environment(_c: &mut Call) -> u32 {
    with_process(|p| pack(0, p.env_sel))
}

fn fatal_exit(c: &mut Call) -> u32 {
    crate::host::crash::report(
        &format!("the program called FatalExit({:#x})", c.w(0)),
        "",
        crate::cpu::trans::program_position(),
    );
    crate::host::exit(1)
}

/// An .INI file: WIN.INI and the names without a folder are in the folder of Windows.
fn ini_path(name: &str) -> std::path::PathBuf {
    files::host_path(&files::ini_path(name))
}

pub(super) fn read_ini(name: &str) -> String {
    std::fs::read(ini_path(name)).map(|b| crate::gui::text::from_ansi(&b)).unwrap_or_default()
}

/// Lines of `ini` with `[section] key` set to `value` (`None` = removed).
fn with_profile_value(ini: &str, section: &str, key: &str, value: Option<&str>) -> String {
    let mut lines: Vec<String> = ini.lines().map(str::to_string).collect();
    let entry = value.map(|v| format!("{key}={v}"));
    match (find_profile_line(&lines, section, key), entry) {
        ((_, Some(i)), Some(e)) => lines[i] = e,
        ((_, Some(i)), None) => drop(lines.remove(i)),
        ((Some(end), None), Some(e)) => lines.insert(end, e),
        ((None, None), Some(e)) => lines.extend([format!("[{section}]"), e]),
        ((_, None), None) => {}
    }
    lines.join("\r\n") + "\r\n"
}

/// `ini` without a section: its name and its keys.
fn without_section(ini: &str, section: &str) -> String {
    let mut lines: Vec<String> = ini.lines().map(str::to_string).collect();
    if let Some((start, end)) = find_section(&lines, section) {
        lines.drain(start - 1..end);
    }
    lines.iter().flat_map(|line| [line, "\r\n"]).collect()
}

/// (where the section starts, where it ends).
fn find_section(lines: &[String], section: &str) -> Option<(usize, usize)> {
    let head = format!("[{section}]");
    let start = lines.iter().position(|l| l.trim().eq_ignore_ascii_case(&head))? + 1;
    let end = lines[start..].iter().position(|l| l.trim_start().starts_with('[')).map_or(lines.len(), |n| start + n);
    Some((start, end))
}

/// (where the section ends, line of the key).
fn find_profile_line(lines: &[String], section: &str, key: &str) -> (Option<usize>, Option<usize>) {
    let Some((start, end)) = find_section(lines, section) else { return (None, None) };
    let line =
        (start..end).find(|&i| lines[i].split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key)));
    (Some(end), line)
}

pub(super) fn profile_value(ini: &str, section: &str, key: &str) -> Option<String> {
    let lines: Vec<String> = ini.lines().map(str::to_string).collect();
    let i = find_profile_line(&lines, section, key).1?;
    lines[i].split_once('=').map(|(_, v)| v.trim().to_string())
}

/// Names of the keys of a section, each one ended by a zero.
fn profile_keys(ini: &str, section: &str) -> String {
    let lines: Vec<String> = ini.lines().map(str::to_string).collect();
    let (start, end) = find_section(&lines, section).unwrap_or((0, 0));
    lines[start..end].iter().filter_map(|l| l.split_once('=')).map(|(k, _)| format!("{}\0", k.trim())).collect()
}

pub(super) fn text_at(p: u32) -> String {
    if p == 0 {
        String::new()
    } else {
        unsafe { crate::gui::text::from_ansi(std::ffi::CStr::from_ptr(p as usize as *const i8).to_bytes()) }
    }
}

/// Copies `text` and a zero to `buf`, cutting it to `size` bytes; returns how many bytes of text went.
pub(super) fn put_text(buf: u32, size: usize, text: &[u8]) -> u32 {
    if buf == 0 || size == 0 {
        return 0;
    }
    let n = text.len().min(size - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), buf as usize as *mut u8, n);
        *((buf as usize + n) as *mut u8) = 0;
    }
    n as u32
}

fn profile_int(ini: &str, section: u32, key: u32, default: u16) -> u32 {
    let value = profile_value(ini, &text_at(section), &text_at(key)).unwrap_or_default();
    let (sign, digits) = value.strip_prefix('-').map_or((1, value.as_str()), |d| (-1, d));
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    digits[..end].parse::<i32>().map_or(default as u32, |v| (sign * v) as u32 & 0xFFFF)
}

fn profile_string(ini: &str, section: u32, key: u32, default: u32, buf: u32, size: u16) -> u32 {
    let section = text_at(section);
    if key == 0 {
        // each name ends in a zero, and the list in another one, also when it is cut
        let names = to_ansi(&profile_keys(ini, &section));
        if names.len() < size as usize || size < 2 {
            return put_text(buf, size as usize, &names);
        }
        let mut names = names[..size as usize - 2].to_vec();
        names.push(0);
        return put_text(buf, size as usize, &names) - 1;
    }
    let text = profile_value(ini, &section, &text_at(key)).unwrap_or_else(|| text_at(default));
    put_text(buf, size as usize, &to_ansi(&text))
}

fn write_profile(file: &str, section: u32, key: u32, value: u32) -> u32 {
    if section == 0 {
        return 1; // writes what is waiting, which here never is
    }
    if key == 0 {
        let new = without_section(&read_ini(file), &text_at(section));
        return std::fs::write(ini_path(file), to_ansi(&new)).is_ok() as u32;
    }
    let value = (value != 0).then(|| text_at(value));
    let new = with_profile_value(&read_ini(file), &text_at(section), &text_at(key), value.as_deref());
    std::fs::write(ini_path(file), to_ansi(&new)).is_ok() as u32
}

fn get_profile_int(c: &mut Call) -> u32 {
    profile_int(&read_ini("WIN.INI"), c.ptr(0), c.ptr(1), c.w(2))
}

fn get_profile_string(c: &mut Call) -> u32 {
    profile_string(&read_ini("WIN.INI"), c.ptr(0), c.ptr(1), c.ptr(2), c.ptr(3), c.w(4))
}

fn write_profile_string(c: &mut Call) -> u32 {
    write_profile("WIN.INI", c.ptr(0), c.ptr(1), c.ptr(2))
}

fn get_private_profile_int(c: &mut Call) -> u32 {
    profile_int(&read_ini(&text_at(c.ptr(3))), c.ptr(0), c.ptr(1), c.w(2))
}

fn get_private_profile_string(c: &mut Call) -> u32 {
    profile_string(&read_ini(&text_at(c.ptr(5))), c.ptr(0), c.ptr(1), c.ptr(2), c.ptr(3), c.w(4))
}

fn write_private_profile_string(c: &mut Call) -> u32 {
    write_profile(&text_at(c.ptr(3)), c.ptr(0), c.ptr(1), c.ptr(2))
}

/// The Windows folders are the program's folder, where its files are, unless there is a whole drive.
fn get_windows_directory(c: &mut Call) -> u32 {
    put_text(c.ptr(0), c.w(1) as usize, files::windows_folder().as_bytes())
}

fn get_system_directory(c: &mut Call) -> u32 {
    put_text(c.ptr(0), c.w(1) as usize, files::system_folder().as_bytes())
}

fn lstrcat(c: &mut Call) -> u32 {
    let (dst, src) = (c.ptr(0), text_at(c.ptr(1)));
    if dst != 0 {
        let src = to_ansi(&src);
        let len = text_at(dst).chars().count() as u32;
        put_text(dst + len, src.len() + 1, &src);
    }
    c.l(0)
}

// ---- selectors ----------------------------------------------------------------------------

/// A new selector for the memory of `sel`, as code or as data.
fn alias(sel: u16, kind: Kind) -> u32 {
    ldt::lookup(selfload::selector(sel)).and_then(|s| ldt::alloc(s.base, s.limit, kind).ok()).unwrap_or(0) as u32
}

/// AllocSelector: another selector for the same memory or, for 0, one of nothing yet.
fn alloc_selector(c: &mut Call) -> u32 {
    match ldt::lookup(c.w(0)) {
        Some(s) => alias(c.w(0), s.kind),
        None => ldt::alloc(0, 0, Kind::Data16).unwrap_or(0) as u32,
    }
}

/// AllocSelectorArray(count): selectors in a row, still without memory. The program gives it to them.
fn alloc_selector_array(c: &mut Call) -> u32 {
    ldt::alloc_empty(c.w(0)).unwrap_or(0) as u32
}

fn alloc_cs_to_ds_alias(c: &mut Call) -> u32 {
    alias(c.w(0), Kind::Data16)
}

fn alloc_ds_to_cs_alias(c: &mut Call) -> u32 {
    alias(c.w(0), Kind::Code16)
}

/// Makes the second selector a copy of the first, with code turned into data and vice versa.
fn presto_chango_selector(c: &mut Call) -> u32 {
    let Some(s) = ldt::lookup(c.w(0)) else { return 0 };
    let kind = if s.kind == Kind::Code16 { Kind::Data16 } else { Kind::Code16 };
    if ldt::redefine(c.w(1), s.base, s.limit, kind).is_ok() { c.w(1) as u32 } else { 0 }
}

fn free_selector(c: &mut Call) -> u32 {
    ldt::release(c.w(0));
    0
}

/// GetInstanceData copies from another copy of the program; there is only one, so the data is already there.
fn get_instance_data(c: &mut Call) -> u32 {
    c.w(2) as u32
}

fn output_debug_string(c: &mut Call) -> u32 {
    eprint!("{}", text_at(c.ptr(0)));
    0
}

fn fatal_app_exit(c: &mut Call) -> u32 {
    crate::host::crash::report(
        &format!("the program stopped: {}", text_at(c.ptr(1))),
        "",
        crate::cpu::trans::program_position(),
    );
    crate::host::exit(1)
}

fn lstrlen(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    if p == 0 { 0 } else { unsafe { std::ffi::CStr::from_ptr(p as usize as *const i8).to_bytes().len() as u32 } }
}

fn lstrcpy(c: &mut Call) -> u32 {
    let (dst, src) = (c.ptr(0), c.ptr(1));
    if dst != 0 && src != 0 {
        unsafe {
            let n = std::ffi::CStr::from_ptr(src as usize as *const i8).to_bytes().len();
            std::ptr::copy(src as usize as *const u8, dst as usize as *mut u8, n + 1);
        }
    }
    c.l(0) // returns the destination pointer (far)
}

fn hmemcpy(c: &mut Call) -> u32 {
    let (dst, src, n) = (c.ptr(0), c.ptr(1), c.l(2));
    if dst != 0 && src != 0 {
        unsafe { std::ptr::copy(src as usize as *const u8, dst as usize as *mut u8, n as usize) };
    }
    0
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "KERNEL", name: "INITTASK", sig: "", f: init_task },
    Impl { module: "KERNEL", name: "WAITEVENT", sig: "w", f: wait_event },
    Impl { module: "KERNEL", name: "GETVERSION", sig: "", f: get_version },
    Impl { module: "KERNEL", name: "LOCALINIT", sig: "www", f: local_init },
    Impl { module: "KERNEL", name: "LOCALALLOC", sig: "ww", f: local_alloc_h },
    Impl { module: "KERNEL", name: "LOCALREALLOC", sig: "www", f: local_realloc_h },
    Impl { module: "KERNEL", name: "LOCALFREE", sig: "w", f: local_free_h },
    Impl { module: "KERNEL", name: "LOCALLOCK", sig: "w", f: local_lock },
    Impl { module: "KERNEL", name: "LOCALUNLOCK", sig: "w", f: zero },
    Impl { module: "KERNEL", name: "LOCALSIZE", sig: "w", f: local_size_h },
    Impl { module: "KERNEL", name: "LOCALHANDLE", sig: "w", f: local_handle },
    Impl { module: "KERNEL", name: "LOCALFLAGS", sig: "w", f: zero },
    Impl { module: "KERNEL", name: "LOCALCOMPACT", sig: "w", f: local_compact },
    Impl { module: "KERNEL", name: "ALLOCSELECTOR", sig: "w", f: alloc_selector },
    Impl { module: "KERNEL", name: "ALLOCSELECTORARRAY", sig: "w", f: alloc_selector_array },
    Impl { module: "KERNEL", name: "LOCALSHRINK", sig: "ww", f: local_shrink },
    Impl { module: "KERNEL", name: "LOCALCOUNTFREE", sig: "", f: local_count_free },
    Impl { module: "KERNEL", name: "LOCALHEAPSIZE", sig: "", f: local_heap_size },
    Impl { module: "KERNEL", name: "GLOBALALLOC", sig: "wl", f: global_alloc_h },
    Impl { module: "KERNEL", name: "GLOBALREALLOC", sig: "wlw", f: global_realloc_h },
    Impl { module: "KERNEL", name: "GLOBALFREE", sig: "w", f: global_free_h },
    Impl { module: "KERNEL", name: "GLOBALLOCK", sig: "w", f: global_lock },
    Impl { module: "KERNEL", name: "GLOBALUNLOCK", sig: "w", f: zero },
    Impl { module: "KERNEL", name: "GLOBALSIZE", sig: "w", f: global_size },
    Impl { module: "KERNEL", name: "GLOBALHANDLE", sig: "w", f: global_handle },
    Impl { module: "KERNEL", name: "GLOBALHANDLENORIP", sig: "w", f: global_handle },
    Impl { module: "KERNEL", name: "GLOBALFLAGS", sig: "w", f: zero },
    Impl { module: "KERNEL", name: "GLOBALCOMPACT", sig: "l", f: global_compact },
    Impl { module: "KERNEL", name: "GETHEAPSPACES", sig: "w", f: get_heap_spaces },
    Impl { module: "KERNEL", name: "FLUSHCACHEDFILEHANDLE", sig: "w", f: zero }, // no file is kept open
    Impl { module: "KERNEL", name: "GETFREESPACE", sig: "w", f: get_free_space },
    Impl { module: "KERNEL", name: "LOCKSEGMENT", sig: "w", f: lock_segment },
    Impl { module: "KERNEL", name: "UNLOCKSEGMENT", sig: "w", f: zero },
    Impl { module: "KERNEL", name: "GETWINFLAGS", sig: "", f: get_win_flags },
    Impl { module: "KERNEL", name: "GETMODULEFILENAME", sig: "wpw", f: get_module_file_name },
    Impl { module: "KERNEL", name: "MAKEPROCINSTANCE", sig: "lw", f: make_proc_instance },
    Impl { module: "KERNEL", name: "FREEPROCINSTANCE", sig: "l", f: free_proc_instance },
    Impl { module: "KERNEL", name: "GETDOSENVIRONMENT", sig: "", f: get_dos_environment },
    Impl { module: "KERNEL", name: "FATALEXIT", sig: "w", f: fatal_exit },
    Impl { module: "KERNEL", name: "GETPROFILEINT", sig: "ppw", f: get_profile_int },
    Impl { module: "KERNEL", name: "WRITEPROFILESTRING", sig: "ppp", f: write_profile_string },
    Impl { module: "KERNEL", name: "GETPROFILESTRING", sig: "ppppw", f: get_profile_string },
    Impl { module: "KERNEL", name: "GETPRIVATEPROFILEINT", sig: "ppwp", f: get_private_profile_int },
    Impl { module: "KERNEL", name: "GETPRIVATEPROFILESTRING", sig: "ppppwp", f: get_private_profile_string },
    Impl { module: "KERNEL", name: "WRITEPRIVATEPROFILESTRING", sig: "pppp", f: write_private_profile_string },
    Impl { module: "KERNEL", name: "GETWINDOWSDIRECTORY", sig: "pw", f: get_windows_directory },
    Impl { module: "KERNEL", name: "GETSYSTEMDIRECTORY", sig: "pw", f: get_system_directory },
    Impl { module: "KERNEL", name: "LSTRCAT", sig: "pp", f: lstrcat },
    Impl { module: "KERNEL", name: "ALLOCCSTODSALIAS", sig: "w", f: alloc_cs_to_ds_alias },
    Impl { module: "KERNEL", name: "ALLOCDSTOCSALIAS", sig: "w", f: alloc_ds_to_cs_alias },
    Impl { module: "KERNEL", name: "PRESTOCHANGOSELECTOR", sig: "ww", f: presto_chango_selector },
    Impl { module: "KERNEL", name: "FREESELECTOR", sig: "w", f: free_selector },
    Impl { module: "KERNEL", name: "GETINSTANCEDATA", sig: "www", f: get_instance_data },
    Impl { module: "KERNEL", name: "OUTPUTDEBUGSTRING", sig: "p", f: output_debug_string },
    Impl { module: "KERNEL", name: "FATALAPPEXIT", sig: "wp", f: fatal_app_exit },
    Impl { module: "KERNEL", name: "LSTRLEN", sig: "p", f: lstrlen },
    Impl { module: "KERNEL", name: "LSTRCPY", sig: "pp", f: lstrcpy },
    Impl { module: "KERNEL", name: "HMEMCPY", sig: "ppl", f: hmemcpy },
];

/// Creates the process's PSP and DOS environment and registers the process data.
pub fn setup(
    (dgroup_sel, dgroup_base): (u16, u32),
    exe_name: &str,
    cmdline: &str,
    stack: u16,
    variables: &[String],
) -> Result<(), String> {
    let psp = global_alloc(256).ok_or("out of memory for the PSP")?;
    let (pbase, _) = global_info(psp).unwrap();
    let cmd = to_ansi(cmdline);
    unsafe {
        let p = pbase as usize as *mut u8;
        *p = 0xCD; // INT 20h
        *p.add(1) = 0x20;
        let n = cmd.len().min(126);
        *p.add(0x80) = n as u8;
        std::ptr::copy_nonoverlapping(cmd.as_ptr(), p.add(0x81), n);
        *p.add(0x81 + n) = 0; // the text is also the lpCmdLine of WinMain
    }
    // the variables, one after the other, an empty one, a count and the name of the program
    let mut block: Vec<u8> = variables.iter().flat_map(|v| [to_ansi(v), vec![0]].concat()).collect();
    if block.is_empty() {
        // there is always one, and some programs count on it
        block.extend(b"PATH=C:\\WINDOWS\0");
    }
    block.extend([0, 1, 0]);
    block.extend(to_ansi(&files::beside_program(exe_name)));
    let env = global_alloc((block.len() as u32 + 1).max(256)).ok_or("out of memory for the environment")?;
    let (ebase, _) = global_info(env).unwrap();
    unsafe {
        std::ptr::copy_nonoverlapping(block.as_ptr(), ebase as usize as *mut u8, block.len());
        std::ptr::write_unaligned((pbase + 0x2C) as usize as *mut u16, env); // PSP: selector of the environment
    }
    set_process(Process {
        dgroup_sel,
        dgroup_base,
        psp_sel: psp,
        exe_name: exe_name.to_string(),
        stack_size: stack,
        env_sel: env,
    });
    Ok(())
}

/// Debugging: walks the internal tables (a corrupted BTreeMap breaks here, right after the guilty API).
pub fn validate() -> usize {
    let n = {
        let b = BLOCKS.lock().unwrap();
        b.values().count()
    };
    n + crate::cpu::ldt::usage()
}

#[cfg(test)]
mod tests {
    /// More blocks than the LDT and the kernel's memory map could hold if any part of a block were left behind.
    #[test]
    fn freed_blocks_can_be_allocated_again_forever() {
        for i in 0..100_000 {
            let size = if i % 50 == 0 { 0x2_1000 } else { 0x400 };
            let sel = super::global_alloc(size).unwrap_or_else(|| panic!("block {i} failed"));
            assert!(super::global_free(sel));
        }
    }

    use super::*;

    #[test]
    fn heap_spaces_tell_the_free_bytes_and_the_size() {
        let sel = global_alloc(0x4000).unwrap();
        let base = ldt::lookup(sel).unwrap().base;
        assert_eq!(heap_spaces(Some(base)), 0xFFFF_FFFF);
        new_local_heap(base, 0x100, 0x3000);
        let split = |v: u32| (v & 0xFFFF, v >> 16);
        let (free, size) = split(heap_spaces(Some(base)));
        assert!(free == size && free > 0x2000);
        assert_ne!(local_alloc(base, 0x800, false), 0);
        let (less, same) = split(heap_spaces(Some(base)));
        assert!(less <= free - 0x800 && same == size);
        LOCAL.lock().unwrap().remove(&base);
        assert!(global_free(sel));
    }

    /// Programs keep addresses inside a block that they make smaller, even when it ends with fewer selectors.
    #[test]
    fn a_smaller_block_keeps_its_selector() {
        let h = global_alloc(0x2_8000).unwrap();
        let next = h + 16;
        unsafe { *(global_info(h).unwrap().0 as usize as *mut u8).add(0x123) = 77 };
        assert_eq!(global_realloc(h, 0x5678), h as u32);
        let (base, size) = global_info(h).unwrap();
        assert_eq!((size >= 0x5678, unsafe { *(base as usize as *const u8).add(0x123) }), (true, 77));
        assert_eq!(ldt::lookup(h).unwrap().base, base);
        assert!(ldt::lookup(next).is_none_or(|s| s.base != base + 0x2_0000));
        assert!(global_free(h));
    }

    #[test]
    fn a_section_is_removed_with_its_keys() {
        let ini = "[Mines]\r\nRows=8\r\nCols=9\r\n[Other]\r\nRows=1\r\n";
        assert_eq!(without_section(ini, "mines"), "[Other]\r\nRows=1\r\n");
        assert_eq!(without_section(ini, "none"), ini);
        assert_eq!(without_section("", "none"), "");
    }

    /// The addresses go as `ptr` gives them, so no selector is needed.
    #[test]
    fn a_list_of_keys_that_does_not_fit_still_has_its_two_zeros() {
        let ini = "[Mines]\r\nRows=8\r\nCols=9\r\n";
        let keys = |size: u16| {
            let mut buf = [0xFFu8; 16];
            let n = profile_string(ini, c"Mines".as_ptr() as u32, 0, 0, buf.as_mut_ptr() as u32, size);
            (n, buf[..size as usize].to_vec())
        };
        assert_eq!(keys(11), (10, b"Rows\0Cols\0\0".to_vec()));
        assert_eq!(keys(8), (6, b"Rows\0C\0\0".to_vec()));
    }

    #[test]
    fn profile_values_are_replaced_added_and_read() {
        let a = with_profile_value("", "Mines", "Rows", Some("8"));
        let b = with_profile_value(&a, "Other", "Rows", Some("1"));
        let c = with_profile_value(&with_profile_value(&b, "mines", "ROWS", Some("16")), "Mines", "Cols", Some("30"));
        assert_eq!(profile_value(&c, "Mines", "Rows").as_deref(), Some("16"));
        assert_eq!(profile_value(&c, "Mines", "Cols").as_deref(), Some("30"));
        assert_eq!(profile_value(&c, "Other", "Rows").as_deref(), Some("1"));
        assert_eq!(profile_value(&c, "Other", "Cols"), None);
        assert_eq!(profile_keys(&c, "Mines"), "ROWS\0Cols\0");
        let d = with_profile_value(&c, "Mines", "Cols", None);
        assert_eq!(profile_value(&d, "Mines", "Cols"), None);
        assert_eq!(profile_value(&d, "Mines", "Rows").as_deref(), Some("16"));
    }

    #[test]
    fn moveable_local_blocks_have_handles() {
        let sel = global_alloc(0x400).unwrap();
        let (base, _) = global_info(sel).unwrap();
        new_local_heap(base, 16, 0x400);
        let address = local_alloc(base, 100, true);
        let h = local_handle_of(base, address);
        assert_eq!((h & 3, local_address(base, h)), (2, address));
        assert_eq!(unsafe { std::ptr::read_unaligned((base + h as u32) as usize as *const u16) }, address);
        // a full heap grows with its global block, and what was in it stays
        assert_eq!(local_alloc(base, 0x800, true), 0);
        assert!(grow_heap(sel, 0x800));
        let (base, _) = global_info(sel).unwrap();
        assert_ne!(local_alloc(base, 0x800, true), 0);
        assert_eq!(local_address(base, h), address);
        global_free(sel);
    }
}
