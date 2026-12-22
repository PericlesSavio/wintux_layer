//! Checked little-endian reads from file contents, which may be truncated or corrupted.

use std::fmt;

/// A read that does not fit in the data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfBounds {
    pub offset: u32,
    pub size: u32,
}

impl fmt::Display for OutOfBounds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} bytes at offset {:#x} are outside the file", self.size, self.offset)
    }
}

impl std::error::Error for OutOfBounds {}

pub fn slice(data: &[u8], offset: u32, size: u32) -> Result<&[u8], OutOfBounds> {
    let error = OutOfBounds { offset, size };
    let start = usize::try_from(offset).map_err(|_| error)?;
    let size = usize::try_from(size).map_err(|_| error)?;
    let end = start.checked_add(size).ok_or(error)?;
    data.get(start..end).ok_or(error)
}

pub fn u16_at(data: &[u8], offset: u32) -> Result<u16, OutOfBounds> {
    array(data, offset, 2).map(u16::from_le_bytes)
}

pub fn u32_at(data: &[u8], offset: u32) -> Result<u32, OutOfBounds> {
    array(data, offset, 4).map(u32::from_le_bytes)
}

fn array<const N: usize>(data: &[u8], offset: u32, size: u32) -> Result<[u8; N], OutOfBounds> {
    slice(data, offset, size)?.try_into().map_err(|_| OutOfBounds { offset, size })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    #[test]
    fn numbers_are_little_endian() {
        let data = [0x4D, 0x5A, 0x78, 0x56, 0x34, 0x12];
        assert_eq!(u16_at(&data, 0), Ok(0x5A4D));
        assert_eq!(u32_at(&data, 2), Ok(0x1234_5678));
    }

    #[test]
    fn read_past_the_end_reports_what_was_asked() {
        assert_eq!(u32_at(&[0; 6], 3), Err(OutOfBounds { offset: 3, size: 4 }));
    }

    #[test]
    fn offset_near_the_32_bit_limit_does_not_wrap_around() {
        assert!(slice(&[0; 16], u32::MAX, 2).is_err());
    }

    /// Any offset and size must give the same answer as a plain 64-bit comparison, and never panic.
    #[test]
    fn random_reads_succeed_only_inside_the_data() {
        for_each_seed(5_000, |random| {
            let data: Vec<u8> = (0..random.below(64)).map(|_| random.byte()).collect();
            let offset = random.size();
            let size = random.size();
            let fits = u64::from(offset) + u64::from(size) <= data.len() as u64;
            let read = slice(&data, offset, size);
            assert_eq!(read.is_ok(), fits, "offset {offset}, size {size}, length {}", data.len());
            if let Ok(read) = read {
                let expected: Vec<u8> = data.iter().copied().skip(offset as usize).take(size as usize).collect();
                assert_eq!(read, expected);
            }
        });
    }
}
