//! Copies of a disc with its whole sectors (`.bin`), and the sheets that describe their tracks (`.cue`): the data
//! track, which holds what an image `.iso` holds, and the music tracks.

use std::fmt;

use crate::iso::SECTOR;

/// The bytes that start each whole sector, for the drive to find it.
const SYNC: [u8; 12] = [0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0];
/// The size of a sector of music, and of a whole one of data.
pub const WHOLE: u32 = 2352;
/// Each second of a disc has 75 sectors.
pub const SECTORS_IN_A_SECOND: u64 = 75;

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

/// The data track of a sheet, and its music.
#[derive(Debug, PartialEq, Eq)]
pub struct Sheet {
    /// As the sheet writes it: usually only a name, in the folder of the sheet.
    pub file: String,
    pub layout: Layout,
    /// Where the data ends in the file, in bytes, or nothing when it goes to the end of the file.
    pub end: Option<u64>,
    pub music: Vec<Music>,
}

/// A track of music: sounds of 16 bits, in two channels, 44100 times a second.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Music {
    pub number: u8,
    /// As in `Sheet`.
    pub file: String,
    /// Where it starts in the file, in bytes.
    pub start: u64,
    /// Where it ends, or nothing when it goes to the end of the file.
    pub end: Option<u64>,
}

/// A track as the sheet describes it.
struct Track<'a> {
    number: u8,
    file: &'a str,
    /// The size of its sectors in the file and where the data starts in each one, or nothing for music.
    data: Option<(u32, u32)>,
    /// Where its sectors start in the file: what comes before the music, and the music.
    before: Option<u64>,
    start: Option<u64>,
}

impl Track<'_> {
    fn size(&self) -> u32 {
        self.data.map_or(WHOLE, |(size, _)| size)
    }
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

/// Finds the first data track, and the music. The sectors of a track come after those of the tracks before it in the
/// same file, which have the same size in every sheet that is known.
pub fn read(text: &str) -> Result<Sheet, Error> {
    let tracks = read_tracks(text)?;
    // Where a track ends: the next one in the same file, from what comes before its own sound.
    let end = |index: usize| {
        let next = tracks.get(index + 1).filter(|next| next.file == tracks[index].file)?;
        Some(next.before.or(next.start)? * u64::from(next.size()))
    };
    let data = tracks.iter().enumerate().find_map(|(index, track)| Some((index, track, track.data?, track.start?)));
    let Some((index, track, (size, data), start)) = data else { return Err(Error::NoData) };
    let data_end = end(index);
    let layout = Layout { start: start * u64::from(size), size, data };
    let music = tracks.iter().enumerate().filter(|(_, track)| track.data.is_none());
    let music = music.filter_map(|(index, track)| {
        let start = track.start? * u64::from(track.size());
        Some(Music { number: track.number, file: track.file.to_owned(), start, end: end(index) })
    });
    Ok(Sheet { file: track.file.to_owned(), layout, end: data_end, music: music.collect() })
}

