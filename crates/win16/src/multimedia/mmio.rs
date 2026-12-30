//! MMSYSTEM.DLL: files that a program reads and writes in the buffer of an MMIOINFO, without a call for each piece.

use crate::api::{Call, Impl, far, far_to_linear};
use crate::kernel::kernel_ext::{dos_seek, read_into, write_from};
use crate::kernel::{global_alloc, global_free, text_at};
use crate::user::{rd32, wr16, wr32};
use std::collections::BTreeMap;
use std::sync::Mutex;

const SIZE: u32 = 8192;
const CANNOT_READ: u32 = 261;

// Places of MMIOINFO
const FLAGS: u32 = 0;
const BUFFER_SIZE: u32 = 16;
const BUFFER: u32 = 20;
const NEXT: u32 = 24;
const END_READ: u32 = 28;
const END_WRITE: u32 = 32;
/// Where the buffer is in the file.
const BUFFER_AT: u32 = 36;
const DISK_AT: u32 = 40;
const HANDLE: u32 = 64;
const INFO_SIZE: usize = 66;

const DIRTY: u32 = 0x1000_0000;

/// The buffer of each file that has one, and its size.
static BUFFERS: Mutex<BTreeMap<u16, (u16, u32)>> = Mutex::new(BTreeMap::new());

fn buffer_of(h: u16, size: u32) -> Option<(u16, u32)> {
    let mut all = BUFFERS.lock().unwrap();
    if let Some(buffer) = all.get(&h) {
        return Some(*buffer);
    }
    let buffer = (global_alloc(size)?, size);
    all.insert(h, buffer);
    Some(buffer)
}

pub(crate) fn closed(h: u16) {
    if let Some((sel, _)) = BUFFERS.lock().unwrap().remove(&h) {
        global_free(sel);
    }
}

/// A far pointer some bytes further on: each 64 KiB of a block have their own selector.
fn further(start: u32, bytes: u32) -> u32 {
    let to = (start & 0xFFFF) + bytes;
    far((start >> 16) as u16 + (to >> 16) as u16 * 8, to as u16)
}

/// The bytes from `start` to `next`, which may be the end of the buffer and so be out of its segment.
fn between(start: u32, next: u32) -> u32 {
    let whole = |p: u32| ((p >> 16) / 8) << 16 | p & 0xFFFF;
    whole(next).saturating_sub(whole(start))
}

/// Writes what the program put in the buffer, and leaves the file where the program is in it.
fn settle(h: u16, info: u32) -> Option<u32> {
    let (flags, start, next, at) =
        unsafe { (rd32(info + FLAGS), rd32(info + BUFFER), rd32(info + NEXT), rd32(info + BUFFER_AT)) };
    let used = between(start, next);
    if flags & DIRTY != 0 {
        dos_seek(h, at as i32, 0)?;
        write_from(h, far_to_linear(start), used);
        unsafe { wr32(info + FLAGS, flags & !DIRTY) };
    }
    dos_seek(h, (at + used) as i32, 0)
}

/// mmioOpen without a name: a file that is a piece of memory, given in the MMIOINFO. What is written to it stays in
/// the copy. Without the memory, the program only wants a buffer of that size, and works directly in it.
pub(crate) fn open_memory(info: u32) -> u32 {
    const KIND: u32 = 4;
    if info == 0 || unsafe { rd32(info + KIND) } != u32::from_le_bytes(*b"MEM ") {
        return 0;
    }
    let (size, from) = unsafe { (rd32(info + BUFFER_SIZE), far_to_linear(rd32(info + BUFFER))) };
    let bytes: &[u8] = match from {
        0 => &[],
        // SAFETY: the memory that the program says it has.
        _ => unsafe { std::slice::from_raw_parts(from as usize as *const u8, size as usize) },
    };
    match crate::kernel::kernel_ext::file_of(bytes) {
        0xFFFF => 0,
        h => {
            if from == 0 && size != 0 {
                buffer_of(h as u16, size);
            }
            h
        }
    }
}

/// mmioGetInfo(file, info, flags): the buffer is empty, at the current position.
fn get_info(c: &mut Call) -> u32 {
    let (h, info) = (c.w(0), c.ptr(1));
    let (Some(at), Some((sel, size))) = (dos_seek(h, 0, 1), buffer_of(h, SIZE)) else { return 5 };
    if info == 0 {
        return 0;
    }
    let start = far(sel, 0);
    unsafe {
        std::ptr::write_bytes(info as usize as *mut u8, 0, INFO_SIZE);
        wr32(info + BUFFER_SIZE, size);
        [BUFFER, NEXT, END_READ].iter().for_each(|o| wr32(info + o, start));
        wr32(info + END_WRITE, further(start, size));
        wr32(info + BUFFER_AT, at);
        wr32(info + DISK_AT, at);
        wr16(info + HANDLE, h);
    }
    0
}

