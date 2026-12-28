//! The file with the settings of the user, `~/.config/wintux/games.conf`.

#![deny(unsafe_code)]

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use wintux_core::settings::{self, NEW_GAMES, Settings};

/// Where the settings of a program are: by its path as it was written, or without the links in it.
#[derive(Clone, Debug)]
pub struct Section {
    pub written: PathBuf,
    /// When it is known.
    pub real: Option<PathBuf>,
}

impl Section {
    /// Looks for the program in the disk.
    pub fn of(program: &Path) -> Self {
        Self { written: program.to_owned(), real: fs::canonicalize(program).ok() }
    }

    /// Without looking for it: the disk may take long to answer.
    pub fn written(program: PathBuf) -> Self {
        Self { written: program, real: None }
    }

    /// The one of what new games have.
    pub fn new_games() -> Self {
        Self::written(NEW_GAMES.into())
    }

    pub fn is(&self, program: &Path) -> bool {
        self.written == program || self.real.as_deref() == Some(program)
    }

    fn matches(&self) -> impl Fn(&str) -> bool {
        |section| self.is(Path::new(section))
    }
}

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
    pub fn settings(&self, program: &Section) -> Settings {
        let read = |section: &Section| {
            let (settings, warnings) = settings::read(&self.text, section.matches());
            for warning in warnings {
                eprintln!("wintux: {}: {warning}", self.path.display());
            }
            settings
        };
        read(program).or(&read(&Section::new_games()))
    }

    /// How the user calls a program, when it was renamed.
    pub fn name(&self, program: &Section) -> Option<String> {
        settings::read(&self.text, program.matches()).0.name
    }

    /// Takes one setting away. It is only written by `save`.
    pub fn unset(&mut self, program: &Section, key: &str) {
        self.text = settings::unset(&self.text, program.matches(), key);
    }

    /// The programs with a section.
    pub fn games(&self) -> Vec<PathBuf> {
        settings::games(&self.text).into_iter().map(PathBuf::from).collect()
    }

    /// Takes away what is set for a program, and its section too when it is not kept. It is only written by `save`.
    pub fn clear(&mut self, program: &Section, keeps_section: bool) {
        self.text = settings::clear(&self.text, program.matches(), keeps_section);
    }

    /// Changes a setting of a program. It is only written by `save`.
    pub fn set(&mut self, program: &Section, key: &str, value: &OsStr) -> Result<(), String> {
        let new = match (program.real.as_ref().unwrap_or(&program.written).to_str(), value.to_str()) {
            (Some(name), Some(value)) => settings::set(&self.text, name, program.matches(), key, value),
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
