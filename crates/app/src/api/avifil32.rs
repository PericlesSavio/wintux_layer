//! `avifil32.dll`: reading the videos of games (`.avi`), a stream of pictures or of sound at a time.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use wintux_core::avi::{self, ReadError, Stream};
use wintux_core::bytes::u32_at;

use crate::api::kernel32::{locate_existing, read_path};
use crate::api::{Export, export};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("AVIFileExit", 0, file_exit as extern "stdcall" fn()),
        export("AVIFileInit", 0, file_init as extern "stdcall" fn()),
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

/// A stream that the game opened, with the whole file.
struct Open {
    file: Arc<(Vec<u8>, Vec<Stream>)>,
    number: usize,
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

/// Nothing to prepare, or to end.
extern "stdcall" fn file_init() {}

extern "stdcall" fn file_exit() {}

/// `AVIStreamOpenFromFileA(to, path, kind, number, mode, handler)`: the stream of that kind and number, or of any kind
/// when it is zero.
extern "stdcall" fn stream_open(to: Address, path: Address, kind: u32, number: u32, _mode: u32, _handler: u32) -> u32 {
    let open = || {
        to.write_u32(0).map_err(|_| BAD_PARAMETER)?;
        let data = read_path(path).and_then(|path| Ok(locate_existing(&path)?.read()?)).map_err(|_| FILE_OPEN)?;
        let Some(all) = avi::read(&data) else {
            state::get().report.add_not_found("avifil32.dll: a file that is not a video".to_owned());
            return Err(FILE_OPEN);
        };
        let found = all.iter().enumerate().filter(|(_, stream)| kind == 0 || stream.kind() == kind);
        let number = found.map(|(index, _)| index).nth(usize::try_from(number).unwrap_or(usize::MAX)).ok_or(NO_DATA)?;
        let mut streams = streams();
        streams.0 += 1;
        let handle = streams.0;
        streams.1.insert(handle, Open { file: Arc::new((data, all)), number });
        to.write_u32(handle).map_err(|_| BAD_PARAMETER)
    };
    code(open())
}

/// What is left of the uses of the stream.
extern "stdcall" fn stream_release(stream: u32) -> u32 {
    streams().1.remove(&stream);
    0
}

extern "stdcall" fn stream_length(stream: u32) -> i32 {
    with_stream(stream, |open| Ok(open.stream().length().try_into().unwrap_or(i32::MAX))).unwrap_or(-1)
}

/// `AVISTREAMINFOA`, from the header of the stream: its kind and codec, its rhythm, its length, the size of its
/// pieces and of its pictures. The name is left empty.
extern "stdcall" fn stream_info(stream: u32, to: Address, size: u32) -> u32 {
    const INFO_SIZE: usize = 140;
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
        bytes.resize(INFO_SIZE, 0);
        Ok(bytes)
    });
    code(info.and_then(|bytes| {
        let size = usize::try_from(size).unwrap_or(0).min(INFO_SIZE);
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
