//! Modules: the program and the DLLs that come with it, found in the program's folder.

use crate::api;
use crate::api::ordinals;
use crate::cpu::trans;
use crate::cpu::trans::{Regs, Thunks};
use crate::host::files;
use crate::kernel;
use crate::multimedia::wavmix;
use crate::program::ne::{self, Exports, Import, Linker, Ne, ResType, Segment};
use crate::program::selfload;
use std::sync::Mutex;

pub struct Module {
    pub name: String,
    /// Windows path of the file.
    pub path: String,
    /// hInstance and hModule: the selector of the automatic data segment.
    pub handle: u16,
    pub ne: Ne,
    data: Vec<u8>,
}

static LOADED: Mutex<Vec<Module>> = Mutex::new(Vec::new());

/// System libraries (MMSYSTEM...), which exist only as functions of this layer.
const SYSTEM: &[&str] = &[
    "KERNEL", "USER", "GDI", "MMSYSTEM", "COMMDLG", "SHELL", "VER", "TOOLHELP", "LZEXPAND", "KEYBOARD", "SOUND",
    "WIN87EM", "SYSTEM", "WING", "WAVMIX16", "DDEML", "DISPDIB",
];

struct Loading {
    name: String,
    exports: Option<Exports>,
}

/// Loads a program or a DLL together with the DLLs it needs.
struct Loader<'a> {
    thunks: &'a mut Thunks,
    /// DLLs whose files are being loaded (they may import each other).
    loading: Vec<Loading>,
    /// DLLs loaded, in the order their entry points must be called.
    loaded: Vec<u16>,
}

impl Loader<'_> {
    fn load(&mut self, name: &str, path: &str, data: &[u8]) -> Result<u16, String> {
        self.loading.push(Loading { name: name.to_string(), exports: None });
        self.load_renamed(data);
        let ne = ne::load(data, self);
        self.loading.pop();
        let ne = ne?;
        let handle = match ne.segs.get(ne.dgroup.unwrap_or(0)) {
            Some(s) if s.sel == 0 => ne.segs[0].sel, // it is still going to load itself
            Some(s) => s.sel,
            // a library that only has resources
            None if ne.is_dll => kernel::global_alloc(16).ok_or("out of memory")?,
            None => return Err("module without segments".into()),
        };
        LOADED.lock().unwrap().push(Module {
            name: name.to_string(),
            path: path.to_string(),
            handle,
            ne,
            data: data.to_vec(),
        });
        Ok(handle)
    }

    /// A module may import from another by the name this one gives itself, when its file has a different name: it is
    /// then in the file of one of the other modules, which are loaded first.
    fn load_renamed(&mut self, data: &[u8]) {
        let mut names = ne::imports(data).unwrap_or_default();
        names.iter_mut().for_each(|n| *n = n.to_uppercase());
        names.retain(|n| !SYSTEM.contains(&n.as_str()) && handle_of(n).is_none());
        if names.iter().any(|n| files::find(&format!("{n}.DLL")).is_none()) {
            for n in &names {
                self.library(n, &format!("{n}.DLL"));
            }
        }
    }

    /// Handle of a DLL of the program, loading its file if necessary.
    fn library(&mut self, name: &str, file: &str) -> Option<u16> {
        if let Some(h) = handle_of(name) {
            return Some(h);
        }
        if self.loading.iter().any(|l| l.name == name) {
            return None;
        }
        let path = files::find(file)?;
        let data = std::fs::read(files::host_path(&path)).ok()?;
        match self.load(name, &path, &data) {
            Ok(h) if !crate::is_ready() && with(h, |m| m.ne.loads_itself) == Some(true) => {
                crate::cpu::journal::warn(&format!("{name}.DLL: it loads itself, and the program is not running yet"));
                None
            }
            Ok(h) => {
                self.loaded.push(h);
                Some(h)
            }
            Err(e) => {
                crate::cpu::journal::warn(&format!("{name}.DLL: {e}"));
                None
            }
        }
    }
}

