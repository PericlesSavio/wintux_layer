//! The screen of 320 x 200 in 256 colors that a program takes for itself with DISPDIB.DLL, writing to the memory and to
//! the ports of the VGA. The picture appears inside the largest window of the program, enlarged.
//!
//! The memory of the VGA has four planes at the same address, and a register chooses the ones that a write changes. The
//! program cannot touch that address: each access stops in the signal handler, and `code` does it together with the
//! instructions that come after it.

mod code;

use crate::cpu::ldt;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn mmap(addr: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut c_void;
}

const PLANE: usize = 0x1_0000;
pub const WIDTH: usize = 320;
pub const HEIGHT: usize = 200;
const SEQUENCER: usize = 0;
const GRAPHICS: usize = 1;
const CRTC: usize = 2;
/// Registers used here: planes to write, memory mode (sequencer), plane to read (graphics), start and width (CRTC).
const MAP_MASK: usize = 2;
const MEMORY_MODE: usize = 4;
const READ_MAP: usize = 4;
const START: usize = 0x0C;
const OFFSET: usize = 0x13;
const CHAIN_4: u8 = 8;

struct Memory {
    /// The four planes, one after the other.
    planes: usize,
    /// The address that the program uses.
    window: usize,
    selector: u16,
}

struct Registers {
    index: [usize; 3],
    value: [[u8; 32]; 3],
    /// Position in the colors, in bytes, for writing and for reading.
    color: [usize; 2],
    /// Times in a row that the program asked for the retrace.
    polls: u32,
}

static MEMORY: OnceLock<Option<Memory>> = OnceLock::new();
static REGISTERS: Mutex<Registers> =
    Mutex::new(Registers { index: [0; 3], value: [[0; 32]; 3], color: [0; 2], polls: 0 });
/// What the thread that shows the windows needs to know.
static ACTIVE: AtomicBool = AtomicBool::new(false);
static CHAINED: AtomicBool = AtomicBool::new(true);
static FIRST: AtomicU32 = AtomicU32::new(0);
static LINE: AtomicU32 = AtomicU32::new(80);
/// Changes with each use of the ports: programs choose a plane before they draw, so the picture may be another one.
static VERSION: AtomicU32 = AtomicU32::new(0);
/// Counted for `trace`.
static PAGES: AtomicU32 = AtomicU32::new(0);
static SHOWN: AtomicU32 = AtomicU32::new(0);
static STOPS: AtomicU32 = AtomicU32::new(0);
/// Red, green and blue of each color, from 0 to 63.
static COLORS: [AtomicU8; 768] = [const { AtomicU8::new(0) }; 768];

fn memory() -> Option<&'static Memory> {
    const PRIVATE_NEW: i32 = 0x22;
    MEMORY
        .get_or_init(|| {
            // SAFETY: new memory, that nothing else uses.
            let map = |size, access| unsafe { mmap(std::ptr::null_mut(), size, access, PRIVATE_NEW, -1, 0) as usize };
            let (planes, window) = (map(4 * PLANE, 3), map(PLANE, 0));
            if planes == usize::MAX || window == usize::MAX {
                return None;
            }
            let selector = ldt::alloc(window as u32, PLANE as u32 - 1, ldt::Kind::Data16).ok()?;
            Some(Memory { planes, window, selector })
        })
        .as_ref()
}

/// Another number whenever the picture may have changed.
pub fn version() -> u32 {
    VERSION.load(Relaxed)
}

/// The program has nothing to do: what it drew after its last use of the ports is shown too. `true`: it has the screen.
pub fn rest() -> bool {
    static SEEN: AtomicU32 = AtomicU32::new(0);
    if active() && SEEN.load(Relaxed) != version() {
        SEEN.store(VERSION.fetch_add(1, Relaxed).wrapping_add(1), Relaxed);
    }
    active()
}

/// With `WIN16_VGA_TRACE`, tells each second how many pictures the program finished and how many the windows asked for.
fn trace() {
    static ON: OnceLock<bool> = OnceLock::new();
    static SINCE: Mutex<Option<Instant>> = Mutex::new(None);
    if !*ON.get_or_init(|| std::env::var_os("WIN16_VGA_TRACE").is_some()) {
        return;
    }
    let since = &mut *SINCE.lock().unwrap();
    let time = since.get_or_insert_with(Instant::now).elapsed();
    if time >= Duration::from_secs(1) {
        let (done, shown, stops) = (PAGES.swap(0, Relaxed), SHOWN.swap(0, Relaxed), STOPS.swap(0, Relaxed));
        eprintln!("[vga] {} ms: {done} pages, {shown} pictures shown, {stops} stops", time.as_millis());
        *since = Some(Instant::now());
    }
}

/// `__A000H`: the selector of the memory of the screen.
pub fn selector() -> u16 {
    memory().map_or(0, |m| m.selector)
}

pub fn active() -> bool {
    ACTIVE.load(Relaxed)
}

