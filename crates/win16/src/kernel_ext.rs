//! KERNEL: NE resources, DOS files (_lopen...), modules and other minor APIs.

use super::api::{Call, Impl};
use super::kernel::{global_alloc, global_info, put_text, text_at};
use super::modules;
use super::ne::{Import, ResKey, ResType};
use crate::host::files;
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::Mutex;

fn pack(ax: u16, dx: u16) -> u32 {
    ax as u32 | (dx as u32) << 16
}

// ---- resources -----------------------------------------------------------------------------

/// A resource located by FindResource (its handle is the index + 1).
struct Found {
    inst: u16,
    ty: ResKey,
    name: ResKey,
    bytes: Vec<u8>,
    /// Global block with its contents, kept after the last FreeResource: programs still read it for a while.
    block: Option<u16>,
    uses: u32,
}

static FOUND: Mutex<Vec<Found>> = Mutex::new(Vec::new());

/// The program freed a global block, which may be a resource.
pub(super) fn block_freed(sel: u16) {
    FOUND.lock().unwrap().iter_mut().filter(|r| r.block == Some(sel)).for_each(|r| (r.block, r.uses) = (None, 0));
}

/// `seg:off` of an LPCSTR parameter -> resource key (integer if the selector is 0; "#n" counts as integer).
pub fn key_of_far(raw: u32) -> ResKey {
    let (off, sel) = (raw as u16, (raw >> 16) as u16);
    if sel == 0 {
        return ResKey::Id(off);
    }
    let lin = super::api::far_to_linear(raw);
    if lin == 0 {
        return ResKey::Id(0);
    }
    let s = unsafe { std::ffi::CStr::from_ptr(lin as usize as *const i8) }.to_string_lossy().to_uppercase();
    match s.strip_prefix('#').and_then(|n| n.parse().ok()) {
        Some(n) => ResKey::Id(n),
        None => ResKey::Name(s),
    }
}

fn key_eq(a: &ResKey, b: &ResKey) -> bool {
    match (a, b) {
        (ResKey::Id(x), ResKey::Id(y)) => x == y,
        (ResKey::Name(x), ResKey::Name(y)) => x.eq_ignore_ascii_case(y),
        _ => false,
    }
}

/// Windows 3.0 programs number their resources and keep the names in a table (type 15) of records:
/// size, type, number (with the high bit set), type name and resource name.
fn numbered(types: &[ResType], data: &[u8], ty: &ResKey, name: &ResKey) -> Option<(ResKey, ResKey)> {
    let table = types.iter().find(|t| key_eq(&t.key, &ResKey::Id(15)))?.entries.first()?;
    let mut d = data.get(table.off as usize..(table.off + table.len) as usize)?;
    while let [a, b, t0, t1, id0, id1, ..] = *d {
        let size = u16::from_le_bytes([a, b]) as usize;
        if size < 8 || size > d.len() {
            return None;
        }
        let number = |a, b| ResKey::Id(u16::from_le_bytes([a, b]) & 0x7FFF);
        let mut texts = d[6..size].split(|&c| c == 0);
        let mut matches = |wanted: &ResKey, id: &ResKey| {
            let text = texts.next();
            match wanted {
                ResKey::Name(n) => text.is_some_and(|t| t.eq_ignore_ascii_case(n.as_bytes())),
                _ => key_eq(wanted, id),
            }
        };
        let (t, id) = (number(t0, t1), number(id0, id1));
        if matches(ty, &t) && matches(name, &id) {
            return Some((t, id));
        }
        d = &d[size..];
    }
    None
}

/// Bytes of a resource of module `inst` (of the program, if it is not a module).
pub fn resource_bytes(inst: u16, ty: &ResKey, name: &ResKey) -> Option<Vec<u8>> {
    modules::with_resources(inst, |types, data| {
        let find = |ty: &ResKey, name: &ResKey| {
            let t = types.iter().find(|t| key_eq(&t.key, ty))?;
            t.entries.iter().find(|e| key_eq(&e.key, name))
        };
        let e = find(ty, name).or_else(|| {
            let (ty, name) = numbered(types, data, ty, name)?;
            find(&ty, &name)
        })?;
        // sizes are rounded up, so the last one may go past the end of the file
        let end = ((e.off + e.len) as usize).min(data.len());
        data.get(e.off as usize..end).map(<[u8]>::to_vec)
    })
}

