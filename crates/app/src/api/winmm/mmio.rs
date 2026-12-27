//! Reading files of pieces, such as `.wav`, with the `mmio` functions. Only reading is supported, and a file is read
//! whole when it is opened: the files that games read this way are small. Its buffer is in the memory of the game,
//! for the games that read it directly, as the samples of DirectX do.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use wintux_core::riff::{self, Chunk, Wanted};

use crate::api::Error;
use crate::api::kernel32::{locate_existing, read_path};
use crate::guest::Address;
use crate::state;

/// A file that is open.
struct Open {
    data: Vec<u8>,
    position: u32,
    /// Its buffer, in the memory of the game, and its size.
    buffer: u32,
    size: u32,
    /// The game gave the buffer, and takes care of it.
    is_of_the_game: bool,
    /// Where in the file the bytes of the buffer come from, and how many there are.
    buffered_from: u32,
    buffered: u32,
}

static FILES: Mutex<BTreeMap<u32, Open>> = Mutex::new(BTreeMap::new());
/// Handles never used again, and unlike handles of another kind.
static NEXT: Mutex<u32> = Mutex::new(0x0600_0000);

const MMSYSERR_INVALHANDLE: u32 = 5;
const MMIOERR_FILENOTFOUND: u16 = 257;
const MMIOERR_CANNOTOPEN: u16 = 259;
const MMIOERR_CANNOTWRITE: u32 = 262;
const MMIOERR_CHUNKNOTFOUND: u32 = 265;
const BUFFER_SIZE: u32 = 0x2000;

fn files() -> std::sync::MutexGuard<'static, BTreeMap<u32, Open>> {
    FILES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Opens a file to read it, even when the game says that it will write too. Returns its handle, or zero and the reason in `wErrorRet` of `MMIOINFO`.
pub extern "stdcall" fn mmio_open(path: Address, info: Address, flags: u32) -> u32 {
    const MMIO_WRITE: u32 = 0x1;
    const MMIO_CREATE: u32 = 0x1000;
    const MMIO_EXIST: u32 = 0x4000;
    let fail = |reason: u16| {
        if info != Address(0) {
            let _ = info.after(12).and_then(|place| place.write(&reason.to_le_bytes()));
        }
        0
    };
    if flags & (MMIO_WRITE | MMIO_CREATE) != 0 {
        state::get().report.add_not_found(format!("winmm.dll: mmioOpenA with the flags {flags:#x}"));
        return fail(MMIOERR_CANNOTOPEN);
    }
    let data = if path == Address(0) { read_memory(info) } else { read_whole(path) };
    let Ok(data) = data else {
        return fail(MMIOERR_FILENOTFOUND);
    };
    if flags & MMIO_EXIST != 0 {
        return 1;
    }
    let Some(buffer) = new_buffer(BUFFER_SIZE) else { return fail(MMIOERR_CANNOTOPEN) };
    let handle = {
        let mut next = NEXT.lock().unwrap_or_else(PoisonError::into_inner);
        *next += 4;
        *next
    };
    let open =
        Open { data, position: 0, buffer, size: BUFFER_SIZE, is_of_the_game: false, buffered_from: 0, buffered: 0 };
    files().insert(handle, open);
    handle
}

fn read_whole(path: Address) -> Result<Vec<u8>, Error> {
    Ok(locate_existing(&read_path(path)?)?.read()?)
}

/// Without a path, `MMIOINFO` tells where in the memory of the game the file is, and its size. It is copied.
fn read_memory(info: Address) -> Result<Vec<u8>, Error> {
    const IN_MEMORY: u32 = u32::from_le_bytes(*b"MEM ");
    const LARGEST: u32 = 0x1000_0000;
    let [_, kind, _, _, _, size, from] = info.read_numbers()?;
    // The kind may be left at zero, when there is a place.
    if ![0, IN_MEMORY].contains(&kind) || from == 0 || size > LARGEST {
        state::get().report.add_not_found(format!("winmm.dll: mmioOpenA of the kind {kind:#x}, without a path"));
        return Err(Error::INVALID_PARAMETER);
    }
    let mut data = vec![0; size as usize];
    Address(from).read(&mut data)?;
    Ok(data)
}

