//! Runs 16-bit Windows programs (Windows 3.x): loads NE executables and runs their code directly on the processor, in
//! LDT segments. Each window of the program is a window of the desktop.
//!
//! Everything of 16 bits is in this crate, and nothing of it is known outside but what is public here. These modules know
//! 16-bit code: `program` (the file, its libraries and other programs), `cpu` (the segments, the passage between 16 and
//! 32 bits, DOS) and the Windows functions as a program calls them, by library: `kernel`, `user`, `gdi` and
//! `multimedia`, which `api` finds by name or number. `gui` is what those functions do, without 16-bit pointers, and
//! `host` is the Linux side.

#[cfg(not(all(target_arch = "x86", not(target_feature = "sse"))))]
compile_error!("this crate shares its process with 16-bit code: build it for i586");

mod api;
mod cpu;
mod gdi;
mod gui;
mod help;
mod host;
mod kernel;
mod multimedia;
mod program;
/// The random input of the tests of `core`, which has it only for itself.
#[cfg(test)]
#[allow(dead_code)]
#[path = "../../core/src/random.rs"]
mod random;
pub mod screen;
mod user;
mod vga;

use cpu::{ldt, trans};
use program::{exec, modules};
use std::fmt;
use std::path::{Path, PathBuf};

/// Who shows the windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Display {
    /// On any desktop; in a Wayland session, through XWayland.
    #[default]
    X11,
    /// Without XWayland. Only on KDE, which lets a program choose where its windows go.
    Wayland,
    /// None is shown: who uses this crate shows them all in a window of its own, with `screen`.
    Inside,
}

/// How to run a program.
#[derive(Clone, Debug)]
pub struct Options {
    /// The name of the program that uses this crate: for its messages, its reports, the sound server and the windows.
    pub name: &'static str,
    /// From 0 to 100. With 0 the sound server is not even called.
    pub volume: u8,
    /// Size of the screen that the program sees. Without it, the free area of the main monitor.
    pub screen: Option<(usize, usize)>,
    /// How many times larger everything is shown, from 1 to 4 in steps of a half.
    pub scale: f32,
    pub display: Display,
    /// Runs without windows and with a virtual clock, and saves this picture (`.png`) when `events` end.
    pub capture: Option<PathBuf>,
    /// A folder that is a whole drive `C:`, with the program and its `WINDOWS` inside. Without it, the program's folder.
    pub drive_c: Option<PathBuf>,
    /// The drive `D:`: a folder, or an image in the folder that has the files of the disc. Without it, the folder `CD`
    /// of `drive_c`.
    pub disc: Option<PathBuf>,
    /// A screen of 256 colors, which some programs demand.
    pub is_palette: bool,
    /// Variables of the DOS environment, as `NAME=VALUE`.
    pub environment: Vec<String>,
    /// The command line that runs a program with these same options, to which a path is added: for the programs that
    /// start others. Without it, they are never found.
    pub launcher: Vec<std::ffi::OsString>,
    /// What the user does, such as `wait 5; kd 13; ku 13; m 120 80; d 0; u 0`. Each `wait` is 1/20 of a second.
    pub events: String,
    /// Called when the program ends, before the process does, with the exit code. After an error it is `FAILED`, and
    /// then anything may be half done.
    pub at_end: Option<fn(u32)>,
}

/// The exit code of a program that did something wrong.
pub const FAILED: u32 = 139;

impl Default for Options {
    fn default() -> Self {
        Self {
            name: "win16",
            volume: 100,
            screen: None,
            scale: 1.0,
            display: Display::X11,
            capture: None,
            drive_c: None,
            disc: None,
            is_palette: false,
            environment: Vec::new(),
            launcher: Vec::new(),
            events: String::new(),
            at_end: None,
        }
    }
}

/// What a program needs from Windows.
pub struct Needs {
    pub functions: usize,
    pub missing: Vec<String>,
}

impl fmt::Display for Needs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Needed from Windows: {} functions, {} missing.", self.functions, self.missing.len())?;
        self.missing.iter().try_for_each(|name| writeln!(f, "  {name}"))
    }
}

/// Whether these are the contents of a 16-bit Windows program.
pub fn is_program(data: &[u8]) -> bool {
    let header = data.get(0x3C..0x40).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    data.starts_with(b"MZ") && header.checked_add(2).and_then(|end| data.get(header..end)) == Some(b"NE")
}

/// The absolute path and the contents of a 16-bit program, whose folder becomes `C:\` if there is no other for it.
fn open(program: &Path, drive_c: Option<&Path>) -> Result<(PathBuf, Vec<u8>), String> {
    let path = std::path::absolute(program).map_err(|e| e.to_string())?;
    let data = std::fs::read(&path).map_err(|e| e.to_string())?;
    if !is_program(&data) {
        return Err("not a 16-bit Windows program".into());
    }
    let folder = path.parent().unwrap_or(Path::new("/"));
    match drive_c {
        None => host::files::set_root(folder.to_path_buf()),
        Some(drive) => {
            let drive = std::path::absolute(drive).map_err(|e| e.to_string())?;
            if !host::files::set_drive(drive, folder) {
                return Err("the program is not inside the drive C:".into());
            }
        }
    }
    Ok((path, data))
}