impl Linker for Loader<'_> {
    fn offer(&mut self, exports: Exports) {
        if let Some(this) = self.loading.last_mut() {
            this.exports = Some(exports);
        }
    }

    fn resolve(&mut self, module: &str, import: Import) -> (u16, u16) {
        let module = &module.to_uppercase(); // some programs name them in lower case
        if !SYSTEM.contains(&module.as_str()) {
            let of = |l: &Loading| l.name == *module || l.exports.as_ref().is_some_and(|e| e.module == *module);
            let waiting = self.loading.iter().find(|l| of(l)).and_then(|l| l.exports.as_ref()?.address(&import));
            let addr =
                waiting.or_else(|| self.library(module, &format!("{module}.DLL")).and_then(|h| export(h, &import)));
            if let Some(addr) = addr {
                return addr;
            }
        }
        // the same library in its first versions
        let module = if module == "WAVEMIX" { wavmix::MODULE } else { module.as_str() };
        match import {
            Import::Ordinal(o) => api::resolve_import(self.thunks, module, o, None),
            Import::Name(n) => match ordinal_of(module, n) {
                Some(o) => api::resolve_import(self.thunks, module, o, None),
                None => api::resolve_import(self.thunks, module, 0, Some(n)),
            },
        }
    }
}

type Names = &'static [(u16, &'static str)];

/// Modules with no names in the table of ordinals, and the functions of theirs that programs ask for by name.
#[rustfmt::skip]
const NAMED: &[(&str, Names)] = &[
    (
        "SHELL",
        &[
            (1, "REGOPENKEY"), (2, "REGCREATEKEY"), (3, "REGCLOSEKEY"), (4, "REGDELETEKEY"), (5, "REGSETVALUE"),
            (6, "REGQUERYVALUE"), (7, "REGENUMKEY"), (9, "DRAGACCEPTFILES"), (11, "DRAGQUERYFILE"), (12, "DRAGFINISH"),
            (13, "DRAGQUERYPOINT"),
            (20, "SHELLEXECUTE"), (21, "FINDEXECUTABLE"), (22, "SHELLABOUT"), (34, "EXTRACTICON"),
        ],
    ),
    (
        "SOUND",
        &[
            (1, "OPENSOUND"), (2, "CLOSESOUND"), (3, "SETVOICEQUEUESIZE"), (4, "SETVOICENOTE"), (5, "SETVOICEACCENT"),
            (6, "SETVOICEENVELOPE"), (7, "SETSOUNDNOISE"), (8, "SETVOICESOUND"), (9, "STARTSOUND"), (10, "STOPSOUND"),
            (11, "WAITSOUNDSTATE"), (12, "SYNCALLVOICES"), (13, "COUNTVOICENOTES"), (14, "GETTHRESHOLDEVENT"),
            (15, "GETTHRESHOLDSTATUS"), (16, "SETVOICETHRESHOLD"), (17, "DOBEEP"),
        ],
    ),
    (
        "KEYBOARD",
        &[
            (4, "TOASCII"), (5, "ANSITOOEM"), (6, "OEMTOANSI"), (128, "OEMKEYSCAN"), (129, "VKKEYSCAN"),
            (130, "GETKEYBOARDTYPE"), (131, "MAPVIRTUALKEY"), (132, "GETKBCODEPAGE"), (133, "GETKEYNAMETEXT"),
            (134, "ANSITOOEMBUFF"), (135, "OEMTOANSIBUFF"),
        ],
    ),
    (
        "TOOLHELP",
        &[
            (50, "GLOBALHANDLETOSEL"), (51, "GLOBALFIRST"), (52, "GLOBALNEXT"), (53, "GLOBALINFO"),
            (54, "GLOBALENTRYHANDLE"), (55, "GLOBALENTRYMODULE"), (56, "LOCALINFO"), (57, "LOCALFIRST"),
            (58, "LOCALNEXT"), (59, "MODULEFIRST"), (60, "MODULENEXT"), (61, "MODULEFINDNAME"),
            (62, "MODULEFINDHANDLE"), (63, "TASKFIRST"), (64, "TASKNEXT"), (65, "TASKFINDHANDLE"),
            (71, "SYSTEMHEAPINFO"), (72, "MEMMANINFO"), (73, "NOTIFYREGISTER"), (74, "NOTIFYUNREGISTER"),
            (75, "INTERRUPTREGISTER"), (76, "INTERRUPTUNREGISTER"), (77, "TERMINATEAPP"), (78, "MEMORYREAD"),
            (79, "MEMORYWRITE"), (80, "TIMERCOUNT"),
        ],
    ),
    (
        "VER",
        &[
            (2, "GETFILERESOURCESIZE"), (3, "GETFILERESOURCE"), (6, "GETFILEVERSIONINFOSIZE"),
            (7, "GETFILEVERSIONINFO"), (8, "VERFINDFILE"), (9, "VERINSTALLFILE"), (10, "VERLANGUAGENAME"),
            (11, "VERQUERYVALUE"),
        ],
    ),
    (
        "LZEXPAND",
        &[
            (1, "LZCOPY"), (2, "LZOPENFILE"), (3, "LZINIT"), (4, "LZSEEK"), (5, "LZREAD"), (6, "LZCLOSE"),
            (7, "LZSTART"), (8, "COPYLZFILE"), (9, "LZDONE"), (10, "GETEXPANDEDNAME"),
        ],
    ),
    (
        "COMMDLG",
        &[
            (1, "GETOPENFILENAME"), (2, "GETSAVEFILENAME"), (5, "CHOOSECOLOR"), (11, "FINDTEXT"), (12, "REPLACETEXT"),
            (15, "CHOOSEFONT"), (20, "PRINTDLG"), (26, "COMMDLGEXTENDEDERROR"), (27, "GETFILETITLE"),
        ],
    ),
];

