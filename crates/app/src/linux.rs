//! The calls to Linux that the standard library does not offer.
//! Constants from `linux/mman.h` and `asm-generic/mman-common.h`; signatures from musl's `sys/mman.h`.

use std::collections::VecDeque;
use std::ffi::{c_long, c_void};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::AtomicU32;

const PROT_READ: i32 = 1;
const PROT_WRITE: i32 = 2;
const PROT_EXEC: i32 = 4;
const MAP_SHARED: i32 = 0x01;
const MAP_PRIVATE: i32 = 0x02;
const MAP_ANONYMOUS: i32 = 0x20;
/// Replaces what is at the address.
const MAP_FIXED: i32 = 0x10;
/// Fails instead of replacing what is already at the address.
const MAP_FIXED_NOREPLACE: i32 = 0x10_0000;

unsafe extern "C" {
    fn mmap(address: *mut c_void, size: usize, protection: i32, flags: i32, file: i32, offset: i64) -> *mut c_void;
    fn munmap(address: *mut c_void, size: usize) -> i32;
    fn mprotect(address: *mut c_void, size: usize, protection: i32) -> i32;
}

/// What the game may do with its memory. There is no "read but not execute": before Windows XP SP2 the
/// processor could not forbid it, and old programs run code from their data.
#[derive(Clone, Copy)]
pub enum Access {
    None,
    Read,
    Write,
}

impl Access {
    fn protection(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Read => PROT_READ | PROT_EXEC,
            Self::Write => PROT_READ | PROT_WRITE | PROT_EXEC,
        }
    }
}

