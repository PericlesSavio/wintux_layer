//! Plays a video as games do: reads its frames and its sound, and has the codec of Windows decompress the frames.
//! Expects `movie.avi`: two frames of 8 by 4 points in Microsoft Video 1, the second one only changing its right
//! half, and the sound "abc".

#![no_std]
#![no_main]

mod windows;
use core::ptr::{null, null_mut};
use windows::*;

#[link(name = "avifil32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn AVIFileInit();
    fn AVIFileExit();
    fn AVIStreamOpenFromFileA(to: *mut u32, path: *const i8, kind: u32, number: i32, mode: u32, handler: u32) -> u32;
    fn AVIStreamInfoA(stream: u32, to: *mut [u32; 35], size: u32) -> u32;
    fn AVIStreamLength(stream: u32) -> i32;
    fn AVIStreamReadFormat(stream: u32, position: i32, to: *mut u8, size: *mut i32) -> u32;
    fn AVIStreamRead(
        stream: u32,
        start: i32,
        count: i32,
        to: *mut u8,
        room: i32,
        bytes: *mut i32,
        read: *mut i32,
    ) -> u32;
    fn AVIStreamRelease(stream: u32) -> u32;
    fn AVIFileOpenW(to: *mut u32, path: *const u16, mode: u32, handler: u32) -> u32;
    fn AVIFileGetStream(file: u32, to: *mut u32, kind: u32, number: i32) -> u32;
    fn AVIFileRelease(file: u32) -> u32;
    fn AVIStreamInfoW(stream: u32, to: *mut [u32; 51], size: u32) -> u32;
    fn AVIStreamStart(stream: u32) -> i32;
    fn AVIStreamGetFrameOpen(stream: u32, format: u32) -> u32;
    fn AVIStreamGetFrame(frames: u32, position: i32) -> *const [u8; 1096];
    fn AVIStreamGetFrameClose(frames: u32) -> u32;
}

#[link(name = "msvfw32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn ICLocate(kind: u32, handler: u32, input: *const u8, output: *const u8, mode: u32) -> u32;
    fn ICSendMessage(codec: u32, message: u32, first: *const u8, second: *mut u8) -> i32;
    fn ICClose(codec: u32) -> i32;
}

#[link(name = "msvfw32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "C" {
    fn ICDecompress(codec: u32, flags: u32, input: *const u8, data: *const u8, output: *const u8, to: *mut u8) -> u32;
}

const fn name(text: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*text)
}

/// The format of the frames, and its colors.
static mut FORMAT: [u8; 1064] = [0; 1064];
static mut OUTPUT: [u8; 1064] = [0; 1064];