fn find_resource(c: &mut Call) -> u32 {
    let (inst, name, ty) = (c.w(0), key_of_far(c.l(1)), key_of_far(c.l(2)));
    let mut all = FOUND.lock().unwrap();
    if let Some(i) = all.iter().position(|r| r.inst == inst && key_eq(&r.ty, &ty) && key_eq(&r.name, &name)) {
        return i as u32 + 1;
    }
    let Some(bytes) = resource_bytes(inst, &ty, &name) else { return 0 };
    all.push(Found { inst, ty, name, bytes, block: None, uses: 0 });
    all.len() as u32
}

/// AllocResource: room for a resource, which the program fills.
fn alloc_resource(c: &mut Call) -> u32 {
    let all = FOUND.lock().unwrap();
    let Some(r) = all.get((c.w(1) as usize).wrapping_sub(1)) else { return 0 };
    let size = if c.l(2) == 0 { r.bytes.len() as u32 } else { c.l(2) };
    global_alloc(size).unwrap_or(0) as u32
}

fn load_resource(c: &mut Call) -> u32 {
    let mut all = FOUND.lock().unwrap();
    let Some(r) = all.get_mut((c.w(1) as usize).wrapping_sub(1)) else { return 0 };
    let Some(sel) = r.block.or_else(|| global_alloc(r.bytes.len() as u32)) else { return 0 };
    if r.uses == 0 {
        // loaded again: as in the file, whatever the program did to the previous copy
        let (base, size) = global_info(sel).unwrap();
        unsafe {
            std::ptr::copy_nonoverlapping(r.bytes.as_ptr(), base as usize as *mut u8, r.bytes.len().min(size as usize))
        };
    }
    r.block = Some(sel);
    r.uses += 1;
    sel as u32
}

/// Blocks with the images of the cursors that the program locked: (cursor, block).
static CURSORS: Mutex<Vec<(u32, u16)>> = Mutex::new(Vec::new());

/// Before a cursor is used: what the program changed in its image.
pub(super) fn refresh_cursor(cursor: u32) {
    let all = CURSORS.lock().unwrap();
    if let Some((base, size)) = all.iter().find(|x| x.0 == cursor).and_then(|x| global_info(x.1)) {
        crate::gui::cursor::set_image(cursor, unsafe {
            std::slice::from_raw_parts(base as usize as *const u8, size as usize)
        });
    }
}

/// A cursor is also a block, which some programs change.
fn lock_cursor(cursor: u32) -> Option<u32> {
    if !crate::gui::cursor::is_custom(cursor) {
        return None;
    }
    let mut all = CURSORS.lock().unwrap();
    if let Some(x) = all.iter().find(|x| x.0 == cursor) {
        return Some(pack(0, x.1));
    }
    let image = crate::gui::cursor::image(cursor)?;
    let block = global_alloc(image.len() as u32)?;
    let (base, size) = global_info(block)?;
    let size = image.len().min(size as usize);
    unsafe { std::ptr::copy_nonoverlapping(image.as_ptr(), base as usize as *mut u8, size) };
    all.push((cursor, block));
    Some(pack(0, block))
}

fn lock_resource(c: &mut Call) -> u32 {
    if global_info(c.w(0)).is_none()
        && let Some(p) = lock_cursor(c.w(0) as u32)
    {
        return p;
    }
    pack(0, c.w(0)) // selector:0
}

fn sizeof_resource(c: &mut Call) -> u32 {
    FOUND.lock().unwrap().get((c.w(1) as usize).wrapping_sub(1)).map_or(0, |r| r.bytes.len() as u32)
}

fn free_resource(c: &mut Call) -> u32 {
    let sel = c.w(0);
    FOUND.lock().unwrap().iter_mut().filter(|r| r.block == Some(sel)).for_each(|r| r.uses = r.uses.saturating_sub(1));
    0
}