/// Lists what a program and its DLLs need from Windows, without running it. Only one program for each process.
pub fn check(program: &Path, drive_c: Option<&Path>) -> Result<Needs, String> {
    let (_, data) = open(program, drive_c)?;
    ldt::pretend();
    trans::init(api::dispatch);
    let mut thunks = Thunks::new()?;
    modules::load_program(&mut thunks, "PROGRAM", &data)?;
    let report = api::report();
    let functions = report.len();
    Ok(Needs { functions, missing: report.into_iter().filter(|(_, ok)| !ok).map(|(name, _)| name).collect() })
}

/// Runs a program, which ends the whole process when it ends. Returns only if it cannot start or if it returns to
/// Windows instead of ending, with its exit code. It takes the signals of the process, so nothing else of Windows may
/// run in it.
pub fn run(program: &Path, args: &[String], options: &Options) -> Result<i32, String> {
    host::set_name(options.name);
    host::set_end(options.at_end);
    if let Some(disc) = &options.disc {
        host::files::set_disc(&std::path::absolute(disc).map_err(|e| e.to_string())?);
    }
    let (path, data) = open(program, options.drive_c.as_deref())?;
    // a screen saver shows itself with /s, and without it opens its settings or nothing
    let is_saver = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("scr"))
        && args.first().is_none_or(|a| a.eq_ignore_ascii_case("/s"));
    let show = ["/s".to_string()];
    let args = if is_saver { &show } else { args };
    let picture = options.screen.or(is_saver.then_some((640, 480)));
    if is_saver {
        gui::user::set_saver();
    }
    exec::set_launcher(&options.launcher);
    gui::user::push_events(&options.events);
    if let Some(file) = &options.capture {
        gui::user::set_capture(std::path::absolute(file).map_err(|e| e.to_string())?);
        let (w, h) = picture.unwrap_or((1024, 768));
        gui::user::set_screen(w, h);
    } else {
        let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match options.display {
            Display::X11 => host::x11::start(&name, picture, options.scale)?,
            Display::Wayland => host::wayland::start(&name, picture, options.scale)?,
            Display::Inside => screen::start(picture),
        }
        // inside, the volume may change later
        if (options.volume > 0 || options.display == Display::Inside)
            && let Err(e) = host::pulse::start(options.volume)
        {
            eprintln!("{}: no sound: {e}", options.name);
        }
    }
    host::crash::install(path.clone());
    start(&path.to_string_lossy(), &data, args, options)
}

use cpu::trans::{Regs, Stack16, Thunks};

/// Win16 runtime state (one program per process; 16-bit code is single-threaded).
struct Runtime {
    thunks: Thunks,
    stack: Stack16,
}

static mut RUNTIME: Option<Runtime> = None;

/// Runtime access. Safe in practice: only the main thread runs Win16 code.
#[allow(static_mut_refs)]
fn rt() -> &'static mut Runtime {
    unsafe { RUNTIME.as_mut().expect("Win16 runtime not initialized") }
}

fn set_runtime(thunks: Thunks, stack: Stack16) {
    unsafe { RUNTIME = Some(Runtime { thunks, stack }) };
}

#[allow(static_mut_refs)]
fn take_thunks() -> Thunks {
    unsafe { RUNTIME.take().expect("Win16 runtime not initialized").thunks }
}

/// Whether the program is already running.
#[allow(static_mut_refs)]
fn is_ready() -> bool {
    unsafe { RUNTIME.is_some() }
}

/// Stack in use when it is at `sp`, and its size, once the program is running.
#[allow(static_mut_refs)]
fn stack_use(sp: u16) -> Option<(i32, u32)> {
    unsafe { RUNTIME.as_ref().map(|r| (r.stack.top as i32 - sp as i32, r.stack.size)) }
}