fn ordinal_of(module: &str, name: &str) -> Option<u16> {
    let named = NAMED.iter().find(|(m, _)| *m == module).map(|(_, table)| *table);
    let table = named.unwrap_or_else(|| ordinals::table(module));
    table.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)).map(|(o, _)| *o)
}

fn handle_of(name: &str) -> Option<u16> {
    let all = LOADED.lock().unwrap();
    let named = all.iter().find(|m| m.name == name);
    named.or_else(|| all.iter().find(|m| m.ne.is_dll && m.ne.module == name)).map(|m| m.handle)
}

/// Address of a function exported by a loaded module.
fn export(handle: u16, import: &Import) -> Option<(u16, u16)> {
    let all = LOADED.lock().unwrap();
    let ne = &all.iter().find(|m| m.handle == handle)?.ne;
    ne::address(import, &ne.entries, &ne.names, |i| ne.segs.get(i).map(|s| s.sel))
}

/// Loads the program and its DLLs; returns the program's handle and those of the DLLs to be started.
pub fn load_program(thunks: &mut Thunks, name: &str, data: &[u8]) -> Result<(u16, Vec<u16>), String> {
    let mut l = Loader { thunks, loading: Vec::new(), loaded: Vec::new() };
    let handle = l.load(name.trim_end_matches(".EXE"), &files::beside_program(name), data)?;
    Ok((handle, l.loaded))
}

/// Lets a compressed module load itself. Returns the handle that it has from now on.
pub fn load_itself(handle: u16) -> Result<u16, String> {
    let needed = |m: &Module| (m.path.clone(), m.data.clone(), m.ne.segs[0].sel, m.ne.entries.clone());
    let Some((path, data, first, functions)) = with(handle, |m| m.ne.loads_itself.then(|| needed(m))).flatten() else {
        return Ok(handle);
    };
    let segments = selfload::boot(&path, &data, first, &functions)?;
    loaded_itself(handle, &segments).ok_or("module without segments".into())
}