/// mmioSetInfo(file, info, flags)
fn set_info(c: &mut Call) -> u32 {
    if c.ptr(1) != 0 && settle(c.w(0), c.ptr(1)).is_some() { 0 } else { 5 }
}

/// mmioAdvance(file, info, flags): the next piece of the file.
fn advance(c: &mut Call) -> u32 {
    const WRITE: u16 = 1;
    let (h, info) = (c.w(0), c.ptr(1));
    if info == 0 {
        return 0;
    }
    let Some(at) = settle(h, info) else { return CANNOT_READ };
    let (start, size) = unsafe { (rd32(info + BUFFER), rd32(info + BUFFER_SIZE)) };
    let read = if c.w(2) & WRITE == 0 { read_into(h, far_to_linear(start), size).unwrap_or(0) } else { 0 };
    unsafe {
        wr32(info + BUFFER_AT, at);
        wr32(info + DISK_AT, at + read);
        wr32(info + NEXT, start);
        wr32(info + END_READ, further(start, read));
        wr32(info + END_WRITE, further(start, size));
    }
    0
}

/// mmioCreateChunk(file, chunk, flags): MMCKINFO has the name, the size, the type and where the data starts.
fn create_chunk(c: &mut Call) -> u32 {
    const CREATE_RIFF: u16 = 0x20;
    const CREATE_LIST: u16 = 0x40;
    const CANNOT_WRITE: u32 = 262;
    let (h, p) = (c.w(0), c.ptr(1));
    let Some(at) = dos_seek(h, 0, 1).filter(|_| p != 0) else { return CANNOT_WRITE };
    unsafe {
        match c.w(2) & (CREATE_RIFF | CREATE_LIST) {
            CREATE_RIFF => wr32(p, u32::from_le_bytes(*b"RIFF")),
            CREATE_LIST => wr32(p, u32::from_le_bytes(*b"LIST")),
            _ => {}
        }
        let whole = c.w(2) & (CREATE_RIFF | CREATE_LIST) != 0;
        wr32(p + 12, at + 8);
        wr32(p + 16, DIRTY);
        let head = [rd32(p), rd32(p + 4), rd32(p + 8)];
        let size = if whole { 12 } else { 8 };
        if write_from(h, head.as_ptr() as usize as u32, size).is_some() { 0 } else { CANNOT_WRITE }
    }
}

/// A chunk that was being written gets its real size, and an even end.
pub(crate) fn finish_chunk(h: u16, p: u32) -> bool {
    let (flags, start) = unsafe { (rd32(p + 16), rd32(p + 12)) };
    if flags & DIRTY == 0 {
        return false;
    }
    let Some(end) = dos_seek(h, 0, 1) else { return true };
    let size = end.saturating_sub(start);
    unsafe {
        wr32(p + 4, size);
        wr32(p + 16, flags & !DIRTY);
    }
    if size & 1 != 0 {
        write_from(h, [0u8].as_ptr() as usize as u32, 1);
    }
    dos_seek(h, start as i32 - 4, 0);
    write_from(h, &raw const size as usize as u32, 4);
    dos_seek(h, (end + (size & 1)) as i32, 0);
    true
}

/// mmioInstallIOProc(type, procedure, flags): says yes, but files are always those of the disk.
fn install_io_proc(c: &mut Call) -> u32 {
    c.l(1)
}

fn flush(_c: &mut Call) -> u32 {
    0
}

/// mmioStringToFOURCC(text, flags): the flag 0x10 is for capital letters.
fn mmio_string_to_fourcc(c: &mut Call) -> u32 {
    let text = text_at(c.ptr(0));
    let text = if c.w(1) & 0x10 != 0 { text.to_uppercase() } else { text };
    let mut code = [b' '; 4];
    code.iter_mut().zip(text.bytes()).for_each(|(a, b)| *a = b);
    u32::from_le_bytes(code)
}

const CHUNK_NOT_FOUND: u32 = 265;

/// Reads the head of the chunk at the current position: name, size and, for RIFF and LIST, the type inside.
fn chunk_head(h: u16) -> Option<[u32; 3]> {
    let mut head = [0u32; 3];
    let p = head.as_mut_ptr() as usize as u32;
    if read_into(h, p, 8) != Some(8) {
        return None;
    }
    if matches!(&head[0].to_le_bytes(), b"RIFF" | b"LIST") && read_into(h, p + 8, 4) != Some(4) {
        return None;
    }
    Some(head)
}

