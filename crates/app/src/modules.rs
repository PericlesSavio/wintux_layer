//! The program and the DLLs in memory: the ones that came with the game and our own versions of the ones of Windows.
//!
//! Loading has two parts. Placing the files in memory and connecting them needs the list locked. Starting them calls
//! `DllMain`, in the game, and happens after that, with nothing locked.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;

use wintux_core::path::WindowsPath;
use wintux_core::pe::{self, Exports, Function};
use wintux_core::resources::{self, Name};
use wintux_core::text::same_name;

use crate::api::{self, Error};
use crate::call::call_game;
use crate::calls;
use crate::folder::Place;
use crate::guest::Address;
use crate::linux::Access;
use crate::memory;
use crate::report;
use crate::state;
use crate::stubs::Stubs;

const PAGE: u32 = 0x1000;

/// Why `DllMain` is called.
#[derive(Clone, Copy)]
pub enum Reason {
    ProcessEnds = 0,
    ProcessStarts = 1,
    ThreadStarts = 2,
    ThreadEnds = 3,
}

struct Module {
    /// As the program wrote it.
    path: WindowsPath,
    base: u32,
    /// What to give back when it leaves: it starts at or before the base.
    region: u32,
    /// Zero when there is none.
    entry: u32,
    contents: Contents,
    /// How many times it was asked for, by the program and by other DLLs.
    users: u32,
    /// The bases of the DLLs that it uses.
    uses: Vec<u32>,
    wants_threads: bool,
    is_started: bool,
    built_for: u32,
    size: u32,
    /// Where its resources are, relative to the base. Zero when there are none.
    resources: u32,
    /// Where the variables of each thread are described, relative to the base. Zero when there are none.
    thread_data: u32,
}

enum Contents {
    /// From the folder of the game.
    File(Exports),
    /// Ours.
    Windows { dll: String },
}

#[derive(Default)]
pub struct Modules {
    /// The program is the first one.
    list: Vec<Module>,
    stubs: Stubs,
    /// The tables of functions of the interfaces, by their names.
    tables: BTreeMap<&'static str, u32>,
}

/// Why a file could not be loaded, for the program and for the user.
#[derive(Debug)]
pub struct LoadError {
    pub code: Error,
    pub text: String,
}

impl LoadError {
    fn new(code: Error, text: impl ToString) -> Self {
        Self { code, text: text.to_string() }
    }
}

impl From<pe::Error> for LoadError {
    fn from(error: pe::Error) -> Self {
        Self::new(Error::BAD_EXE_FORMAT, error)
    }
}

/// Where the program starts.
pub struct Loaded {
    pub entry: u32,
    pub stack_size: u32,
}

/// Puts the program and every DLL that it needs in memory, before it starts.
pub fn load_program(file: &Path) -> Result<Loaded, String> {
    let data = std::fs::read(file).map_err(|error| error.to_string())?;
    let program = pe::Program::read_game(&data).map_err(|error| error.to_string())?;
    let mut modules = state::get().modules();
    modules.load(&program, state::get().program.path.clone()).map_err(|error| error.text)?;
    Ok(Loaded { entry: modules.list[0].entry, stack_size: program.stack_size })
}

/// Calls `DllMain` of the DLLs that came with the program. Must run in the first thread, before the program.
pub fn start_all() {
    let waiting = state::get().modules().waiting();
    for base in waiting {
        if !start(base, true) {
            let name = state::get().modules().path(base).map(|path| path.to_string()).unwrap_or_default();
            report::fail(&format!("{name} refused to start"));
            report::end(1);
        }
    }
}

/// `DllMain` also receives whether the DLL came with the program; `storm.dll` depends on it.
fn start(base: u32, came_with_program: bool) -> bool {
    let entry = {
        let mut modules = state::get().modules();
        let Some(module) = modules.find_mut(base) else { return false };
        // A DLL that asks for another one while it starts makes the ones that wait start before their turn.
        if module.is_started {
            return true;
        }
        module.is_started = true;
        module.entry
    };
    entry == 0 || call_game(entry, [base, Reason::ProcessStarts as u32, came_with_program.into()]) != 0
}