fn loaded_itself(handle: u16, segments: &[(u16, u32)]) -> Option<u16> {
    let mut all = LOADED.lock().unwrap();
    let m = all.iter_mut().find(|m| m.handle == handle)?;
    m.ne.segs = segments
        .iter()
        .map(|&(sel, size)| Segment { sel, base: crate::cpu::ldt::lookup(sel).map_or(0, |s| s.base), size })
        .collect();
    m.handle = m.ne.segs.get(m.ne.dgroup.unwrap_or(0))?.sel;
    m.ne.loads_itself = false;
    if m.ne.is_dll {
        ne::use_own_data(&m.ne.shared, &m.ne.segs, m.ne.dgroup);
    }
    Some(m.handle)
}

/// Calls the entry points of DLLs that were just loaded.
pub fn start(dlls: &[u16]) {
    for &h in dlls {
        let Some((cs, ip, heap)) = with(h, |m| {
            let (seg, ip) = m.ne.entry;
            m.ne.segs.get((seg as usize).wrapping_sub(1)).map(|s| (s.sel, ip, m.ne.heap))
        })
        .flatten() else {
            continue;
        };
        let r = crate::rt();
        // Startup registers of a DLL: DI = hInstance, CX = local heap, ES:SI = command line.
        let regs =
            Regs { ax: h, cx: heap, di: h, si: 0x80, es: kernel::with_process(|p| p.psp_sel), ..Default::default() };
        trans::call16_regs(&r.thunks, &r.stack, cs, ip, h, &[], regs);
    }
}

/// Module name and segment number (from 1, as in the file) of a selector.
pub fn segment_of(sel: u16) -> Option<(String, usize)> {
    let all = LOADED.lock().unwrap();
    all.iter().find_map(|m| m.ne.segs.iter().position(|s| s.sel == sel).map(|i| (m.name.clone(), i + 1)))
}

pub fn with<R>(handle: u16, f: impl FnOnce(&Module) -> R) -> Option<R> {
    LOADED.lock().unwrap().iter().find(|m| m.handle == handle).map(f)
}

/// The handle of a module is the selector of its data segment.
pub fn is_data_segment(sel: u16) -> bool {
    with(sel, |_| ()).is_some()
}

/// The resources of module `handle`, or of the program when it is not one of the modules.
pub fn with_resources<R>(handle: u16, f: impl FnOnce(&[ResType], &[u8]) -> Option<R>) -> Option<R> {
    let all = LOADED.lock().unwrap();
    // the program is the last one loaded at startup and the only one that is not a DLL
    let m = all.iter().find(|m| m.handle == handle).or_else(|| all.iter().find(|m| !m.ne.is_dll))?;
    f(&m.ne.resources, &m.data)
}

/// Handle of a system library: the selector of its data segment, made the first time it is asked for. Programs walk
/// the local heap of USER and GDI to know how much room is left, so it holds one, with a single free block.
fn system_handle(i: usize) -> u16 {
    static HANDLES: Mutex<[u16; SYSTEM.len()]> = Mutex::new([0; SYSTEM.len()]);
    const SIZE: u32 = 0xF000;
    const FIRST: usize = 0x20; // each block: address of the previous one and kind (0 = free, 1 = in use), next one
    const LAST: usize = 0xEFF0;
    let mut handles = HANDLES.lock().unwrap();
    if handles[i] == 0 {
        let Some(sel) = kernel::global_alloc(SIZE) else { return 0 };
        let base = crate::cpu::ldt::lookup(sel).map_or(0, |s| s.base);
        for (at, value) in [(6, FIRST + 4), (FIRST + 2, LAST), (LAST, FIRST | 1), (LAST + 2, LAST)] {
            // SAFETY: inside the block just allocated.
            unsafe { ((base as usize + at) as *mut u16).write_unaligned(value as u16) };
        }
        handles[i] = sel;
    }
    handles[i]
}

/// Position in `SYSTEM` of the library with this handle.
fn system_of(handle: u16) -> Option<usize> {
    (0..SYSTEM.len()).find(|&i| handle != 0 && system_handle(i) == handle)
}

