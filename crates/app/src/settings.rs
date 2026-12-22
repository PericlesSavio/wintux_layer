//! The file with the settings of the user, `~/.config/wintux/games.conf`.

#![deny(unsafe_code)]

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use wintux_core::settings::{self, Settings};

pub struct File {
    pub path: PathBuf,
    text: String,
}

impl File {
    /// Opens the file, which is empty if it does not exist yet. `None` when the user has no folder for settings.
    pub fn open() -> Option<Result<Self, String>> {
        let variable = |name| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
        let folder = variable("XDG_CONFIG_HOME").or_else(|| Some(variable("HOME")?.join(".config")))?;
        let path = folder.join("wintux/games.conf");
        Some(match fs::read_to_string(&path) {
            Ok(text) => Ok(Self { path, text }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self { path, text: String::new() }),
            Err(error) => Err(format!("{}: {error}", path.display())),
        })
    }

    /// Reads what is set for a program, and says what is wrong in it.
    pub fn settings(&self, program: &Path) -> Settings {
        let (settings, warnings) = settings::read(&self.text, is_program(program));
        for warning in warnings {
            eprintln!("wintux: {}: {warning}", self.path.display());
        }
        settings
    }

    /// Changes a setting of a program. It is only written by `save`.
    pub fn set(&mut self, program: &Path, key: &str, value: &OsStr) -> Result<(), String> {
        let new = match (program.to_str(), value.to_str()) {
            (Some(name), Some(value)) => settings::set(&self.text, name, is_program(program), key, value),
            _ => None,
        };
        self.text = new.ok_or("a path with these characters cannot be saved")?;
        Ok(())
    }

    pub fn save(&self) -> Result<(), String> {
        self.write().map_err(|error| format!("{}: {error}", self.path.display()))
    }

    /// Writes another file and then puts it in the place of this one, which is never left half written.
    fn write(&self) -> io::Result<()> {
        // The file may be a link to where the user keeps all the settings.
        let path = fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone());
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let new = path.with_extension("conf.new");
        fs::write(&new, &self.text)?;
        fs::rename(new, path)
    }
}

/// A section has the path of the program, as it was written or without the links in it.
fn is_program(program: &Path) -> impl Fn(&str) -> bool {
    let direct = fs::canonicalize(program).ok();
    move |section| {
        let section = Path::new(section);
        section == program || direct.as_deref() == Some(section)
    }
}