/// Gives the thread that starts its own copy of the variables that the program and its DLLs have for each one. The list
/// of the copies, by the number that each file was given, goes in the structure of the thread. A DLL that is loaded
/// later does not have them, as in the Windows of the time.
pub fn give_thread_data() -> Option<u32> {
    let descriptions: Vec<Address> = {
        let modules = state::get().modules();
        let with_data = modules.list.iter().filter(|module| module.thread_data != 0);
        with_data.map(|module| Address(module.base.wrapping_add(module.thread_data))).collect()
    };
    if descriptions.is_empty() {
        return None;
    }
    let mut copies = Vec::new();
    for (number, description) in (0..).zip(descriptions) {
        // Where the first values are, where their number goes, functions to call, and how many zeros come after.
        let [start, end, number_at, functions, zeros, _] = description.read_numbers().ok()?;
        let mut data = vec![0; end.saturating_sub(start) as usize];
        Address(start).read(&mut data).ok()?;
        data.resize(data.len() + zeros as usize, 0);
        let copy = state::get().heaps().take(u32::try_from(data.len()).ok()?.max(4)).ok()?;
        Address(copy).write(&data).ok()?;
        Address(number_at).write_u32(number).ok()?;
        if Address(functions).read_u32().is_ok_and(|first| first != 0) {
            state::get().report.add_not_found("the functions that start the variables of a thread".to_owned());
        }
        copies.push(copy);
    }
    let list = state::get().heaps().take(u32::try_from(copies.len() * 4).ok()?).ok()?;
    Address(list).write_numbers(&copies).ok()?;
    Some(list)
}

/// Tells every DLL that a thread starts or ends, or that the process ends.
pub fn notify(reason: Reason) {
    let is_thread = matches!(reason, Reason::ThreadStarts | Reason::ThreadEnds);
    let is_end = matches!(reason, Reason::ThreadEnds | Reason::ProcessEnds);
    let mut entries: Vec<(u32, u32)> = {
        let modules = state::get().modules();
        let interested = modules
            .list
            .iter()
            .skip(1)
            .filter(|module| module.entry != 0 && module.is_started && (module.wants_threads || !is_thread));
        interested.map(|module| (module.entry, module.base)).collect()
    };
    if is_end {
        entries.reverse();
    }
    for (entry, base) in entries {
        call_game(entry, [base, reason as u32, u32::from(!is_thread)]);
    }
}

/// `LoadLibrary`: the DLL is ready to use when this returns.
pub fn load_library(written: &str) -> Result<u32, LoadError> {
    let (base, waiting) = {
        let mut modules = state::get().modules();
        let base = modules.load_dll(written)?;
        (base, modules.waiting())
    };
    for new in waiting {
        if !start(new, false) {
            free_library(base);
            return Err(LoadError::new(Error::DLL_INIT_FAILED, "the DLL refused to start"));
        }
    }
    api::user32::learn_of(base);
    Ok(base)
}

/// `FreeLibrary`: takes the DLL out of memory when nobody uses it any more. `false` when there is no such DLL.
pub fn free_library(base: u32) -> bool {
    let Some(unused) = state::get().modules().leave(base) else { return false };
    for (entry, base) in unused {
        if entry != 0 {
            call_game(entry, [base, Reason::ProcessEnds as u32, 0]);
        }
        state::get().modules().remove(base);
    }
    true
}

/// The name used to compare DLLs: the last part of the path, with the extension that a program may leave out.
fn file_name(written: &str) -> String {
    let name = written.rsplit(['\\', '/', ':']).next().unwrap_or(written);
    if name.contains('.') { name.trim_end_matches('.').to_owned() } else { format!("{name}.dll") }
}

impl Module {
    fn name(&self) -> &str {
        self.path.parts.last().map_or("", String::as_str)
    }
}

impl Modules {
    fn find(&self, base: u32) -> Option<&Module> {
        self.list.iter().find(|module| module.base == base)
    }

    fn find_mut(&mut self, base: u32) -> Option<&mut Module> {
        self.list.iter_mut().find(|module| module.base == base)
    }

    /// The program itself.
    pub fn program(&self) -> u32 {
        self.list.first().map_or(0, |module| module.base)
    }

    pub fn path(&self, base: u32) -> Option<WindowsPath> {
        self.find(base).map(|module| module.path.clone())
    }

    /// The address of something that does not exist, which ends the program with its name if called.
    pub fn missing(&mut self, name: String) -> Result<u32, memory::Error> {
        self.stubs.missing(name)
    }

    /// Where the description of a resource is in memory. Zero is the program.
    pub fn resource(&self, base: u32, kind: &Name, name: &Name) -> Option<Address> {
        let module = self.find(if base == 0 { self.program() } else { base }).filter(|module| module.resources != 0)?;
        let read = |rva: u32| Address(module.base).after(rva).ok()?.read_u32().ok();
        Address(module.base).after(resources::describe(module.resources, kind, name, read)?).ok()
    }

