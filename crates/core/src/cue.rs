//! Copies of a disc with its whole sectors (`.bin`), and the sheets that describe their tracks (`.cue`). Only the data
//! track is read: it holds what an image `.iso` holds.

use std::fmt;

use crate::iso::SECTOR;

/// The bytes that start each whole sector, for the drive to find it.
const SYNC: [u8; 12] = [0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0];
const WHOLE: u32 = 2352;
/// Each second of a disc has 75 sectors.
const SECTORS_IN_A_SECOND: u64 = 75;

/// Where the data of each sector is in a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// Where the first sector of the track starts.
    pub start: u64,
    /// The size of each sector in the file.
    pub size: u32,
    /// Where the data starts in each sector.
    pub data: u32,
}

impl Layout {
    /// An image `.iso`, with only the data.
    pub const ONLY_DATA: Self = Self { start: 0, size: SECTOR, data: 0 };

    /// Tells it by the start of the file: the whole sectors begin with `SYNC`, then the place and the mode.
    #[must_use]
    pub fn of(start: &[u8]) -> Self {
        match (start.get(..SYNC.len()), start.get(15)) {
            (Some(sync), Some(1)) if *sync == SYNC => Self { start: 0, size: WHOLE, data: 16 },
            (Some(sync), Some(2)) if *sync == SYNC => Self { start: 0, size: WHOLE, data: 24 },
            _ => Self::ONLY_DATA,
        }
    }

    /// Where a byte of the data is in the file, and how many of the data come after it in the same sector.
    #[must_use]
    pub fn place(self, position: u64) -> (u64, u32) {
        let sector = position / u64::from(SECTOR);
        // Less than `SECTOR`.
        let inside = u32::try_from(position % u64::from(SECTOR)).unwrap_or(0);
        let at = self.start + sector * u64::from(self.size) + u64::from(self.data + inside);
        (at, SECTOR - inside)
    }
}

/// The data track of a sheet.
#[derive(Debug, PartialEq, Eq)]
pub struct Sheet {
    /// As the sheet writes it: usually only a name, in the folder of the sheet.
    pub file: String,
    pub layout: Layout,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Only music.
    NoData,
    Mode(String),
    /// The number of the line.
    Damaged(usize),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoData => f.write_str("this disc only has music, and no data track"),
            Self::Mode(mode) => write!(f, "its data track is {mode}, which is not supported"),
            Self::Damaged(line) => write!(f, "line {line} of the sheet cannot be read"),
        }
    }
}

/// Finds the first data track. Its sectors come after those of the tracks before it in the same file, which have the
/// same size in every sheet that is known.
pub fn read(text: &str) -> Result<Sheet, Error> {
    let mut file = None;
    let mut track = None;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let line = line.trim();
        let (command, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        match command.to_ascii_uppercase().as_str() {
            "FILE" => {
                let name = match rest.strip_prefix('"') {
                    Some(quoted) => quoted.split_once('"').map(|(name, _)| name),
                    None => rest.split_whitespace().next(),
                };
                file = Some(name.filter(|name| !name.is_empty()).ok_or(Error::Damaged(number))?);
                track = None;
            }
            "TRACK" => {
                let mode = rest.split_whitespace().nth(1).ok_or(Error::Damaged(number))?.to_ascii_uppercase();
                track = match mode.as_str() {
                    "AUDIO" => None,
                    "MODE1/2048" => Some((SECTOR, 0)),
                    "MODE1/2352" => Some((WHOLE, 16)),
                    "MODE2/2352" => Some((WHOLE, 24)),
                    _ => return Err(Error::Mode(mode)),
                };
            }
            "INDEX" => {
                let (Some((size, data)), Some(file)) = (track, file) else { continue };
                let mut words = rest.split_whitespace();
                if words.next() != Some("01") {
                    continue;
                }
                let sector = words.next().and_then(read_time).ok_or(Error::Damaged(number))?;
                let layout = Layout { start: sector * u64::from(size), size, data };
                return Ok(Sheet { file: file.to_owned(), layout });
            }
            _ => {}
        }
    }
    Err(Error::NoData)
}

