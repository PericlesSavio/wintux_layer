//! Windows paths: the program's folder is `C:\`, and names are found whatever their letter case. A folder can also be
//! given as a whole `C:`, with its own `WINDOWS`; its folder `CD`, if there is one, is then the drive `D:` too.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

static ROOT: OnceLock<PathBuf> = OnceLock::new();
/// The current folder, from the root (empty = the root itself).
static CURRENT: Mutex<String> = Mutex::new(String::new());
/// While the current drive is `D:`, the current folder of `C:`; and then `CURRENT` is inside `CD`.
static LEFT_IN_C: Mutex<Option<String>> = Mutex::new(None);

/// Folder of the program, from the root.
static HOME: Mutex<String> = Mutex::new(String::new());
/// The folder given as a whole drive has its own `WINDOWS`.
static WHOLE: AtomicBool = AtomicBool::new(false);

/// Sets the folder seen as `C:\`.
pub fn set_root(dir: PathBuf) {
    let _ = ROOT.set(dir);
}

/// Sets a folder as the whole `C:`, and the folder of the program, which must be inside it. A program of the CD, such as
/// an installer, starts in `D:`.
pub fn set_drive(dir: PathBuf, home: &Path) -> bool {
    set_root(dir);
    WHOLE.store(true, Ordering::Relaxed);
    let root = ROOT.get().cloned().unwrap_or_default();
    let Ok(inside) = home.strip_prefix(&root) else { return false };
    let names: Vec<String> = inside.iter().map(|n| n.to_string_lossy().to_uppercase()).collect();
    *HOME.lock().unwrap() = names.join("\\");
    let known = set_current(&format!("C:\\{}", names.join("\\")));
    if known && in_disc(&names.join("\\")).is_some() {
        set_current_drive(true);
        *LEFT_IN_C.lock().unwrap() = Some(String::new());
    }
    known
}

/// What comes after `CD` in a folder of `C:`, when that is also the drive `D:`.
fn in_disc(folder: &str) -> Option<&str> {
    let (first, rest) = folder.split_once('\\').unwrap_or((folder, ""));
    (first == "CD" && has_cd()).then_some(rest)
}

fn in_folder(folder: &str, name: &str) -> String {
    if folder.is_empty() { format!("C:\\{name}") } else { format!("C:\\{folder}\\{name}") }
}

/// Windows path of a file next to the program.
pub fn beside_program(name: &str) -> String {
    let home = HOME.lock().unwrap();
    match in_disc(&home) {
        Some("") => format!("D:\\{name}"),
        Some(folder) => format!("D:\\{folder}\\{name}"),
        None => in_folder(&home, name),
    }
}

/// The folder of Windows and the one of its system files, without a bar at the end unless they are the root.
pub fn windows_folder() -> &'static str {
    if WHOLE.load(Ordering::Relaxed) && host_path("C:\\WINDOWS").is_dir() { "C:\\WINDOWS" } else { "C:\\" }
}

pub fn system_folder() -> &'static str {
    let has_system = windows_folder() != "C:\\" && host_path("C:\\WINDOWS\\SYSTEM").is_dir();
    if has_system { "C:\\WINDOWS\\SYSTEM" } else { windows_folder() }
}

/// Windows path of an .INI file: names without a folder are in the one of Windows.
pub fn ini_path(name: &str) -> String {
    if name.contains([':', '\\', '/']) { name.into() } else { in_folder(windows_folder()[3..].into(), name) }
}

/// Where Windows finds a file: its own path or, for a name alone, the usual folders.
pub fn find(name: &str) -> Option<String> {
    if name.contains([':', '\\', '/']) {
        return host_path(name).is_file().then(|| name.to_string());
    }
    let folders = [windows_folder()[3..].into(), system_folder()[3..].into(), HOME.lock().unwrap().clone()];
    let here = if in_cd() { full_path(name) } else { in_folder(&current(), name) };
    let elsewhere = folders.iter().map(|folder| in_folder(folder, name));
    std::iter::once(here).chain(elsewhere).find(|path| host_path(path).is_file())
}

/// Whether there is a drive `D:`.
pub fn has_cd() -> bool {
    WHOLE.load(Ordering::Relaxed) && host_path("C:\\CD").is_dir()
}

