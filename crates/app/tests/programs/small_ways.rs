//! Small functions that one game or another asks for, and variables that each thread has for itself.

#![no_std]
#![no_main]

mod windows;
use core::arch::asm;
use core::ptr::{null, null_mut};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows::*;

#[link(name = "kernel32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn DosDateTimeToFileTime(date: u16, time: u16, to: *mut [u32; 2]) -> i32;
    fn FileTimeToDosDateTime(from: *const [u32; 2], date: *mut u16, time: *mut u16) -> i32;
    fn GetEnvironmentVariableA(name: *const i8, to: *mut u8, size: u32) -> u32;
    fn GetPrivateProfileSectionA(section: *const i8, to: *mut u8, size: u32, file: *const i8) -> u32;
    fn GlobalCompact(wanted: u32) -> u32;
    fn LoadModule(name: *const i8, parameters: *const u32) -> u32;
    fn SetEnvironmentVariableA(name: *const i8, value: *const i8) -> i32;
    fn VirtualLock(place: *const u8, size: u32) -> i32;
    fn WritePrivateProfileStringA(section: *const i8, name: *const i8, value: *const i8, file: *const i8) -> i32;
    fn _lcreat(path: *const i8, attributes: u32) -> u32;
    fn _lclose(file: u32) -> u32;
    fn _lwrite(file: u32, from: *const u8, size: u32) -> u32;
}

#[link(name = "advapi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn RegCloseKey(key: u32) -> u32;
    fn RegCreateKeyA(parent: u32, name: *const i8, to: *mut u32) -> u32;
    fn RegFlushKey(key: u32) -> u32;
    fn RegOpenKeyA(parent: u32, name: *const i8, to: *mut u32) -> u32;
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CharLowerA(text: *mut u8) -> *mut u8;
    fn GetClassLongA(window: u32, index: i32) -> u32;
    fn GetKeyNameTextA(message: u32, to: *mut u8, size: u32) -> u32;
    fn IsCharAlphaA(character: u32) -> i32;
    fn IsCharAlphaNumericA(character: u32) -> i32;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
}

#[link(name = "gdi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn AnimatePalette(palette: u32, first: u32, count: u32, colors: *const [u8; 4]) -> i32;
    fn CreateCompatibleDC(context: u32) -> u32;
    fn CreateDIBSection(
        context: u32,
        info: *const [u32; 12],
        usage: u32,
        points: *mut *mut u8,
        section: u32,
        at: u32,
    ) -> u32;
    fn CreatePalette(description: *const [u16; 6]) -> u32;
    fn GetDIBColorTable(context: u32, first: u32, count: u32, to: *mut u32) -> u32;
    fn GetPaletteEntries(palette: u32, first: u32, count: u32, to: *mut [u8; 4]) -> u32;
    fn GetPixel(context: u32, x: i32, y: i32) -> u32;
    fn SetPixel(context: u32, x: i32, y: i32, color: u32) -> u32;
    fn ResizePalette(palette: u32, count: u32) -> i32;
    fn SelectObject(context: u32, object: u32) -> u32;
    fn SetDIBitsToDevice(
        context: u32,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        from_x: i32,
        from_y: i32,
        first: u32,
        count: u32,
        points: *const u32,
        info: *const [u32; 10],
        usage: u32,
    ) -> u32;
}

#[link(name = "winmm", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn midiOutGetDevCapsA(device: u32, to: *mut [u8; 52], size: u32) -> u32;
    fn midiOutGetNumDevs() -> u32;
    fn mmioClose(file: u32, flags: u32) -> u32;
    fn mmioOpenA(path: *const i8, info: *mut [u32; 18], flags: u32) -> u32;
    fn mmioRead(file: u32, to: *mut u8, size: i32) -> i32;
    fn sndPlaySoundA(sound: *const u8, flags: u32) -> i32;
    fn timeSetEvent(
        delay: u32,
        resolution: u32,
        function: extern "stdcall" fn(u32, u32, u32, u32, u32),
        user: u32,
        flags: u32,
    ) -> u32;
    fn PlaySoundA(sound: *const u8, module: u32, flags: u32) -> i32;
}

