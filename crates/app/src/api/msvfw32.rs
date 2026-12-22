//! `msvfw32.dll`: Video for Windows. Its own codecs decompress the videos of 256 colors: Microsoft Video 1, runs of
//! one color, and points as they are. None is installed for a game to list.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::video::{self, Kind};

use crate::api::error::FALSE;
use crate::api::{Export, export, export_c};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export("ICClose", 4, ic_close as extern "stdcall" fn(_) -> _),
        export_c("ICDecompress", ic_decompress as extern "C" fn(_, _, _, _, _, _) -> _),
        export("ICInfo", 12, ic_info as extern "stdcall" fn(_, _, _) -> _),
        export("ICLocate", 20, ic_locate as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("ICSendMessage", 16, ic_send_message as extern "stdcall" fn(_, _, _, _) -> _),
    ]
}

const OK: i32 = 0;
const UNSUPPORTED: i32 = -1;
const BAD_FORMAT: i32 = -2;
const BAD_HANDLE: i32 = -8;

/// A codec that the game opened, with the last frame, over which the next one is decoded.
struct Decoder {
    kind: Kind,
    width: usize,
    height: usize,
    frame: Vec<u8>,
}

fn decoders() -> MutexGuard<'static, (u32, BTreeMap<u32, Decoder>)> {
    static DECODERS: Mutex<(u32, BTreeMap<u32, Decoder>)> = Mutex::new((0x5B00_0000, BTreeMap::new()));
    DECODERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What matters of a `BITMAPINFOHEADER`: the size, the bits of a point, the compression and the size of the data.
struct Format {
    width: usize,
    height: i32,
    bits: u32,
    compression: u32,
    size: u32,
}

fn read_format(format: Address) -> Option<Format> {
    let [_, width, height, planes_and_bits, compression, size] = format.read_numbers().ok()?;
    let width = usize::try_from(width.cast_signed()).ok().filter(|&width| (1..=4096).contains(&width))?;
    let height = height.cast_signed();
    (1..=4096).contains(&height.unsigned_abs()).then_some(Format {
        width,
        height,
        bits: planes_and_bits >> 16,
        compression,
        size,
    })
}

/// The frames that a codec makes have the size of the ones it receives, and 256 colors.
fn can_make(input: &Format, output: &Format) -> bool {
    output.bits == 8
        && output.compression == 0
        && output.width == input.width
        && output.height.unsigned_abs() == input.height.unsigned_abs()
}

/// Says that no codec is installed.
extern "stdcall" fn ic_info(_kind: u32, _handler: u32, _to: u32) -> i32 {
    FALSE
}

/// `ICLocate(kind, handler, input, output, mode)`: a codec for frames of this format, into that one when it is
/// given. Zero when there is none.
extern "stdcall" fn ic_locate(_kind: u32, _handler: u32, input: Address, output: Address, _mode: u32) -> u32 {
    let Some(format) = read_format(input) else { return 0 };
    let kind = Kind::of(format.compression).filter(|_| format.bits == 8);
    let fits = output == Address(0) || read_format(output).is_some_and(|output| can_make(&format, &output));
    let Some(kind) = kind.filter(|_| fits) else {
        let [a, b, c, d] = format.compression.to_le_bytes().map(char::from);
        let what = format!("msvfw32.dll: a codec for {a}{b}{c}{d} of {} bits, or into the format asked", format.bits);
        state::get().report.add_not_found(what);
        return 0;
    };
    let height = usize::try_from(format.height.unsigned_abs()).unwrap_or(0);
    let frame = vec![0; video::row_size(format.width) * height];
    let mut decoders = decoders();
    decoders.0 += 1;
    let handle = decoders.0;
    decoders.1.insert(handle, Decoder { kind, width: format.width, height, frame });
    handle
}

extern "stdcall" fn ic_close(codec: u32) -> i32 {
    if decoders().1.remove(&codec).is_some() { OK } else { BAD_HANDLE }
}