fn new_buffer(size: u32) -> Option<u32> {
    let mut heaps = state::get().heaps();
    let heap = heaps.process().ok()?;
    heaps.allocate(heap, size)?.ok()
}

fn free_buffer(open: &Open) {
    let mut heaps = state::get().heaps();
    if !open.is_of_the_game
        && let Some(blocks) = heaps.process().ok().and_then(|heap| heaps.blocks(heap))
    {
        blocks.free(open.buffer);
    }
}

pub extern "stdcall" fn mmio_close(file: u32, _flags: u32) -> u32 {
    let Some(open) = files().remove(&file) else { return MMSYSERR_INVALHANDLE };
    free_buffer(&open);
    0
}

/// Changes the buffer for one of this size, which the game gives or leaves for us to make.
pub extern "stdcall" fn mmio_set_buffer(file: u32, buffer: Address, size: u32, _flags: u32) -> u32 {
    const MMIOERR_OUTOFMEMORY: u32 = 258;
    let mut files = files();
    let Some(open) = files.get_mut(&file) else { return MMSYSERR_INVALHANDLE };
    let is_of_the_game = buffer != Address(0);
    let Some(new) = (if is_of_the_game { Some(buffer.0) } else { new_buffer(size) }) else {
        return MMIOERR_OUTOFMEMORY;
    };
    free_buffer(open);
    (open.buffer, open.size, open.is_of_the_game) = (new, size, is_of_the_game);
    (open.buffered_from, open.buffered) = (open.position, 0);
    0
}

/// Returns how many bytes were read, or -1.
pub extern "stdcall" fn mmio_read(file: u32, to: Address, size: i32) -> i32 {
    let mut files = files();
    let Some(open) = files.get_mut(&file) else { return -1 };
    let start = (open.position as usize).min(open.data.len());
    let end = start.saturating_add(usize::try_from(size).unwrap_or(0)).min(open.data.len());
    if to.write(&open.data[start..end]).is_err() {
        return -1;
    }
    open.position = u32::try_from(end).unwrap_or(u32::MAX);
    i32::try_from(end - start).unwrap_or(-1)
}

/// From the start, from where it is, or from the end. Returns the new position, or -1.
pub extern "stdcall" fn mmio_seek(file: u32, distance: i32, origin: i32) -> i32 {
    let mut files = files();
    let Some(open) = files.get_mut(&file) else { return -1 };
    let base = match origin {
        0 => 0,
        1 => i64::from(open.position),
        2 => i64::try_from(open.data.len()).unwrap_or(i64::MAX),
        _ => return -1,
    };
    let Ok(position) = u32::try_from(base + i64::from(distance)) else { return -1 };
    open.position = position;
    i32::try_from(position).unwrap_or(-1)
}

fn read_chunk(from: Address) -> Option<Chunk> {
    let [id, size, kind, data] = from.read_numbers().ok()?;
    Some(Chunk { id, size, kind, data })
}

/// Goes into the next piece, or the one asked for, inside its parent when it is given, and describes it.
pub extern "stdcall" fn mmio_descend(file: u32, chunk: Address, parent: Address, flags: u32) -> u32 {
    const MMIO_FINDCHUNK: u32 = 0x10;
    const MMIO_FINDRIFF: u32 = 0x20;
    const MMIO_FINDLIST: u32 = 0x40;
    let mut files = files();
    let Some(open) = files.get_mut(&file) else { return MMSYSERR_INVALHANDLE };
    let Some(asked) = read_chunk(chunk) else { return MMIOERR_CHUNKNOTFOUND };
    let wanted = match flags & (MMIO_FINDCHUNK | MMIO_FINDRIFF | MMIO_FINDLIST) {
        MMIO_FINDCHUNK => Wanted::Named(asked.id),
        MMIO_FINDRIFF => Wanted::Riff(asked.kind),
        MMIO_FINDLIST => Wanted::List(asked.kind),
        _ => Wanted::Any,
    };
    let end =
        if parent == Address(0) { u32::MAX } else { read_chunk(parent).map_or(0, |parent| parent.data + parent.size) };
    let Some((found, next)) = riff::find(&open.data, open.position, end, wanted) else { return MMIOERR_CHUNKNOTFOUND };
    if chunk.write_numbers(&[found.id, found.size, found.kind, found.data, 0]).is_err() {
        return MMIOERR_CHUNKNOTFOUND;
    }
    open.position = next;
    0
}

