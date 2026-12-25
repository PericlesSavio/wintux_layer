//! Files and folders, from Linux or from inside the image of a disc: the game does not see the difference.

#![deny(unsafe_code)]

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use wintux_core::cue::{self, Layout};
use wintux_core::iso::{self, Content};

/// The image of a disc.
#[derive(Debug)]
pub struct Image {
    file: Arc<Sectors>,
    pub contents: iso::Disc,
    /// The sectors of its data track.
    pub sectors: u64,
    /// Only a sheet tells where the music is.
    pub music: Vec<Music>,
}

/// A track of music of the disc, in the file where it is.
#[derive(Debug)]
pub struct Music {
    pub number: u8,
    pub file: File,
    /// Where it starts and ends in the file, in bytes.
    pub start: u64,
    pub end: u64,
}

impl Image {
    /// An image `.iso`, a copy `.bin` with whole sectors, or the sheet `.cue` that says where its data is.
    pub fn open(path: &Path) -> Result<Self, iso::Error> {
        let is_sheet = path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("cue"));
        let (file, music) = if is_sheet { Sectors::of_sheet(path)? } else { (Sectors::of_file(path)?, Vec::new()) };
        let contents = iso::Disc::read(|start, size| {
            let mut data = vec![0; size as usize];
            let mut done = 0;
            while done < data.len() {
                match file.read_at(&mut data[done..], start + done as u64)? {
                    0 => break,
                    count => done += count,
                }
            }
            data.truncate(done);
            Ok(data)
        })?;
        Ok(Self { sectors: file.count, file: Arc::new(file), contents, music })
    }
}

/// The data of a disc, in the file where its sectors are.
#[derive(Debug)]
pub struct Sectors {
    file: File,
    layout: Layout,
    count: u64,
}

impl Sectors {
    fn new(file: File, layout: Layout, end: Option<u64>) -> Result<Self, iso::Error> {
        let end = end.map_or_else(|| file.metadata().map(|data| data.len()), Ok).map_err(iso::Error::Unreadable)?;
        Ok(Self { file, layout, count: end.saturating_sub(layout.start) / u64::from(layout.size) })
    }

    fn of_file(path: &Path) -> Result<Self, iso::Error> {
        let file = File::open(path).map_err(iso::Error::Unreadable)?;
        let mut start = [0; 16];
        let count = file.read_at(&mut start, 0).map_err(iso::Error::Unreadable)?;
        Self::new(file, Layout::of(&start[..count]), None)
    }

    /// The files are in the folder of the sheet. A track of music whose file cannot be opened is left out.
    fn of_sheet(path: &Path) -> Result<(Self, Vec<Music>), iso::Error> {
        let text = fs::read(path).map_err(iso::Error::Unreadable)?;
        let sheet = cue::read(&String::from_utf8_lossy(&text)).map_err(iso::Error::Sheet)?;
        let folder = path.parent().unwrap_or(Path::new("."));
        let file = open_beside(folder, &sheet.file).map_err(iso::Error::Unreadable)?;
        let music = sheet.music.iter().filter_map(|track| {
            let file = open_beside(folder, &track.file).inspect_err(|error| eprintln!("wintux: {error}")).ok()?;
            let end = track.end.or_else(|| file.metadata().ok().map(|data| data.len()))?;
            Some(Music { number: track.number, file, start: track.start, end })
        });
        Ok((Self::new(file, sheet.layout, sheet.end)?, music.collect()))
    }

    /// Reads from a position of the data, at most up to the end of its sector.
    fn read_at(&self, data: &mut [u8], position: u64) -> io::Result<usize> {
        let (at, left) = self.layout.place(position);
        let wanted = data.len().min(left as usize);
        self.file.read_at(&mut data[..wanted], at)
    }
}

/// A file named by a sheet, which may come from Windows, where case does not matter.
fn open_beside(folder: &Path, name: &str) -> io::Result<File> {
    let name = name.replace('\\', "/");
    let mut file = folder.join(&name);
    if !file.exists()
        && let Ok(entries) = fs::read_dir(folder)
    {
        let same = entries
            .flatten()
            .find(|entry| entry.file_name().to_str().is_some_and(|found| found.eq_ignore_ascii_case(&name)));
        file = same.map_or(file, |entry| entry.path());
    }
    File::open(&file).map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", file.display())))
}

/// A file or folder that exists.
#[derive(Clone, Debug)]
pub enum Item {
    Linux(PathBuf),
    /// By its number in the image.
    Disc(Arc<Image>, usize),
}

/// What the game may ask about a file or folder.
#[derive(Debug)]
pub struct Details {
    pub is_folder: bool,
    pub is_read_only: bool,
    pub size: u64,
    pub created: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
    pub modified: Option<SystemTime>,
}

impl Details {
    fn of(metadata: &fs::Metadata) -> Self {
        let modified = metadata.modified().ok();
        Self {
            is_folder: metadata.is_dir(),
            is_read_only: metadata.permissions().readonly(),
            size: metadata.len(),
            created: metadata.created().ok().or(modified),
            accessed: metadata.accessed().ok().or(modified),
            modified,
        }
    }
}

fn disc_time(seconds: u64) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
}

impl Item {
    pub fn is_folder(&self) -> bool {
        match self {
            Self::Linux(path) => path.is_dir(),
            Self::Disc(image, number) => matches!(image.contents.entry(*number).content, Content::Folder(_)),
        }
    }

    pub fn details(&self) -> io::Result<Details> {
        match self {
            Self::Linux(path) => Ok(Details::of(&fs::metadata(path)?)),
            Self::Disc(image, number) => {
                let entry = image.contents.entry(*number);
                let time = disc_time(entry.modified);
                let (is_folder, size) = match entry.content {
                    Content::Folder(_) => (true, 0),
                    Content::File { size, .. } => (false, size.into()),
                };
                Ok(Details { is_folder, is_read_only: true, size, created: time, accessed: time, modified: time })
            }
        }
    }

