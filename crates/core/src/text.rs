//! Text of the "A" functions of Windows, in code page 1252 (Western European).

/// What 0x80 to 0x9F mean. The five bytes without a character keep their number, as Windows does.
/// Source: Unicode Consortium, `CP1252.TXT`.
const HIGH_CONTROLS: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}', '\u{90}', '‘', '’',
    '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
];

/// What 0x80 to 0xFF mean in code page 437, the one of MS-DOS in the United States.
/// Source: Unicode Consortium, `CP437.TXT`.
const HIGH_OEM: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀\
    αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{A0}";

/// A character of MS-DOS in the code page of Windows. One that does not exist there is a question mark.
#[must_use]
pub fn from_oem(byte: u8) -> u8 {
    let high = usize::from(byte).checked_sub(0x80).and_then(|index| HIGH_OEM.chars().nth(index));
    let Some(high) = high else { return byte };
    encode(high.encode_utf8(&mut [0; 4])).and_then(|bytes| bytes.first().copied()).unwrap_or(b'?')
}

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

/// English of the United States, the language of Windows when there is no other.
pub const ENGLISH: u32 = 0x0409;

/// The languages written in code page 1252: their number in Windows (its "LCID"), their name in Linux, and the short
/// name that Windows gives them.
/// Source: Microsoft, "[MS-LCID]: Windows Language Code Identifier Reference", and `GetLocaleInfoA` of Windows 98.
const LANGUAGES: [(u32, &str, &str); 10] = [
    (0x0416, "pt_BR", "PTB"),
    (0x0816, "pt", "PTG"),
    (0x080A, "es_MX", "ESM"),
    (0x0C0A, "es", "ESN"),
    (0x0809, "en_GB", "ENG"),
    (ENGLISH, "en", "ENU"),
    (0x040C, "fr", "FRA"),
    (0x0407, "de", "DEU"),
    (0x0410, "it", "ITA"),
    (0x0413, "nl", "NLD"),
];

/// The language of the user for Windows, from the one of Linux, such as `pt_BR.UTF-8`. A language not written in code
/// page 1252 is English, as on a Windows of the time without that language.
pub fn windows_language(linux: &str) -> u32 {
    let name = linux.split(['.', '@']).next().unwrap_or_default();
    let language = name.split('_').next().unwrap_or_default();
    let found = LANGUAGES
        .iter()
        .find(|(_, known, _)| *known == name)
        .or_else(|| LANGUAGES.iter().find(|(_, known, _)| *known == language));
    found.map_or(ENGLISH, |(number, ..)| *number)
}

/// The short name of a language of Windows, such as `PTB`, which programs put in the names of their files.
pub fn short_language_name(number: u32) -> Option<&'static str> {
    LANGUAGES.iter().find(|(known, ..)| *known == number).map(|(.., short)| *short)
}

/// The numbers of the languages that exist here.
pub fn languages() -> impl Iterator<Item = u32> {
    LANGUAGES.iter().map(|(number, ..)| *number)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_of_ms_dos_become_the_ones_of_windows() {
        assert_eq!(HIGH_OEM.chars().count(), 128);
        assert_eq!([b'a', 0x87, 0x82, 0xE1, 0xFF].map(from_oem), [b'a', 0xE7, 0xE9, 0xDF, 0xA0]);
        assert_eq!(from_oem(0xC9), b'?');
    }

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
    fn languages_of_linux_have_their_number_in_windows() {
        assert_eq!(windows_language("pt_BR.UTF-8"), 0x0416);
        assert_eq!(windows_language("pt_PT@euro"), 0x0816);
        assert_eq!(windows_language("es_ES.UTF-8"), 0x0C0A);
        assert_eq!(windows_language("es_MX"), 0x080A);
        assert_eq!(windows_language("de_DE.UTF-8"), 0x0407);
        assert_eq!(windows_language("en_US.UTF-8"), 0x0409);
        assert_eq!(windows_language("ja_JP.UTF-8"), 0x0409, "not in code page 1252");
        assert_eq!(windows_language("C"), 0x0409);
        assert_eq!(windows_language(""), 0x0409);
    }

    #[test]
    fn languages_have_their_short_names() {
        assert_eq!(short_language_name(0x0416), Some("PTB"));
        assert_eq!(short_language_name(0x0C0A), Some("ESN"));
        assert_eq!(short_language_name(ENGLISH), Some("ENU"));
        assert_eq!(short_language_name(0x0411), None, "Japanese");
    }

    #[test]
    fn names_differ_only_by_more_than_case() {
        assert!(same_name("AÇÃO.Dat", "ação.DAT"));
        assert!(!same_name("a.dat", "a.da"));
    }
}
