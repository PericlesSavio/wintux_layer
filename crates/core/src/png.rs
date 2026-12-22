//! Writes PNG files, without compression.

use crate::pixels::Picture;

/// Largest piece of data that the format takes without compression.
const MAX_STORED: usize = 0xFFFF;

pub fn encode(picture: &Picture) -> Vec<u8> {
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend(picture.width.to_be_bytes());
    header.extend(picture.height.to_be_bytes());
    // 8 bits for each of red, green and blue; the other choices have only this value.
    header.extend([8, 2, 0, 0, 0]);
    add_chunk(&mut file, *b"IHDR", &header);
    add_chunk(&mut file, *b"IDAT", &store(&rows(picture)));
    add_chunk(&mut file, *b"IEND", &[]);
    file
}

fn rows(picture: &Picture) -> Vec<u8> {
    let mut data = Vec::new();
    for row in picture.colors.chunks(picture.width.max(1) as usize) {
        // This row has no filter.
        data.push(0);
        data.extend(row.iter().flat_map(|color| {
            let [_, red, green, blue] = color.to_be_bytes();
            [red, green, blue]
        }));
    }
    data
}

/// Wraps data as `zlib` does, in pieces that are not compressed.
fn store(data: &[u8]) -> Vec<u8> {
    let mut stored = vec![0x78, 0x01];
    let mut pieces = data.chunks(MAX_STORED).peekable();
    while let Some(piece) = pieces.next() {
        stored.push(pieces.peek().is_none().into());
        let size = u16::try_from(piece.len()).unwrap_or(u16::MAX);
        stored.extend(size.to_le_bytes());
        stored.extend((!size).to_le_bytes());
        stored.extend(piece);
    }
    let (mut low, mut high) = (1, 0);
    for &byte in data {
        low = (low + u32::from(byte)) % 65521;
        high = (high + low) % 65521;
    }
    stored.extend((high << 16 | low).to_be_bytes());
    stored
}

fn add_chunk(file: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    file.extend(u32::try_from(data.len()).unwrap_or(u32::MAX).to_be_bytes());
    let start = file.len();
    file.extend(kind);
    file.extend(data);
    let check = checksum(&file[start..]);
    file.extend(check.to_be_bytes());
}

/// The CRC-32 of the PNG standard.
fn checksum(data: &[u8]) -> u32 {
    !data.iter().fold(u32::MAX, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| if crc & 1 == 0 { crc >> 1 } else { crc >> 1 ^ 0xEDB8_8320 })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smallest_picture_matches_a_known_file() {
        assert_eq!(checksum(b"123456789"), 0xCBF4_3926);
        let file = encode(&Picture { width: 1, height: 1, colors: vec![0xFF_0000] });
        // Made with another program, from the same picture and without compression.
        let expected = b"\x00\x00\x00\x0fIDAT\x78\x01\x01\x04\x00\xfb\xff\x00\xff\x00\x00\x03\x01\x01\x00";
        assert!(file.windows(expected.len()).any(|part| part == expected), "{file:02x?}");
    }

    #[test]
    fn large_picture_is_stored_in_pieces() {
        let stored = store(&vec![7; MAX_STORED + 10]);
        assert_eq!(stored[2..5], [0, 0xFF, 0xFF]);
        assert_eq!(stored[MAX_STORED + 7..MAX_STORED + 12], [1, 10, 0, 0xF5, 0xFF]);
    }
}