    /// What is in a folder, with the names. One that is not valid text cannot be told to the game, and is left out.
    pub fn list(&self) -> io::Result<Vec<(String, Self)>> {
        match self {
            Self::Linux(path) => {
                let mut list = Vec::new();
                for entry in fs::read_dir(path)? {
                    let entry = entry?;
                    if let Ok(name) = entry.file_name().into_string() {
                        list.push((name, Self::Linux(entry.path())));
                    }
                }
                Ok(list)
            }
            Self::Disc(image, number) => match &image.contents.entry(*number).content {
                Content::Folder(inside) => Ok(inside
                    .iter()
                    .map(|&number| (image.contents.entry(number).name.clone(), Self::Disc(Arc::clone(image), number)))
                    .collect()),
                Content::File { .. } => Err(io::ErrorKind::NotADirectory.into()),
            },
        }
    }

    /// Opens a file to read and, if wanted, also to write.
    pub fn open(&self, write: bool) -> io::Result<OpenFile> {
        match self {
            Self::Linux(path) => Ok(OpenFile::Linux(File::options().read(true).write(write).open(path)?)),
            Self::Disc(..) if write => Err(io::ErrorKind::ReadOnlyFilesystem.into()),
            Self::Disc(image, number) => match image.contents.entry(*number) {
                &iso::Entry { content: Content::File { start, size }, modified, .. } => Ok(OpenFile::Disc {
                    image: Arc::clone(&image.file),
                    start,
                    size,
                    modified: disc_time(modified),
                    position: Mutex::new(0),
                }),
                _ => Err(io::ErrorKind::IsADirectory.into()),
            },
        }
    }

    pub fn read(&self) -> io::Result<Vec<u8>> {
        let mut data = Vec::new();
        (&self.open(false)?).read_to_end(&mut data)?;
        Ok(data)
    }
}

/// A file that can be seen in memory, up to a size.
pub struct Mapping {
    pub file: Arc<OpenFile>,
    pub size: u64,
    /// Whether what is written in the memory goes to the file.
    pub is_writable: bool,
}

#[derive(Debug)]
pub enum OpenFile {
    Linux(File),
    /// A part of the image. Each open file has its own position in it.
    Disc {
        image: Arc<Sectors>,
        start: u64,
        size: u32,
        modified: Option<SystemTime>,
        position: Mutex<u64>,
    },
}

impl OpenFile {
    /// Reads from a place, without moving the position of the file. Returns how much there was.
    pub fn read_at(&self, data: &mut [u8], offset: u64) -> io::Result<usize> {
        let mut done = 0;
        while done < data.len() {
            let count = match self {
                Self::Linux(file) => file.read_at(&mut data[done..], offset + done as u64)?,
                Self::Disc { image, start, size, .. } => {
                    let left = u64::from(*size).saturating_sub(offset + done as u64);
                    let wanted = (data.len() - done).min(usize::try_from(left).unwrap_or(usize::MAX));
                    if wanted == 0 {
                        break;
                    }
                    image.read_at(&mut data[done..done + wanted], start + offset + done as u64)?
                }
            };
            if count == 0 {
                break;
            }
            done += count;
        }
        Ok(done)
    }

    pub fn size(&self) -> io::Result<u64> {
        match self {
            Self::Linux(file) => Ok(file.metadata()?.len()),
            Self::Disc { size, .. } => Ok((*size).into()),
        }
    }

    /// What the game may ask about the file, with the number that Linux gives it, which stays the same while it exists.
    pub fn details(&self) -> io::Result<(Details, u64)> {
        match self {
            Self::Linux(file) => {
                let metadata = file.metadata()?;
                Ok((Details::of(&metadata), std::os::unix::fs::MetadataExt::ino(&metadata)))
            }
            &Self::Disc { start, size, modified, .. } => {
                let details = Details {
                    is_folder: false,
                    is_read_only: true,
                    size: size.into(),
                    created: modified,
                    accessed: modified,
                    modified,
                };
                Ok((details, start))
            }
        }
    }
}

fn lock(position: &Mutex<u64>) -> MutexGuard<'_, u64> {
    position.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Read for &OpenFile {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        match self {
            OpenFile::Linux(file) => { file }.read(data),
            OpenFile::Disc { image, start, size, position, .. } => {
                let mut position = lock(position);
                let left = u64::from(*size).saturating_sub(*position);
                let wanted = data.len().min(usize::try_from(left).unwrap_or(usize::MAX));
                if wanted == 0 {
                    return Ok(0);
                }
                let count = image.read_at(&mut data[..wanted], start + *position)?;
                if count == 0 {
                    // The image ends before the file does.
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                *position += count as u64;
                Ok(count)
            }
        }
    }
}

impl Write for &OpenFile {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match self {
            OpenFile::Linux(file) => { file }.write(data),
            OpenFile::Disc { .. } => Err(io::ErrorKind::PermissionDenied.into()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            OpenFile::Linux(file) => { file }.flush(),
            OpenFile::Disc { .. } => Ok(()),
        }
    }
}

impl Seek for &OpenFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        match self {
            OpenFile::Linux(file) => { file }.seek(to),
            OpenFile::Disc { size, position, .. } => {
                let mut position = lock(position);
                let new = match to {
                    SeekFrom::Start(new) => Some(new),
                    SeekFrom::Current(distance) => position.checked_add_signed(distance),
                    SeekFrom::End(distance) => u64::from(*size).checked_add_signed(distance),
                };
                *position = new.ok_or(io::ErrorKind::InvalidInput)?;
                Ok(*position)
            }
        }
    }
}