/// Starting, ending and checking a decompression need nothing. The format of the frames that come out, and their
/// colors, are the ones of the frames that go in, without compression; without a place for them, their size.
extern "stdcall" fn ic_send_message(codec: u32, message: u32, first: u32, second: u32) -> i32 {
    const GET_FORMAT: u32 = 0x400A;
    const QUERY: u32 = 0x400B;
    const BEGIN: u32 = 0x400C;
    const END: u32 = 0x400E;
    const GET_PALETTE: u32 = 0x401E;
    let Some((width, height)) = decoders().1.get(&codec).map(|decoder| (decoder.width, decoder.height)) else {
        return BAD_HANDLE;
    };
    let (input, output) = (Address(first), Address(second));
    match message {
        QUERY | BEGIN | END => OK,
        GET_FORMAT | GET_PALETTE => {
            let Some(colors) = read_colors(input) else { return BAD_FORMAT };
            let count = u32::try_from(colors.len() / 4).unwrap_or(0);
            if output == Address(0) {
                return i32::try_from(HEADER_SIZE as usize + colors.len()).unwrap_or(BAD_FORMAT);
            }
            let image_size = u32::try_from(video::row_size(width) * height).unwrap_or(0);
            let width = u32::try_from(width).unwrap_or(0);
            let height = input.after(8).and_then(Address::read_u32).unwrap_or(0);
            let header = [HEADER_SIZE, width, height, 1 | 8 << 16, 0, image_size, 0, 0, count, 0];
            let written = if message == GET_FORMAT {
                output.write_numbers(&header).and_then(|()| output.after(HEADER_SIZE)?.write(&colors))
            } else {
                output.after(32).and_then(|count_place| count_place.write_u32(count)).and_then(|()| {
                    let size = output.read_u32()?;
                    output.after(size)?.write(&colors)
                })
            };
            if written.is_err() { BAD_FORMAT } else { OK }
        }
        _ => {
            state::get().report.add_not_found(format!("msvfw32.dll: ICSendMessage with the message {message:#x}"));
            UNSUPPORTED
        }
    }
}

/// `BITMAPINFOHEADER`.
const HEADER_SIZE: u32 = 40;

/// The colors after a `BITMAPINFOHEADER`: as many as it says, or all 256.
fn read_colors(format: Address) -> Option<Vec<u8>> {
    let size = format.read_u32().ok()?;
    let count = format.after(32).and_then(Address::read_u32).ok()?;
    let count = if count == 0 || count > 256 { 256 } else { count };
    let mut colors = vec![0; usize::try_from(count).ok()? * 4];
    format.after(size).and_then(|place| place.read(&mut colors)).ok()?;
    Some(colors)
}

/// `ICDecompress(codec, flags, input format, data, output format, points)`. The frame goes to the points from the
/// bottom row, or from the top one when the height of the output is negative.
extern "C" fn ic_decompress(
    codec: u32,
    _flags: u32,
    input: Address,
    data: Address,
    output: Address,
    to: Address,
) -> i32 {
    let (Some(input), Some(output)) = (read_format(input), read_format(output)) else { return BAD_FORMAT };
    if !can_make(&input, &output) {
        return BAD_FORMAT;
    }
    let mut decoders = decoders();
    let Some(decoder) = decoders.1.get_mut(&codec) else { return BAD_HANDLE };
    let row = video::row_size(decoder.width);
    // Without compression, the size may be left at zero.
    let size = if input.size == 0 { row * decoder.height } else { usize::try_from(input.size).unwrap_or(0) };
    let mut bytes = vec![0; size];
    if data.read(&mut bytes).is_err() {
        return BAD_FORMAT;
    }
    video::decode(decoder.kind, &bytes, decoder.width, decoder.height, &mut decoder.frame);
    let rows = decoder.frame.chunks(row);
    let written = if output.height < 0 {
        let row = u32::try_from(row).unwrap_or(u32::MAX);
        rows.rev().zip(0..).try_for_each(|(points, index)| to.after(index * row)?.write(points))
    } else {
        to.write(&decoder.frame)
    };
    if written.is_err() { BAD_FORMAT } else { OK }
}