/// mmioDescend(file, chunk, parent, flags). MMCKINFO: name, size, type, where the data starts and flags.
fn mmio_descend(c: &mut Call) -> u32 {
    const FIND_CHUNK: u16 = 0x10;
    const FIND_RIFF: u16 = 0x20;
    const FIND_LIST: u16 = 0x40;
    let (h, p, parent, flags) = (c.w(0), c.ptr(1), c.ptr(2), c.w(3));
    if p == 0 {
        return CHUNK_NOT_FOUND;
    }
    let end = if parent == 0 { u32::MAX } else { unsafe { rd32(parent + 12).saturating_add(rd32(parent + 4)) } };
    let (name, kind) = unsafe { (rd32(p), rd32(p + 8)) };
    let wanted = |[id, _, of]: [u32; 3]| match flags & (FIND_CHUNK | FIND_RIFF | FIND_LIST) {
        FIND_CHUNK => id == name,
        FIND_RIFF => id == u32::from_le_bytes(*b"RIFF") && of == kind,
        FIND_LIST => id == u32::from_le_bytes(*b"LIST") && of == kind,
        _ => true,
    };
    loop {
        let Some(at) = dos_seek(h, 0, 1).filter(|at| *at < end) else { return CHUNK_NOT_FOUND };
        let Some(head) = chunk_head(h) else { return CHUNK_NOT_FOUND };
        if wanted(head) {
            unsafe { [head[0], head[1], head[2], at + 8, 0].iter().zip(0..).for_each(|(v, i)| wr32(p + i * 4, *v)) };
            return 0;
        }
        let next = (at + 8).saturating_add(head[1]).saturating_add(head[1] & 1);
        // the size of a sound that was never finished is the largest one
        if next > i32::MAX as u32 || dos_seek(h, next as i32, 0).is_none() {
            return CHUNK_NOT_FOUND;
        }
    }
}

/// mmioAscend(file, chunk, flags): goes to the end of the chunk.
fn mmio_ascend(c: &mut Call) -> u32 {
    let p = c.ptr(1);
    if p != 0 && !finish_chunk(c.w(0), p) {
        let (size, start) = unsafe { (rd32(p + 4), rd32(p + 12)) };
        let end = start.saturating_add(size).saturating_add(size & 1).min(i32::MAX as u32);
        dos_seek(c.w(0), end as i32, 0);
    }
    0
}

fn mmio_seek(c: &mut Call) -> u32 {
    dos_seek(c.w(0), c.l(1) as i32, c.w(2) as u8).unwrap_or(u32::MAX)
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "MMSYSTEM", name: "MMIOSTRINGTOFOURCC", sig: "pw", f: mmio_string_to_fourcc },
    Impl { module: "MMSYSTEM", name: "MMIODESCEND", sig: "wppw", f: mmio_descend },
    Impl { module: "MMSYSTEM", name: "MMIOASCEND", sig: "wpw", f: mmio_ascend },
    Impl { module: "MMSYSTEM", name: "MMIOSEEK", sig: "wlw", f: mmio_seek },
    Impl { module: "MMSYSTEM", name: "MMIOGETINFO", sig: "wpw", f: get_info },
    Impl { module: "MMSYSTEM", name: "MMIOSETINFO", sig: "wpw", f: set_info },
    Impl { module: "MMSYSTEM", name: "MMIOADVANCE", sig: "wpw", f: advance },
    Impl { module: "MMSYSTEM", name: "MMIOCREATECHUNK", sig: "wpw", f: create_chunk },
    Impl { module: "MMSYSTEM", name: "MMIOSETBUFFER", sig: "wplw", f: flush }, // each file has its own
    Impl { module: "MMSYSTEM", name: "MMIOFLUSH", sig: "ww", f: flush },
    Impl { module: "MMSYSTEM", name: "MMIOINSTALLIOPROC", sig: "lll", f: install_io_proc },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::global_info;

    #[test]
    fn buffers_belong_to_their_files() {
        let (a, b) = (buffer_of(900, SIZE).unwrap().0, buffer_of(901, 0x4000).unwrap().0);
        assert!(a != b && buffer_of(900, SIZE) == Some((a, SIZE)));
        assert_eq!(buffer_of(901, SIZE), Some((b, 0x4000)));
        assert_eq!((further(0x45BF_0000, 0x1_0000), further(0x45BF_0010, 5)), (0x45C7_0000, 0x45BF_0015));
        // a buffer used to its last byte ends out of its segment, and one of 64 KB in the next selector
        assert_eq!((between(0x45BF_0000, 0x45BF_2000), between(0x45BF_0010, 0x45C7_0010)), (0x2000, 0x1_0000));
        closed(900);
        assert!(global_info(a).is_none() && global_info(b).is_some());
        closed(901);
    }
}