// ---- DOS files ---------------------------------------------------------------------------

static FILES: Mutex<BTreeMap<u16, File>> = Mutex::new(BTreeMap::new());
const HFILE_ERROR: u32 = 0xFFFF;

pub(super) fn open_file(path: &str, create: bool, mode: u16) -> u32 {
    let p = files::host_path(path);
    if std::env::var_os("WIN16_CALLS").is_some() {
        eprintln!("[win16] open {path:?} -> {p:?} (create={create})");
    }
    if p.is_dir() {
        return HFILE_ERROR; // Linux would open the folder
    }
    let mut o = OpenOptions::new();
    if create {
        o.read(true).write(true).create(true).truncate(true);
    } else {
        match mode & 3 {
            0 => o.read(true),
            1 => o.write(true),
            _ => o.read(true).write(true),
        };
    }
    // Programs look for the files of the system libraries before using them. Not in the folder of an installer, which has
    // the library compressed: it looks there for the plain file first, and would copy this empty one.
    let compressed = || path.get(..path.len() - 1).is_some_and(|start| files::find(&format!("{start}_")).is_some());
    let opened = match o.open(&p) {
        Err(_) if !create && modules::is_system_file(path) && !compressed() => File::open("/dev/null"),
        r => r,
    };
    opened.map_or(HFILE_ERROR, keep_file)
}

/// The number that a program knows an open file by.
fn keep_file(f: File) -> u32 {
    let mut t = FILES.lock().unwrap();
    let h = (5..u16::MAX).find(|h| !t.contains_key(h)).unwrap_or(5);
    t.insert(h, f);
    h as u32
}

/// Another number for the same open file, which keeps the position in common.
pub(super) fn duplicate_file(h: u16) -> Option<u16> {
    let copy = FILES.lock().unwrap().get(&h)?.try_clone().ok()?;
    Some(keep_file(copy) as u16)
}

/// Some bytes as an open file.
pub(super) fn file_of(bytes: &[u8]) -> u32 {
    unsafe extern "C" {
        fn memfd_create(name: *const i8, flags: u32) -> i32;
    }
    let fd = unsafe { memfd_create(c"memory".as_ptr(), 1) }; // MFD_CLOEXEC
    if fd < 0 {
        return HFILE_ERROR;
    }
    let mut f = unsafe { <File as std::os::fd::FromRawFd>::from_raw_fd(fd) };
    if f.write_all(bytes).and_then(|_| f.rewind()).is_err() { HFILE_ERROR } else { keep_file(f) }
}

/// AccessResource: a resource as an open file.
fn access_resource(c: &mut Call) -> u32 {
    let all = FOUND.lock().unwrap();
    let Some(r) = all.get((c.w(1) as usize).wrapping_sub(1)) else { return HFILE_ERROR };
    file_of(&r.bytes)
}

/// OpenFile(name, OFSTRUCT, action). OFSTRUCT: size, fixed disk, error (word), 4 bytes and the whole path.
pub(super) fn open_file_h(c: &mut Call) -> u32 {
    const OF_PARSE: u16 = 0x100;
    const OF_DELETE: u16 = 0x200;
    const OF_CREATE: u16 = 0x1000;
    const OF_EXIST: u16 = 0x4000;
    const OF_REOPEN: u16 = 0x8000;
    const PATH_AT: u32 = 8;
    let (about, action) = (c.ptr(1), c.w(2));
    let path = if action & OF_REOPEN != 0 && about != 0 {
        text_at(about + PATH_AT)
    } else {
        files::full_path(&path_arg(c, 0))
    };
    let looks = action & (OF_PARSE | OF_CREATE | OF_REOPEN) == 0;
    let path = files::find(&path_arg(c, 0)).filter(|_| looks).map_or(path, |found| files::full_path(&found));
    let finish = |result: u32| {
        if about != 0 {
            let error: u16 = if result == HFILE_ERROR { 2 } else { 0 }; // file not found
            unsafe { *((about) as usize as *mut [u8; 4]) = [136, 1, error as u8, 0] };
            put_text(about + PATH_AT, 128, &crate::gui::text::to_ansi(&path));
        }
        result
    };
    if action & OF_PARSE != 0 {
        return finish(0);
    }
    if action & OF_DELETE != 0 {
        let gone = std::fs::remove_file(files::host_path(&path)).is_ok();
        return finish(if gone { 1 } else { HFILE_ERROR });
    }
    let h = open_file(&path, action & OF_CREATE != 0, action);
    if h != HFILE_ERROR && action & OF_EXIST != 0 {
        dos_close(h as u16);
    }
    finish(h)
}

