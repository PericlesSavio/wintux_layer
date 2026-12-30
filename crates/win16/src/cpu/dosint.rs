//! Software interrupts (INT n) executed by 16-bit code. On Linux they become SIGSEGV;
//! the handler decodes `CD nn`, calls `handle` and resumes execution after the instruction.

mod dpmi;

use crate::gui::user as user32;
use crate::host::files;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Mutex, OnceLock};

/// Registers saved in the signal context (i386 `sigcontext` order):
/// GS FS ES DS EDI ESI EBP ESP EBX EDX ECX EAX TRAPNO ERR EIP CS EFL UESP SS.
pub struct Regs<'a>(pub &'a mut [u32]);

/// The error of the last function that failed, which programs ask for with AH=59h.
static LAST_ERROR: AtomicU16 = AtomicU16::new(2);

impl Regs<'_> {
    fn ax(&self) -> u16 {
        self.0[11] as u16
    }
    fn set_ax(&mut self, v: u16) {
        self.0[11] = (self.0[11] & 0xFFFF_0000) | v as u32;
    }
    fn ah(&self) -> u8 {
        (self.0[11] >> 8) as u8
    }
    fn al(&self) -> u8 {
        self.0[11] as u8
    }
    fn set_al(&mut self, v: u8) {
        self.0[11] = (self.0[11] & !0xFF) | v as u32;
    }
    fn bx(&self) -> u16 {
        self.0[8] as u16
    }
    fn cx(&self) -> u16 {
        self.0[10] as u16
    }
    fn dx(&self) -> u16 {
        self.0[9] as u16
    }
    /// ASCIZ path at DS:DX.
    fn path_dsdx(&self) -> Option<String> {
        let p = crate::cpu::ldt::linear(self.0[3] as u16, self.dx())?;
        Some(crate::gui::text::from_ansi(unsafe { std::ffi::CStr::from_ptr(p as usize as *const i8) }.to_bytes()))
    }
    fn fail(&mut self, code: u16) {
        LAST_ERROR.store(code, Ordering::Relaxed);
        self.set_ax(code);
        self.set_carry(true);
    }
    fn set_cx(&mut self, v: u16) {
        self.0[10] = (self.0[10] & 0xFFFF_0000) | v as u32;
    }
    fn set_dx(&mut self, v: u16) {
        self.0[9] = (self.0[9] & 0xFFFF_0000) | v as u32;
    }
    fn set_bx(&mut self, v: u16) {
        self.0[8] = (self.0[8] & 0xFFFF_0000) | v as u32;
    }
    fn set_dh_dl(&mut self, dh: u8, dl: u8) {
        self.set_dx(((dh as u16) << 8) | dl as u16);
    }
    fn set_carry(&mut self, on: bool) {
        self.0[16] = if on { self.0[16] | 1 } else { self.0[16] & !1 };
    }
}

/// Files found by the searches in progress, the next one last. Each search keeps its number in its own record.
static SEARCHES: Mutex<VecDeque<(u16, Vec<Found>)>> = Mutex::new(VecDeque::new());
/// Where the records of searches go (the DTA), after the program chooses a place.
static DTA: Mutex<Option<(u16, u16)>> = Mutex::new(None);

struct Found {
    name: String,
    size: u32,
    /// 8 = label of the disc, 10h = folder, 20h = file
    attribute: u8,
}

fn dta() -> (u16, u16) {
    DTA.lock().unwrap().unwrap_or_else(|| (crate::kernel::with_process(|p| p.psp_sel), 0x80))
}

/// Starts a search of the files that match a path with `*` and `?`.
fn start_search(path: &str, attributes: u16) -> u16 {
    const FOLDERS: u16 = 0x10;
    const LABEL: u16 = 8;
    let at = path.rfind(['\\', '/', ':']).map_or(0, |i| i + 1);
    let (folder, pattern) = path.split_at(at);
    let folder = files::host_path(if folder.is_empty() { "." } else { folder });
    let entry = |e: std::fs::DirEntry| {
        let name = e.file_name().to_string_lossy().to_uppercase();
        let about = e.metadata().ok()?;
        let fits = name.split('.').count() <= 2 && name.split('.').next()?.len() <= 8 && name.len() <= 12;
        let is_folder = about.is_dir();
        (fits && !name.starts_with('.') && (!is_folder || attributes & FOLDERS != 0)).then_some(Found {
            name,
            size: about.len() as u32,
            attribute: if is_folder { FOLDERS as u8 } else { 0x20 },
        })
    };
    // only the label of the disc
    let label = (attributes & LABEL != 0 && files::has_cd()).then(|| (files::host_path("D:\\"), files::cd_label()));
    if let Some((cd, Some(name))) = label
        && folder == cd
    {
        let mut name: String = name.chars().take(11).collect();
        if name.len() > 8 {
            name.insert(8, '.');
        }
        return add_search(vec![Found { name, size: 0, attribute: LABEL as u8 }], pattern);
    }
    let found: Vec<Found> = std::fs::read_dir(folder).into_iter().flatten().flatten().filter_map(entry).collect();
    add_search(found, pattern)
}

