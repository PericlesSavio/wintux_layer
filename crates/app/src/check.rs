//! `--check`: lists what a program needs from Windows, without running it.

#![deny(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use wintux_core::pe::{self, Function};

use crate::api;

pub struct Report {
    program: String,
    /// DLLs found in the program's folder; the text explains why one could not be read.
    own_dlls: BTreeMap<String, Result<(), String>>,
    /// What the program and its own DLLs take from each DLL that is not in the folder.
    windows: BTreeMap<String, BTreeSet<Function>>,
}

/// Reads the program and, through it, every DLL of its folder that it uses.
pub fn check(program: &Path) -> Result<Report, String> {
    let explain = |error: &dyn fmt::Display| format!("{}: {error}", program.display());
    let imports = read_imports(program).map_err(|error| explain(&error))?;
    let folder = match program.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    let files = dlls_in(folder).map_err(|error| explain(&error))?;

    let name = program.file_name().unwrap_or(program.as_os_str()).to_string_lossy().into_owned();
    let mut report = Report { program: name, own_dlls: BTreeMap::new(), windows: BTreeMap::new() };
    let mut pending = imports;
    while let Some(import) = pending.pop() {
        let dll = dll_name(&import.dll);
        let Some(file) = files.get(&dll).filter(|_| !api::has(&dll) || api::prefers_file(&dll)) else {
            report.windows.entry(dll).or_default().extend(import.functions);
            continue;
        };
        if report.own_dlls.contains_key(&dll) {
            continue;
        }
        let read = read_imports(&folder.join(file)).map(|imports| pending.extend(imports));
        report.own_dlls.insert(dll, read);
    }
    Ok(report)
}

fn read_imports(path: &Path) -> Result<Vec<pe::Import>, String> {
    let data = std::fs::read(path).map_err(|error| error.to_string())?;
    pe::Program::read(&data).and_then(|program| program.imports()).map_err(|error| error.to_string())
}

/// The DLLs of a folder by lowercase name: Windows does not tell `Smackw32.DLL` from `smackw32.dll`.
fn dlls_in(folder: &Path) -> io::Result<BTreeMap<String, OsString>> {
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(folder)? {
        let file = entry?.file_name();
        let name = file.to_string_lossy().to_ascii_lowercase();
        if PathBuf::from(&name).extension().is_some_and(|extension| extension == "dll") {
            files.insert(name, file);
        }
    }
    Ok(files)
}

/// The name used to compare DLLs: lowercase, and with the extension that a program may leave out.
fn dll_name(written: &str) -> String {
    let mut name = written.to_ascii_lowercase();
    if !name.contains('.') {
        name.push_str(".dll");
    }
    name
}

impl Report {
    /// How many functions of Windows are not implemented.
    fn missing(&self) -> usize {
        let all =
            self.windows.iter().flat_map(|(dll, functions)| functions.iter().map(move |function| (dll, function)));
        all.filter(|(dll, function)| api::find(dll, function).is_none()).count()
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}", self.program)?;
        if !self.own_dlls.is_empty() {
            writeln!(f, "\nDLLs in the game folder:")?;
        }
        for (dll, read) in &self.own_dlls {
            match read {
                Ok(()) => writeln!(f, "  {dll}")?,
                Err(error) => writeln!(f, "  {dll} (not read: {error})")?,
            }
        }
        let total: usize = self.windows.values().map(BTreeSet::len).sum();
        writeln!(f, "\nNeeded from Windows: {total} functions, {} missing.", self.missing())?;
        for (dll, functions) in &self.windows {
            writeln!(f, "\n{dll} ({})", functions.len())?;
            for function in functions {
                let status = if api::find(dll, function).is_some() { "" } else { "  (missing)" };
                writeln!(f, "  {function}{status}")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dll_names_are_compared_without_case_and_with_extension() {
        assert_eq!(dll_name("KERNEL32"), "kernel32.dll");
        assert_eq!(dll_name("Smackw32.DLL"), "smackw32.dll");
        assert_eq!(dll_name("WINSPOOL.DRV"), "winspool.drv");
    }
}