fn read_tracks(text: &str) -> Result<Vec<Track<'_>>, Error> {
    let mut file = None;
    let mut tracks: Vec<Track<'_>> = Vec::new();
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
            }
            "TRACK" => {
                let mut words = rest.split_whitespace();
                let track = words.next().and_then(|word| word.parse().ok());
                let mode = words.next().zip(track).ok_or(Error::Damaged(number))?.0.to_ascii_uppercase();
                let data = match mode.as_str() {
                    "AUDIO" => None,
                    "MODE1/2048" => Some((SECTOR, 0)),
                    "MODE1/2352" => Some((WHOLE, 16)),
                    "MODE2/2352" => Some((WHOLE, 24)),
                    _ => return Err(Error::Mode(mode)),
                };
                // Without a file, a track has nowhere to be.
                if let (Some(file), Some(track)) = (file, track) {
                    tracks.push(Track { number: track, file, data, before: None, start: None });
                }
            }
            "INDEX" => {
                let Some(track) = tracks.last_mut().filter(|track| Some(track.file) == file) else { continue };
                let mut words = rest.split_whitespace();
                // The number of the index may be written with one digit or two.
                let which = words.next().and_then(|word| word.parse::<u8>().ok());
                let sector = words.next().and_then(read_time).ok_or(Error::Damaged(number))?;
                match which {
                    Some(0) => track.before = Some(sector),
                    Some(1) => track.start = Some(sector),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Ok(tracks)
}

/// A time in a track, as the programs of Windows give it: the track, minutes, seconds and sectors, one in each byte.
/// Returns the track and the place in it, in bytes.
#[must_use]
pub fn time_in_track(time: u32) -> (u8, u64) {
    let [track, minutes, seconds, sectors] = time.to_le_bytes();
    let sector = (u64::from(minutes) * 60 + u64::from(seconds)) * SECTORS_IN_A_SECOND + u64::from(sectors);
    (track, sector * u64::from(WHOLE))
}

/// The other way: a place in a track, in bytes, as a time. Parts of a sector are left out.
#[must_use]
pub fn track_time(track: u8, byte: u64) -> u32 {
    let sector = byte / u64::from(WHOLE);
    let seconds = sector / SECTORS_IN_A_SECOND;
    let [minutes, seconds, sectors] =
        [seconds / 60, seconds % 60, sector % SECTORS_IN_A_SECOND].map(|part| u8::try_from(part).unwrap_or(u8::MAX));
    u32::from_le_bytes([track, minutes, seconds, sectors])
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
        let file = "Star Craft (Disc 1).bin".to_owned();
        assert_eq!(found, Sheet { file, layout: Layout::of(&whole_start(1)), end: None, music: Vec::new() });
        let sheet = "file game.bin binary\ntrack 1 mode2/2352\nindex 01 00:02:01\n";
        assert_eq!(read(sheet).unwrap().layout, Layout { start: 151 * 2352, size: 2352, data: 24 });
        // Numbers of one digit, as in the sheet of Take No Prisoners.
        let sheet = "FILE \"t.bin\" BINARY\r\n   TRACK 1 MODE2/2352\r\n   INDEX 1 00:00:00\r\n   TRACK 2 AUDIO\r\n   \
                     INDEX 0 00:01:00\r\n   INDEX 1 00:03:00\r\n";
        let sheet = read(sheet).unwrap();
        assert_eq!(sheet.layout, Layout { start: 0, size: 2352, data: 24 });
        assert_eq!((sheet.music[0].start, sheet.music[0].end), (225 * 2352, None));
    }

    #[test]
    fn music_before_the_data_and_other_files_are_skipped() {
        let sheet = "FILE \"a.bin\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n\
            FILE \"b.bin\" BINARY\nTRACK 02 MODE1/2048\nINDEX 00 00:00:00\nINDEX 01 00:02:00\n\
            TRACK 03 MODE1/2352\nINDEX 01 09:00:00\n";
        let found = read(sheet).unwrap();
        assert_eq!((found.file.as_str(), found.layout), ("b.bin", Layout { start: 150 * 2048, ..Layout::ONLY_DATA }));
        assert_eq!(found.music, [Music { number: 1, file: "a.bin".to_owned(), start: 0, end: None }]);
    }

    #[test]
    fn music_ends_where_the_next_track_starts() {
        // As in BHunter, with what comes before the second track out of the file; then one that has it.
        let sheet = "FILE \"g.bin\" BINARY\n TRACK 01 MODE1/2352\n INDEX 01 00:00:00\n TRACK 02 AUDIO\n PREGAP 00:02:00\n \
            INDEX 01 07:09:00\n TRACK 3 AUDIO\n INDEX 00 08:00:00\n INDEX 01 08:02:00\n TRACK 04 AUDIO\n \
            INDEX 01 09:00:00\nFILE \"h.bin\" BINARY\n TRACK 05 AUDIO\n INDEX 01 00:00:00\n";
        let Sheet { end, music, .. } = read(sheet).unwrap();
        let at = |minutes: u64, seconds: u64| (minutes * 60 + seconds) * 75 * 2352;
        let track = |number, file: &str, start, end| Music { number, file: file.to_owned(), start, end };
        assert_eq!(end, Some(at(7, 9)), "the data");
        assert_eq!(
            music,
            [
                track(2, "g.bin", at(7, 9), Some(at(8, 0))),
                track(3, "g.bin", at(8, 2), Some(at(9, 0))),
                track(4, "g.bin", at(9, 0), None),
                track(5, "h.bin", 0, None),
            ]
        );
    }

    #[test]
    fn what_cannot_be_read_is_told() {
        assert_eq!(read("FILE \"a.bin\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n"), Err(Error::NoData));
        assert_eq!(read(""), Err(Error::NoData));
        assert_eq!(read("FILE a BINARY\nTRACK 01 CDG\n"), Err(Error::Mode("CDG".to_owned())));
        assert_eq!(read("FILE a BINARY\nTRACK 01 MODE1/2352\nINDEX 01 00:60:00\n"), Err(Error::Damaged(3)));
        assert_eq!(read("FILE \"\" BINARY\n"), Err(Error::Damaged(1)));
        assert_eq!(read("FILE a BINARY\nTRACK MODE1/2352\n"), Err(Error::Damaged(2)));
        // Without a file, a track has nowhere to be.
        assert_eq!(read("TRACK 01 MODE1/2048\nINDEX 01 00:00:00\n"), Err(Error::NoData));
    }

    #[test]
    fn times_in_tracks_are_read() {
        assert_eq!(time_in_track(2), (2, 0));
        // BHunter: up to 21 minutes and 50 seconds of the second track.
        assert_eq!(time_in_track(0x0032_1502), (2, (21 * 60 + 50) * 75 * 2352));
        assert_eq!(time_in_track(0x0400_0003), (3, 4 * 2352));
        assert_eq!(track_time(2, (21 * 60 + 50) * 75 * 2352 + 100), 0x0032_1502);
        assert_eq!(track_time(3, 4 * 2352), 0x0400_0003);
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