/// Takes memory, filled with zeros, exactly at `address`. Fails if any of it is in use.
pub fn map_at(address: u32, size: u32, access: Access) -> io::Result<()> {
    let flags = MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED_NOREPLACE;
    let wanted = std::ptr::without_provenance_mut(address as usize);
    // SAFETY: MAP_FIXED_NOREPLACE never touches memory that is already in use.
    let mapped = unsafe { mmap(wanted, size as usize, access.protection(), flags, -1, 0) };
    if mapped == wanted { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Throws away the contents of whole pages, which become inaccessible. When used again, they are zeros.
///
/// # Safety
/// The pages must belong to the game: Rust code must not own anything in them.
pub unsafe fn discard(address: u32, size: u32) -> io::Result<()> {
    let wanted = std::ptr::without_provenance_mut(address as usize);
    let flags = MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED;
    // SAFETY: the caller guarantees that no Rust value lives there.
    let mapped = unsafe { mmap(wanted, size as usize, Access::None.protection(), flags, -1, 0) };
    if mapped == wanted { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Puts a part of a file in whole pages: what is written there goes to the file, and the other way around. The offset
/// is a multiple of the size of a page. No code runs from there, which Linux may not allow for the disk of the file.
///
/// # Safety
/// The pages must belong to the game: Rust code must not own anything in them.
pub unsafe fn map_file(address: u32, size: u32, file: &File, offset: u64) -> io::Result<()> {
    let wanted = std::ptr::without_provenance_mut(address as usize);
    let offset = offset.try_into().map_err(io::Error::other)?;
    let (protection, flags) = (PROT_READ | PROT_WRITE, MAP_SHARED | MAP_FIXED);
    // SAFETY: the caller guarantees that no Rust value lives there.
    let mapped = unsafe { mmap(wanted, size as usize, protection, flags, file.as_raw_fd(), offset) };
    if mapped == wanted { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Gives whole pages back to Linux.
///
/// # Safety
/// The pages must belong to the game: Rust code must not own anything in them.
pub unsafe fn unmap(address: u32, size: u32) -> io::Result<()> {
    // SAFETY: the caller guarantees that no Rust value lives there.
    let result = unsafe { munmap(std::ptr::without_provenance_mut(address as usize), size as usize) };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Changes the access to whole pages.
///
/// # Safety
/// The pages must belong to the game: Rust code must not own anything in them.
pub unsafe fn protect(address: u32, size: u32, access: Access) -> io::Result<()> {
    // SAFETY: the caller guarantees that no Rust value lives there.
    let result =
        unsafe { mprotect(std::ptr::without_provenance_mut(address as usize), size as usize, access.protection()) };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

// Threads and signals. Structures from `asm/ldt.h` and `asm/signal.h`; `sigaction` as in musl's `signal.h`.

const SYS_GETTID: c_long = 224;
const SYS_TGKILL: c_long = 270;
const SYS_FUTEX: c_long = 240;
const SYS_SET_THREAD_AREA: c_long = 243;
const FUTEX_WAIT_PRIVATE: i32 = 128;
const FUTEX_WAKE_PRIVATE: i32 = 129;
const SA_SIGINFO: i32 = 0x04;
const SA_ONSTACK: i32 = 0x0800_0000;
/// Calls to Linux that the signal interrupts start again.
const SA_RESTART: i32 = 0x1000_0000;
/// `SIGUSR1`, which Rust and musl leave alone.
pub const SUSPEND_SIGNAL: i32 = 10;
const SS_DISABLE: i32 = 2;

unsafe extern "C" {
    fn syscall(number: c_long, ...) -> c_long;
    fn sigaction(signal: i32, action: *const SignalAction, old: *mut SignalAction) -> i32;
    fn sigaltstack(stack: *const SignalStack, old: *mut SignalStack) -> i32;
}

/// `struct user_desc`.
#[repr(C)]
struct Segment {
    entry: u32,
    base: u32,
    limit: u32,
    flags: u32,
}

#[repr(C)]
struct SignalAction {
    handler: SignalHandler,
    mask: [u32; 32],
    flags: i32,
    restorer: usize,
}

#[repr(C)]
struct SignalStack {
    start: *mut c_void,
    flags: i32,
    size: usize,
}

/// Receives the signal, its `siginfo_t` and its `ucontext_t`.
pub type SignalHandler = extern "C" fn(i32, *const c_void, *mut c_void);

/// Describes a segment of data for this thread and returns its entry in the table. Entry `None` lets Linux choose.
pub fn set_segment(entry: Option<u32>, base: u32, size: u32) -> io::Result<u32> {
    const DATA_32_BITS: u32 = 1;
    const USEABLE: u32 = 1 << 6;
    let entry = entry.unwrap_or(u32::MAX);
    let mut segment = Segment { entry, base, limit: size - 1, flags: DATA_32_BITS | USEABLE };
    // SAFETY: the structure is the one that Linux expects, and it only describes an address: it uses none.
    let result = unsafe { syscall(SYS_SET_THREAD_AREA, &raw mut segment) };
    if result == 0 { Ok(segment.entry) } else { Err(io::Error::last_os_error()) }
}

/// Sleeps while the word keeps this value. May also return for no reason.
pub fn wait_while_equal(word: &AtomicU32, value: u32) {
    // SAFETY: the reference is valid during the call, and a null time means no limit.
    unsafe { syscall(SYS_FUTEX, word.as_ptr(), FUTEX_WAIT_PRIVATE, value, std::ptr::null::<c_void>()) };
}

/// Wakes one thread that sleeps on this word.
pub fn wake_one(word: &AtomicU32) {
    // SAFETY: Linux only uses the address to find who sleeps on it.
    unsafe { syscall(SYS_FUTEX, word.as_ptr(), FUTEX_WAKE_PRIVATE, 1) };
}

/// Wakes every thread that sleeps on this word.
pub fn wake_all(word: &AtomicU32) {
    // SAFETY: Linux only uses the address to find who sleeps on it.
    unsafe { syscall(SYS_FUTEX, word.as_ptr(), FUTEX_WAKE_PRIVATE, i32::MAX) };
}

/// Calls the handler, on the signal stack, for every signal that comes from a fault of the processor.
///
/// # Safety
/// The handler must only do what is allowed inside a signal.
pub unsafe fn handle_faults(handler: SignalHandler) -> io::Result<()> {
    const ILL: i32 = 4;
    const TRAP: i32 = 5;
    const BUS: i32 = 7;
    const FPE: i32 = 8;
    const SEGV: i32 = 11;
    let action = SignalAction { handler, mask: [0; 32], flags: SA_SIGINFO | SA_ONSTACK, restorer: 0 };
    for signal in [ILL, TRAP, BUS, FPE, SEGV] {
        // SAFETY: the structure is the one of musl, and the caller answers for the handler.
        if unsafe { sigaction(signal, &raw const action, std::ptr::null_mut()) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Calls the handler, on the signal stack, when this signal comes. Calls to Linux that it interrupts start again.
///
/// # Safety
/// The handler must only do what is allowed inside a signal.
pub unsafe fn handle_signal(signal: i32, handler: SignalHandler) -> io::Result<()> {
    let action = SignalAction { handler, mask: [0; 32], flags: SA_SIGINFO | SA_ONSTACK | SA_RESTART, restorer: 0 };
    // SAFETY: the structure is the one of musl, and the caller answers for the handler.
    if unsafe { sigaction(signal, &raw const action, std::ptr::null_mut()) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The number of the current thread for Linux.
pub fn thread_number() -> u32 {
    // SAFETY: only asks for a number.
    let number = unsafe { syscall(SYS_GETTID) };
    u32::try_from(number).unwrap_or(0)
}

/// Sends a signal to a thread of this process.
pub fn send_signal(thread_number: u32, signal: i32) -> io::Result<()> {
    // SAFETY: only sends a signal, which has a handler.
    let result = unsafe { syscall(SYS_TGKILL, std::process::id(), thread_number, signal) };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// A stack only for signals, in use by the thread that created it until it is dropped.
pub struct FaultStack {
    memory: Vec<u8>,
}

impl FaultStack {
    /// The state of the processor alone takes some 3 KB with AVX-512.
    const SIZE: usize = 0x1_0000;

    pub fn install() -> io::Result<Self> {
        let mut stack = Self { memory: vec![0; Self::SIZE] };
        let description = SignalStack { start: stack.memory.as_mut_ptr().cast(), flags: 0, size: Self::SIZE };
        // SAFETY: the memory lives until `drop`, which takes it out of use first.
        let result = unsafe { sigaltstack(&raw const description, std::ptr::null_mut()) };
        if result == 0 { Ok(stack) } else { Err(io::Error::last_os_error()) }
    }
}

impl Drop for FaultStack {
    fn drop(&mut self) {
        let none = SignalStack { start: std::ptr::null_mut(), flags: SS_DISABLE, size: 0 };
        // SAFETY: only takes the stack out of use.
        unsafe { sigaltstack(&raw const none, std::ptr::null_mut()) };
    }
}

// Files sent by a socket. Structures from musl's `sys/socket.h`, for 32 bits.

const SOL_SOCKET: i32 = 1;
const SCM_RIGHTS: i32 = 1;

#[repr(C)]
struct Piece {
    start: *mut c_void,
    size: usize,
}

#[repr(C)]
struct SocketMessage {
    name: *mut c_void,
    name_size: u32,
    pieces: *mut Piece,
    piece_count: i32,
    control: *mut c_void,
    control_size: u32,
    flags: i32,
}

/// `struct cmsghdr`, and after it room for more files than anyone sends to us at once.
#[repr(C)]
struct Files {
    size: u32,
    level: i32,
    kind: i32,
    files: [i32; Files::MOST],
}

impl Files {
    const MOST: usize = 28;
    const HEADER: usize = 12;
}

unsafe extern "C" {
    fn sendmsg(socket: i32, message: *const SocketMessage, flags: i32) -> isize;
    fn recvmsg(socket: i32, message: *mut SocketMessage, flags: i32) -> isize;
}

fn socket_message(piece: &mut Piece, files: &mut Files, size: usize) -> SocketMessage {
    SocketMessage {
        name: std::ptr::null_mut(),
        name_size: 0,
        pieces: piece,
        piece_count: 1,
        control: std::ptr::from_mut(files).cast(),
        control_size: u32::try_from(size).unwrap_or(0),
        flags: 0,
    }
}

/// Sends some bytes and an open file. Returns how many bytes were sent; the file goes with the first one.
pub fn send_with_file(socket: &UnixStream, data: &[u8], file: &File) -> io::Result<usize> {
    const NO_SIGNAL: i32 = 0x4000;
    let size = Files::HEADER + size_of::<i32>();
    let mut files =
        Files { size: u32::try_from(size).unwrap_or(0), level: SOL_SOCKET, kind: SCM_RIGHTS, files: [0; Files::MOST] };
    files.files[0] = file.as_raw_fd();
    // Linux only reads it.
    let mut piece = Piece { start: data.as_ptr().cast_mut().cast(), size: data.len() };
    let message = socket_message(&mut piece, &mut files, size);
    // SAFETY: the structures are the ones of musl, and all that they point to lives during the call.
    let sent = unsafe { sendmsg(socket.as_raw_fd(), &raw const message, NO_SIGNAL) };
    usize::try_from(sent).map_err(|_| io::Error::last_os_error())
}

/// Receives some bytes and the files that came with them. Returns how many bytes.
pub fn receive_with_files(socket: &UnixStream, data: &mut [u8], received: &mut VecDeque<OwnedFd>) -> io::Result<usize> {
    /// Another program that we start must not have them.
    const CLOSE_ON_EXEC: i32 = 0x4000_0000;
    let mut files = Files { size: 0, level: 0, kind: 0, files: [0; Files::MOST] };
    let mut piece = Piece { start: data.as_mut_ptr().cast(), size: data.len() };
    let mut message = socket_message(&mut piece, &mut files, size_of::<Files>());
    // SAFETY: the structures are the ones of musl, and all that they point to lives during the call.
    let size = unsafe { recvmsg(socket.as_raw_fd(), &raw mut message, CLOSE_ON_EXEC) };
    let size = usize::try_from(size).map_err(|_| io::Error::last_os_error())?;
    // Linux puts all the files of a call in one list.
    if message.control_size as usize >= Files::HEADER && (files.level, files.kind) == (SOL_SOCKET, SCM_RIGHTS) {
        let count = (files.size as usize).saturating_sub(Files::HEADER) / size_of::<i32>();
        for &file in files.files.iter().take(count) {
            // SAFETY: Linux has just opened it for us, and nobody else knows its number.
            received.push_back(unsafe { OwnedFd::from_raw_fd(file) });
        }
    }
    Ok(size)
}

/// A moment, in the usual calendar.
pub struct Date {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    /// Zero is Sunday.
    pub week_day: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
    /// How far the clock is from the universal time.
    pub seconds_east: i32,
}

/// `struct tm` of musl.
#[repr(C)]
#[derive(Default)]
struct BrokenTime {
    second: i32,
    minute: i32,
    hour: i32,
    day: i32,
    month: i32,
    year: i32,
    week_day: i32,
    year_day: i32,
    is_daylight: i32,
    seconds_east: c_long,
    zone: usize,
}

unsafe extern "C" {
    // The names of the versions with 64 bits, which the headers of musl choose for programs of 32 bits.
    #[link_name = "__localtime64_r"]
    fn localtime(time: *const i64, to: *mut BrokenTime) -> *mut BrokenTime;
    #[link_name = "__gmtime64_r"]
    fn gmtime(time: *const i64, to: *mut BrokenTime) -> *mut BrokenTime;
}

pub fn local_date(since_1970: u64) -> Option<Date> {
    let mut time = BrokenTime::default();
    // SAFETY: both pointers are valid, and nobody changes the environment that says the time zone.
    let done = unsafe { localtime(&since_1970.cast_signed(), &raw mut time) };
    (!done.is_null()).then(|| time.date())
}

pub fn universal_date(since_1970: u64) -> Option<Date> {
    let mut time = BrokenTime::default();
    // SAFETY: both pointers are valid.
    let done = unsafe { gmtime(&since_1970.cast_signed(), &raw mut time) };
    (!done.is_null()).then(|| time.date())
}

impl BrokenTime {
    fn date(&self) -> Date {
        Date {
            year: self.year + 1900,
            month: self.month + 1,
            day: self.day,
            week_day: self.week_day,
            hour: self.hour,
            minute: self.minute,
            second: self.second,
            seconds_east: self.seconds_east,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_goes_by_a_socket() {
        use std::io::{Read, Write};
        let (from, to) = UnixStream::pair().unwrap();
        let file = File::open("/proc/self/cmdline").unwrap();
        assert_eq!(send_with_file(&from, b"abc", &file).unwrap(), 3);
        let (mut data, mut files) = ([0; 8], VecDeque::new());
        assert_eq!(receive_with_files(&to, &mut data, &mut files).unwrap(), 3);
        assert_eq!((&data[..3], files.len()), (&b"abc"[..], 1));
        let mut text = String::new();
        File::from(files.pop_front().unwrap()).read_to_string(&mut text).unwrap();
        assert!(!text.is_empty());
        (&from).write_all(b"d").unwrap();
        assert_eq!((receive_with_files(&to, &mut data, &mut files).unwrap(), files.len()), (1, 0));
    }

    #[test]
    fn known_moment_has_its_date() {
        // From `date -u -d @951827696`: after 2038 the 32-bit versions would fail.
        for (seconds, expected) in
            [(951_827_696, [2000, 2, 29, 2, 12, 34, 56]), (4_102_444_799, [2099, 12, 31, 4, 23, 59, 59])]
        {
            let date = universal_date(seconds).unwrap();
            let found = [date.year, date.month, date.day, date.week_day, date.hour, date.minute, date.second];
            assert_eq!(found, expected);
        }
    }
}

unsafe extern "C" {
    fn ioctl(file: i32, request: i32, ...) -> i32;
}

/// The codes of the axes and of the buttons of a joystick, in the order of its events. Requests of `joystick.h`.
pub fn joystick_codes(file: &File) -> io::Result<(Vec<u8>, Vec<u16>)> {
    const AXES: usize = 0x40;
    const BUTTONS: usize = 0x200;
    // Reads this many bytes, with the letter of the joysticks and the number of the request.
    let request = |number: u32, size: usize| {
        (2 << 30 | u32::try_from(size).unwrap_or(0) << 16 | u32::from(b'j') << 8 | number).cast_signed()
    };
    let ask = |request: i32, to: *mut c_void| {
        // SAFETY: each request below comes with room for as many bytes as it says.
        let result = unsafe { ioctl(file.as_raw_fd(), request, to) };
        if result < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    };
    let (mut axis_count, mut button_count) = (0_u8, 0_u8);
    let (mut axes, mut buttons) = ([0_u8; AXES], [0_u16; BUTTONS]);
    ask(request(0x11, 1), (&raw mut axis_count).cast())?;
    ask(request(0x12, 1), (&raw mut button_count).cast())?;
    ask(request(0x32, size_of_val(&axes)), axes.as_mut_ptr().cast())?;
    ask(request(0x34, size_of_val(&buttons)), buttons.as_mut_ptr().cast())?;
    let axes = axes.into_iter().take(axis_count.into()).collect();
    Ok((axes, buttons.into_iter().take(button_count.into()).collect()))
}