fn stem(path: &str) -> String {
    let file = path.rsplit(['\\', '/', ':']).next().unwrap_or("").to_uppercase();
    file.split('.').next().unwrap_or("").to_string()
}

/// Whether a path names the file of a system library: programs look for it before using the library. Not in the folder of
/// an installer, which has the library compressed: it looks there for the plain file first, and would copy an empty one.
pub fn is_system_file(path: &str) -> bool {
    let compressed = || path.get(..path.len() - 1).is_some_and(|start| files::find(&format!("{start}_")).is_some());
    path.to_uppercase().ends_with(".DLL") && SYSTEM.contains(&stem(path).as_str()) && !compressed()
}

/// LoadLibrary: a handle, or an error below 32.
pub fn load_library(path: &str) -> u16 {
    let name = stem(path);
    if let Some(i) = SYSTEM.iter().position(|s| *s == name) {
        return system_handle(i);
    }
    let mut l = Loader { thunks: &mut crate::rt().thunks, loading: Vec::new(), loaded: Vec::new() };
    let file = path.rsplit(['\\', '/', ':']).next().unwrap_or("");
    let path = if file.contains('.') { path.to_string() } else { format!("{path}.DLL") };
    // programs also ask for a file in a folder where it is not
    let path = if files::find(&path).is_some() { path } else { path.rsplit(['\\', '/', ':']).next().unwrap().into() };
    let mut h = l.library(&name, &path);
    let mut loaded = l.loaded;
    loaded.retain_mut(|x| match load_itself(*x) {
        Ok(now) => {
            if h == Some(*x) {
                h = Some(now);
            }
            *x = now;
            true
        }
        Err(e) => {
            crate::cpu::journal::warn(&format!("{name}: {e}"));
            LOADED.lock().unwrap().retain(|m| m.handle != *x);
            h = h.filter(|h| h != x);
            false
        }
    });
    start(&loaded);
    h.unwrap_or(2) // ERROR_FILE_NOT_FOUND
}

/// The version of Windows a loaded module was made for (0x30A = 3.10).
pub fn version_of(handle: u16) -> Option<u16> {
    let all = LOADED.lock().unwrap();
    let data = &all.iter().find(|m| m.handle == handle)?.data;
    let header = u32::from_le_bytes(data.get(0x3C..0x40)?.try_into().ok()?) as usize;
    Some(u16::from_le_bytes(data.get(header + 0x3E..header + 0x40)?.try_into().ok()?))
}

/// GetModuleHandle: 0 when the module is not loaded.
pub fn module_handle(path: &str) -> u16 {
    let name = stem(path);
    SYSTEM.iter().position(|s| *s == name).map(system_handle).or_else(|| handle_of(&name)).unwrap_or(0)
}

/// GetProcAddress: a far pointer, or 0 when the function does not exist.
pub fn proc_address(handle: u16, import: Import) -> u32 {
    let Some(module) = system_of(handle).map(|i| SYSTEM[i]) else {
        return export(handle, &import).map_or(0, |(sel, off)| api::far(sel, off));
    };
    let ordinal = match import {
        Import::Ordinal(o) => Some(o),
        Import::Name(n) => ordinal_of(module, n),
    };
    let linking = selfload::busy();
    if let Some(value) = ordinal.and_then(|o| api::absolute(module, o)) {
        return api::far(0xFFFF, value); // a number, not an address
    }
    match ordinal {
        // programs look for functions that may not exist, and do without them; one that is loading itself links to
        // all those it has, as any other
        Some(o) if linking || api::exists(module, o) => {
            let (sel, off) = api::resolve_import(&mut crate::rt().thunks, module, o, None);
            api::far(sel, off)
        }
        _ => {
            let name = match import {
                Import::Ordinal(o) => o.to_string(),
                Import::Name(n) => n.to_string(),
            };
            crate::cpu::journal::warn(&format!("GetProcAddress: {module}.{name} does not exist"));
            0
        }
    }
}
