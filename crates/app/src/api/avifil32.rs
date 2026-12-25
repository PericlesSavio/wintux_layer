//! `avifil32.dll`: reading the videos of games (`.avi`), a stream of pictures or of sound at a time. The pictures are
//! decompressed by the codecs of `msvfw32`.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use wintux_core::avi::{self, ReadError, Stream};
use wintux_core::bytes::u32_at;

use crate::api::kernel32::{locate_existing, read_path};
use crate::api::wide::{address_of, narrow};
use crate::api::{Export, export, msvfw32};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("AVIFileInfoA", 12, file_info as extern "stdcall" fn(_, _, _) -> _),
        export("AVIStreamAddRef", 4, stream_add_ref as extern "stdcall" fn(_) -> _),
        export("AVIStreamTimeToSample", 8, time_to_sample as extern "stdcall" fn(_, _) -> _),
        export("AVIStreamSampleToTime", 8, sample_to_time as extern "stdcall" fn(_, _) -> _),
        export("AVIFileExit", 0, file_exit as extern "stdcall" fn()),
        export("AVIFileInit", 0, file_init as extern "stdcall" fn()),
        export("AVIFileGetStream", 16, file_stream as extern "stdcall" fn(_, _, _, _) -> _),
        export("AVIFileOpenA", 16, file_open as extern "stdcall" fn(_, _, _, _) -> _),
        export("AVIFileOpenW", 16, file_open_wide as extern "stdcall" fn(_, _, _, _) -> _),
        export("AVIFileRelease", 4, file_release as extern "stdcall" fn(_) -> _),
        export("AVIStreamGetFrame", 8, frame as extern "stdcall" fn(_, _) -> _),
        export("AVIStreamGetFrameClose", 4, frames_close as extern "stdcall" fn(_) -> _),
        export("AVIStreamGetFrameOpen", 8, frames_open as extern "stdcall" fn(_, _) -> _),
        export("AVIStreamInfoW", 12, stream_info_wide as extern "stdcall" fn(_, _, _) -> _),
        export("AVIStreamOpenFromFileW", 24, stream_open_wide as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("AVIStreamStart", 4, stream_start as extern "stdcall" fn(_) -> _),
        export("AVIStreamInfoA", 12, stream_info as extern "stdcall" fn(_, _, _) -> _),
        export("AVIStreamLength", 4, stream_length as extern "stdcall" fn(_) -> _),
        export("AVIStreamOpenFromFileA", 24, stream_open as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("AVIStreamRead", 28, stream_read as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
        export("AVIStreamReadFormat", 16, stream_read_format as extern "stdcall" fn(_, _, _, _) -> _),
        export("AVIStreamRelease", 4, stream_release as extern "stdcall" fn(_) -> _),
    ]
}

const FILE_OPEN: u32 = 0x8004_406D;
const NO_DATA: u32 = 0x8004_4071;
const BUFFER_TOO_SMALL: u32 = 0x8004_4074;
const BAD_PARAMETER: u32 = 0x8004_4066;

/// A whole file and what it has.
type File = Arc<(Vec<u8>, Vec<Stream>)>;

/// A stream that the game opened.
#[derive(Clone)]
struct Open {
    file: File,
    number: usize,
    users: u32,
}

impl Open {
    fn stream(&self) -> &Stream {
        &self.file.1[self.number]
    }
}

/// The streams by the numbers that the game has, which are not addresses: it only gives them back to these functions.
fn streams() -> MutexGuard<'static, (u32, BTreeMap<u32, Open>)> {
    static STREAMS: Mutex<(u32, BTreeMap<u32, Open>)> = Mutex::new((0x5A00_0000, BTreeMap::new()));
    STREAMS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn with_stream<T>(stream: u32, action: impl FnOnce(&Open) -> Result<T, u32>) -> Result<T, u32> {
    streams().1.get(&stream).ok_or(BAD_PARAMETER).and_then(action)
}

fn code(result: Result<(), u32>) -> u32 {
    result.err().unwrap_or(0)
}

/// The files that the game opened, by the numbers that it has, as the streams.
fn files() -> MutexGuard<'static, (u32, BTreeMap<u32, File>)> {
    static FILES: Mutex<(u32, BTreeMap<u32, File>)> = Mutex::new((0x5C00_0000, BTreeMap::new()));
    FILES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The pictures of a stream, decompressed one after the other.
struct Frames {
    open: Open,
    codec: u32,
    /// The picture to decompress next: each one changes the one before it.
    next: u32,
    /// The last picture, in the memory of the game: its format, its colors and its points.
    place: Address,
    colors_end: u32,
}

fn all_frames() -> MutexGuard<'static, (u32, BTreeMap<u32, Frames>)> {
    static FRAMES: Mutex<(u32, BTreeMap<u32, Frames>)> = Mutex::new((0x5D00_0000, BTreeMap::new()));
    FRAMES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Nothing to prepare, or to end.
extern "stdcall" fn file_init() {}

extern "stdcall" fn file_exit() {}

fn read_file(path: Address) -> Result<File, u32> {
    let data = read_path(path).and_then(|path| Ok(locate_existing(&path)?.read()?)).map_err(|_| FILE_OPEN)?;
    let Some(all) = avi::read(&data) else {
        state::get().report.add_not_found("avifil32.dll: a file that is not a video".to_owned());
        return Err(FILE_OPEN);
    };
    Ok(Arc::new((data, all)))
}

/// Gives the program the stream of that kind and number, or of any kind when it is zero.
fn open_stream(file: File, kind: u32, number: u32, to: Address) -> Result<(), u32> {
    let found = file.1.iter().enumerate().filter(|(_, stream)| kind == 0 || stream.kind() == kind);
    let number = found.map(|(index, _)| index).nth(usize::try_from(number).unwrap_or(usize::MAX)).ok_or(NO_DATA)?;
    let mut streams = streams();
    streams.0 += 1;
    let handle = streams.0;
    streams.1.insert(handle, Open { file, number, users: 1 });
    to.write_u32(handle).map_err(|_| BAD_PARAMETER)
}

/// `AVIFileOpenA(to, path, mode, handler)`: only to read.
extern "stdcall" fn file_open(to: Address, path: Address, mode: u32, _handler: u32) -> u32 {
    /// `OF_WRITE`, `OF_READWRITE` and `OF_CREATE`.
    const WRITES: u32 = 0x1 | 0x2 | 0x1000;
    let open = || {
        to.write_u32(0).map_err(|_| BAD_PARAMETER)?;
        if mode & WRITES != 0 {
            state::get().report.add_not_found("avifil32.dll: AVIFileOpen, to write a video".to_owned());
            return Err(FILE_OPEN);
        }
        let file = read_file(path)?;
        let mut files = files();
        files.0 += 1;
        let handle = files.0;
        files.1.insert(handle, file);
        to.write_u32(handle).map_err(|_| BAD_PARAMETER)
    };
    code(open())
}

extern "stdcall" fn file_open_wide(to: Address, path: Address, mode: u32, handler: u32) -> u32 {
    file_open(to, narrow(path).at(), mode, handler)
}

/// What is left of the uses of the file. Its streams go on without it.
extern "stdcall" fn file_release(file: u32) -> u32 {
    files().1.remove(&file);
    0
}

extern "stdcall" fn file_stream(file: u32, to: Address, kind: u32, number: u32) -> u32 {
    let file = files().1.get(&file).cloned().ok_or(BAD_PARAMETER);
    code(file.and_then(|file| {
        to.write_u32(0).map_err(|_| BAD_PARAMETER)?;
        open_stream(file, kind, number, to)
    }))
}

/// Prepares to decompress the pictures of a stream, into the format of the program or, without one, the usual one of
/// the codec. Zero without a codec for them.
extern "stdcall" fn frames_open(stream: u32, wanted: Address) -> u32 {
    /// `AVIGETFRAMEF_BESTDISPLAYFMT`: a number in place of a format.
    const BEST_FOR_SCREEN: u32 = 1;
    /// The colors of 256.
    const MOST_COLORS: u32 = 1024;
    let Ok(open) = with_stream(stream, |open| Ok(open.clone())) else { return 0 };
    if open.stream().kind() != avi::VIDEO {
        return 0;
    }
    let input = address_of(&open.stream().format);
    let has_format = wanted != Address(0) && wanted.0 != BEST_FOR_SCREEN;
    let codec = msvfw32::ic_locate(0, 0, input, if has_format { wanted } else { Address(0) }, 0);
    if codec == 0 {
        return 0;
    }
    let prepare = || {
        let mut format = vec![0u8; (msvfw32::HEADER_SIZE + MOST_COLORS) as usize];
        if has_format {
            let mut header = [0; msvfw32::HEADER_SIZE as usize];
            wanted.read(&mut header).ok()?;
            format[..header.len()].copy_from_slice(&header);
            let colors = header_number(&header, 14) >> 16;
            // The colors, or the masks of each one, are after the header.
            let rest = if colors <= 8 { MOST_COLORS } else { 12 };
            let _ = wanted.after(msvfw32::HEADER_SIZE).and_then(|place| {
                let start = msvfw32::HEADER_SIZE as usize;
                place.read(&mut format[start..start + rest as usize])
            });
        } else {
            let to = u32::try_from(format.as_mut_ptr().expose_provenance()).ok()?;
            let made = msvfw32::ic_send_message(codec, msvfw32::GET_FORMAT, input.0, to);
            if made < 0 {
                return None;
            }
            let mut written = vec![0; format.len()];
            Address(to).read(&mut written).ok()?;
            format = written;
        }
        let [width, height, bits] = [4, 8, 14].map(|at| header_number(&format, at));
        let bits = bits & 0xFFFF;
        let colors_end = msvfw32::HEADER_SIZE + if bits <= 8 { MOST_COLORS } else { 0 };
        let row = width.checked_mul(bits)?.div_ceil(32) * 4;
        let size = row.checked_mul(height.cast_signed().unsigned_abs())?.checked_add(colors_end)?;
        let place = Address(state::get().heaps().take(size).ok()?);
        place.clear(size).ok()?;
        place.write(&format[..colors_end as usize]).ok()?;
        Some(Frames { open, codec, next: 0, place, colors_end })
    };
    let Some(frames) = prepare() else {
        msvfw32::ic_close(codec);
        return 0;
    };
    let mut all = all_frames();
    all.0 += 1;
    let handle = all.0;
    all.1.insert(handle, frames);
    handle
}

fn header_number(format: &[u8], at: u32) -> u32 {
    u32_at(format, at).unwrap_or(0)
}

/// Where the picture is, until the next one takes its place. Zero without one.
extern "stdcall" fn frame(frames: u32, position: i32) -> u32 {
    let mut all = all_frames();
    let Some(frames) = all.1.get_mut(&frames) else { return 0 };
    let Some(position) = u32::try_from(position).ok().filter(|&at| at < frames.open.stream().length()) else {
        return 0;
    };
    if position + 1 < frames.next {
        frames.next = 0;
    }
    let mut input = frames.open.stream().format.clone();
    let Ok(points) = frames.place.after(frames.colors_end) else { return 0 };
    while frames.next <= position {
        let Ok((data, _)) = frames.open.stream().read(&frames.open.file.0, frames.next, 1, u32::MAX) else { return 0 };
        frames.next += 1;
        // A picture without data is the same as the one before.
        if data.is_empty() {
            continue;
        }
        // The size of the data, in the header.
        const SIZE: std::ops::Range<usize> = 20..24;
        if let Some(size) = input.get_mut(SIZE) {
            size.copy_from_slice(&u32::try_from(data.len()).unwrap_or(0).to_le_bytes());
        }
        let (input, data) = (address_of(&input), address_of(&data));
        if msvfw32::ic_decompress(frames.codec, 0, input, data, frames.place, points) != 0 {
            return 0;
        }
    }
    frames.place.0
}

extern "stdcall" fn frames_close(frames: u32) -> u32 {
    let Some(frames) = all_frames().1.remove(&frames) else { return BAD_PARAMETER };
    msvfw32::ic_close(frames.codec);
    state::get().heaps().give_back(frames.place.0);
    0
}

extern "stdcall" fn stream_open_wide(
    to: Address,
    path: Address,
    kind: u32,
    number: u32,
    mode: u32,
    handler: u32,
) -> u32 {
    stream_open(to, narrow(path).at(), kind, number, mode, handler)
}

/// The number of its first picture or piece of sound.
extern "stdcall" fn stream_start(stream: u32) -> i32 {
    let start = with_stream(stream, |open| Ok(header_number(&open.stream().header, 28)));
    start.map_or(-1, |start| start.try_into().unwrap_or(-1))
}

/// `AVISTREAMINFOW`, which has longer characters in the name.
extern "stdcall" fn stream_info_wide(stream: u32, to: Address, size: u32) -> u32 {
    const INFO_SIZE: usize = 204;
    give_info(stream, to, size, INFO_SIZE)
}

/// `AVIStreamOpenFromFileA(to, path, kind, number, mode, handler)`: the stream of that kind and number.
extern "stdcall" fn stream_open(to: Address, path: Address, kind: u32, number: u32, _mode: u32, _handler: u32) -> u32 {
    let open = || {
        to.write_u32(0).map_err(|_| BAD_PARAMETER)?;
        open_stream(read_file(path)?, kind, number, to)
    };
    code(open())
}

/// What is left of the uses of the stream.
extern "stdcall" fn stream_release(stream: u32) -> u32 {
    let mut streams = streams();
    let Some(open) = streams.1.get_mut(&stream) else { return 0 };
    open.users -= 1;
    let users = open.users;
    if users == 0 {
        streams.1.remove(&stream);
    }
    users
}

extern "stdcall" fn stream_length(stream: u32) -> i32 {
    with_stream(stream, |open| Ok(open.stream().length().try_into().unwrap_or(i32::MAX))).unwrap_or(-1)
}

/// `AVISTREAMINFOA`, from the header of the stream: its kind and codec, its rhythm, its length, the size of its
/// pieces and of its pictures. The name is left empty.
extern "stdcall" fn stream_info(stream: u32, to: Address, size: u32) -> u32 {
    const INFO_SIZE: usize = 140;
    give_info(stream, to, size, INFO_SIZE)
}

fn give_info(stream: u32, to: Address, size: u32, whole_size: usize) -> u32 {
    let info = with_stream(stream, |open| {
        let stream = open.stream();
        let header = |at| u32_at(&stream.header, at).unwrap_or(0);
        let [width, height] = [4, 8].map(|at| u32_at(&stream.format, at).unwrap_or(0));
        let height = height.cast_signed().unsigned_abs();
        let rectangle = if stream.kind() == avi::VIDEO { [0, 0, width, height] } else { [0; 4] };
        let mut numbers = vec![header(0), header(4), header(8), 0, header(12)];
        numbers.extend([header(20), header(24), header(28), stream.length(), header(16), header(36), header(40)]);
        numbers.extend([header(44)]);
        numbers.extend(rectangle);
        let mut bytes: Vec<u8> = numbers.iter().flat_map(|number| number.to_le_bytes()).collect();
        bytes.resize(whole_size, 0);
        Ok(bytes)
    });
    code(info.and_then(|bytes| {
        let size = usize::try_from(size).unwrap_or(0).min(whole_size);
        to.write(&bytes[..size]).map_err(|_| BAD_PARAMETER)
    }))
}

/// The format of the stream. Without a place for it, only its size.
extern "stdcall" fn stream_read_format(stream: u32, _position: i32, to: Address, size: Address) -> u32 {
    code(with_stream(stream, |open| {
        let format = &open.stream().format;
        let length = u32::try_from(format.len()).unwrap_or(u32::MAX);
        if to != Address(0) {
            let room = size.read_u32().map_err(|_| BAD_PARAMETER)?.min(length);
            to.write(&format[..room as usize]).map_err(|_| BAD_PARAMETER)?;
        }
        size.write_u32(length).map_err(|_| BAD_PARAMETER)
    }))
}

/// `AVIStreamRead(stream, start, count, to, room, bytes, count_read)`: a frame, or blocks of sound. Without a place
/// for them, only how many bytes they need.
extern "stdcall" fn stream_read(
    stream: u32,
    start: i32,
    count: i32,
    to: Address,
    room: u32,
    bytes: Address,
    read: Address,
) -> u32 {
    /// `AVISTREAMREAD_CONVENIENT`: as much as fits.
    const AS_MUCH_AS_FITS: i32 = -1;
    let result = with_stream(stream, |open| {
        let start = u32::try_from(start).map_err(|_| NO_DATA)?;
        let room = if to == Address(0) { u32::MAX } else { room };
        let count = if count == AS_MUCH_AS_FITS { u32::MAX } else { count.max(0).cast_unsigned() };
        match open.stream().read(&open.file.0, start, count, room) {
            Ok(found) => Ok(found),
            Err(ReadError::NoData) => Err(NO_DATA),
            Err(ReadError::TooSmall(needed)) => {
                if bytes != Address(0) {
                    let _ = bytes.write_u32(needed);
                }
                Err(BUFFER_TOO_SMALL)
            }
        }
    });
    code(result.and_then(|(data, blocks)| {
        if to != Address(0) {
            to.write(&data).map_err(|_| BAD_PARAMETER)?;
        }
        let length = u32::try_from(data.len()).unwrap_or(u32::MAX);
        for (place, number) in [(bytes, length), (read, blocks)] {
            if place != Address(0) {
                place.write_u32(number).map_err(|_| BAD_PARAMETER)?;
            }
        }
        Ok(())
    }))
}

/// `AVIFILEINFOA`: the sizes of the pictures, their rhythm and how many streams there are. The text with the kind of
/// the file is left empty.
extern "stdcall" fn file_info(file: u32, to: Address, size: u32) -> u32 {
    const INFO_SIZE: usize = 108;
    /// Any part of it can be read, and there are pieces of every kind.
    const CAN_READ: u32 = 0x1;
    let info = files().1.get(&file).map(|file| {
        let streams = &file.1;
        let video = streams.iter().find(|stream| stream.kind() == avi::VIDEO);
        let format = |at| video.and_then(|stream| u32_at(&stream.format, at).ok()).unwrap_or(0);
        let header = |at| video.and_then(|stream| u32_at(&stream.header, at).ok()).unwrap_or(0);
        let count = u32::try_from(streams.len()).unwrap_or(0);
        let height = format(8).cast_signed().unsigned_abs();
        let length = video.map_or(0, Stream::length);
        let numbers = [0, 0, CAN_READ, count, header(36), format(4), height, header(20), header(24), length, 0];
        let mut bytes: Vec<u8> = numbers.iter().flat_map(|number: &u32| number.to_le_bytes()).collect();
        bytes.resize(INFO_SIZE, 0);
        bytes
    });
    code(info.ok_or(BAD_PARAMETER).and_then(|bytes| {
        let size = usize::try_from(size).unwrap_or(0).min(INFO_SIZE);
        to.write(&bytes[..size]).map_err(|_| BAD_PARAMETER)
    }))
}

extern "stdcall" fn stream_add_ref(stream: u32) -> u32 {
    streams().1.get_mut(&stream).map_or(0, |open| {
        open.users += 1;
        open.users
    })
}

/// The scale and the rate of a stream: the rate divided by the scale is how many samples there are in a second.
fn rhythm(open: &Open) -> Result<(u64, u64), u32> {
    let header = |at| u32_at(&open.stream().header, at).map(u64::from).unwrap_or(0);
    let (scale, rate) = (header(20), header(24));
    if scale == 0 || rate == 0 { Err(BAD_PARAMETER) } else { Ok((scale, rate)) }
}

/// The sample that is heard or seen at a moment, in milliseconds.
extern "stdcall" fn time_to_sample(stream: u32, time: u32) -> i32 {
    let sample = with_stream(stream, |open| {
        rhythm(open).map(|(scale, rate)| (u64::from(time) * rate + scale * 500) / (scale * 1000))
    });
    sample.ok().and_then(|sample| i32::try_from(sample).ok()).unwrap_or(-1)
}

extern "stdcall" fn sample_to_time(stream: u32, sample: u32) -> i32 {
    let time = with_stream(stream, |open| {
        rhythm(open).map(|(scale, rate)| (u64::from(sample) * scale * 1000 + rate / 2) / rate)
    });
    time.ok().and_then(|time| i32::try_from(time).ok()).unwrap_or(-1)
}