fn add_search(mut found: Vec<Found>, pattern: &str) -> u16 {
    found.retain(|f| crate::user::window::matches_pattern(&f.name, pattern));
    found.sort_by(|a, b| b.name.cmp(&a.name));
    let mut all = SEARCHES.lock().unwrap();
    let number = all.back().map_or(1, |s| s.0.wrapping_add(1));
    all.push_back((number, found));
    if all.len() > 64 {
        all.pop_front();
    }
    number
}

/// Writes the next file of a search in the DTA; false when there are no more.
fn next_found(number: Option<u16>) -> bool {
    let (sel, off) = dta();
    let Some(p) = crate::cpu::ldt::linear(sel, off) else { return false };
    let record = unsafe { std::slice::from_raw_parts_mut(p as usize as *mut u8, 43) };
    let number = number.unwrap_or(u16::from_le_bytes([record[0], record[1]]));
    record[..2].copy_from_slice(&number.to_le_bytes());
    let mut all = SEARCHES.lock().unwrap();
    let Some(f) = all.iter_mut().find(|s| s.0 == number).and_then(|s| s.1.pop()) else { return false };
    record[21] = f.attribute;
    record[22..26].copy_from_slice(&[0, 0x60, 0x21, 0x1A]); // 12:00, January 1st of 1993
    record[26..30].copy_from_slice(&f.size.to_le_bytes());
    record[30..43].fill(0);
    let name = crate::gui::text::to_ansi(&f.name);
    let n = name.len().min(12);
    record[30..30 + n].copy_from_slice(&name[..n]);
    true
}

fn unimplemented(int: u8, r: &Regs) -> ! {
    let position = crate::host::crash::Position {
        cs: r.0[15] as u16,
        ip: r.0[14] as u16,
        ss: r.0[18] as u16,
        sp: r.0[7] as u16,
        bp: r.0[6] as u16,
    };
    crate::host::crash::report(&format!("INT {int:02X}h not implemented (AX={:04x})", r.ax()), "", Some(position));
    crate::host::exit(3)
}

/// Time since 1970. In capture mode it follows the virtual clock, as the other clocks do, from a whole second: programs
/// draw lots with the hundredths, and two captures have to be equal.
fn since_epoch() -> std::time::Duration {
    static START: std::sync::OnceLock<std::time::Duration> = std::sync::OnceLock::new();
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    if user32::shot_mode() {
        *START.get_or_init(|| std::time::Duration::from_secs(now().as_secs()))
            + std::time::Duration::from_millis(user32::read_clock() as u64)
    } else {
        now()
    }
}

/// The local date and time: year, month, day, day of the week, hour, minute, second and
/// hundredths, with which Visual Basic programs measure short times.
fn clock() -> (u16, u8, u8, u8, u8, u8, u8, u8) {
    static ZONE: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    let now = since_epoch();
    let secs = now.as_secs() as i64 + *ZONE.get_or_init(|| crate::host::seconds_from_utc(now.as_secs() as i64));
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + (month <= 2) as i64;
    (
        year as u16,
        month as u8,
        day as u8,
        (days + 4).rem_euclid(7) as u8,
        (rem / 3600) as u8,
        (rem % 3600 / 60) as u8,
        (rem % 60) as u8,
        (now.subsec_millis() / 10) as u8,
    )
}