/// The program takes the screen, or gives it back.
pub fn set_active(on: bool) -> bool {
    let ready = memory().is_some();
    if on && ready {
        set_mode();
    }
    ACTIVE.store(on && ready, Relaxed);
    VERSION.fetch_add(1, Relaxed);
    ready
}

/// Mode 13h: a byte for each pixel, in order, and an empty screen.
pub fn set_mode() {
    let Some(m) = memory() else { return };
    // SAFETY: the four planes.
    unsafe { std::ptr::write_bytes(m.planes as *mut u8, 0, 4 * PLANE) };
    let r = &mut *REGISTERS.lock().unwrap();
    r.value = [[0; 32]; 3];
    r.value[SEQUENCER][MAP_MASK] = 0x0F;
    r.value[SEQUENCER][MEMORY_MODE] = 0x0E;
    r.value[CRTC][OFFSET] = 40;
    r.changed();
}

impl Registers {
    /// What the windows show depends on these registers.
    fn changed(&self) {
        CHAINED.store(self.is_chained(), Relaxed);
        FIRST.store(u16::from_be_bytes([self.value[CRTC][START], self.value[CRTC][START + 1]]) as u32, Relaxed);
        LINE.store(self.value[CRTC][OFFSET] as u32 * 2, Relaxed);
    }

    /// All the pixels are in order, in the first plane.
    fn is_chained(&self) -> bool {
        self.value[SEQUENCER][MEMORY_MODE] & CHAIN_4 != 0
    }

    /// Reads the memory of the screen.
    fn byte(&self, m: &Memory, at: usize) -> u8 {
        let plane = if self.is_chained() { 0 } else { self.value[GRAPHICS][READ_MAP] as usize & 3 };
        // SAFETY: inside the planes.
        unsafe { ((m.planes + plane * PLANE + (at & (PLANE - 1))) as *const u8).read_volatile() }
    }

    /// Writes to the planes chosen.
    fn set_byte(&self, m: &Memory, at: usize, v: u8) {
        let mask = if self.is_chained() { 1 } else { self.value[SEQUENCER][MAP_MASK] };
        for plane in (0..4).filter(|p| mask & 1 << p != 0) {
            // SAFETY: as above.
            unsafe { ((m.planes + plane * PLANE + (at & (PLANE - 1))) as *mut u8).write_volatile(v) };
        }
    }

    fn output(&mut self, port: u16, v: u8) {
        VERSION.fetch_add(1, Relaxed);
        let (group, is_index) = match port {
            0x3C4 | 0x3C5 => (SEQUENCER, port == 0x3C4),
            0x3CE | 0x3CF => (GRAPHICS, port == 0x3CE),
            0x3D4 | 0x3D5 => (CRTC, port == 0x3D4),
            0x3C7 => return self.color[1] = v as usize * 3,
            0x3C8 => return self.color[0] = v as usize * 3,
            0x3C9 => {
                COLORS[self.color[0]].store(v & 63, Relaxed);
                self.color[0] = (self.color[0] + 1) % 768;
                return;
            }
            _ => return,
        };
        if is_index {
            return self.index[group] = v as usize & 31;
        }
        let index = self.index[group];
        self.value[group][index] = v;
        if (group, index) == (CRTC, START) {
            PAGES.fetch_add(1, Relaxed);
        }
        self.changed();
    }

    fn input(&mut self, port: u16) -> u8 {
        match port {
            0x3DA => {
                VERSION.fetch_add(1, Relaxed); // the end of a picture
                trace();
                let answer = status();
                self.polls = if answer == 0 { self.polls + 1 } else { 0 };
                if self.polls > 4 {
                    std::thread::sleep(Duration::from_micros(300)); // it is waiting for the retrace
                }
                answer
            }
            0x3C5 => self.value[SEQUENCER][self.index[SEQUENCER]],
            0x3CF => self.value[GRAPHICS][self.index[GRAPHICS]],
            0x3D5 => self.value[CRTC][self.index[CRTC]],
            0x3C9 => {
                let v = COLORS[self.color[1]].load(Relaxed);
                self.color[1] = (self.color[1] + 1) % 768;
                v
            }
            _ => 0xFF,
        }
    }
}

/// Port 3DAh: bit 3 during the vertical retrace, 70 times a second, and bit 0 while nothing is being drawn.
fn status() -> u8 {
    const PERIOD_US: u128 = 14_286;
    const RETRACE_US: u128 = 1_500;
    static START_OF_TIME: OnceLock<Instant> = OnceLock::new();
    let at = START_OF_TIME.get_or_init(Instant::now).elapsed().as_micros() % PERIOD_US;
    if at < RETRACE_US { 0x09 } else { 0 }
}

/// Whether a port is of the VGA. The one that tells the retrace works even if the program did not take the screen, because
/// there are programs that wait for it.
pub fn is_port(port: u16) -> bool {
    port == 0x3DA || active() && (0x3C0..0x3DA).contains(&port)
}

/// Whether the memory at `address` is the one of the screen.
pub fn is_screen(address: u32) -> bool {
    MEMORY.get().and_then(Option::as_ref).is_some_and(|m| (m.window..m.window + PLANE).contains(&(address as usize)))
}

