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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuids_are_read_as_windows_keeps_them() {
        let read = parse("6B29FC40-ca47-1067-B31D-00DD010662DA");
        let expected = [0x40, 0xFC, 0x29, 0x6B, 0x47, 0xCA, 0x67, 0x10, 0xB3, 0x1D, 0x00, 0xDD, 0x01, 0x06, 0x62, 0xDA];
        assert_eq!(read, Some(expected));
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