/// `IMAGE_TLS_DIRECTORY`: the first values, from where to where, the place for their number, the functions, the zeros
/// that come after, and the alignment.
#[repr(C)]
struct ThreadData {
    start: *const u32,
    end: *const u32,
    number: *mut u32,
    functions: *const u32,
    zeros: u32,
    alignment: u32,
}

// SAFETY: nobody changes it.
unsafe impl Sync for ThreadData {}

static FIRST_VALUES: [u32; 2] = [7, 9];
static mut NUMBER: u32 = 77;

/// The linker finds it by its name.
#[unsafe(export_name = "_tls_used")]
static THREAD_DATA: ThreadData = ThreadData {
    start: (&raw const FIRST_VALUES).cast(),
    end: (&raw const FIRST_VALUES).wrapping_add(1).cast(),
    number: &raw mut NUMBER,
    functions: null(),
    zeros: 4,
    alignment: 0,
};

/// The variables of this thread, as compilers find them.
fn mine() -> *mut u32 {
    let list: *const *mut u32;
    // SAFETY: the list is there since the thread started, with one copy for the only file that has them.
    unsafe {
        asm!("mov {0:e}, fs:[0x2C]", out(reg) list, options(nostack, readonly));
        *list.add((&raw const NUMBER).read_volatile() as usize)
    }
}

static OF_TIMER: AtomicU32 = AtomicU32::new(0);

/// The thread of the timers has them too.
extern "stdcall" fn timer(_: u32, _: u32, event: u32, _: u32, _: u32) {
    OF_TIMER.store(other_thread(0), Relaxed);
    // SAFETY: the event is there while the first thread waits for it.
    unsafe { SetEvent(event) };
}

extern "stdcall" fn other_thread(_: u32) -> u32 {
    let mine = mine();
    // SAFETY: two values and one zero.
    unsafe { *mine * 100 + *mine.add(1) * 10 + *mine.add(2) }
}

/// A sound of 8 bits with 80 points, a hundredth of a second.
const WAVE: [u8; 44 + 80] = {
    let mut wave = [0x80; 124];
    let header = *b"RIFF\x74\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1F\0\0\x40\x1F\0\0\x01\0\x08\0data\x50\0\0\0";
    let mut at = 0;
    while at < header.len() {
        wave[at] = header[at];
        at += 1;
    }
    wave
};

unsafe fn threads() {
    // SAFETY: as in `other_thread`.
    unsafe {
        let mine = mine();
        check("values of this thread", *mine == 7 && *mine.add(1) == 9 && *mine.add(2) == 0);
        *mine = 1;
        let thread = CreateThread(0, 0, other_thread, 0, 0, null_mut());
        let mut code = 0;
        check(
            "the other ends",
            WaitForSingleObject(thread, u32::MAX) == 0 && GetExitCodeThread(thread, &mut code) != 0,
        );
        check("it has its own", code == 790 && *mine == 1);
        let event = CreateEventA(0, 0, 0, 0);
        check("timer", timeSetEvent(1, 0, timer, event, 0) != 0 && WaitForSingleObject(event, u32::MAX) == 0);
        check("the timer has its own", OF_TIMER.load(Relaxed) == 790);
    }
}