fn number_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// A frame of one color, in 16 bits with the bits of each color told by the format, and in 24.
fn cinepak() {
    // One strip: the first square of the book has light 128 and red 32 above it; then two blocks of it.
    let frame: [u8; 49] = [
        0, 0, 0, 49, 0, 8, 0, 4, 0, 1, // the frame
        0x10, 0, 0, 39, 0, 0, 0, 0, 0, 4, 0, 8, // the strip
        0x22, 0, 0, 10, 128, 128, 128, 128, 0, 16, // the book
        0x32, 0, 0, 6, 0, 0, // the blocks
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    let input = [40u32, 8, 4, 1 | 24 << 16, name(b"cvid"), 49, 0, 0, 0, 0];
    let output = [40u32, 8, 4, 1 | 16 << 16, 3, 64, 0, 0, 0, 0, 0xF800, 0x7E0, 0x1F];
    let indexed = [40u32, 8, 4, 1 | 8 << 16, 0, 32, 0, 0, 0, 0];
    let mut points = [0u16; 32];
    let mut plain = [0u32; 10];
    // SAFETY: every pointer is valid during its call.
    unsafe {
        let (input, output) = (input.as_ptr().cast(), output.as_ptr().cast());
        check("not in 256 colors", ICLocate(name(b"vidc"), 0, input, indexed.as_ptr().cast(), 2) == 0);
        let codec = ICLocate(name(b"vidc"), name(b"cvid"), input, output, 2);
        check("cinepak", codec != 0 && ICSendMessage(codec, 0x400C, input, null_mut()) == 0);
        let done = ICDecompress(codec, 0, input, frame.as_ptr(), output, points.as_mut_ptr().cast());
        check("its frame", done == 0 && points == [20 << 11 | 28 << 5 | 16; 32]);
        check("in 24 bits", ICSendMessage(codec, 0x400A, input, plain.as_mut_ptr().cast()) == 0);
        check("without compression", plain[3] == 1 | 24 << 16 && plain[4] == 0 && plain[5] == 96);
        check("closed", ICClose(codec) == 0);
    }
}

/// The whole frames, decompressed by Windows, in any order.
fn whole_frames() {
    let mut path = [0; 10];
    "movie.avi".encode_utf16().zip(&mut path).for_each(|(unit, place)| *place = unit);
    let (mut file, mut stream, mut info) = (0, 0, [0; 51]);
    // SAFETY: every pointer is valid during its call.
    unsafe {
        check("not to write", AVIFileOpenW(&mut file, path.as_ptr(), 1, 0) != 0 && file == 0);
        check("file", AVIFileOpenW(&mut file, path.as_ptr(), 0, 0) == 0 && file != 0);
        check("no second one", AVIFileGetStream(file, &mut stream, name(b"vids"), 1) != 0);
        check("its pictures", AVIFileGetStream(file, &mut stream, name(b"vids"), 0) == 0);
        AVIFileRelease(file);
        check("its info", AVIStreamInfoW(stream, &mut info, 204) == 0 && info[1] == name(b"CRAM"));
        check("starts at", AVIStreamStart(stream) == 0);
        let frames = AVIStreamGetFrameOpen(stream, 0);
        check("ready", frames != 0);
        for (position, right) in [(1, 7), (0, 6), (1, 7), (1, 7)] {
            let frame = AVIStreamGetFrame(frames, position);
            check("whole frame", !frame.is_null());
            let frame = frame.read();
            check("its header", number_at(&frame, 4) == 8 && frame[40 + 5 * 4..40 + 6 * 4] == [1, 2, 3, 0]);
            check("its points", frame[1064..1068] == [5; 4] && frame[1068..1072] == [right; 4]);
        }
        check("after the last", AVIStreamGetFrame(frames, 2).is_null());
        check("closed frames", AVIStreamGetFrameClose(frames) == 0 && AVIStreamGetFrame(frames, 0).is_null());
        AVIStreamRelease(stream);
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during its call, and one thread uses the statics.
    unsafe {
        let (format, output) = (&mut *(&raw mut FORMAT), &mut *(&raw mut OUTPUT));
        AVIFileInit();
        let mut stream = 0;
        let path = c"movie.avi".as_ptr();
        check(
            "no such file",
            AVIStreamOpenFromFileA(&mut stream, c"none.avi".as_ptr(), 0, 0, 0, 0) != 0 && stream == 0,
        );
        check("pictures", AVIStreamOpenFromFileA(&mut stream, path, name(b"vids"), 0, 0, 0) == 0 && stream != 0);
        check("frames", AVIStreamLength(stream) == 2);
        let mut info = [0; 35];
        check("info", AVIStreamInfoA(stream, &mut info, 140) == 0);
        check("kind and codec", info[0] == name(b"vids") && info[1] == name(b"CRAM") && info[8] == 2);
        check("rectangle", info[13..17] == [0, 0, 8, 4]);
        let mut size = 0;
        check("size of the format", AVIStreamReadFormat(stream, 0, null_mut(), &mut size) == 0 && size == 1064);
        check("format", AVIStreamReadFormat(stream, 0, format.as_mut_ptr(), &mut size) == 0);
        check("its colors", format[40 + 5 * 4..40 + 6 * 4] == [1, 2, 3, 0]);

        let codec = ICLocate(name(b"vidc"), 0, format.as_ptr(), null(), 2);
        check("codec", codec != 0);
        check("size of what comes out", ICSendMessage(codec, 0x400A, format.as_ptr(), null_mut()) == 1064);
        check("what comes out", ICSendMessage(codec, 0x400A, format.as_ptr(), output.as_mut_ptr()) == 0);
        check("in 256 colors", number_at(output, 12) == 1 | 8 << 16 && number_at(output, 16) == 0);
        check("with the colors", output[40 + 5 * 4..40 + 6 * 4] == [1, 2, 3, 0]);
        check("begin", ICSendMessage(codec, 0x400C, format.as_ptr(), output.as_mut_ptr()) == 0);

        let mut data = [0u8; 16];
        let mut points = [0u8; 32];
        for (frame, right) in [(0, 6), (1, 7)] {
            let (mut bytes, mut read) = (0, 0);
            let done = AVIStreamRead(stream, frame, 1, data.as_mut_ptr(), 16, &mut bytes, &mut read);
            check("frame", done == 0 && bytes == 4 && read == 1);
            format[20..24].copy_from_slice(&(bytes as u32).to_le_bytes());
            check(
                "decompress",
                ICDecompress(codec, 0, format.as_ptr(), data.as_ptr(), output.as_ptr(), points.as_mut_ptr()) == 0,
            );
            check("left stays", points[..4] == [5; 4] && points[24..28] == [5; 4]);
            check("right changes", points[4..8] == [right; 4] && points[28..32] == [right; 4]);
        }
        let mut bytes = 0;
        check("past the end", AVIStreamRead(stream, 2, 1, data.as_mut_ptr(), 16, &mut bytes, null_mut()) != 0);
        check("too small", AVIStreamRead(stream, 0, 1, data.as_mut_ptr(), 3, &mut bytes, null_mut()) == 0x8004_4074);
        check("close", ICClose(codec) == 0 && ICClose(codec) != 0);
        AVIStreamRelease(stream);

        check("sound", AVIStreamOpenFromFileA(&mut stream, path, name(b"auds"), 0, 0, 0) == 0);
        check("its length", AVIStreamLength(stream) == 3);
        let (mut bytes, mut read) = (0, 0);
        check("all of it", AVIStreamRead(stream, 0, -1, data.as_mut_ptr(), 16, &mut bytes, &mut read) == 0);
        check("abc", data[..3] == *b"abc" && bytes == 3 && read == 3);
        AVIStreamRelease(stream);
        check("no third stream", AVIStreamOpenFromFileA(&mut stream, path, 0, 2, 0, 0) != 0);
        whole_frames();
        AVIFileExit();
        cinepak();
    }
    print(b"ok");
    finish(0)
}