/// Loads and runs an NE program. Only returns if the program ends without calling `exit`.
fn start(path: &str, data: &[u8], args: &[String], options: &Options) -> Result<i32, String> {
    trans::init(api::dispatch);
    let mut thunks = Thunks::new()?;
    let exe_name = std::path::Path::new(path)
        .file_name()
        .map_or("PROGRAM.EXE".to_string(), |n| n.to_string_lossy().to_uppercase());
    crate::gui::user::set_quirks(exe_name.trim_end_matches(".EXE"));
    let (handle, dlls) = modules::load_program(&mut thunks, &exe_name, data)?;
    if options.is_palette || api::report().iter().any(|(name, _)| name.starts_with("WING.")) {
        gui::palette::enable(); // WinG was made for 256-color screens, and its programs ask for one
    }

    user::install_hooks();
    let mut handle = handle;
    if modules::with(handle, |m| m.ne.loads_itself) == Some(true) {
        let memory = trans::map_rwx(0x1_0000) as usize as u32;
        let ss = ldt::alloc(memory, 0xFFFF, ldt::Kind::Data16)?;
        let top = 0xFF00;
        trans::set_stack_base(memory);
        kernel::setup((ss, memory), &exe_name, "", top as u16, &options.environment)?;
        set_runtime(thunks, Stack16 { ss: ss.into(), base: memory.into(), top, size: top, cur_sp: top.into() });
        handle = modules::load_itself(handle)?;
        thunks = take_thunks();
    }
    let start = modules::with(handle, |m| {
        let ne = &m.ne;
        let dseg = &ne.segs[ne.dgroup.ok_or("program without automatic data segment (DGROUP)")?];
        // SP = 0 in the header: the stack sits right after the DGROUP data
        let sp = if ne.stack_start.1 == 0 {
            (dseg.size.min(0xFFFE) as u16).saturating_sub(ne.heap)
        } else {
            ne.stack_start.1
        };
        let (cs_seg, ip) = ne.entry;
        let cs = ne.segs.get((cs_seg as usize).wrapping_sub(1)).ok_or("invalid entry segment")?.sel;
        Ok::<_, String>((dseg.sel, dseg.base, dseg.size, sp & !1, cs, ip, ne.stack, ne.heap))
    });
    let (ds, base, size, sp, cs, ip, stack_size, heap) = start.ok_or("program not loaded")??;
    trans::set_stack_base(base);
    let stack = Stack16 {
        ss: ds.into(),
        base: base.into(),
        top: sp as u32,
        size: stack_size as u32,
        cur_sp: (sp as u32).into(),
    };
    kernel::setup((ds, base), &exe_name, &args.join(" "), stack_size, &options.environment)?;
    if heap > 0 && size < 0xFF00 + heap as u32 {
        kernel::init_local_heap(base, (size - heap as u32) as u16);
    }

    let psp = kernel::with_process(|p| p.psp_sel);
    set_runtime(thunks, stack);
    modules::start(&dlls);
    let r = rt();
    // Startup registers of a Win16 task: BX = stack, CX = heap, DI = hInstance, ES = PSP.
    let regs = Regs { ax: 0, bx: stack_size, cx: heap, dx: 0, si: 0, di: ds, es: psp };
    let (ax, _) = trans::call16_regs(&r.thunks, &r.stack, cs, ip, ds, &[], regs);
    Ok(ax as i32)
}

/// Feasibility test: runs a hand-written piece of 16-bit code that adds 3+4 by calling an
/// "API" (id 0) through a stub, and checks AX = 7 on return.
pub fn selftest() -> Result<(), String> {
    trans::init(selftest_dispatch);
    let mut thunks = Thunks::new()?;
    let api_off = thunks.add_api(0);

    // code segment: push 3; push 4; call far thunk:api; retf
    let code = trans::map_rwx(4096);
    let mut c: Vec<u8> = vec![0x6A, 0x03, 0x6A, 0x04, 0x9A];
    c.extend_from_slice(&api_off.to_le_bytes());
    c.extend_from_slice(&thunks.sel.to_le_bytes());
    c.push(0xCB); // retf
    unsafe { std::ptr::copy_nonoverlapping(c.as_ptr(), code, c.len()) };
    let code_sel = ldt::alloc(code as usize as u32, 4095, ldt::Kind::Code16)?;

    // 64 KiB data/stack segment
    let data = trans::map_rwx(0x1_0000);
    let data_sel = ldt::alloc(data as usize as u32, 0xFFFF, ldt::Kind::Data16)?;
    trans::set_stack_base(data as usize as u32);
    let stack = Stack16 {
        ss: data_sel.into(),
        base: (data as usize as u32).into(),
        top: 0xFFF0,
        size: 0xFFF0,
        cur_sp: 0xFFF0.into(),
    };

    let (ax, _dx) = trans::call16(&thunks, &stack, code_sel, 0, data_sel, &[]);
    if ax == 7 { Ok(()) } else { Err(format!("expected AX=7, got {ax}")) }
}

/// Selftest dispatcher: API 0 = sum of two words (PASCAL: a, b pushed in that order,
/// so `b` is at the lowest address).
extern "C" fn selftest_dispatch(sp16: u32) {
    unsafe {
        let f = trans::frame_ptr(sp16);
        let rd = |o: usize| std::ptr::read_unaligned(f.add(o) as *const u16);
        let (id, b, a) = (rd(trans::FRAME_ID), rd(trans::FRAME_ARGS), rd(trans::FRAME_ARGS + 2));
        let r = if id == 0 { a.wrapping_add(b) } else { 0xFFFF };
        std::ptr::write_unaligned(f.add(trans::FRAME_EAX) as *mut u32, r as u32);
        trans::set_return(4, false);
    }
}