    /// The numbers of the resources of a kind.
    pub fn resource_numbers(&self, base: u32, kind: u32) -> Vec<u32> {
        let Some(module) = self.find(base).filter(|module| module.resources != 0) else { return Vec::new() };
        let read = |rva: u32| Address(module.base).after(rva).ok()?.read_u32().ok();
        resources::numbers(module.resources, kind, read)
    }

    /// Finds a file in memory by its name.
    pub fn handle(&self, written: &str) -> Option<u32> {
        let name = file_name(written);
        self.list.iter().find(|module| same_name(module.name(), &name)).map(|module| module.base)
    }

    /// `DisableThreadLibraryCalls`. `false` when there is no such DLL.
    pub fn ignore_threads(&mut self, base: u32) -> bool {
        self.find_mut(base).map(|module| module.wants_threads = false).is_some()
    }

    /// The address of a function of a module. The outer `None` means that there is no such module.
    pub fn function(&mut self, base: u32, function: &Function) -> Option<Option<u32>> {
        let module = self.find(base)?;
        let export = match &module.contents {
            Contents::File(exports) => return Some(exports.find(function).map(|rva| base.wrapping_add(rva))),
            Contents::Windows { dll } => {
                let export = api::find(dll, function).map(|export| (dll.clone(), export));
                if export.is_none() && api::is_promised(dll, function) {
                    let name = format!("{dll}: {function}");
                    return Some(self.stubs.missing(name).ok());
                }
                export
            }
        };
        Some(export.and_then(|(dll, export)| self.address_of(&dll, export).ok()))
    }

    /// The table of functions that every object of an interface points to.
    pub fn table(&mut self, interface: &api::Interface) -> Result<u32, LoadError> {
        if let Some(&table) = self.tables.get(interface.name) {
            return Ok(table);
        }
        let exports = (interface.methods)();
        let mut addresses = Vec::new();
        for method in interface.order {
            addresses.push(match exports.iter().find(|export| export.name == *method) {
                Some(export) => self.address_of(interface.name, export)?,
                None => self.stubs.missing(format!("{}: {method}", interface.name))?,
            });
        }
        let table = {
            let size = u32::try_from(addresses.len() * 4).unwrap_or(u32::MAX);
            let mut memory = state::get().memory();
            let base = memory.reserve(0, size)?.base;
            memory.commit(base, size, Access::Write)?;
            base
        };
        let outside = |_| LoadError::new(Error::INVALID_ADDRESS, "its memory is not available");
        Address(table).write_numbers(&addresses).map_err(outside)?;
        self.tables.insert(interface.name, table);
        Ok(table)
    }

    /// Where the program must go to call a function of ours.
    fn address_of(&mut self, dll: &str, export: &api::Export) -> Result<u32, LoadError> {
        if export.is_data {
            return Ok(export.address);
        }
        let name = format!("{dll}: {}", export.name);
        if calls::is_noisy(dll, export.name) && !state::get().report.is_wanted {
            return Ok(self.stubs.direct(name, export.address)?);
        }
        Ok(self.stubs.recorded(name, export.address, export.argument_count())?)
    }

    /// The modules that did not start yet, in the order in which they must: each one after the ones that it uses.
    fn waiting(&self) -> Vec<u32> {
        fn visit(modules: &Modules, base: u32, seen: &mut Vec<u32>, order: &mut Vec<u32>) {
            let Some(module) = modules.find(base).filter(|_| !seen.contains(&base)) else { return };
            seen.push(base);
            module.uses.iter().for_each(|&used| visit(modules, used, seen, order));
            if !module.is_started {
                order.push(base);
            }
        }
        let (mut seen, mut order) = (Vec::new(), Vec::new());
        self.list.iter().for_each(|module| visit(self, module.base, &mut seen, &mut order));
        // The program is not a DLL: it starts by another way.
        order.retain(|&base| base != self.program());
        order
    }

