//! Windows paths: the program's folder is `C:\`, and names are found whatever their letter case. A folder can also be
//! given as a whole `C:`, with its own `WINDOWS`; its folder `CD`, if there is one, is then the drive `D:` too. Or any
//! other folder is that drive.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

static ROOT: OnceLock<PathBuf> = OnceLock::new();
/// The current folder, from the root (empty = the root itself).
static CURRENT: Mutex<String> = Mutex::new(String::new());
/// While the current drive is `D:`, the current folder of `C:`; and then `CURRENT` is inside `CD`.
static LEFT_IN_C: Mutex<Option<String>> = Mutex::new(None);
/// The current folder of `D:`, as in `CURRENT`, while the drive is `C:` and the disc is out of it.
static LEFT_IN_D: Mutex<Option<String>> = Mutex::new(None);

/// The disc, when it is out of `C:`.
struct Disc {
    folder: PathBuf,
    /// The name of its image, without the ending, when it was the image that was given.
    image: Option<OsString>,
}

static DISC: OnceLock<Disc> = OnceLock::new();
/// The first name of `CURRENT` in a disc that is out of `C:`: no folder can have it.
const OUT_OF_C: &str = "CD:";

/// Folder of the program, from the root.
static HOME: Mutex<String> = Mutex::new(String::new());
/// The folder given as a whole drive has its own `WINDOWS`.
static WHOLE: AtomicBool = AtomicBool::new(false);

/// Sets the folder seen as `C:\`.
pub fn set_root(dir: PathBuf) {
    let _ = ROOT.set(dir);
}

/// Sets the drive `D:`: a folder, or the one that has this image, with the files of the disc next to it.
pub fn set_disc(disc: &Path) {
    let folder = if disc.is_dir() { disc } else { disc.parent().unwrap_or(Path::new("/")) };
    let image = disc.file_stem().filter(|_| !disc.is_dir()).map(OsString::from);
    let _ = DISC.set(Disc { folder: folder.to_owned(), image });
}

/// The file of the disc with this ending, next to what a program sees: the image that was given, or the first one.
pub fn image_file(ending: &str) -> Option<PathBuf> {
    let name = DISC.get().and_then(|disc| disc.image.as_deref());
    let files = std::fs::read_dir(disc_folder()?).ok()?.flatten().map(|entry| entry.path());
    let is_image = |file: &PathBuf| {
        file.extension().is_some_and(|e| e.eq_ignore_ascii_case(ending))
            && name.is_none_or(|name| file.file_stem().is_some_and(|stem| stem.eq_ignore_ascii_case(name)))
    };
    files.filter(is_image).min()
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
    (first == "CD" && DISC.get().is_none() && has_cd()).then_some(rest)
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
    disc_folder().is_some()
}

fn disc_folder() -> Option<PathBuf> {
    let in_c = || WHOLE.load(Ordering::Relaxed).then(|| host_path("C:\\CD")).filter(|folder| folder.is_dir());
    DISC.get().map(|disc| disc.folder.clone()).or_else(in_c)
}

/// The first name of `CURRENT` when the current drive is `D:`.
fn disc_name() -> &'static str {
    if DISC.get().is_some() { OUT_OF_C } else { "CD" }
}

/// The Linux folder of a current folder, as in `CURRENT`.
fn place_of(current: &str) -> PathBuf {
    let mut names = current.split('\\').filter(|name| !name.is_empty()).peekable();
    let disc = DISC.get().filter(|_| names.next_if_eq(&OUT_OF_C).is_some());
    let mut place = disc.map(|disc| disc.folder.clone()).or_else(|| ROOT.get().cloned()).unwrap_or_default();
    place.extend(names);
    place
}

/// The bytes of a sector of data, and the number of the one with the first descriptor of a disc.
pub const SECTOR: usize = 2048;
const DESCRIPTORS: u64 = 16;

/// The descriptor number `n` of the disc in `D:`, when its image (`.iso` or `.bin`) is in the folder too.
pub fn cd_descriptor(n: u16) -> Option<[u8; SECTOR]> {
    let image = std::fs::File::open(["iso", "bin", "img"].into_iter().find_map(image_file)?).ok()?;
    descriptor_in(|at, to| std::os::unix::fs::FileExt::read_exact_at(&image, to, at).is_ok(), n)
}

/// The sectors of an image are only the data, or have marks of the disc around it.
fn descriptor_in(read: impl Fn(u64, &mut [u8]) -> bool, n: u16) -> Option<[u8; SECTOR]> {
    const KINDS: [(u64, u64); 3] = [(SECTOR as u64, 0), (2352, 16), (2352, 24)];
    let mut data = [0; SECTOR];
    let mut get = |sector: u64, (size, before): (u64, u64)| {
        (read(sector * size + before, &mut data) && data[1..6] == *b"CD001").then_some(data)
    };
    let kind = KINDS.into_iter().find(|kind| get(DESCRIPTORS, *kind).is_some())?;
    get(DESCRIPTORS + u64::from(n), kind)
}