unsafe fn files() {
    // SAFETY: every pointer is valid during the call that receives it.
    unsafe {
        let mut text = [0u8; 64];
        let file = _lcreat(c"new.txt".as_ptr(), 0);
        check("made", file != INVALID && _lwrite(file, b"abc".as_ptr(), 3) == 3 && _lclose(file) == 0);
        let file = _lcreat(c"new.txt".as_ptr(), 0);
        check("emptied", GetFileSize(file, null_mut()) == 0 && _lclose(file) == 0);
        check("no other program", LoadModule(c"other.exe".as_ptr(), null()) < 32);

        // The 24th of December of 2026, at 13:45:30.
        let (date, time) = ((46 << 9) | (12 << 5) | 24, (13 << 11) | (45 << 5) | 15);
        let (mut moment, mut back) = ([0u32; 2], [0u16; 2]);
        check("a moment", DosDateTimeToFileTime(date, time, &mut moment) != 0);
        let [back_date, back_time] = &mut back;
        check("and back", FileTimeToDosDateTime(&moment, back_date, back_time) != 0 && back == [date, time]);
        check("no such month", DosDateTimeToFileTime(15 << 5, 0, &mut moment) == 0);

        let ini = c".\\new.ini".as_ptr();
        WritePrivateProfileStringA(c"One".as_ptr(), c"a".as_ptr(), c"1".as_ptr(), ini);
        WritePrivateProfileStringA(c"One".as_ptr(), c"b".as_ptr(), c"two".as_ptr(), ini);
        let size = GetPrivateProfileSectionA(c"one".as_ptr(), text.as_mut_ptr(), 64, ini);
        check("section", size == 10 && &text[..11] == b"a=1\0b=two\0\0");

        // The libraries of C keep the folder of each drive like this.
        check("folder of a drive", SetEnvironmentVariableA(c"=C:".as_ptr(), c"C:\\x".as_ptr()) != 0);
        let size = GetEnvironmentVariableA(c"=C:".as_ptr(), text.as_mut_ptr(), 64);
        check("is kept", size == 4 && &text[..5] == b"C:\\x\0");
        check("not a name", SetEnvironmentVariableA(c"A=B".as_ptr(), c"1".as_ptr()) == 0);
        check("memory", GlobalCompact(0) > 0 && VirtualLock(text.as_ptr(), 64) != 0);

        let mut key = 0;
        check("key", RegCreateKeyA(0x8000_0001, c"Software\\New".as_ptr(), &mut key) == 0);
        check("kept", RegFlushKey(key) == 0 && RegCloseKey(key) == 0);
        check("found", RegOpenKeyA(0x8000_0001, c"software\\new".as_ptr(), &mut key) == 0 && RegCloseKey(key) == 0);
    }
}

unsafe fn texts() {
    // SAFETY: as in `files`.
    unsafe {
        let mut text = *b"ABC \xC1\0";
        CharLowerA(text.as_mut_ptr());
        check("lower case", text == *b"abc \xE1\0");
        check("one character", CharLowerA(core::ptr::without_provenance_mut(0x51)).addr() == 0x71);
        check("letters", IsCharAlphaNumericA(0x41) != 0 && IsCharAlphaNumericA(0x37) != 0);
        check("not letters", IsCharAlphaNumericA(0x20) == 0);
        check("only letters", IsCharAlphaA(0xE1) != 0 && IsCharAlphaA(0x37) == 0);
        check("nothing copied", IsClipboardFormatAvailable(1) == 0);
        let mut name = [0u8; 16];
        check("a key", GetKeyNameTextA(30 << 16, name.as_mut_ptr(), 16) == 1 && &name[..2] == b"A\0");
        let extended = (72 << 16) | (1 << 24);
        check("an arrow", GetKeyNameTextA(extended, name.as_mut_ptr(), 16) == 2 && &name[..3] == b"Up\0");
        check("cut", GetKeyNameTextA(57 << 16, name.as_mut_ptr(), 3) == 2 && &name[..3] == b"Sp\0");
        check("no window", GetClassLongA(1, -12) == 0);
    }
}