    /// Finds a DLL in memory, among ours or in the folder of the game, and counts one more user.
    fn load_dll(&mut self, written: &str) -> Result<u32, LoadError> {
        let not_found = || LoadError::new(Error::MOD_NOT_FOUND, "not found");
        if let Some(base) = self.handle(written) {
            if let Some(module) = self.find_mut(base) {
                module.users += 1;
            }
            return Ok(base);
        }
        let name = file_name(written);
        let dll = name.to_lowercase();
        let has_ours = api::has(&dll);
        if has_ours && !api::prefers_file(&dll) {
            return self.add_windows(dll);
        }
        let folder = written.strip_suffix(written.rsplit(['\\', '/', ':']).next().unwrap_or(written)).unwrap_or("");
        let current = state::get().current_folder().clone();
        // Windows looks next to the program, in the current folder and then in its own, where installers put DLLs.
        let system = ["WINDOWS", "SYSTEM"].map(str::to_owned).to_vec();
        let system = WindowsPath { parts: system, ..WindowsPath::default() };
        let places = if folder.is_empty() { vec![WindowsPath::default(), current, system] } else { vec![current] };
        for place in places {
            let path = WindowsPath::parse(&format!("{folder}{name}"), &place).map_err(|_| not_found())?;
            let located =
                state::get().folder.locate(&path).map_err(|error| LoadError::new(error.into(), "not readable"))?;
            let Place::Exists(file) = located else { continue };
            let data = file.read().map_err(|error| LoadError::new(Error::ACCESS_DENIED, error))?;
            return self.load(&pe::Program::read(&data)?, path);
        }
        if has_ours { self.add_windows(dll) } else { Err(not_found()) }
    }

    /// Adds one of our DLLs, which only needs an address to be known by.
    fn add_windows(&mut self, dll: String) -> Result<u32, LoadError> {
        let base = {
            let mut memory = state::get().memory();
            let base = memory.reserve(0, PAGE)?.base;
            memory.commit(base, PAGE, Access::Read)?;
            base
        };
        let system = ["WINDOWS", "SYSTEM", &dll].map(str::to_owned).to_vec();
        self.list.push(Module {
            path: WindowsPath { parts: system, ..WindowsPath::default() },
            base,
            region: base,
            entry: 0,
            contents: Contents::Windows { dll },
            // Never leaves.
            users: u32::MAX / 2,
            uses: Vec::new(),
            wants_threads: false,
            is_started: true,
            built_for: base,
            size: PAGE,
            resources: 0,
            thread_data: 0,
        });
        Ok(base)
    }

    /// Puts a file in memory and connects it to the DLLs that it uses. When it fails, nothing new stays.
    fn load(&mut self, program: &pe::Program, path: WindowsPath) -> Result<u32, LoadError> {
        let (base, region) = reserve(program)?;
        let entry = if program.entry == 0 { 0 } else { base + program.entry };
        // In the list before its DLLs, because they may use it too.
        self.list.push(Module {
            path,
            base,
            region,
            entry,
            contents: Contents::File(Exports::default()),
            users: 1,
            uses: Vec::new(),
            wants_threads: true,
            is_started: false,
            built_for: program.base,
            size: program.size,
            resources: program.resources,
            thread_data: program.thread_data,
        });
        let result = self.fill(program, base);
        if result.is_err() {
            self.discard(base);
        }
        result.map(|()| base)
    }

    /// Undoes a `load` that failed in the middle.
    fn discard(&mut self, base: u32) {
        let uses = self.find(base).map(|module| module.uses.clone()).unwrap_or_default();
        self.remove(base);
        for used in uses {
            // Nothing new was started yet, so there is no one to tell.
            for (_, unused) in self.leave(used).unwrap_or_default() {
                self.remove(unused);
            }
        }
    }

    fn fill(&mut self, program: &pe::Program, base: u32) -> Result<(), LoadError> {
        let mut image = program.image()?;
        if base != program.base {
            program.relocate(&mut image, base.wrapping_sub(program.base))?;
        }
        if let Some(module) = self.find_mut(base) {
            module.contents = Contents::File(program.exports()?);
        }
        for import in program.imports()? {
            self.connect(&import, base, &mut image)?;
        }
        let outside = |_| LoadError::new(Error::INVALID_ADDRESS, "its memory is not available");
        let mut memory = state::get().memory();
        memory.commit(base, program.size, Access::Write)?;
        Address(base).write(&image).map_err(outside)?;
        memory.commit(base, program.size, Access::Read)?;
        for pages in program.writable_pages() {
            memory.commit(base + pages.rva, pages.size, Access::Write)?;
        }
        Ok(())
    }