/// Goes out of a piece, to the start of the next one.
pub extern "stdcall" fn mmio_ascend(file: u32, chunk: Address, _flags: u32) -> u32 {
    let mut files = files();
    let Some(open) = files.get_mut(&file) else { return MMSYSERR_INVALHANDLE };
    let Some(chunk) = read_chunk(chunk) else { return MMSYSERR_INVALHANDLE };
    open.position = chunk.end();
    0
}

/// `MMIOINFO`, of 72 bytes, with the buffer as it is: the game reads from `pchNext` up to `pchEndRead`.
pub extern "stdcall" fn mmio_get_info(file: u32, info: Address, _flags: u32) -> u32 {
    let mut files = files();
    let Some(open) = files.get_mut(&file) else { return MMSYSERR_INVALHANDLE };
    let inside = open.position.checked_sub(open.buffered_from).filter(|&distance| distance <= open.buffered);
    let next = inside.unwrap_or_else(|| {
        (open.buffered_from, open.buffered) = (open.position, 0);
        0
    });
    let [buffer, from, count] = [open.buffer, open.buffered_from, open.buffered];
    let mut numbers = [0u32; 18];
    numbers[5..12].copy_from_slice(&[
        open.size,
        buffer,
        buffer + next,
        buffer + count,
        buffer + open.size,
        from,
        from + count,
    ]);
    numbers[17] = file;
    if info.write_numbers(&numbers).is_err() { MMSYSERR_INVALHANDLE } else { 0 }
}

/// Where the game is in the file, from what it says of the buffer.
fn position_in(info: Address) -> Option<u32> {
    let numbers: [u32; 18] = info.read_numbers().ok()?;
    // `pchBuffer`, `pchNext` and `lBufOffset`.
    let [buffer, next, from] = [numbers[6], numbers[7], numbers[10]];
    from.checked_add(next.checked_sub(buffer)?)
}

/// Fills the buffer again from where the game is, which is at the end when nothing more is read.
pub extern "stdcall" fn mmio_advance(file: u32, info: Address, flags: u32) -> u32 {
    const MMIO_WRITE: u32 = 0x1;
    if flags & MMIO_WRITE != 0 {
        return MMIOERR_CANNOTWRITE;
    }
    let Some(position) = position_in(info) else { return MMSYSERR_INVALHANDLE };
    {
        let mut files = files();
        let Some(open) = files.get_mut(&file) else { return MMSYSERR_INVALHANDLE };
        let start = (position as usize).min(open.data.len());
        let end = start.saturating_add(open.size as usize).min(open.data.len());
        if Address(open.buffer).write(&open.data[start..end]).is_err() {
            return MMSYSERR_INVALHANDLE;
        }
        open.position = position;
        (open.buffered_from, open.buffered) = (position, u32::try_from(end - start).unwrap_or(0));
    }
    mmio_get_info(file, info, 0)
}

/// The game is done with the buffer, and is where it says.
pub extern "stdcall" fn mmio_set_info(file: u32, info: Address, _flags: u32) -> u32 {
    let Some(position) = position_in(info) else { return MMSYSERR_INVALHANDLE };
    let mut files = files();
    let Some(open) = files.get_mut(&file) else { return MMSYSERR_INVALHANDLE };
    open.position = position;
    0
}

/// The number of four letters that marks a part of a file. A shorter text is completed with spaces.
pub extern "stdcall" fn mmio_string_to_code(text: Address, flags: u32) -> u32 {
    const TO_UPPER: u32 = 0x10;
    let mut code = [b' '; 4];
    for (place, letter) in (0..).zip(&mut code) {
        let mut byte = [0];
        let is_read = text.after(place).is_ok_and(|from| from.read(&mut byte).is_ok());
        if !is_read || byte == [0] {
            break;
        }
        *letter = if flags & TO_UPPER == 0 { byte[0] } else { byte[0].to_ascii_uppercase() };
    }
    u32::from_le_bytes(code)
}