pub fn handle(int: u8, r: &mut Regs) {
    match int {
        0x1A => match r.ah() {
            // BIOS: read tick counter (18.2 Hz) since midnight
            0 => {
                // Capture mode: each read advances the virtual clock, so busy waits (which
                // call `clock()` in a loop) finish quickly instead of taking real seconds.
                user32::tick_virtual(2);
                let ms = if user32::shot_mode() { user32::now_ms() } else { user32::real_ms() };
                let ticks = (ms as u64 * 182_065 / 10_000_000) as u32;
                r.set_cx((ticks >> 16) as u16);
                r.set_dx(ticks as u16);
                r.set_al(0);
            }
            2 => {
                // RTC: time in BCD
                let (_, _, _, _, h, m, s, _) = clock();
                let bcd = |v: u8| ((v / 10) << 4) | (v % 10);
                r.0[10] = ((bcd(h) as u32) << 8) | bcd(m) as u32; // CH:CL
                r.set_dh_dl(bcd(s), 0);
                r.set_carry(false);
            }
            4 => {
                // RTC: date in BCD, with the century apart
                let (y, mo, d, ..) = clock();
                let bcd = |v: u16| (((v / 10) << 4) | (v % 10)) as u8;
                r.set_cx(u16::from_be_bytes([bcd(y / 100), bcd(y % 100)]));
                r.set_dh_dl(bcd(mo as u16), bcd(d as u16));
                r.set_carry(false);
            }
            _ => unimplemented(int, r),
        },
        0x21 => match r.ah() {
            0x30 => r.set_ax(0x0005), // DOS 5.0 (AL = major, AH = minor)
            0x4C => crate::host::exit(r.al() as u32),
            0x2C => {
                let (_, _, _, _, h, m, s, cs) = clock();
                r.0[10] = ((h as u32) << 8) | m as u32;
                r.set_dh_dl(s, cs);
            }
            0x2A => {
                let (y, mo, d, dow, ..) = clock();
                r.set_cx(y);
                r.set_dh_dl(mo, d);
                r.set_al(dow);
            }
            0x19 => r.set_al(if files::in_cd() { 3 } else { 2 }), // current drive, from A: = 0
            0x0E => {
                files::set_current_drive(r.dx() as u8 > 2);
                r.set_al(if files::has_cd() { 4 } else { 3 }); // how many drives
            }
            0x47 => {
                // current directory (DS:SI receives the path without the drive letter and without a leading `\\`)
                if let Some(p) = crate::cpu::ldt::linear(r.0[3] as u16, r.0[5] as u16) {
                    let current = crate::gui::text::to_ansi(&crate::host::files::current());
                    crate::kernel::put_text(p, 64, &current);
                }
                r.set_carry(false);
            }
            0x34 => {
                // where MS-DOS says that it is busy: never
                static BUSY: OnceLock<u16> = OnceLock::new();
                r.0[2] = *BUSY.get_or_init(|| crate::kernel::global_alloc(16).unwrap_or(0)) as u32; // ES
                r.set_bx(0);
            }
            0x60 => {
                // the whole path of the one in DS:SI, to ES:DI (128 bytes)
                let from = crate::cpu::ldt::linear(r.0[3] as u16, r.0[5] as u16);
                let to = crate::cpu::ldt::linear(r.0[2] as u16, r.0[4] as u16);
                let (Some(from), Some(to)) = (from, to) else { return r.fail(3) };
                let whole = files::full_path(&crate::kernel::text_at(from));
                crate::kernel::put_text(to, 128, &crate::gui::text::to_ansi(&whole));
                r.set_carry(false);
            }
            0x3B => {
                // enter a folder: installers find out in this way whether they have to make it
                let Some(path) = r.path_dsdx() else { return r.fail(3) };
                if files::set_current(&path) {
                    r.set_carry(false);
                } else {
                    crate::cpu::journal::warn(&format!("no folder {path}"));
                    r.fail(3)
                }
            }
            0x3C | 0x3D => {
                // create / open (DS:DX = path; 3D: AL = access mode)
                let (create, mode) = (r.ah() == 0x3C, (r.al() & 3) as u16);
                let Some(path) = r.path_dsdx() else { return r.fail(3) };
                let h = crate::kernel::kernel_ext::open_file(&path, create, mode);
                if h == 0xFFFF {
                    let exists = crate::host::files::host_path(&path).exists();
                    r.fail(if exists { 5 } else { 2 });
                } else {
                    r.set_ax(h as u16);
                    r.set_carry(false);
                }
            }
            0x3E => {
                if crate::kernel::kernel_ext::dos_close(r.bx()) {
                    r.set_carry(false)
                } else {
                    r.fail(6)
                }
            }
            0x3F | 0x40 => {
                let (n, h) = (r.cx() as u32, r.bx());
                let Some(buf) = crate::cpu::ldt::linear(r.0[3] as u16, r.dx()) else { return r.fail(5) };
                let done = if r.ah() == 0x3F {
                    crate::kernel::kernel_ext::read_into(h, buf, n)
                } else if n == 0 {
                    // writing 0 bytes truncates at the current position
                    crate::kernel::kernel_ext::dos_truncate_here(h).then_some(0)
                } else {
                    crate::kernel::kernel_ext::write_from(h, buf, n)
                };
                let Some(done) = done else { return r.fail(6) };
                r.set_ax(done as u16);
                r.set_carry(false);
            }
            0x41 => {
                let Some(path) = r.path_dsdx() else { return r.fail(3) };
                if std::fs::remove_file(crate::host::files::host_path(&path)).is_ok() {
                    r.set_carry(false)
                } else {
                    r.fail(2)
                }
            }
            0x42 => {
                let off = ((r.cx() as u32) << 16 | r.dx() as u32) as i32;
                match crate::kernel::kernel_ext::dos_seek(r.bx(), off, r.al()) {
                    Some(p) => {
                        r.set_ax(p as u16);
                        r.set_dx((p >> 16) as u16);
                        r.set_carry(false);
                    }
                    None => r.fail(6),
                }
            }
            0x43 => {
                // file attributes: 0 = read (CX), 1 = write (accepted)
                let Some(path) = r.path_dsdx() else { return r.fail(3) };
                let p = crate::host::files::host_path(&path);
                match std::fs::metadata(&p) {
                    Ok(m) => {
                        if r.al() == 0 {
                            r.set_cx(if m.is_dir() { 0x10 } else { 0x20 });
                        }
                        r.set_carry(false);
                    }
                    // SimAnt looks for MMSYSTEM.DLL this way, and without it plays everything through the PC speaker
                    Err(_) if r.al() == 0 && crate::program::modules::is_system_file(&path) => {
                        r.set_cx(0x20);
                        r.set_carry(false);
                    }
                    Err(_) => r.fail(2),
                }
            }
            0x36 => {
                // free space: 8 sectors/cluster, 512 bytes/sector, ~128 MB free
                r.set_ax(8);
                r.set_bx(0x7000);
                r.set_cx(512);
                r.set_dx(0x7000);
            }
            0x44 => {
                // IOCTL: device information -> regular file
                r.set_dx(0);
                r.set_ax(0);
                r.set_carry(false);
            }
            0x57 => {
                // file date/time: returns the current date/time
                let (y, mo, d, _, h, mi, s, _) = clock();
                if r.al() == 0 {
                    r.set_cx(((h as u16) << 11) | ((mi as u16) << 5) | (s as u16 / 2));
                    r.set_dx(((y.saturating_sub(1980)) << 9) | ((mo as u16) << 5) | d as u16);
                }
                r.set_carry(false);
            }
            0x25 | 0x0D | 0x2E => {}
            0x1A => *DTA.lock().unwrap() = Some((r.0[3] as u16, r.dx())),
            0x2F => {
                let (sel, off) = dta();
                r.set_bx(off);
                r.0[2] = sel as u32; // ES
            }
            0x4E | 0x4F => {
                let mut wanted = None;
                let number = if r.ah() == 0x4E {
                    let Some(path) = r.path_dsdx() else { return r.fail(3) };
                    let number = start_search(&path, r.cx());
                    wanted = Some(path);
                    Some(number)
                } else {
                    None
                };
                let found = next_found(number);
                if let Some(path) = wanted.filter(|_| !found) {
                    crate::cpu::journal::warn(&format!("no file matches {path}"));
                }
                if found {
                    r.set_ax(0);
                    r.set_carry(false);
                } else {
                    r.fail(18) // no more files
                }
            }
            0x39 | 0x3A => {
                // make or remove a folder
                let Some(path) = r.path_dsdx() else { return r.fail(3) };
                let path = files::host_path(&path);
                let done = if r.ah() == 0x39 { std::fs::create_dir(path) } else { std::fs::remove_dir(path) };
                if done.is_ok() { r.set_carry(false) } else { r.fail(5) }
            }
            0x56 => {
                // rename: from DS:DX to ES:DI
                let new = crate::cpu::ldt::linear(r.0[2] as u16, r.0[4] as u16);
                let (Some(old), Some(new)) = (r.path_dsdx(), new) else { return r.fail(3) };
                let done = files::rename(&old, &crate::kernel::text_at(new));
                if done { r.set_carry(false) } else { r.fail(5) }
            }
            0x33 => r.set_dx(0), // Ctrl+Break is not checked
            0x54 => r.set_al(0), // what is written is not read again to check it
            0x59 => r.set_ax(LAST_ERROR.load(Ordering::Relaxed)),
            0x45 => match crate::kernel::kernel_ext::duplicate_file(r.bx()) {
                Some(h) => {
                    r.set_ax(h);
                    r.set_carry(false);
                }
                None => r.fail(6), // invalid handle
            },
            0x1C | 0x1B => {
                // about a drive: sectors of a cluster, bytes of a sector, clusters and a far pointer to the kind of disk
                static KIND: std::sync::OnceLock<Option<u16>> = std::sync::OnceLock::new();
                let sel = *KIND.get_or_init(|| {
                    let sel = crate::kernel::global_alloc(16)?;
                    let at = crate::cpu::ldt::linear(sel, 0)?;
                    unsafe { *(at as usize as *mut u8) = 0xF8 }; // hard disk
                    Some(sel)
                });
                r.set_al(8);
                r.set_cx(512);
                r.set_dx(0x7000);
                r.0[3] = sel.unwrap_or(0) as u32; // DS:BX
                r.set_bx(0);
            }
            0x69 if r.al() == 0 => {
                // number of the disk and its label
                let drive = match r.bx() as u8 {
                    0 => 3 + files::in_cd() as u8,
                    n => n,
                };
                let label = match drive {
                    3 => None,
                    4 if files::has_cd() => files::cd_label(),
                    _ => return r.fail(15), // no such drive
                };
                let Some(to) = crate::cpu::ldt::linear(r.0[3] as u16, r.dx()) else { return r.fail(5) };
                let record = disk_record(drive, label.as_deref());
                // SAFETY: the buffer of the program, which must have room for the record.
                unsafe { std::ptr::copy_nonoverlapping(record.as_ptr(), to as usize as *mut u8, record.len()) };
                r.set_carry(false);
            }
            0x69 => r.fail(5),                 // the number does not change
            0x5C => r.set_carry(false),        // locks: nobody else uses the files
            0x5E => r.fail(1),                 // no network
            0x71 => r.fail(0x7100),            // no long names
            0x68 | 0x6A => r.set_carry(false), // what was written is already in the file
            0x35 => {
                r.set_bx(0);
                r.0[2] = 0; // ES = 0
            }
            0x62 | 0x51 => r.set_bx(crate::kernel::with_process(|p| p.psp_sel)), // current PSP
            _ => unimplemented(int, r),
        },
        0x31 => dpmi::handle(r),
        0x10 => match r.ah() {
            0x0F => {
                r.set_ax(0x5012); // 80 columns, mode 12h
                r.set_bx(r.bx() & 0xFF);
            }
            0x1A if r.al() == 0 => {
                r.set_al(0x1A);
                r.set_bx(8); // VGA with a color monitor
            }
            0x12 if r.bx() as u8 == 0x10 => {
                r.set_bx(3); // color, 256 KiB
                r.set_cx(9);
            }
            0 if crate::vga::active() => crate::vga::set_mode(),
            _ => {} // the screen belongs to Windows
        },
        0x13 => r.fail(0x0100),   // the disks themselves
        0x11 => r.set_ax(0x4227), // floppy drives, coprocessor, mouse, a serial port and a printer
        0x12 => r.set_ax(640),    // KiB of memory
        0x16 => match r.ah() {
            0 | 0x10 => r.set_ax(0),
            1 | 0x11 => {
                r.set_ax(0);
                r.0[16] |= 0x40; // zero flag: no key waiting
            }
            _ => {} // shift keys: none; the rate of repetition stays the user's
        },
        0x4B => r.set_carry(true), // no help for devices that move data by themselves
        0x15 => {
            r.set_ax(0x8600 | r.ax() & 0xFF); // the BIOS does not have this function
            r.set_carry(true);
        }
        0x2F => multiplex(r, files::has_cd()),
        _ => unimplemented(int, r),
    }
}