/// The label of the disc in `D:`.
pub fn cd_label() -> Option<String> {
    label_in(&cd_descriptor(0)?)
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
    let has_drive = win.as_bytes().get(1) == Some(&b':');
    let is_disc = if has_drive { win.as_bytes()[0].to_ascii_uppercase() > b'C' } else { in_cd() };
    if let Some(disc) = DISC.get().filter(|_| is_disc) {
        let Some(inside) = path.strip_prefix(&disc.folder).ok().filter(|_| path.is_dir()) else { return false };
        let names = std::iter::once(OUT_OF_C.into()).chain(inside.iter().map(|n| n.to_string_lossy()));
        let names = names.collect::<Vec<_>>().join("\\");
        if in_cd() {
            *CURRENT.lock().unwrap() = names;
        } else {
            *LEFT_IN_D.lock().unwrap() = Some(names);
        }
        return true;
    }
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
    match folder.strip_prefix(disc_name()) {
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
        let in_disc = std::mem::replace(&mut *folder, old);
        *LEFT_IN_D.lock().unwrap() = DISC.get().map(|_| in_disc);
        return;
    }
    if DISC.get().is_some() {
        let new = LEFT_IN_D.lock().unwrap().take().unwrap_or_else(|| OUT_OF_C.into());
        *left = Some(std::mem::replace(&mut *folder, new));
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

/// Renames or moves a file of the program; one that exists is not replaced.
pub fn rename(old: &str, new: &str) -> bool {
    let new = host_path(new);
    !new.exists() && std::fs::rename(host_path(old), new).is_ok()
}

/// Linux path of a Windows path. `..` never leaves the program's folder.
pub fn host_path(win: &str) -> PathBuf {
    let mut root = ROOT.get().cloned().unwrap_or_default();
    let mut path = win.replace('\\', "/");
    let has_drive = path.as_bytes().get(1) == Some(&b':');
    if has_drive {
        // any letter after C: is the CD, as games remember the one of the computer where they were installed
        if path.as_bytes()[0].to_ascii_uppercase() > b'C'
            && let Some(disc) = disc_folder()
        {
            root = disc;
            path.insert(2, '/'); // there is no current folder in this drive
        }
        path.drain(..2);
    } else if in_cd() && (path.starts_with('/') || DISC.get().is_some()) {
        root = disc_folder().unwrap_or(root);
    }
    let cur_of_c = || LEFT_IN_C.lock().unwrap().clone().filter(|_| has_drive && DISC.get().is_some());
    let mut cur = if path.starts_with('/') {
        root.clone()
    } else {
        place_of(&cur_of_c().unwrap_or_else(|| CURRENT.lock().unwrap().clone()))
    };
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
    fn descriptors_of_an_image() {
        for (size, before) in [(2048, 0), (2352, 16), (2352, 24)] {
            let mut image = vec![0u8; 18 * size];
            for (n, kind) in [(16, b"\x01CD001"), (17, b"\xFFCD001")] {
                image[n * size + before..][..6].copy_from_slice(kind);
            }
            let read = |at: u64, to: &mut [u8]| {
                let from = image.get(at as usize..at as usize + to.len());
                from.map(|from| to.copy_from_slice(from)).is_some()
            };
            let first = |n| descriptor_in(read, n).map(|d| d[0]);
            assert_eq!(first(0), Some(1), "{size} {before}");
            assert_eq!(first(1), Some(0xFF), "{size} {before}");
            assert_eq!(first(2), None);
        }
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
        // a disc out of `C:`, given by its image, with its files next to it
        let disc = dir.with_extension("disc");
        std::fs::create_dir_all(disc.join("Art")).unwrap();
        for name in ["Other.cue", "Game.cue", "GAME.BIN", "Art/a.bmp"] {
            std::fs::write(disc.join(name), b"x").unwrap();
        }
        set_disc(&disc.join("Game.cue"));
        assert_eq!((image_file("cue"), image_file("bin")), (Some(disc.join("Game.cue")), Some(disc.join("GAME.BIN"))));
        assert_eq!(
            (host_path("D:\\ART\\A.BMP"), host_path("map.dat")),
            (disc.join("Art/a.bmp"), dir.join("Data/Map.dat"))
        );
        assert_eq!(host_path("D:\\..\\x"), disc.join("x"));
        // each drive has its own current folder
        assert!(set_current("D:\\Art") && !set_current("D:\\None"));
        assert_eq!((current().as_str(), in_cd()), ("DATA", false));
        set_current_drive(true);
        assert_eq!((current().as_str(), full_path("a.bmp").as_str()), ("ART", "D:\\ART\\A.BMP"));
        assert_eq!((host_path("a.BMP"), host_path("\\y")), (disc.join("Art/a.bmp"), disc.join("y")));
        assert_eq!(host_path("c:map.dat"), dir.join("Data/Map.dat"));
        assert!(set_current("..") && set_current("C:\\") && current().is_empty());
        set_current_drive(false);
        assert_eq!((current().as_str(), host_path("z")), ("", dir.join("z")));
        std::fs::remove_dir_all(disc).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
