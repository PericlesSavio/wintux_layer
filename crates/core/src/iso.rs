//! Images of CD-ROMs (`.iso`, and the data track of a `.bin`, see `cue`): ISO 9660, as in ECMA-119, and its extension Joliet, which gives longer names.

use std::collections::HashSet;
use std::fmt;

use crate::bytes::{self, OutOfBounds};
use crate::text::{self, same_name};

pub const SECTOR: u32 = 2048;
/// The disc describes itself from this sector on, in at most `DESCRIPTORS` sectors.
const FIRST_DESCRIPTOR: u32 = 16;
const DESCRIPTORS: u32 = 32;
/// Far more than any disc has in one folder. A damaged size must not decide how much memory we take.
const LARGEST_FOLDER: u32 = 16 << 20;

#[derive(Debug)]
pub enum Error {
    NotADisc,
    /// What is wrong in the sheet `.cue`.
    Sheet(crate::cue::Error),
    /// Something of the format that no disc of a game is known to use.
    Unsupported(&'static str),
    Damaged(OutOfBounds),
    LargeFolder,
    Unreadable(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotADisc => f.write_str("this is not the image of a CD-ROM"),
            Self::Sheet(error) => write!(f, "in the sheet: {error}"),
            Self::Unsupported(what) => write!(f, "this image has {what}, which are not supported"),
            Self::Damaged(error) => write!(f, "this image is damaged: {error}"),
            Self::LargeFolder => f.write_str("this image is damaged: a folder is too large"),
            Self::Unreadable(error) => error.fmt(f),
        }
    }
}

impl From<OutOfBounds> for Error {
    fn from(error: OutOfBounds) -> Self {
        Self::Damaged(error)
    }
}

/// What is in a disc.
#[derive(Debug)]
pub struct Disc {
    /// The name of the disc, which some games look for.
    pub name: String,
    /// The first one is the root.
    entries: Vec<Entry>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub content: Content,
    /// Seconds since 1970.
    pub modified: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Content {
    /// The numbers of its entries.
    Folder(Vec<usize>),
    /// Where its bytes are in the image.
    File { start: u64, size: u32 },
}

/// Bytes of the image, in sectors that follow each other.
#[derive(Clone, Copy)]
struct Extent {
    sector: u32,
    size: u32,
}

#[derive(Clone, Copy)]
enum Names {
    Plain,
    /// In UTF-16 with the upper half first.
    Joliet,
}

impl Names {
    fn read(self, bytes: &[u8]) -> String {
        match self {
            Self::Plain => text::decode(bytes),
            Self::Joliet => {
                let units = bytes.as_chunks::<2>().0.iter().map(|&unit| u16::from_be_bytes(unit));
                char::decode_utf16(units).map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
            }
        }
    }
}

impl Disc {
    /// Reads all the folders. `read` gives the bytes of the image from a position, or fewer if it ends before.
    pub fn read(mut read: impl FnMut(u64, u32) -> std::io::Result<Vec<u8>>) -> Result<Self, Error> {
        let mut read = |extent: Extent| read(position(extent.sector), extent.size).map_err(Error::Unreadable);
        let descriptors = read(Extent { sector: FIRST_DESCRIPTOR, size: DESCRIPTORS * SECTOR })?;
        let Some((name, root, names)) = find_volume(&descriptors)? else { return Err(Error::NotADisc) };
        let mut disc = Self {
            name,
            entries: vec![Entry { name: String::new(), content: Content::Folder(Vec::new()), modified: 0 }],
        };
        let mut waiting = vec![(0, root)];
        // In a damaged image, a folder may be inside itself.
        let mut seen = HashSet::from([root.sector]);
        while let Some((number, extent)) = waiting.pop() {
            if extent.size > LARGEST_FOLDER {
                return Err(Error::LargeFolder);
            }
            let mut inside = Vec::new();
            for (entry, folder) in read_folder(&read(extent)?, extent.size, names)? {
                if let Some(folder) = folder {
                    if !seen.insert(folder.sector) {
                        continue;
                    }
                    waiting.push((disc.entries.len(), folder));
                }
                inside.push(disc.entries.len());
                disc.entries.push(entry);
            }
            disc.entries[number].content = Content::Folder(inside);
        }
        Ok(disc)
    }

    /// Finds a file or folder without telling upper from lower case. No parts means the root.
    pub fn find<'a>(&self, parts: impl IntoIterator<Item = &'a String>) -> Option<usize> {
        parts.into_iter().try_fold(0, |folder, part| {
            let Content::Folder(inside) = &self.entries[folder].content else { return None };
            inside.iter().copied().find(|&number| same_name(&self.entries[number].name, part))
        })
    }

    /// An entry by its number, given by `find` or by a folder.
    pub fn entry(&self, number: usize) -> &Entry {
        &self.entries[number]
    }
}