// ---- drives, temporary files, tasks -----------------------------------------------------------

/// GetDriveType: C: is a fixed disk, and D: may be a CD.
fn get_drive_type(c: &mut Call) -> u32 {
    match c.w(0) {
        2 => 3,
        3 if files::has_cd() => 4, // Windows 3.1 takes a CD for a drive of the network
        _ => 0,
    }
}

fn get_temp_drive(_c: &mut Call) -> u32 {
    pack(u16::from_le_bytes(*b"C:"), 1) // DX = 1: it is a fixed disk
}

/// GetTempFileName(drive, prefix, number, buffer): with the number 0, finds one and creates the file.
fn get_temp_file_name(c: &mut Call) -> u32 {
    let prefix: String = path_arg(c, 1).chars().take(3).collect();
    let name = |n: u16| format!("C:\\~{prefix}{n:04X}.TMP").to_uppercase();
    let number = match c.w(2) {
        0 => {
            let Some(n) = (1..u16::MAX).find(|n| !files::host_path(&name(*n)).exists()) else { return 0 };
            if File::create(files::host_path(&name(n))).is_err() {
                return 0;
            }
            n
        }
        n => n,
    };
    put_text(c.ptr(3), 144, &crate::gui::text::to_ansi(&name(number)));
    number as u32
}

/// GetCodeHandle: the segment of a procedure, as handle and selector.
fn get_code_handle(c: &mut Call) -> u32 {
    let sel = (c.l(0) >> 16) as u16;
    pack(sel, sel)
}

fn get_current_pdb(_c: &mut Call) -> u32 {
    let psp = super::kernel::with_process(|p| p.psp_sel);
    pack(psp, psp)
}

fn dos3_call(c: &mut Call) -> u32 {
    c.interrupt(0x21)
}

pub(super) fn path_arg(c: &Call, i: usize) -> String {
    let p = c.ptr(i);
    if p == 0 {
        String::new()
    } else {
        crate::gui::text::from_ansi(unsafe { std::ffi::CStr::from_ptr(p as usize as *const i8) }.to_bytes())
    }
}

fn lopen(c: &mut Call) -> u32 {
    open_file(&path_arg(c, 0), false, c.w(1))
}

fn lcreat(c: &mut Call) -> u32 {
    open_file(&path_arg(c, 0), true, 0)
}

/// INT 21h: closes/seeks files through the same handles as `_lopen`.
pub(super) fn dos_close(h: u16) -> bool {
    FILES.lock().unwrap().remove(&h).is_some()
}

pub(super) fn dos_seek(h: u16, off: i32, origin: u8) -> Option<u32> {
    let mut t = FILES.lock().unwrap();
    let f = t.get_mut(&h)?;
    let from = match origin {
        0 => SeekFrom::Start(off.max(0) as u64),
        1 => SeekFrom::Current(off as i64),
        _ => SeekFrom::End(off as i64),
    };
    f.seek(from).ok().map(|p| p as u32)
}

pub(super) fn dos_truncate_here(h: u16) -> bool {
    let mut t = FILES.lock().unwrap();
    match t.get_mut(&h) {
        Some(f) => f.stream_position().and_then(|p| f.set_len(p)).is_ok(),
        None => false,
    }
}

fn lclose(c: &mut Call) -> u32 {
    FILES.lock().unwrap().remove(&c.w(0));
    0
}