/// Runs the program from an access to the screen. `false`: it does so in a way that is not known.
pub fn run(g: &mut [u32]) -> bool {
    let Some(m) = memory() else { return false };
    STOPS.fetch_add(1, Relaxed);
    code::Code::new(g, &mut REGISTERS.lock().unwrap(), m).run()
}

/// The picture on the screen, or `None` if no program took it.
pub fn picture() -> Option<Vec<u32>> {
    let m = if active() { MEMORY.get()?.as_ref()? } else { return None };
    SHOWN.fetch_add(1, Relaxed);
    let level = |i: usize| COLORS[i].load(Relaxed) as u32 * 255 / 63;
    let colors: Vec<u32> =
        (0..256).map(|c| 0xFF00_0000 | level(c * 3) << 16 | level(c * 3 + 1) << 8 | level(c * 3 + 2)).collect();
    let (first, line, chained) = (FIRST.load(Relaxed) as usize, LINE.load(Relaxed) as usize, CHAINED.load(Relaxed));
    let pixel = |i: usize| {
        let (x, y) = (i % WIDTH, i / WIDTH);
        let (plane, at) = if chained { (0, first * 4 + y * line * 4 + x) } else { (x & 3, first + y * line + x / 4) };
        // SAFETY: inside the planes; the program may be writing, and the next picture will have it.
        colors[unsafe { ((m.planes + plane * PLANE + (at & (PLANE - 1))) as *const u8).read_volatile() } as usize]
    };
    Some((0..WIDTH * HEIGHT).map(pixel).collect())
}

/// Largest rectangle with the shape of a monitor (4 x 3) inside an area, in the middle: x, y, width and height.
pub fn place(w: i32, h: i32) -> (i32, i32, i32, i32) {
    let width = w.min(h * 4 / 3);
    let height = width * 3 / 4;
    ((w - width) / 2, (h - height) / 2, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs 16-bit code with the screen in ES, until an instruction that is not known.
    fn run_code(code: &[u8], g: &mut [u32; 19]) {
        let block = crate::cpu::trans::map_rwx(4096);
        // SAFETY: it fits.
        unsafe { std::ptr::copy(code.as_ptr(), block, code.len()) };
        g[15] = ldt::alloc(block as usize as u32, 4095, ldt::Kind::Code16).unwrap() as u32;
        g[2] = selector() as u32;
        g[14] = 0;
        assert!(run(g));
        assert_eq!(g[14] as usize, code.len() - 1, "stopped before the end");
    }

    #[test]
    fn planes_colors_and_pages() {
        const HLT: u8 = 0xF4;
        assert!(set_active(true));
        let before = version();
        let mut g = [0u32; 19];
        let out = |g: &mut [u32; 19], port: u16, v: u16| {
            let ([a, b], [c, d]) = (port.to_le_bytes(), v.to_le_bytes());
            run_code(&[0xBA, a, b, 0xB8, c, d, 0xEF, HLT], g); // mov dx, port; mov ax, v; out dx, ax
        };
        out(&mut g, 0x3C4, 0x0604); // each address has four pixels
        out(&mut g, 0x3C8, 0x3F07); // color 7: red
        out(&mut g, 0x3C4, 0x0202); // plane 1
        // a column of three pixels from x = 1, y = 1: mov al, 7; mov di, 80; mov cx, 3; again: stosb; add di, 79; loop
        run_code(&[0xB0, 7, 0xBF, 80, 0, 0xB9, 3, 0, 0xAA, 0x83, 0xC7, 79, 0xE2, 0xFA, HLT], &mut g);
        out(&mut g, 0x3C4, 0x0F02); // all the planes
        // mov ax, 0707h; mov di, 4000h; mov cx, 2; rep stosw
        run_code(&[0xB8, 7, 7, 0xBF, 0, 0x40, 0xB9, 2, 0, 0xF3, 0xAB, HLT], &mut g);
        assert_eq!((g[10], g[4]), (0, 0x4004));
        let red = 0xFFFF_0000;
        let reds = |p: &[u32]| p.iter().enumerate().filter(|(_, c)| **c == red).map(|(i, _)| i).collect::<Vec<_>>();
        assert_eq!(reds(&picture().unwrap()), [321, 641, 961]);
        out(&mut g, 0x3D4, 0x400C); // the second page
        assert_eq!(reds(&picture().unwrap()), (0..16).collect::<Vec<_>>());
        for (plane, expected) in [(0, 0), (1, 7)] {
            out(&mut g, 0x3CE, plane << 8 | 4);
            run_code(&[0x26, 0xA0, 80, 0, HLT], &mut g); // mov al, es:[80]
            assert_eq!(g[11] as u8, expected);
        }
        assert_ne!(version(), before); // the windows are shown again
        set_active(false);
        assert_eq!(picture(), None);
    }

    #[test]
    fn shape_of_the_picture() {
        assert_eq!(
            (place(640, 480), place(700, 480), place(640, 600)),
            ((0, 0, 640, 480), (30, 0, 640, 480), (0, 60, 640, 480))
        );
    }
}