fn position(sector: u32) -> u64 {
    u64::from(sector) * u64::from(SECTOR)
}

/// The name of the disc, its root and how its names are written. The names of Joliet are the ones that Windows shows.
fn find_volume(descriptors: &[u8]) -> Result<Option<(String, Extent, Names)>, Error> {
    const PLAIN: u8 = 1;
    const OTHER: u8 = 2;
    let mut found = None;
    for sector in descriptors.as_chunks::<{ SECTOR as usize }>().0 {
        if sector[1..6] != *b"CD001" {
            break;
        }
        let names = match sector[0] {
            PLAIN if found.is_none() => Names::Plain,
            // The three levels of Joliet, which differ in the characters that they allow.
            OTHER if matches!(sector[88..91], [b'%', b'/', b'@' | b'C' | b'E']) => Names::Joliet,
            _ => continue,
        };
        let name = names.read(&sector[40..72]).trim_end_matches([' ', '\0']).to_owned();
        let root = Extent { sector: bytes::u32_at(sector, 158)?, size: bytes::u32_at(sector, 166)? };
        found = Some((name, root, names));
    }
    Ok(found)
}

/// Reads the entries of a folder and, for each one that is a folder too, where its own entries are.
fn read_folder(data: &[u8], size: u32, names: Names) -> Result<Vec<(Entry, Option<Extent>)>, Error> {
    const IS_FOLDER: u8 = 2;
    /// Belongs to another file, for computers of Apple. Windows does not show it.
    const IS_ASSOCIATED: u8 = 4;
    const IS_CONTINUED: u8 = 0x80;
    let mut found = Vec::new();
    let mut at = 0;
    while at < size {
        let length = u32::from(bytes::slice(data, at, 1)?[0]);
        if length == 0 {
            // An entry is never split between two sectors: the rest of this one is empty.
            at = (at / SECTOR + 1) * SECTOR;
            continue;
        }
        let record = bytes::slice(data, at, length)?;
        at += length;
        let &[flags, unit, gap] = bytes::slice(record, 25, 3)?.as_array().ok_or(OutOfBounds { offset: 25, size: 3 })?;
        let name = bytes::slice(record, 33, u32::from(bytes::slice(record, 32, 1)?[0]))?;
        // The folder itself and the one above it.
        if matches!(name, [0 | 1]) || flags & IS_ASSOCIATED != 0 {
            continue;
        }
        if flags & IS_CONTINUED != 0 {
            return Err(Error::Unsupported("files in many parts"));
        }
        if unit != 0 || gap != 0 {
            return Err(Error::Unsupported("files with gaps"));
        }
        // What comes before the content, almost always nothing, is counted in sectors.
        let before = u32::from(record[1]);
        let extent =
            Extent { sector: bytes::u32_at(record, 2)?.saturating_add(before), size: bytes::u32_at(record, 10)? };
        let is_folder = flags & IS_FOLDER != 0;
        let content = if is_folder {
            Content::Folder(Vec::new())
        } else {
            Content::File { start: position(extent.sector), size: extent.size }
        };
        let name = names.read(name);
        // The number of the version comes after `;`, and a name without an extension ends with a dot.
        let name = name.split_once(';').map_or(name.as_str(), |(name, _)| name).trim_end_matches('.').to_owned();
        let modified = read_time(bytes::slice(record, 18, 7)?);
        found.push((Entry { name, content, modified }, is_folder.then_some(extent)));
    }
    Ok(found)
}

