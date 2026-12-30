//! `msvfw32.dll`: Video for Windows. Its own codecs decompress the videos of 256 colors: Microsoft Video 1, runs of
//! one color, and points as they are; and Cinepak and Windows Media Video 9 the ones of more colors. None is installed
//! for a game to list.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::cinepak;
use wintux_core::indeo3;
use wintux_core::indeo4;
use wintux_core::truemotion1;
use wintux_core::video::{self, Kind};
use wintux_core::wmv9;

use crate::api::error::FALSE;
use crate::api::{Export, export, export_c};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![
        export_c("MCIWndCreateA", mci_window as extern "C" fn(_, _, _, _) -> _),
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
    width: usize,
    height: usize,
    codec: Codec,
}

enum Codec {
    /// 256 colors, and the points from the bottom row.
    Indexed(Kind, Vec<u8>),
    Cinepak(cinepak::Decoder),
    /// Microsoft Video 1 of 16 bits.
    Video1(Vec<cinepak::Color>),
    Indeo3(indeo3::Decoder),
    Indeo4(Box<indeo4::Decoder>),
    Wmv9(Box<wmv9::Decoder>),
    TrueMotion1(truemotion1::Decoder),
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

/// The frames that a codec makes have the size of the ones it receives; in 256 colors, or in more for the codecs of more colors.
fn can_make(input: &Format, output: &Format) -> bool {
    let is_known = if has_more_colors(input) {
        matches!((output.bits, output.compression), (16 | 24 | 32, 0) | (16 | 32, BIT_FIELDS))
    } else {
        output.bits == 8 && output.compression == 0
    };
    is_known && output.width == input.width && output.height.unsigned_abs() == input.height.unsigned_abs()
}

/// The format says itself where the bits of each color are.
const BIT_FIELDS: u32 = 3;

fn is_named(format: &Format, name: &[u8; 4]) -> bool {
    format.compression.to_le_bytes().eq_ignore_ascii_case(name)
}

/// Whether its codec makes more than 256 colors.
fn has_more_colors(format: &Format) -> bool {
    is_named(format, b"cvid")
        || is_named(format, b"wmv3")
        || is_video1_of_16_bits(format)
        || is_indeo3(format)
        || is_named(format, b"iv41")
        || is_truemotion1(format)
}

fn is_video1_of_16_bits(format: &Format) -> bool {
    format.bits == 16 && [b"cram", b"msvc", b"wham"].iter().any(|name| is_named(format, name))
}

fn is_indeo3(format: &Format) -> bool {
    is_named(format, b"iv31") || is_named(format, b"iv32")
}

/// Duck and Horizons sold the same codec with their names.
fn is_truemotion1(format: &Format) -> bool {
    is_named(format, b"duck") || is_named(format, b"pvez")
}

/// The bits of red, green and blue in a point.
fn read_masks(address: Address, format: &Format) -> Option<[u32; 3]> {
    match (format.compression, format.bits) {
        (BIT_FIELDS, _) => address.after(HEADER_SIZE).and_then(Address::read_numbers).ok(),
        (_, 16) => Some([0x7C00, 0x3E0, 0x1F]),
        _ => Some([0xFF_0000, 0xFF00, 0xFF]),
    }
}

/// Says that no codec is installed.
extern "stdcall" fn ic_info(_kind: u32, _handler: u32, _to: u32) -> i32 {
    FALSE
}

/// `ICLocate(kind, handler, input, output, mode)`: a codec for frames of this format, into that one when it is
/// given. Zero when there is none.
pub extern "stdcall" fn ic_locate(_kind: u32, _handler: u32, input: Address, output: Address, _mode: u32) -> u32 {
    let Some(format) = read_format(input) else { return 0 };
    let height = usize::try_from(format.height.unsigned_abs()).unwrap_or(0);
    let codec = if is_named(&format, b"cvid") {
        Some(Codec::Cinepak(cinepak::Decoder::new(format.width, height)))
    } else if is_named(&format, b"wmv3") {
        let features = input.after(HEADER_SIZE).and_then(Address::read_u32).ok();
        let decoder = features.and_then(|features| wmv9::Decoder::new(format.width, height, features.to_le_bytes()));
        decoder.map(|decoder| Codec::Wmv9(Box::new(decoder)))
    } else if is_video1_of_16_bits(&format) {
        Some(Codec::Video1(vec![[0; 3]; format.width * height]))
    } else if is_indeo3(&format) {
        indeo3::Decoder::new(format.width, height).map(Codec::Indeo3)
    } else if is_named(&format, b"iv41") {
        indeo4::Decoder::new(format.width, height).map(|decoder| Codec::Indeo4(Box::new(decoder)))
    } else if is_truemotion1(&format) {
        truemotion1::Decoder::new(format.width, height).map(Codec::TrueMotion1)
    } else {
        let frame = || vec![0; video::row_size(format.width) * height];
        Kind::of(format.compression).filter(|_| format.bits == 8).map(|kind| Codec::Indexed(kind, frame()))
    };
    let fits = output == Address(0) || read_format(output).is_some_and(|output| can_make(&format, &output));
    let Some(codec) = codec.filter(|_| fits) else {
        let [a, b, c, d] = format.compression.to_le_bytes().map(char::from);
        let what = format!("msvfw32.dll: a codec for {a}{b}{c}{d} of {} bits, or into the format asked", format.bits);
        state::get().report.add_not_found(what);
        return 0;
    };
    let mut decoders = decoders();
    decoders.0 += 1;
    let handle = decoders.0;
    decoders.1.insert(handle, Decoder { width: format.width, height, codec });
    handle
}

pub extern "stdcall" fn ic_close(codec: u32) -> i32 {
    if decoders().1.remove(&codec).is_some() { OK } else { BAD_HANDLE }
}

/// Starting, ending and checking a decompression need nothing. The format of the frames that come out, and their
/// colors, are the ones of the frames that go in, without compression; without a place for them, their size. The
/// frames of more colors come out in 24 bits, and the ones of Video 1 in 16, as they were made.
pub extern "stdcall" fn ic_send_message(codec: u32, message: u32, first: u32, second: u32) -> i32 {
    const QUERY: u32 = 0x400B;
    const BEGIN: u32 = 0x400C;
    const END: u32 = 0x400E;
    const GET_PALETTE: u32 = 0x401E;
    let find = |decoder: &Decoder| {
        let bytes = match decoder.codec {
            Codec::Indexed(..) => 1,
            Codec::Video1(_) => 2,
            _ => 3,
        };
        (decoder.width, decoder.height, bytes)
    };
    let Some((width, height, bytes)) = decoders().1.get(&codec).map(find) else { return BAD_HANDLE };
    let (input, output) = (Address(first), Address(second));
    let has_more_colors = bytes > 1;
    match message {
        QUERY | BEGIN | END => OK,
        GET_FORMAT if has_more_colors => {
            if output == Address(0) {
                return HEADER_SIZE.cast_signed();
            }
            let image_size = u32::try_from(cinepak::row_size(width, bytes) * height).unwrap_or(0);
            let width = u32::try_from(width).unwrap_or(0);
            let height = input.after(8).and_then(Address::read_u32).unwrap_or(0);
            let bits = if bytes == 2 { 16 } else { 24 };
            let header = [HEADER_SIZE, width, height, 1 | bits << 16, 0, image_size, 0, 0, 0, 0];
            if output.write_numbers(&header).is_err() { BAD_FORMAT } else { OK }
        }
        GET_FORMAT | GET_PALETTE if !has_more_colors => {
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

/// `ICM_DECOMPRESS_GET_FORMAT`.
pub const GET_FORMAT: u32 = 0x400A;

/// `BITMAPINFOHEADER`.
pub const HEADER_SIZE: u32 = 40;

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
pub extern "C" fn ic_decompress(
    codec: u32,
    _flags: u32,
    input: Address,
    data: Address,
    output: Address,
    to: Address,
) -> i32 {
    let (Some(input), Some(format)) = (read_format(input), read_format(output)) else { return BAD_FORMAT };
    let Some(masks) = read_masks(output, &format).filter(|_| can_make(&input, &format)) else { return BAD_FORMAT };
    let mut decoders = decoders();
    let Some(decoder) = decoders.1.get_mut(&codec) else { return BAD_HANDLE };
    // Without compression, the size may be left at zero.
    let whole = video::row_size(decoder.width) * decoder.height;
    let size = if input.size == 0 { whole } else { usize::try_from(input.size).unwrap_or(0) };
    let mut bytes = vec![0; size];
    if data.read(&mut bytes).is_err() {
        return BAD_FORMAT;
    }
    let width = decoder.width;
    let to_rows = |points: &[cinepak::Color]| {
        cinepak::rows(points, width, usize::try_from(format.bits / 8).unwrap_or(0), masks).rev().collect()
    };
    // From the bottom row.
    let mut rows: Vec<Vec<u8>> = match &mut decoder.codec {
        Codec::Indexed(kind, frame) => {
            video::decode(*kind, &bytes, decoder.width, decoder.height, frame);
            frame.chunks(video::row_size(decoder.width)).map(<[u8]>::to_vec).collect()
        }
        Codec::Cinepak(codec) => {
            codec.decode(&bytes);
            to_rows(codec.points())
        }
        Codec::Video1(points) => {
            video::video1_of_16_bits(&bytes, width, decoder.height, points);
            to_rows(points)
        }
        Codec::Indeo3(codec) => {
            codec.decode(&bytes);
            to_rows(&codec.points())
        }
        Codec::Indeo4(codec) => {
            codec.decode(&bytes);
            to_rows(&codec.points())
        }
        Codec::Wmv9(codec) => {
            codec.decode(&bytes);
            to_rows(&codec.points())
        }
        Codec::TrueMotion1(codec) => {
            codec.decode(&bytes);
            to_rows(&codec.points())
        }
    };
    if format.height < 0 {
        rows.reverse();
    }
    if to.write(&rows.concat()).is_err() { BAD_FORMAT } else { OK }
}

/// The window that plays a film by itself is not made: games go on without the film. The ones that ask that window
/// whether the film is over, without seeing that there is none, are told that it is, in `SendMessageA`.
extern "C" fn mci_window(_parent: u32, _module: u32, _style: u32, path: Address) -> u32 {
    let path = path.read_text(260).ok().flatten().unwrap_or_default();
    let path = wintux_core::text::decode(&path);
    state::get().report.add_not_found(format!("msvfw32.dll: MCIWndCreateA, to play {path:?}"));
    0
}
