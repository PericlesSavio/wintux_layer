//! Paths of Windows. The game sees its own folder as drive `C:` and, if there is one, its disc as drive `D:`.
//! Rules from Microsoft's "Naming Files, Paths, and Namespaces".

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Empty,
    /// Network paths, devices and drives other than these two.
    NoSuchDrive,
    InvalidCharacter,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Drive {
    /// `C:`, the folder of the game.
    #[default]
    Game,
    /// `D:`, a CD-ROM.
    Disc,
}

impl Drive {
    pub fn from_letter(letter: char) -> Option<Self> {
        match letter {
            'C' | 'c' => Some(Self::Game),
            'D' | 'd' => Some(Self::Disc),
            _ => None,
        }
    }

    pub fn letter(self) -> char {
        match self {
            Self::Game => 'C',
            Self::Disc => 'D',
        }
    }
}

/// An absolute path, without `.` or `..`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowsPath {
    pub drive: Drive,
    pub parts: Vec<String>,
}

impl WindowsPath {
    /// Reads a path written by the game; a relative one starts at `current`.
    pub fn parse(text: &str, current: &Self) -> Result<Self, Error> {
        if text.is_empty() {
            return Err(Error::Empty);
        }
        if text.starts_with([SEPARATOR, '/']) && text[1..].starts_with([SEPARATOR, '/']) {
            return Err(Error::NoSuchDrive);
        }
        let (mut rest, mut chosen) = (text, current.drive);
        let mut characters = text.chars();
        if let (Some(drive), Some(':')) = (characters.next(), characters.next()) {
            chosen = Drive::from_letter(drive).ok_or(Error::NoSuchDrive)?;
            rest = characters.as_str();
        }
        // Only the current drive remembers a folder.
        let is_from_root = rest.starts_with([SEPARATOR, '/']) || chosen != current.drive;
        let mut path = if is_from_root { Self { drive: chosen, parts: Vec::new() } } else { current.clone() };
        for part in rest.split([SEPARATOR, '/']) {
            match part {
                // The root is its own parent, so no path leaves the folder of its drive.
                ".." => _ = path.parts.pop(),
                _ => {
                    // Windows ignores dots and spaces at the end of a name.
                    let name = part.trim_end_matches(['.', ' ']);
                    if name.contains(is_forbidden) {
                        return Err(Error::InvalidCharacter);
                    }
                    if !name.is_empty() {
                        path.parts.push(name.to_owned());
                    }
                }
            }
        }
        Ok(path)
    }

    /// Splits what the game searches for, such as `SAVE\*.DAT`, into the folder and the pattern.
    pub fn parse_search<'a>(text: &'a str, current: &Self) -> Result<(Self, &'a str), Error> {
        let start = text.rfind([SEPARATOR, '/', ':']).map_or(0, |separator| separator + 1);
        let (folder, pattern) = text.split_at(start);
        if pattern.is_empty() {
            return Err(if text.is_empty() { Error::Empty } else { Error::InvalidCharacter });
        }
        let folder = if folder.is_empty() { current.clone() } else { Self::parse(folder, current)? };
        Ok((folder, pattern))
    }
}

impl fmt::Display for WindowsPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:\\{}", self.drive.letter(), self.parts.join("\\"))
    }
}

const SEPARATOR: char = '\\';

fn is_forbidden(character: char) -> bool {
    matches!(character, '<' | '>' | '"' | '|' | '*' | '?' | ':' | '\0'..='\x1F')
}

/// Whether a name of a folder could be the short name, as on the disc, of a file that the game asks for by its long
/// name: discs of the time keep `SUMERI_1.AI`, and their installer copies it as `Sumeria Catapults.ai`. A folder copied
/// from the disc without the installer has only the short names. The short name keeps at most six letters or digits,
/// then `_` and a number; the letters need not come from the long name. The numbers start at 1, so `TAP_00.KQS` of
/// "King's Quest: Mask of Eternity" is a name that the game chose.
pub fn may_be_short_name_of(short: &str, long: &str) -> bool {
    let Some((long_stem, long_extension)) = long.rsplit_once('.') else { return false };
    let is_long = long_stem.chars().count() > 8 || long_extension.chars().count() > 3 || long_stem.contains([' ', '.']);
    let Some((stem, extension)) = short.rsplit_once('.') else { return false };
    let Some((start, number)) = stem.rsplit_once('_') else { return false };
    let is_short = (1..=6).contains(&start.len())
        && start.chars().all(|character| character.is_ascii_uppercase() || character.is_ascii_digit())
        && !number.is_empty()
        && !number.starts_with('0')
        && number.chars().all(|character| character.is_ascii_digit())
        && stem.len() <= 8;
    let same_extension =
        long_extension.chars().take(3).map(|character| character.to_ascii_uppercase()).eq(extension.chars());
    is_long && is_short && same_extension
}