    /// Writes the address of each imported function where the program expects it.
    fn connect(&mut self, import: &pe::Import, user: u32, image: &mut [u8]) -> Result<(), LoadError> {
        let dll = match self.load_dll(&import.dll) {
            Ok(base) => {
                if let Some(module) = self.find_mut(user) {
                    module.uses.push(base);
                }
                Some(base)
            }
            // Most programs never call some of what they ask for: the ones that do are told by name.
            Err(LoadError { code: Error::MOD_NOT_FOUND, .. }) => None,
            Err(error) => return Err(LoadError { text: format!("{}: {}", import.dll, error.text), ..error }),
        };
        let mut slot = import.address_table as usize;
        for function in &import.functions {
            let address = match dll.and_then(|dll| self.function(dll, function)).flatten() {
                Some(address) => address,
                None => self.stubs.missing(format!("{}: {function}", file_name(&import.dll).to_lowercase()))?,
            };
            image
                .get_mut(slot..)
                .and_then(|rest| rest.first_chunk_mut::<4>())
                .ok_or(LoadError::new(Error::BAD_EXE_FORMAT, "damaged file: a table of functions is outside it"))?
                .copy_from_slice(&address.to_le_bytes());
            slot = slot.saturating_add(4);
        }
        Ok(())
    }

    /// Counts one user less. Returns the entry and the base of the DLLs that nobody uses any more, in the order in
    /// which they must be told and removed. `None` when there is no such DLL.
    fn leave(&mut self, base: u32) -> Option<Vec<(u32, u32)>> {
        let program = self.program();
        let module = self.find_mut(base).filter(|module| module.base != program && module.users > 0)?;
        module.users -= 1;
        let mut unused = Vec::new();
        if module.users == 0 {
            unused.push((if module.is_started { module.entry } else { 0 }, base));
            for used in module.uses.clone() {
                unused.extend(self.leave(used).unwrap_or_default());
            }
        }
        Some(unused)
    }

    fn remove(&mut self, base: u32) {
        if let Some(position) = self.list.iter().position(|module| module.base == base) {
            let module = self.list.remove(position);
            // The region is ours, so giving it back cannot fail.
            let _ = state::get().memory().release(module.region);
        }
    }

    /// Where each file is, for the report.
    pub fn places(&self) -> Places {
        let files = self.list.iter().filter(|module| matches!(module.contents, Contents::File(_)));
        let name = |module: &Module| module.path.parts.last().cloned().unwrap_or_default();
        Places(files.map(|module| (module.base..module.base.saturating_add(module.size), name(module))).collect())
    }

    /// One line for each file, for the report.
    pub fn describe(&self) -> Vec<String> {
        let files = self.list.iter().filter(|module| matches!(module.contents, Contents::File(_)));
        let line = |module: &Module| {
            let moved = match module.built_for {
                same if same == module.base => String::new(),
                other => format!(" (moved from {other:#010x})"),
            };
            format!("{:#010x} {}{moved}", module.base, module.path)
        };
        files.map(line).collect()
    }
}

/// Where the files of the program are in memory.
#[derive(Default)]
pub struct Places(Vec<(Range<u32>, String)>);

impl Places {
    /// An address with the file that it is in, as ` (GAME.EXE+0x1234)`, or nothing.
    pub fn tell(&self, address: u32) -> String {
        let place = self.0.iter().find(|(range, _)| range.contains(&address));
        place.map(|(range, name)| format!(" ({name}+{:#x})", address - range.start)).unwrap_or_default()
    }
}

/// Takes the address that the program was built for or, if it is in use and the program can move, another one.
/// Returns the base and the start of the region.
fn reserve(program: &pe::Program) -> Result<(u32, u32), LoadError> {
    let base = program.base;
    if !base.is_multiple_of(PAGE) || base.checked_add(program.size).is_none() || program.size == 0 {
        return Err(LoadError::new(Error::BAD_EXE_FORMAT, format!("damaged file: impossible address {base:#x}")));
    }
    if program.entry >= program.size {
        return Err(LoadError::new(Error::BAD_EXE_FORMAT, "damaged file: it starts outside its own memory"));
    }
    let mut memory = state::get().memory();
    // Zero would mean any address.
    if base != 0
        && let Ok(region) = memory.reserve(base, program.size)
    {
        return Ok((base, region.base));
    }
    if !program.can_move() {
        let text = format!("the address {base:#x}, which the program needs, is not available");
        return Err(LoadError::new(Error::INVALID_ADDRESS, text));
    }
    let region = memory.reserve(0, program.size)?;
    Ok((region.base, region.base))
}

impl From<crate::memory::Error> for LoadError {
    fn from(error: crate::memory::Error) -> Self {
        Self::new(error.into(), "there is no memory for it")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dll_is_known_by_the_last_part_of_its_path() {
        for (written, expected) in [
            ("Storm", "Storm.dll"),
            ("C:\\GAME\\x.DLL", "x.DLL"),
            ("a/b.drv", "b.drv"),
            ("plain.", "plain"),
            ("C:y", "y.dll"),
        ] {
            assert_eq!(file_name(written), expected);
        }
    }
}