/// What INT 21h, AX=6900h tells of a disk: level 0, a number that is always the same, the label and the file system.
fn disk_record(drive: u8, label: Option<&str>) -> [u8; 25] {
    let mut record = [b' '; 25];
    record[..2].fill(0);
    record[2..6].copy_from_slice(&(0x1631_0000 + drive as u32).to_le_bytes());
    let label = label.unwrap_or("NO NAME").bytes().take(11);
    record[6..17].iter_mut().zip(label).for_each(|(to, b)| *to = b);
    record[17..22].copy_from_slice(if drive == 3 { b"FAT16" } else { b"CDROM" });
    record
}

/// INT 2Fh: only MSCDEX, by which programs look for the CD drive. It is always `D:`.
fn multiplex(r: &mut Regs, has_cd: bool) {
    const CD: u16 = 3; // counted from A: = 0
    match (r.ax(), has_cd) {
        (0x1500, true) => {
            r.set_bx(1);
            r.set_cx(CD);
        }
        (0x1505, true) => {
            // a descriptor of the disc, to ES:BX: the first one has its label
            const NOT_READY: u16 = 21;
            const INVALID_DRIVE: u16 = 15;
            if r.cx() != CD {
                return r.fail(INVALID_DRIVE);
            }
            let to = crate::cpu::ldt::linear(r.0[2] as u16, r.bx());
            let (Some(data), Some(to)) = (files::cd_descriptor(r.dx()), to) else { return r.fail(NOT_READY) };
            // SAFETY: the buffer of the program, which must have room for a sector.
            unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), to as usize as *mut u8, data.len()) };
            r.set_ax(data[0] as u16); // 1, or 255 for the one that ends the list
        }
        (0x150B, true) => {
            r.set_ax(if r.cx() == CD { 0x5AD8 } else { 0 });
            r.set_bx(0xADAD);
        }
        (0x150C, true) => r.set_bx(0x0217), // version 2.23
        (0x150D, true) => match crate::cpu::ldt::linear(r.0[2] as u16, r.bx()) {
            // SAFETY: a byte in the buffer of the program.
            Some(letters) => unsafe { *(letters as usize as *mut u8) = CD as u8 },
            None => return r.set_carry(true),
        },
        _ => return r.set_carry(true), // "not supported"
    }
    r.set_carry(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_has_a_number_and_a_label() {
        let (c, d) = (disk_record(3, None), disk_record(4, Some("A LABEL TOO LONG")));
        assert_eq!((&c[6..17], &c[17..]), (&b"NO NAME    "[..], &b"FAT16   "[..]));
        assert_eq!((&d[6..17], &d[17..]), (&b"A LABEL TOO"[..], &b"CDROM   "[..]));
        assert_ne!(c[2..6], d[2..6]);
    }

    #[test]
    fn programs_find_the_cd_drive() {
        let ask = |ax: u16, cx: u32, has_cd| {
            let mut g = [0u32; 19];
            (g[11], g[10]) = (ax as u32, cx);
            multiplex(&mut Regs(&mut g), has_cd);
            (g[11] as u16, g[8] as u16, g[10] as u16, g[16] & 1)
        };
        assert_eq!(ask(0x1500, 0, true), (0x1500, 1, 3, 0));
        assert_eq!(ask(0x1500, 0, false), (0x1500, 0, 0, 1));
        assert_eq!(ask(0x1505, 4, true).3, 1); // another drive
        assert_eq!((ask(0x150B, 3, true).0 != 0, ask(0x150B, 4, true).0), (true, 0));
    }

    #[test]
    fn searches_find_files_one_by_one() {
        let memory = crate::cpu::trans::map_rwx(4096) as usize as u32;
        let sel = crate::cpu::ldt::alloc(memory, 4095, crate::cpu::ldt::Kind::Data16).unwrap();
        let found = ["B.DAT", "A.DAT"].map(|n| Found { name: n.into(), size: 0x1234, attribute: 0x20 });
        SEARCHES.lock().unwrap().push_back((500, found.into()));
        *DTA.lock().unwrap() = Some((sel, 16));
        let record = unsafe { std::slice::from_raw_parts((memory + 16) as usize as *const u8, 43) };
        assert!(next_found(Some(500)));
        assert_eq!((&record[30..36], &record[26..28]), (&b"A.DAT\0"[..], &[0x34, 0x12][..]));
        assert!(next_found(None));
        assert_eq!(&record[30..36], b"B.DAT\0");
        assert!(!next_found(None));
    }
}