pub(super) fn read_into(h: u16, ptr: u32, n: u32) -> u32 {
    let mut t = FILES.lock().unwrap();
    let Some(f) = t.get_mut(&h) else { return HFILE_ERROR };
    let buf = unsafe { std::slice::from_raw_parts_mut(ptr as usize as *mut u8, n as usize) };
    let mut total = 0;
    while total < buf.len() {
        match f.read(&mut buf[total..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => total += k,
        }
    }
    if total > 0 {
        crate::gui::user::has_read();
    }
    total as u32
}

pub(super) fn lread(c: &mut Call) -> u32 {
    read_into(c.w(0), c.ptr(1), c.w(2) as u32)
}

fn hread(c: &mut Call) -> u32 {
    read_into(c.w(0), c.ptr(1), c.l(2))
}

pub(super) fn write_from(h: u16, ptr: u32, n: u32) -> u32 {
    let mut t = FILES.lock().unwrap();
    let Some(f) = t.get_mut(&h) else { return HFILE_ERROR };
    let buf = unsafe { std::slice::from_raw_parts(ptr as usize as *const u8, n as usize) };
    if f.write_all(buf).is_ok() { n } else { HFILE_ERROR }
}

fn lwrite(c: &mut Call) -> u32 {
    write_from(c.w(0), c.ptr(1), c.w(2) as u32)
}

fn hwrite(c: &mut Call) -> u32 {
    write_from(c.w(0), c.ptr(1), c.l(2))
}

pub(super) fn llseek(c: &mut Call) -> u32 {
    let (h, off, origin) = (c.w(0), c.l(1) as i32, c.w(2));
    let mut t = FILES.lock().unwrap();
    let Some(f) = t.get_mut(&h) else { return u32::MAX };
    let from = match origin {
        0 => SeekFrom::Start(off.max(0) as u64),
        1 => SeekFrom::Current(off as i64),
        _ => SeekFrom::End(off as i64),
    };
    f.seek(from).map_or(u32::MAX, |p| p as u32) // DX:AX = new position
}

// ---- modules ------------------------------------------------------------------------------

fn load_library(c: &mut Call) -> u32 {
    modules::load_library(&path_arg(c, 0)) as u32
}

fn get_module_handle(c: &mut Call) -> u32 {
    // the name may be a module handle already
    if c.l(0) >> 16 == 0 {
        return c.l(0) & 0xFFFF;
    }
    let name = path_arg(c, 0);
    match modules::module_handle(&name) {
        0 => super::exec::running_module(&name).unwrap_or(0) as u32,
        own => own as u32,
    }
}

fn get_proc_address(c: &mut Call) -> u32 {
    match key_of_far(c.l(1)) {
        ResKey::Id(o) => modules::proc_address(c.w(0), Import::Ordinal(o)),
        ResKey::Name(n) => modules::proc_address(c.w(0), Import::Name(&n)),
    }
}

// ---- MMSYSTEM / COMMDLG / WIN87EM ---------------------------------------------------------

/// sndPlaySound(lpszSound, wFlags): the sound goes out through the viewer (see `audio.rs`). Synchronous
/// calls (SND_SYNC) do not block; the game continues while the browser plays.
fn snd_play_sound(c: &mut Call) -> u32 {
    let (name, flags) = (c.ptr(0), c.w(1) as u32);
    let end = crate::ldt::lookup((c.l(0) >> 16) as u16).map_or(0, |s| s.base.saturating_add(s.size()));
    unsafe { crate::host::audio::play_sound(name, end.saturating_sub(name) as usize, flags) }
}

/// waveOutGetDevCaps: one stereo device with every standard format.
fn wave_out_caps(c: &mut Call) -> u32 {
    let mut caps = [0u8; 48];
    let name = b"Wave Out";
    caps[6..6 + name.len()].copy_from_slice(name);
    caps[38..42].copy_from_slice(&0xFFFu32.to_le_bytes());
    caps[42] = 2; // channels
    let n = caps.len().min(c.w(2) as usize);
    if c.ptr(1) != 0 {
        unsafe { std::ptr::copy_nonoverlapping(caps.as_ptr(), c.ptr(1) as usize as *mut u8, n) };
    }
    0
}

/// Writes a chosen file in an OPENFILENAME. `whole`: gives the folder to a name without one.
pub unsafe fn give_file_name(ofn: u32, name: &str, whole: fn(&str) -> String) {
    unsafe {
        let rd32 = |o: u32| std::ptr::read_unaligned((ofn + o) as usize as *const u32);
        let far = |o: u32| super::api::far_to_linear(rd32(o));
        let (file, max_file) = (far(24), rd32(28) as usize);
        if file == 0 || max_file < 2 {
            return;
        }
        let mut name = name.to_string();
        let def_ext = if far(56) == 0 { String::new() } else { crate::gui::user::cstr(far(56)) };
        if !name.contains('.') && !def_ext.is_empty() {
            name = format!("{name}.{def_ext}");
        }
        let full = if name.contains(':') || name.contains('\\') { name } else { whole(&name) };
        let full = crate::gui::text::to_ansi(&full);
        let n = full.len().min(max_file - 1);
        std::ptr::copy_nonoverlapping(full.as_ptr(), file as usize as *mut u8, n);
        *((file + n as u32) as usize as *mut u8) = 0;
        let off = full.iter().rposition(|&c| c == b'\\').map_or(0, |i| i + 1);
        let ext_off = full.iter().rposition(|&c| c == b'.').map_or(0, |i| i + 1);
        std::ptr::write_unaligned((ofn + 52) as usize as *mut u16, off as u16);
        std::ptr::write_unaligned((ofn + 54) as usize as *mut u16, ext_off as u16);
        let (title_buf, title_max) = (far(32), rd32(36) as usize);
        if title_buf != 0 && title_max > 1 {
            let fname = &full[off..];
            let m = fname.len().min(title_max - 1);
            std::ptr::copy_nonoverlapping(fname.as_ptr(), title_buf as usize as *mut u8, m);
            *((title_buf + m as u32) as usize as *mut u8) = 0;
        }
    }
}

/// 16-bit OPENFILENAME: lStructSize(4) hwndOwner(2) hInstance(2) lpstrFilter(4) lpstrCustomFilter(4)
/// nMaxCustFilter(4) nFilterIndex(4) lpstrFile(4) nMaxFile(4) lpstrFileTitle(4) nMaxFileTitle(4)
/// lpstrInitialDir(4) lpstrTitle(4) Flags(4) nFileOffset(2) nFileExtension(2) lpstrDefExt(4)
fn get_file_name(c: &mut Call, save: bool) -> u32 {
    let ofn = c.ptr(0);
    if ofn == 0 {
        return 0;
    }
    if let Some(chosen) = super::file_box::show(c.l(0)) {
        return chosen as u32;
    }
    unsafe {
        let rd32 = |o: u32| std::ptr::read_unaligned((ofn + o) as usize as *const u32);
        let far = |o: u32| super::api::far_to_linear(rd32(o));
        let cstr = |p: u32| -> String {
            if p == 0 {
                String::new()
            } else {
                crate::gui::text::from_ansi(std::ffi::CStr::from_ptr(p as usize as *const i8).to_bytes())
            }
        };
        let (file, max_file) = (far(24), rd32(28) as usize);
        if file == 0 || max_file < 2 {
            return 0;
        }
        // extension of the chosen filter: "description\0pattern\0" pairs terminated by \0\0
        let mut ext = String::new();
        let filter = far(8);
        if filter != 0 {
            let mut p = filter;
            let mut parts = Vec::new();
            loop {
                let s = cstr(p);
                if s.is_empty() {
                    break;
                }
                p += s.len() as u32 + 1;
                parts.push(s);
            }
            let idx = (rd32(20) as usize).max(1);
            if let Some(pat) = parts.get(idx * 2 - 1) {
                ext = pat.clone();
            }
        }
        let title = {
            let t = cstr(far(44));
            if t.is_empty() { (if save { "Save As" } else { "Open" }).to_string() } else { t }
        };
        let default_name = cstr(file);
        let Some(name) = crate::gui::user::file_dialog(0, &title, &cstr(far(40)), &ext, &default_name, save) else {
            return 0;
        };
        give_file_name(ofn, &name, files::beside_program);
    }
    1
}

fn get_open_file_name(c: &mut Call) -> u32 {
    get_file_name(c, false)
}

fn get_save_file_name(c: &mut Call) -> u32 {
    get_file_name(c, true)
}

fn zero(_c: &mut Call) -> u32 {
    0
}

fn one(_c: &mut Call) -> u32 {
    1
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "KERNEL", name: "ALLOCRESOURCE", sig: "wwl", f: alloc_resource },
    Impl { module: "KERNEL", name: "FINDRESOURCE", sig: "wll", f: find_resource },
    Impl { module: "KERNEL", name: "LOADRESOURCE", sig: "ww", f: load_resource },
    Impl { module: "KERNEL", name: "LOCKRESOURCE", sig: "w", f: lock_resource },
    Impl { module: "KERNEL", name: "SIZEOFRESOURCE", sig: "ww", f: sizeof_resource },
    Impl { module: "KERNEL", name: "FREERESOURCE", sig: "w", f: free_resource },
    Impl { module: "KERNEL", name: "ACCESSRESOURCE", sig: "ww", f: access_resource },
    Impl { module: "KERNEL", name: "OPENFILE", sig: "ppw", f: open_file_h },
    Impl { module: "KERNEL", name: "GETDRIVETYPE", sig: "w", f: get_drive_type },
    Impl { module: "KERNEL", name: "GETTEMPDRIVE", sig: "w", f: get_temp_drive },
    Impl { module: "KERNEL", name: "GETTEMPFILENAME", sig: "wpwp", f: get_temp_file_name },
    Impl { module: "KERNEL", name: "SETERRORMODE", sig: "w", f: zero }, // errors never open a box
    Impl { module: "KERNEL", name: "GETCODEHANDLE", sig: "l", f: get_code_handle },
    Impl { module: "KERNEL", name: "GETCURRENTPDB", sig: "", f: get_current_pdb },
    Impl { module: "KERNEL", name: "DEBUGBREAK", sig: "", f: zero },
    Impl { module: "KERNEL", name: "DOS3CALL", sig: "", f: dos3_call },
    Impl { module: "KERNEL", name: "_LOPEN", sig: "pw", f: lopen },
    Impl { module: "KERNEL", name: "_LCREAT", sig: "pw", f: lcreat },
    Impl { module: "KERNEL", name: "_LCLOSE", sig: "w", f: lclose },
    Impl { module: "KERNEL", name: "_LREAD", sig: "wpw", f: lread },
    Impl { module: "KERNEL", name: "_LWRITE", sig: "wpw", f: lwrite },
    Impl { module: "KERNEL", name: "_LLSEEK", sig: "wlw", f: llseek },
    Impl { module: "KERNEL", name: "_HREAD", sig: "wpl", f: hread },
    Impl { module: "KERNEL", name: "_HWRITE", sig: "wpl", f: hwrite },
    Impl { module: "KERNEL", name: "LOADLIBRARY", sig: "p", f: load_library },
    Impl { module: "KERNEL", name: "FREELIBRARY", sig: "w", f: zero },
    Impl { module: "KERNEL", name: "GETMODULEHANDLE", sig: "l", f: get_module_handle },
    Impl { module: "KERNEL", name: "GETPROCADDRESS", sig: "wl", f: get_proc_address },
    Impl { module: "MMSYSTEM", name: "SNDPLAYSOUND", sig: "pw", f: snd_play_sound },
    Impl { module: "MMSYSTEM", name: "WAVEOUTGETNUMDEVS", sig: "", f: one },
    Impl { module: "MMSYSTEM", name: "WAVEOUTGETDEVCAPS", sig: "wpw", f: wave_out_caps },
    Impl { module: "COMMDLG", name: "ORD1", sig: "p", f: get_open_file_name },
    Impl { module: "COMMDLG", name: "ORD2", sig: "p", f: get_save_file_name },
    Impl { module: "COMMDLG", name: "ORD26", sig: "", f: zero },
];