/// Whether a short name of the disc starts as the long name does: `CAVALR_1.AI` for `Cavalry Iron.ai`.
pub fn short_name_starts_as(short: &str, long: &str) -> bool {
    let letters = long.chars().filter(char::is_ascii_alphanumeric).map(|character| character.to_ascii_uppercase());
    short.split('_').next().is_some_and(|start| !start.is_empty() && start.chars().zip(letters).all(|(a, b)| a == b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    #[test]
    fn short_names_of_the_disc_are_known() {
        assert!(may_be_short_name_of("SUMERI_1.AI", "Sumeria Catapults.ai"));
        assert!(may_be_short_name_of("SUMERI_2.AI", "Sumeria Catapults.ai"), "the number is not known");
        assert!(may_be_short_name_of("MU0815_1.SCN", "Border Patrol (4 players only).scn"), "nor the letters");
        assert!(may_be_short_name_of("AGGRES_1.PER", "AGGRESSIVE NO DEFEND.PER"));
        assert!(!may_be_short_name_of("SUMERI_1.AI", "sumeria.ai"), "a short name is asked for");
        assert!(!may_be_short_name_of("SUMERI_1.PER", "Sumeria Catapults.ai"), "another kind of file");
        assert!(!may_be_short_name_of("sumeri_1.ai", "Sumeria Catapults.ai"), "the disc has capitals");
        assert!(!may_be_short_name_of("SUMERIA.AI", "Sumeria Catapults.ai"));
        assert!(!may_be_short_name_of("SUMERIAN_1.AI", "Sumeria Catapults.ai"));
        assert!(!may_be_short_name_of("TAP_00.KQS", "X_Z-Attack.kqs"), "a name of the game");
        assert!(!may_be_short_name_of("SUMERI_.AI", "Sumeria Catapults.ai"));
        assert!(!may_be_short_name_of("SUMERI_1", "Sumeria Catapults"));
    }

    #[test]
    fn a_short_name_may_start_as_the_long_one() {
        assert!(short_name_starts_as("CAVALR_1.AI", "Cavalry Iron.ai"));
        assert!(short_name_starts_as("SHANGC_1.AI", "Shang Cavalry.ai"), "without the space");
        assert!(!short_name_starts_as("ARCHER_1.AI", "Cavalry Iron.ai"));
        assert!(!short_name_starts_as("MU0815_1.SCN", "Border Patrol.scn"));
    }

    fn parse(text: &str) -> Result<String, Error> {
        let current = WindowsPath { drive: Drive::Game, parts: vec!["DATA".to_owned(), "MAPS".to_owned()] };
        WindowsPath::parse(text, &current).map(|path| path.to_string())
    }

    #[test]
    fn every_way_of_writing_a_path_ends_in_the_same_form() {
        for (written, expected) in [
            ("C:\\Save.dat", "C:\\Save.dat"),
            ("c:/save/1.dat", "C:\\save\\1.dat"),
            ("\\Save.dat", "C:\\Save.dat"),
            ("Save.dat", "C:\\DATA\\MAPS\\Save.dat"),
            ("C:Save.dat", "C:\\DATA\\MAPS\\Save.dat"),
            ("..\\Save.dat", "C:\\DATA\\Save.dat"),
            (".\\.\\a\\\\b\\", "C:\\DATA\\MAPS\\a\\b"),
            ("\\name. . ", "C:\\name"),
            ("\\", "C:\\"),
            (".", "C:\\DATA\\MAPS"),
            ("d:\\Install.exe", "D:\\Install.exe"),
            ("D:Install.exe", "D:\\Install.exe"),
            ("D:", "D:\\"),
        ] {
            assert_eq!(parse(written).as_deref(), Ok(expected), "{written}");
        }
    }

    #[test]
    fn parent_of_the_root_is_the_root() {
        assert_eq!(parse("..\\..\\..\\..\\etc\\passwd").as_deref(), Ok("C:\\etc\\passwd"));
    }

    #[test]
    fn paths_outside_the_drive_are_refused() {
        assert_eq!(parse(""), Err(Error::Empty));
        for path in ["E:\\x", "\\\\server\\x", "//server/x", "\\\\.\\C:", "\\\\?\\C:\\x"] {
            assert_eq!(parse(path), Err(Error::NoSuchDrive), "{path}");
        }
        for path in ["a*b", "a?b", "a\"b", "C:a:b", "C:\\a\x01"] {
            assert_eq!(parse(path), Err(Error::InvalidCharacter), "{path}");
        }
    }

    #[test]
    fn search_is_split_at_the_last_separator() {
        let current = WindowsPath { drive: Drive::Game, parts: vec!["DATA".to_owned()] };
        let split =
            |text| WindowsPath::parse_search(text, &current).map(|(folder, pattern)| (folder.to_string(), pattern));
        assert_eq!(split("*.dat"), Ok(("C:\\DATA".to_owned(), "*.dat")));
        assert_eq!(split("C:\\SAVE\\*"), Ok(("C:\\SAVE".to_owned(), "*")));
        assert_eq!(split("C:*.*"), Ok(("C:\\DATA".to_owned(), "*.*")));
        assert!(split("C:\\SAVE\\").is_err());
    }

    /// Whatever the game writes, no part may climb out of its folder.
    #[test]
    fn random_paths_never_escape_nor_panic() {
        let pieces = ["..", ".", "\\", "/", "C:", "a", " ", ". .", "ç", "*", ":", "...", "..\\"];
        for_each_seed(20_000, |random| {
            let text: String = (0..random.below(10)).map(|_| pieces[random.below(13) as usize]).collect();
            let _ = WindowsPath::parse_search(&text, &WindowsPath::default());
            if let Ok(path) = WindowsPath::parse(&text, &WindowsPath::default()) {
                for part in &path.parts {
                    assert!(!part.is_empty() && part != "." && part != ".." && !part.contains(['/', '\\']), "{text:?}");
                }
            }
        });
    }
}