unsafe fn pictures() {
    // SAFETY: as in `files`.
    unsafe {
        let palette = CreatePalette(&[0x300, 2, 0x0201, 0x0003, 0x0605, 0x0007]);
        let mut colors = [[0u8; 4]; 2];
        check("changed", AnimatePalette(palette, 1, 1, &[9, 8, 7, 0]) != 0);
        check("its colors", GetPaletteEntries(palette, 0, 2, colors.as_mut_ptr()) == 2);
        check("the new one", colors[0][..3] == [1, 2, 3] && colors[1][..3] == [9, 8, 7]);
        check("longer", ResizePalette(palette, 5) != 0 && GetPaletteEntries(palette, 0, 0, null_mut()) == 5);

        // Of 2 by 2 points of 8 bits, with two colors.
        let mut points = null_mut();
        let info = [40, 2, 2, 1 | (8 << 16), 0, 0, 0, 0, 2, 0, 0x11_2233, 0x44_5566];
        let context = CreateCompatibleDC(0);
        SelectObject(context, CreateDIBSection(0, &info, 0, &mut points, 0, 0));
        let mut table = [0u32; 2];
        let count = GetDIBColorTable(context, 0, 2, table.as_mut_ptr());
        check("table", count == 2 && table == [0x11_2233, 0x44_5566]);

        // Of 3 by 1 points of 4 bits: two of them share a byte.
        let info = [40, 3, 1, 1 | (4 << 16), 0, 0, 0, 0, 2, 0, 0x11_2233, 0x44_5566];
        SelectObject(context, CreateDIBSection(0, &info, 0, &mut points, 0, 0));
        check("its own point", SetPixel(context, 1, 0, 0x66_5544) == 0x66_5544);
        check("half of a byte", *points.cast::<[u8; 2]>() == [0x01, 0]);
        check("back", GetPixel(context, 1, 0) == 0x66_5544 && GetPixel(context, 2, 0) == 0x33_2211);
        let count = GetDIBColorTable(context, 0, 256, [0u32; 256].as_mut_ptr());
        check("sixteen colors", count == 16);

        // Of 32 bits, to draw in it.
        let info = [40, 4, 4, 1 | (32 << 16), 0, 0, 0, 0, 0, 0, 0, 0];
        SelectObject(context, CreateDIBSection(0, &info, 0, &mut points, 0, 0));
        let from = [40, 2, 2, 1 | (32 << 16), 0, 0, 0, 0, 0, 0];
        // From the bottom row.
        let dots = [0x01_0000u32, 0x02_0000, 0x03_0000, 0x04_0000];
        let drawn = SetDIBitsToDevice(context, 1, 1, 2, 2, 0, 0, 0, 2, dots.as_ptr(), &from, 0);
        check("rows drawn", drawn == 2);
        check("in their places", GetPixel(context, 1, 1) == 3 && GetPixel(context, 2, 2) == 2);
    }
}

unsafe fn sounds() {
    // SAFETY: as in `files`.
    unsafe {
        const WAIT_MEMORY: u32 = 0x4;
        const ASYNC_LOOPING_MEMORY: u32 = 0x1 | 0x4 | 0x8;
        const NO_STOP: u32 = 0x10;
        check("a sound", sndPlaySoundA(WAVE.as_ptr(), WAIT_MEMORY) != 0);
        check("the other way", PlaySoundA(WAVE.as_ptr(), 0, WAIT_MEMORY) != 0);
        check("without an end", sndPlaySoundA(WAVE.as_ptr(), ASYNC_LOOPING_MEMORY) != 0);
        check("is not stopped", sndPlaySoundA(WAVE.as_ptr(), WAIT_MEMORY | NO_STOP) == 0);
        check("silence", sndPlaySoundA(null(), 0) != 0);
        check("no such file", sndPlaySoundA(c"none.wav".as_ptr().cast(), 1) == 0);
        let mut caps = [0u8; 52];
        check("a synthesizer", midiOutGetNumDevs() == 1 && midiOutGetDevCapsA(0, &mut caps, 52) == 0 && caps[40] == 2);
        check("only one", midiOutGetDevCapsA(1, &mut caps, 52) == 2);

        let mut info = [0u32; 18];
        (info[1], info[5], info[6]) = (u32::from_le_bytes(*b"MEM "), 124, WAVE.as_ptr().addr() as u32);
        let file = mmioOpenA(null(), &mut info, 2);
        let mut start = [0u8; 4];
        check("in memory", file != 0 && mmioRead(file, start.as_mut_ptr(), 4) == 4 && start == *b"RIFF");
        check("closed", mmioClose(file, 0) == 0);
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: each one says why.
    unsafe {
        threads();
        files();
        texts();
        pictures();
        sounds();
    }
    // Kept, so that the linker sees it.
    check("description", THREAD_DATA.zeros == 4);
    print(b"ok");
    finish(0)
}