/// Seconds since 1970 of the year from 1900, month, day, hour, minute, second and zone in quarters of an hour.
/// An impossible time, as in the discs that leave it empty, is 1970.
fn read_time(time: &[u8]) -> u64 {
    let &[year, month @ 1..=12, day @ 1..=31, hour, minute, second, zone] = time else { return 0 };
    // The year starts in March, so that the day that not all of them have is the last one.
    let (year, month) = (i64::from(year) + 1900 - i64::from(month < 3), (i64::from(month) + 9) % 12);
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + i64::from(day) - 719_469;
    let minutes = (days * 24 + i64::from(hour)) * 60 + i64::from(minute) - i64::from(zone.cast_signed()) * 15;
    u64::try_from(minutes * 60 + i64::from(second)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iso_writer::write;
    use crate::random::for_each_seed;

    const FILES: [(&str, &[u8]); 4] =
        [("README", b"hello"), ("DATA/MAPS/ONE.DAT", &[7; 3000]), ("DATA/EMPTY.DAT", b""), ("SETUP.EXE", b"MZ")];

    fn read(image: &[u8]) -> Result<Disc, Error> {
        Disc::read(|start, size| {
            let start = usize::try_from(start).unwrap_or(usize::MAX).min(image.len());
            Ok(image[start..image.len().min(start.saturating_add(size as usize))].to_vec())
        })
    }

    fn find(disc: &Disc, path: &str) -> Option<usize> {
        let parts: Vec<String> = path.split_terminator('/').map(str::to_owned).collect();
        disc.find(&parts)
    }

    fn content<'a>(disc: &Disc, image: &'a [u8], path: &str) -> &'a [u8] {
        match disc.entry(find(disc, path).unwrap()).content {
            Content::File { start, size } => &image[usize::try_from(start).unwrap()..][..size as usize],
            Content::Folder(_) => panic!("{path} is a folder"),
        }
    }

    #[test]
    fn files_are_found_with_their_content() {
        let image = write("GAME DISC", &FILES, false);
        let disc = read(&image).unwrap();
        assert_eq!(disc.name, "GAME DISC");
        for (path, data) in FILES {
            assert_eq!(content(&disc, &image, &path.to_lowercase()), data, "{path}");
        }
        let Content::Folder(inside) = &disc.entry(find(&disc, "data").unwrap()).content else { panic!("a folder") };
        let names: Vec<&str> = inside.iter().map(|&number| disc.entry(number).name.as_str()).collect();
        assert_eq!(names, ["EMPTY.DAT", "MAPS"]);
        assert_eq!(find(&disc, ""), Some(0));
        for absent in ["DATA/NONE", "NONE/ONE.DAT", "README/ONE.DAT", "ONE.DAT"] {
            assert_eq!(find(&disc, absent), None, "{absent}");
        }
    }

    #[test]
    fn long_names_win_over_the_short_ones() {
        let files: [(&str, &[u8]); 2] = [("Long folder name/Ação 日本.data file", b"x"), ("a", b"y")];
        let image = write("Disco Nº 1", &files, true);
        let disc = read(&image).unwrap();
        assert_eq!(disc.name, "Disco Nº 1");
        assert_eq!(content(&disc, &image, "long FOLDER name/ação 日本.DATA file"), b"x");
    }

    #[test]
    fn folder_with_many_files_uses_more_than_one_sector() {
        let names: Vec<String> = (0..200).map(|number| format!("FILE{number}.DAT")).collect();
        let files: Vec<(&str, &[u8])> = names.iter().map(|name| (name.as_str(), name.as_bytes())).collect();
        let image = write("MANY", &files, false);
        let disc = read(&image).unwrap();
        assert!(names.iter().all(|name| content(&disc, &image, name) == name.as_bytes()));
    }

    #[test]
    fn times_count_from_1970() {
        // `date -u -d '1999-02-01 18:08:36' +%s` and the others.
        assert_eq!(read_time(&[99, 2, 1, 18, 8, 36, 0]), 917_892_516);
        assert_eq!(read_time(&[99, 2, 1, 15, 8, 36, (-12i8).cast_unsigned()]), 917_892_516);
        assert_eq!(read_time(&[100, 2, 29, 0, 0, 0, 0]), 951_782_400);
        assert_eq!(read_time(&[70, 1, 1, 0, 0, 1, 0]), 1);
        assert_eq!(read_time(&[0; 7]), 0);
    }

    #[test]
    fn other_files_are_told_apart() {
        assert!(matches!(read(&[0; 100_000]), Err(Error::NotADisc)));
        assert!(matches!(read(b"MZ"), Err(Error::NotADisc)));
    }

    #[test]
    fn folder_inside_itself_is_read_once() {
        let mut image = write("LOOP", &[("FOLDER/A", b"a")], false);
        let start = image.windows(6).position(|name| name == b"FOLDER").unwrap() - 33;
        let root = image[16 * 2048 + 158..][..4].to_vec();
        image[start + 2..start + 6].copy_from_slice(&root);
        assert_eq!(find(&read(&image).unwrap(), "FOLDER"), None);
    }

    #[test]
    fn folder_with_an_absurd_size_is_not_read() {
        let mut image = write("LARGE", &FILES, false);
        image[16 * 2048 + 166..][..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(read(&image), Err(Error::LargeFolder)));
    }

    /// Whatever is wrong in the image, reading it ends, without a panic.
    #[test]
    fn damaged_images_never_panic() {
        let image = write("DAMAGED", &FILES, true);
        for_each_seed(3_000, |random| {
            let mut image = image.clone();
            // Where the disc and its folders are described.
            let from = (16 * SECTOR) as usize;
            for _ in 0..=random.below(8) {
                let at = from + random.below(u32::try_from(image.len() - from).unwrap()) as usize;
                image[at] = random.byte();
            }
            if random.below(4) == 0 {
                image.truncate(random.below(u32::try_from(image.len()).unwrap()) as usize);
            }
            if let Ok(disc) = read(&image) {
                assert!(matches!(disc.entry(0).content, Content::Folder(_)));
            }
        });
    }
}