/// `minutes:seconds:sectors`, as the number of the sector.
fn read_time(time: &str) -> Option<u64> {
    let mut parts = time.split(':').map(|part| part.parse::<u64>().ok());
    let (minutes, seconds, sectors) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || seconds >= 60 || sectors >= SECTORS_IN_A_SECOND {
        return None;
    }
    Some((minutes * 60 + seconds) * SECTORS_IN_A_SECOND + sectors)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    #[test]
    fn data_track_is_found() {
        let sheet = "FILE \"Star Craft (Disc 1).bin\" BINARY\r\n  TRACK 01 MODE1/2352\r\n    INDEX 01 00:00:00\r\n";
        let found = read(sheet).unwrap();
        assert_eq!(found, Sheet { file: "Star Craft (Disc 1).bin".to_owned(), layout: Layout::of(&whole_start(1)) });
        let sheet = "file game.bin binary\ntrack 1 mode2/2352\nindex 01 00:02:01\n";
        assert_eq!(read(sheet).unwrap().layout, Layout { start: 151 * 2352, size: 2352, data: 24 });
    }

    #[test]
    fn music_before_the_data_and_other_files_are_skipped() {
        let sheet = "FILE \"a.bin\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n\
            FILE \"b.bin\" BINARY\nTRACK 02 MODE1/2048\nINDEX 00 00:00:00\nINDEX 01 00:02:00\n\
            TRACK 03 MODE1/2352\nINDEX 01 09:00:00\n";
        assert_eq!(
            read(sheet).unwrap(),
            Sheet { file: "b.bin".to_owned(), layout: Layout { start: 150 * 2048, ..Layout::ONLY_DATA } }
        );
    }

    #[test]
    fn what_cannot_be_read_is_told() {
        assert_eq!(read("FILE \"a.bin\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n"), Err(Error::NoData));
        assert_eq!(read(""), Err(Error::NoData));
        assert_eq!(read("FILE a BINARY\nTRACK 01 CDG\n"), Err(Error::Mode("CDG".to_owned())));
        assert_eq!(read("FILE a BINARY\nTRACK 01 MODE1/2352\nINDEX 01 00:60:00\n"), Err(Error::Damaged(3)));
        assert_eq!(read("FILE \"\" BINARY\n"), Err(Error::Damaged(1)));
        // Without a file, a track has nowhere to be.
        assert_eq!(read("TRACK 01 MODE1/2048\nINDEX 01 00:00:00\n"), Err(Error::NoData));
    }

    fn whole_start(mode: u8) -> Vec<u8> {
        [&SYNC[..], &[0, 2, 0, mode]].concat()
    }

    #[test]
    fn layout_is_told_by_the_file() {
        assert_eq!(Layout::of(&whole_start(1)), Layout { start: 0, size: 2352, data: 16 });
        assert_eq!(Layout::of(&whole_start(2)), Layout { start: 0, size: 2352, data: 24 });
        assert_eq!(Layout::of(&whole_start(0)), Layout::ONLY_DATA);
        assert_eq!(Layout::of(b"CD001"), Layout::ONLY_DATA);
    }

    #[test]
    fn data_is_found_in_its_sector() {
        let whole = Layout { start: 100, size: 2352, data: 16 };
        assert_eq!(whole.place(0), (116, 2048));
        assert_eq!(whole.place(2047), (116 + 2047, 1));
        assert_eq!(whole.place(2048 * 3 + 5), (100 + 2352 * 3 + 16 + 5, 2043));
        assert_eq!(Layout::ONLY_DATA.place(5000), (5000, 2048 * 3 - 5000));
    }

    /// Whatever is in the sheet, reading it ends, without a panic.
    #[test]
    fn damaged_sheets_never_panic() {
        let sheet =
            b"FILE \"a b.bin\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 02 MODE1/2352\nINDEX 01 01:02:03\n";
        for_each_seed(3_000, |random| {
            let mut sheet = sheet.to_vec();
            for _ in 0..=random.below(6) {
                let at = random.below(u32::try_from(sheet.len()).unwrap()) as usize;
                sheet[at] = random.byte();
            }
            if let Ok(found) = read(&String::from_utf8_lossy(&sheet)) {
                assert!(found.layout.data < found.layout.size);
            }
        });
    }
}
