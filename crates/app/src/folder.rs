//! The folders that the game sees as drives: its own one is `C:`, and its disc is `D:`.

#![deny(unsafe_code)]

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use wintux_core::path::{Drive, WindowsPath};
use wintux_core::text::same_name;

use crate::file::{Image, Item};

pub struct GameFolder {
    root: PathBuf,
    /// What is in the CD-ROM drive, which exists only when there is something in it. It may change while the game
    /// waits for a disc.
    disc: Mutex<Option<Arc<Disc>>>,
}

pub enum Disc {
    Folder(PathBuf),
    Image(Arc<Image>),
}

impl Disc {
    pub fn open(path: &Path) -> Result<Self, String> {
        if path.is_dir() {
            return Ok(Self::Folder(path.to_owned()));
        }
        let image = Image::open(path).map_err(|error| format!("the disc '{}': {error}", path.display()))?;
        Ok(Self::Image(Arc::new(image)))
    }

    /// The name of the disc. A folder does not have one.
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Folder(_) => None,
            Self::Image(image) => Some(&image.contents.name),
        }
    }
}

/// Where a path of the game is.
#[derive(Debug)]
pub enum Place {
    Exists(Item),
    /// The folder exists and the file does not: this is where it would be created. A disc has no such place.
    Absent(Option<PathBuf>),
    NoFolder,
}

impl GameFolder {
    pub fn new(root: PathBuf, disc: Option<Disc>) -> Self {
        Self { root, disc: Mutex::new(disc.map(Arc::new)) }
    }

    /// Where a folder of the game is, or the main one.
    pub fn place_of(&self, folder: &WindowsPath) -> PathBuf {
        match self.locate(folder) {
            Ok(Place::Exists(Item::Linux(path))) => path,
            _ => self.root.clone(),
        }
    }

    /// The folder that the game sees as `C:`.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The path that the game would write for a file, which may not exist yet. `None` when it is not in its folder.
    pub fn windows_path(&self, file: &Path) -> Option<WindowsPath> {
        let folder = file.parent()?.canonicalize().ok()?;
        let inside = folder.strip_prefix(self.root.canonicalize().ok()?).ok()?;
        let names = inside.iter().chain(file.file_name());
        let parts = names.map(|name| name.to_str().map(str::to_owned)).collect::<Option<Vec<String>>>()?;
        Some(WindowsPath { drive: Drive::Game, parts })
    }

    pub fn disc(&self) -> Option<Arc<Disc>> {
        self.disc.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Puts another disc in the drive. Files already open keep reading the one before.
    pub fn change_disc(&self, disc: Disc) {
        *self.disc.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(disc));
    }

    /// Looks for a path without telling upper from lower case. An exact match wins over the others.
    pub fn locate(&self, path: &WindowsPath) -> io::Result<Place> {
        match (path.drive, self.disc().as_deref()) {
            (Drive::Game, _) => match locate_in(&self.root, &path.parts)? {
                Place::NoFolder => locate_installed(&self.root, &path.parts),
                place => Ok(place),
            },
            (Drive::Disc, Some(Disc::Folder(root))) => Ok(match locate_in(root, &path.parts)? {
                Place::Absent(_) => Place::Absent(None),
                place => place,
            }),
            (Drive::Disc, Some(Disc::Image(image))) => Ok(locate_in_image(image, &path.parts)),
            (Drive::Disc, None) => Ok(Place::NoFolder),
        }
    }
}

fn locate_in(root: &Path, parts: &[String]) -> io::Result<Place> {
    let mut place = root.to_owned();
    for (index, part) in parts.iter().enumerate() {
        let exact = place.join(part);
        if exact.symlink_metadata().is_ok() {
            place = exact;
            continue;
        }
        if !place.is_dir() {
            return Ok(Place::NoFolder);
        }
        match find_other_case(&place, part)? {
            Some(found) => place = found,
            None if index + 1 == parts.len() => return Ok(Place::Absent(Some(exact))),
            None => return Ok(Place::NoFolder),
        }
    }
    Ok(Place::Exists(Item::Linux(place)))
}