/// The label of the disc in `D:`, when its image (`.iso`) is in the folder too.
pub fn cd_label() -> Option<String> {
    let folder = std::fs::read_dir(host_path("D:\\")).ok()?;
    let is_image = |p: &PathBuf| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("iso"));
    let image = folder.flatten().map(|e| e.path()).find(is_image)?;
    let mut descriptor = [0; 72];
    std::os::unix::fs::FileExt::read_exact_at(&std::fs::File::open(image).ok()?, &mut descriptor, 16 * 2048).ok()?;
    label_in(&descriptor)
}

/// The label in the start of the first descriptor of a disc (ISO 9660).
fn label_in(descriptor: &[u8]) -> Option<String> {
    let label = descriptor.starts_with(b"\x01CD001").then(|| descriptor.get(40..72))??;
    let label = String::from_utf8_lossy(label).trim_end_matches([' ', '\0']).to_uppercase();
    Some(label).filter(|l| !l.is_empty())
}

/// Changes the current folder; false if there is no such folder.
pub fn set_current(win: &str) -> bool {
    let path = host_path(win);
    let root = ROOT.get().cloned().unwrap_or_default();
    let inside = path.strip_prefix(&root).ok().filter(|_| path.is_dir());
    let Some(inside) = inside else { return false };
    let names: Vec<String> = inside.iter().map(|n| n.to_string_lossy().into_owned()).collect();
    let names = names.join("\\");
    match LEFT_IN_C.lock().unwrap().as_mut() {
        Some(left) if win.starts_with(['C', 'c']) && win[1..].starts_with(':') => *left = names,
        _ => *CURRENT.lock().unwrap() = names,
    }
    true
}

/// The current folder as MS-DOS tells it: without the drive nor the first bar.
pub fn current() -> String {
    let folder = CURRENT.lock().unwrap().to_uppercase();
    match folder.strip_prefix("CD") {
        Some(inside) if in_cd() => inside.trim_start_matches('\\').into(),
        _ => folder,
    }
}

/// Whether the current drive is `D:`, instead of `C:`.
pub fn in_cd() -> bool {
    LEFT_IN_C.lock().unwrap().is_some()
}

/// Changes the current drive, when it exists. A program may have chosen the folder of the CD before the drive.
pub fn set_current_drive(cd: bool) {
    if cd == in_cd() || (cd && !has_cd()) {
        return;
    }
    let mut left = LEFT_IN_C.lock().unwrap();
    let mut folder = CURRENT.lock().unwrap();
    if let Some(old) = left.take() {
        *folder = old;
        return;
    }
    let inside = folder.split('\\').next().is_some_and(|first| first.eq_ignore_ascii_case("CD"));
    let new = if inside { folder.clone() } else { "CD".into() };
    *left = Some(std::mem::replace(&mut folder, new));
}

/// The whole path, with drive and folders, of a path that may count from the current folder.
pub fn full_path(win: &str) -> String {
    let win = win.replace('/', "\\").to_uppercase();
    let here = if in_cd() { "D:" } else { "C:" };
    let (drive, path) = if win.as_bytes().get(1) == Some(&b':') { win.split_at(2) } else { (here, win.as_str()) };
    let current = if drive == here && !path.starts_with('\\') { current() } else { String::new() };
    let mut parts: Vec<&str> = Vec::new();
    for part in current.split('\\').chain(path.split('\\')) {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            _ => parts.push(part),
        }
    }
    format!("{drive}\\{}", parts.join("\\"))
}

/// Linux path of a Windows path. `..` never leaves the program's folder.
pub fn host_path(win: &str) -> PathBuf {
    let mut root = ROOT.get().cloned().unwrap_or_default();
    let mut path = win.replace('\\', "/");
    if path.as_bytes().get(1) == Some(&b':') {
        // any letter after C: is the CD, as games remember the one of the computer where they were installed
        if path.as_bytes()[0].to_ascii_uppercase() > b'C' && has_cd() {
            root = host_path("C:\\CD");
            path.insert(2, '/'); // there is no current folder in this drive
        }
        path.drain(..2);
    } else if path.starts_with('/') && in_cd() {
        root = host_path("C:\\CD");
    }
    let mut cur = root.clone();
    if !path.starts_with('/') {
        cur.extend(CURRENT.lock().unwrap().split('\\').filter(|n| !n.is_empty()));
    }
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    if let Some(found) = locate(&cur, &parts) {
        return found;
    }
    for part in path.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." {
            if cur != root {
                cur.pop();
            }
            continue;
        }
        let exact = cur.join(part);
        cur = if exact.exists() {
            exact
        } else {
            let entry = std::fs::read_dir(&cur)
                .ok()
                .and_then(|dir| dir.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(part)));
            entry.map_or(exact, |e| e.path())
        };
    }
    cur
}

