//! Text of the "A" functions of Windows, in code page 1252 (Western European).

/// What 0x80 to 0x9F mean. The five bytes without a character keep their number, as Windows does.
/// Source: Unicode Consortium, `CP1252.TXT`.
const HIGH_CONTROLS: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}', '\u{90}', '‘', '’',
    '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
];

pub fn decode(bytes: &[u8]) -> String {
    let character = |&byte: &u8| match byte {
        0x80..=0x9F => HIGH_CONTROLS[usize::from(byte - 0x80)],
        _ => char::from(byte),
    };
    bytes.iter().map(character).collect()
}

/// `None` when a character does not exist in the code page.
pub fn encode(text: &str) -> Option<Vec<u8>> {
    let byte = |character: char| {
        let position = HIGH_CONTROLS.iter().position(|&high| high == character);
        match position.and_then(|position| u8::try_from(position).ok()) {
            Some(position) => Some(0x80 + position),
            None => u8::try_from(character).ok().filter(|byte| !(0x80..=0x9F).contains(byte)),
        }
    };
    text.chars().map(byte).collect()
}

/// Writes a question mark for each character that does not exist in the code page. Also returns whether there was one.
pub fn encode_known(text: &str) -> (Vec<u8>, bool) {
    let mut has_unknown = false;
    let mut buffer = [0; 4];
    let byte = |character: char| match encode(character.encode_utf8(&mut buffer)).as_deref() {
        Some(&[byte]) => byte,
        _ => {
            has_unknown = true;
            b'?'
        }
    };
    let bytes = text.chars().map(byte).collect();
    (bytes, has_unknown)
}

/// Whether two names are the same for Windows, which ignores case.
pub fn same_name(a: &str, b: &str) -> bool {
    a.chars().flat_map(char::to_lowercase).eq(b.chars().flat_map(char::to_lowercase))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_survives_the_round_trip() {
        let all: Vec<u8> = (0..=u8::MAX).collect();
        assert_eq!(encode(&decode(&all)), Some(all));
    }

    #[test]
    fn known_characters_have_their_bytes() {
        assert_eq!(encode("Ação€"), Some(vec![b'A', 0xE7, 0xE3, b'o', 0x80]));
        assert_eq!(encode("日本"), None);
        assert_eq!(encode_known("日é"), (vec![b'?', 0xE9], true));
    }

    #[test]
    fn names_differ_only_by_more_than_case() {
        assert!(same_name("AÇÃO.Dat", "ação.DAT"));
        assert!(!same_name("a.dat", "a.da"));
    }
}