/// Looks for a path of where the game was installed, such as `C:\GOG Games\A Game\Data\Map.dat`, which its settings
/// may keep. Its folder is `C:` itself here: the rest of the path is looked for there, from its first folder that exists.
fn locate_installed(root: &Path, parts: &[String]) -> io::Result<Place> {
    let is_folder = |part: &String| -> io::Result<bool> {
        Ok(matches!(locate_in(root, std::slice::from_ref(part))?, Place::Exists(item) if item.is_folder()))
    };
    for (index, part) in parts.iter().enumerate() {
        if is_folder(part)? {
            // A path that already starts at a folder of the game was looked for as it is.
            return if index == 0 { Ok(Place::NoFolder) } else { locate_in(root, &parts[index..]) };
        }
    }
    Ok(Place::NoFolder)
}

fn locate_in_image(image: &Arc<Image>, parts: &[String]) -> Place {
    let find = |parts: &[String]| image.contents.find(parts).map(|number| Item::Disc(Arc::clone(image), number));
    if let Some(found) = find(parts) {
        return Place::Exists(found);
    }
    let folder = parts.split_last().and_then(|(_, folder)| find(folder));
    if folder.is_some_and(|folder| folder.is_folder()) { Place::Absent(None) } else { Place::NoFolder }
}

fn find_other_case(folder: &Path, wanted: &str) -> io::Result<Option<PathBuf>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_name().to_str().is_some_and(|name| same_name(name, wanted)) {
            found.push(entry.path());
        }
    }
    // Linux may have both `a.dat` and `A.DAT`, in any order: always answer the same one.
    Ok(found.into_iter().min())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_is_ignored_and_an_exact_match_wins() {
        let root = std::env::temp_dir().join(format!("wintux-folder-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Data")).unwrap();
        std::fs::create_dir_all(root.join("Disc")).unwrap();
        for file in ["Data/Map.dat", "Data/x", "Data/X", "Disc/INSTALL.EXE"] {
            std::fs::write(root.join(file), "").unwrap();
        }
        let folder = GameFolder::new(root.clone(), Some(Disc::open(&root.join("Disc")).unwrap()));
        let locate = |path: &str| {
            let path = WindowsPath::parse(path, &WindowsPath::default()).unwrap();
            match folder.locate(&path).unwrap() {
                Place::Exists(Item::Linux(place)) => (true, Some(place)),
                Place::Absent(place) => (false, place),
                Place::NoFolder => (false, Some("no folder".into())),
                Place::Exists(Item::Disc(..)) => panic!("there is no image"),
            }
        };
        let no_folder = || (false, Some("no folder".into()));
        assert_eq!(locate("DATA\\MAP.DAT"), (true, Some(root.join("Data/Map.dat"))));
        assert_eq!(locate("data\\x"), (true, Some(root.join("Data/x"))));
        assert_eq!(locate("data\\X"), (true, Some(root.join("Data/X"))));
        assert_eq!(locate("DATA\\New.sav"), (false, Some(root.join("Data/New.sav"))));
        assert_eq!(locate("NONE\\New.sav"), no_folder());
        assert_eq!(locate("DATA\\MAP.DAT\\x"), no_folder());
        assert_eq!(locate("C:\\Games\\This One\\Data\\Map.dat"), (true, Some(root.join("Data/Map.dat"))));
        assert_eq!(locate("C:\\Games\\This One\\Data\\New.sav"), (false, Some(root.join("Data/New.sav"))));
        assert_eq!(locate("C:\\Games\\Data"), (true, Some(root.join("Data"))));
        assert_eq!(locate("C:\\Data\\None\\Data\\x"), no_folder());
        assert_eq!(locate("\\"), (true, Some(root.clone())));
        assert_eq!(locate("D:\\Install.exe"), (true, Some(root.join("Disc/INSTALL.EXE"))));
        assert_eq!(locate("D:\\..\\Data"), (false, None));
        std::fs::remove_dir_all(root).unwrap();
    }
}