/// The file whose path only differs in case. There may be two folders with the same letters, which for Windows are one.
fn locate(folder: &Path, parts: &[&str]) -> Option<PathBuf> {
    let Some((part, rest)) = parts.split_first() else { return Some(folder.to_path_buf()) };
    if *part == ".." {
        return None;
    }
    let exact = folder.join(part);
    if exact.exists()
        && let Some(found) = locate(&exact, rest)
    {
        return Some(found);
    }
    let same = |e: &std::fs::DirEntry| e.file_name().to_string_lossy().eq_ignore_ascii_case(part);
    std::fs::read_dir(folder).ok()?.flatten().filter(same).find_map(|e| locate(&e.path(), rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_of_a_disc() {
        let disc = format!("\x01CD001\x01\0{:32}{:32}", "", "Game_1");
        assert_eq!(label_in(disc.as_bytes()).as_deref(), Some("GAME_1"));
        assert_eq!(label_in(&[0; 72]), None);
    }

    #[test]
    fn whole_paths() {
        assert_eq!(full_path(r"d:\GAME\.\a\..\x.dat"), r"D:\GAME\X.DAT");
        assert_eq!(full_path(r"\..\win.ini"), r"C:\WIN.INI");
    }

    #[test]
    fn paths_stay_in_the_program_folder_and_ignore_case() {
        let dir = std::env::temp_dir().join(format!("wintux-win16-files-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Data")).unwrap();
        std::fs::write(dir.join("Data/Map.dat"), b"x").unwrap();
        set_root(dir.clone());
        assert_eq!(host_path("C:\\DATA\\MAP.DAT"), dir.join("Data/Map.dat"));
        assert_eq!(host_path("data/map.dat"), dir.join("Data/Map.dat"));
        assert_eq!(host_path("..\\..\\new.sav"), dir.join("new.sav"));
        assert!(!set_current("nowhere") && set_current("C:\\DATA"));
        assert_eq!((current().as_str(), host_path("map.DAT")), ("DATA", dir.join("Data/Map.dat")));
        assert_eq!(host_path("\\new.sav"), dir.join("new.sav"));
        assert!(set_current("..") && current().is_empty());
        // two folders whose names only differ in case are the same one
        std::fs::create_dir_all(dir.join("Game")).unwrap();
        std::fs::create_dir_all(dir.join("GAME")).unwrap();
        std::fs::write(dir.join("Game/a.dll"), b"x").unwrap();
        assert_eq!(host_path("C:\\GAME\\A.DLL"), dir.join("Game/a.dll"));
        // the same folder as a whole drive
        assert_eq!((ini_path("a.ini").as_str(), windows_folder()), ("C:\\a.ini", "C:\\"));
        std::fs::create_dir_all(dir.join("Windows/System")).unwrap();
        std::fs::create_dir_all(dir.join("cd")).unwrap();
        std::fs::write(dir.join("Windows/System/Lib.dll"), b"x").unwrap();
        assert!(set_drive(dir.clone(), &dir.join("Data")));
        assert_eq!(beside_program("MAP.DAT"), "C:\\DATA\\MAP.DAT");
        assert_eq!(ini_path("a.ini"), "C:\\WINDOWS\\a.ini");
        assert_eq!(find("LIB.DLL").as_deref(), Some("C:\\WINDOWS\\SYSTEM\\LIB.DLL"));
        assert_eq!((find("map.dat").as_deref(), find("none")), (Some("C:\\DATA\\map.dat"), None));
        assert_eq!(host_path("D:\\..\\x"), dir.join("cd/x"));
        assert_eq!(host_path("z:x"), dir.join("cd/x"));
        // a program of the CD, as an installer: the folder of the other drive is another one
        assert!(set_drive(dir.clone(), &dir.join("cd")) && in_cd());
        assert_eq!((beside_program("SETUP.EXE").as_str(), full_path("a").as_str()), ("D:\\SETUP.EXE", "D:\\A"));
        assert!(set_current("C:\\DATA") && !set_current("C:\\NONE"));
        assert_eq!((current().as_str(), host_path("b")), ("", dir.join("cd/b")));
        set_current_drive(false);
        assert_eq!(current(), "DATA");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
