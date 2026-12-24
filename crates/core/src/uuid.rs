//! Numbers that name things for all time (UUID, or GUID in Windows), written as `6B29FC40-CA47-1067-B31D-00DD010662DA`.

/// The 16 bytes as Windows keeps them: the first three groups in little endian, the other two as written.
pub fn parse(text: &str) -> Option<[u8; 16]> {
    let groups: Vec<&str> = text.split('-').collect();
    let sizes: Vec<usize> = groups.iter().map(|group| group.len()).collect();
    if sizes != [8, 4, 4, 4, 12] || !text.bytes().all(|byte| byte == b'-' || byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = Vec::with_capacity(16);
    for (number, group) in groups.iter().enumerate() {
        let mut values: Vec<u8> = (0..group.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&group[at..at + 2], 16))
            .collect::<Result<_, _>>()
            .ok()?;
        if number < 3 {
            values.reverse();
        }
        bytes.extend(values);
    }
    bytes.try_into().ok()
}

/// Writes the 16 bytes as text, as Windows does: with small letters.
#[must_use]
pub fn write(bytes: &[u8; 16]) -> String {
    // The place of each byte of the text, and the ones after which a dash goes.
    const ORDER: [usize; 16] = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
    let mut text = String::with_capacity(36);
    for (number, &place) in ORDER.iter().enumerate() {
        if matches!(number, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        text.push_str(&format!("{:02x}", bytes[place]));
    }
    text
}

/// A new number, from random bytes: version 4, of the usual variant.
#[must_use]
pub fn from_random(mut bytes: [u8; 16]) -> [u8; 16] {
    bytes[7] = bytes[7] & 0x0F | 0x40;
    bytes[8] = bytes[8] & 0x3F | 0x80;
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuids_are_read_as_windows_keeps_them() {
        let read = parse("6B29FC40-ca47-1067-B31D-00DD010662DA");
        let expected = [0x40, 0xFC, 0x29, 0x6B, 0x47, 0xCA, 0x67, 0x10, 0xB3, 0x1D, 0x00, 0xDD, 0x01, 0x06, 0x62, 0xDA];
        assert_eq!(read, Some(expected));
        assert_eq!(write(&expected), "6b29fc40-ca47-1067-b31d-00dd010662da");
        assert_eq!(write(&from_random([0xFF; 16])), "ffffffff-ffff-4fff-bfff-ffffffffffff");
        for wrong in [
            "",
            "6B29FC40CA471067B31D00DD010662DA",
            "{6B29FC40-CA47-1067-B31D-00DD010662DA}",
            "6B29FC4-0CA47-1067-B31D-00DD010662DA",
            "6B29FC40-CA47-1067-B31D-00DD010662DG",
            "+B29FC40-CA47-1067-B31D-00DD010662DA",
        ] {
            assert_eq!(parse(wrong), None, "{wrong:?}");
        }
    }
}
