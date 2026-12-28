//! The messages of Wayland, without sending them, and the description that it gives of the keyboard.
//!
//! Format from the "Wire Format" chapter of the Wayland documentation; the keyboard is in the text format of libxkbcommon,
//! already without anything to be looked for in other files.

use std::collections::BTreeMap;

use crate::bytes::{OutOfBounds, slice, u32_at};
use crate::input::{self, Written};

const HEADER: u32 = 8;

/// A message to an object of the compositor.
pub struct Request(Vec<u8>);

impl Request {
    #[must_use]
    pub fn new(object: u32, code: u16) -> Self {
        Self([object, code.into()].map(u32::to_le_bytes).concat())
    }

    #[must_use]
    pub fn number(mut self, value: u32) -> Self {
        self.0.extend(value.to_le_bytes());
        self
    }

    #[must_use]
    pub fn signed(self, value: i32) -> Self {
        self.number(value.cast_unsigned())
    }

    /// A whole number of pixels where fractions are allowed: the last 8 bits are after the point.
    #[must_use]
    pub fn fixed(self, value: u32) -> Self {
        self.number(value << 8)
    }

    /// Its size counts the zero at the end, but not what completes the last word.
    #[must_use]
    pub fn text(mut self, text: &str) -> Self {
        self = self.number(u32::try_from(text.len() + 1).unwrap_or(0));
        self.0.extend(text.as_bytes());
        self.0.push(0);
        self.0.resize(self.0.len().next_multiple_of(4), 0);
        self
    }

    /// Writes the size, which goes with the code.
    #[must_use]
    pub fn finish(mut self) -> Vec<u8> {
        let size = u16::try_from(self.0.len()).unwrap_or(0);
        self.0[6..8].copy_from_slice(&size.to_le_bytes());
        self.0
    }
}

/// A message from an object of the compositor. What it says is read in order.
#[derive(Debug, PartialEq, Eq)]
pub struct Event {
    pub object: u32,
    pub code: u16,
    data: Vec<u8>,
    position: u32,
}

impl Event {
    /// Takes the first event of what was received, when all of it is there.
    pub fn take(received: &mut Vec<u8>) -> Result<Option<Self>, OutOfBounds> {
        let (Ok(object), Ok(word)) = (u32_at(received, 0), u32_at(received, 4)) else { return Ok(None) };
        let [low, high, ..] = word.to_le_bytes();
        let size = word >> 16;
        if size < HEADER {
            return Err(OutOfBounds { offset: 4, size });
        }
        if received.len() < size as usize {
            return Ok(None);
        }
        let data = received.drain(..size as usize).skip(HEADER as usize).collect();
        Ok(Some(Self { object, code: u16::from_le_bytes([low, high]), data, position: 0 }))
    }

    pub fn number(&mut self) -> Result<u32, OutOfBounds> {
        let value = u32_at(&self.data, self.position)?;
        self.position += 4;
        Ok(value)
    }

    pub fn signed(&mut self) -> Result<i32, OutOfBounds> {
        self.number().map(u32::cast_signed)
    }

    /// Without what is after the point.
    pub fn fixed(&mut self) -> Result<i32, OutOfBounds> {
        self.signed().map(|value| value >> 8)
    }

    pub fn array(&mut self) -> Result<&[u8], OutOfBounds> {
        let size = self.number()?;
        let start = self.position;
        let array = slice(&self.data, start, size)?;
        // It is inside of the message, which is small.
        self.position = start + size.next_multiple_of(4);
        Ok(array)
    }

    pub fn text(&mut self) -> Result<String, OutOfBounds> {
        self.array().map(|text| String::from_utf8_lossy(text).trim_end_matches('\0').to_owned())
    }

    /// The states of a window, one in each word.
    pub fn has_state(&mut self, state: u32) -> Result<bool, OutOfBounds> {
        self.array().map(|states| states.as_chunks().0.iter().any(|&word| u32::from_le_bytes(word) == state))
    }
}

/// The names of the characters that do not write themselves, in the order of ASCII, from the first one of each group.
const NAMES: [(u8, &str); 4] = [
    (
        b' ',
        "space exclam quotedbl numbersign dollar percent ampersand apostrophe parenleft parenright asterisk plus comma minus period slash",
    ),
    (b':', "colon semicolon less equal greater question at"),
    (b'[', "bracketleft backslash bracketright asciicircum underscore grave"),
    (b'{', "braceleft bar braceright asciitilde"),
];

/// The same for the other half of Latin-1.
const LATER_NAMES: &str = "\
    nobreakspace exclamdown cent sterling currency yen brokenbar section diaeresis copyright ordfeminine \
    guillemotleft notsign hyphen registered macron degree plusminus twosuperior threesuperior acute mu paragraph \
    periodcentered cedilla onesuperior masculine guillemotright onequarter onehalf threequarters questiondown \
    Agrave Aacute Acircumflex Atilde Adiaeresis Aring AE Ccedilla Egrave Eacute Ecircumflex Ediaeresis Igrave \
    Iacute Icircumflex Idiaeresis ETH Ntilde Ograve Oacute Ocircumflex Otilde Odiaeresis multiply Oslash Ugrave \
    Uacute Ucircumflex Udiaeresis Yacute THORN ssharp agrave aacute acircumflex atilde adiaeresis aring ae \
    ccedilla egrave eacute ecircumflex ediaeresis igrave iacute icircumflex idiaeresis eth ntilde ograve oacute \
    ocircumflex otilde odiaeresis division oslash ugrave uacute ucircumflex udiaeresis yacute thorn ydiaeresis";

/// The character of a symbol of the keyboard, if it is one of Latin-1.
fn character(symbol: &str) -> Option<u8> {
    if let &[character] = symbol.as_bytes()
        && character.is_ascii_alphanumeric()
    {
        return Some(character);
    }
    let later = std::iter::once((0xA0, LATER_NAMES));
    let named = NAMES.into_iter().chain(later).find_map(|(first, names)| {
        let index = names.split(' ').position(|name| name == symbol)?;
        Some(first + u8::try_from(index).ok()?)
    });
    named.or_else(|| {
        // Those without a name, and the two that changed theirs.
        match symbol {
            "guillemetleft" => Some(0xAB),
            "ordmasculine" => Some(0xBA),
            "guillemetright" => Some(0xBB),
            _ => {
                // Newer versions of the format only have numbers, and the ones of these characters are the same.
                let code = symbol.strip_prefix("0x").or(symbol.strip_prefix('U'))?;
                let code = u32::from_str_radix(code, 16).ok()?;
                u8::try_from(code).ok().filter(|&code| code >= b' ')
            }
        }
    })
}

/// The accent for the next letter, when the symbol is one.
fn accent(symbol: &str) -> Option<u8> {
    let number = symbol.strip_prefix("0x").and_then(|code| u32::from_str_radix(code, 16).ok());
    number.and_then(input::accent).or_else(|| input::accent_named(symbol))
}

/// What each key writes alone and with Shift, by the position that Linux gives to it.
#[must_use]
pub fn characters(keyboard: &str) -> Vec<Written> {
    /// The numbers of this format are the ones of X11.
    const FIRST_KEY: usize = 8;
    const ALL: usize = 248;
    let mut characters = vec![Written::default(); ALL];
    // First come the numbers of the keys, as `<AE01> = 10;`, and then their symbols, as `key <AE01> { [ 1, exclam ] };`.
    let (numbers, symbols) = keyboard.split_once("xkb_symbols").unwrap_or_default();
    let number = |line: &str| {
        let (name, number) = line.trim().strip_prefix('<')?.split_once('>')?;
        let number: usize = number.trim().strip_prefix('=')?.trim().trim_end_matches(';').parse().ok()?;
        Some((name.to_owned(), number))
    };
    let numbers: BTreeMap<_, _> = numbers.lines().filter_map(number).collect();
    for key in symbols.split("key <").skip(1) {
        let Some((name, body)) = key.split_once('>') else { continue };
        let body = body.split("};").next().unwrap_or(body);
        // With more than one layout, the first one, as in X11.
        let list =
            body.split_once("symbols[").and_then(|(_, rest)| rest.split_once('=')).map_or(body, |(_, list)| list);
        let list = list.split_once('[').and_then(|(_, list)| list.split_once(']')).map_or("", |(list, _)| list);
        let mut levels = list.split(',').map(|symbol| character(symbol.trim()).or_else(|| accent(symbol.trim())));
        let (alone, with_shift) = (levels.next().flatten(), levels.next().flatten());
        let position = numbers.get(name).and_then(|number| number.checked_sub(FIRST_KEY));
        if let Some(written) = position.and_then(|position| characters.get_mut(position)) {
            *written = input::written(alone, with_shift);
        }
    }
    characters
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    #[test]
    fn messages_have_their_size_and_whole_words() {
        let message = Request::new(3, 2).signed(-1).text("abcd").fixed(2).finish();
        assert_eq!(message[..16], [3, 0, 0, 0, 2, 0, 28, 0, 0xFF, 0xFF, 0xFF, 0xFF, 5, 0, 0, 0][..]);
        assert_eq!(message[16..], [b'a', b'b', b'c', b'd', 0, 0, 0, 0, 0, 2, 0, 0]);

        let mut received = [message.clone(), message[..10].to_vec()].concat();
        let mut event = Event::take(&mut received).unwrap().unwrap();
        assert_eq!((event.object, event.code, event.signed()), (3, 2, Ok(-1)));
        assert_eq!((event.text(), event.fixed()), (Ok("abcd".to_owned()), Ok(2)));
        assert!(event.number().is_err());
        // The second one did not arrive whole.
        assert_eq!((Event::take(&mut received), received.len()), (Ok(None), 10));
        assert!(Event::take(&mut vec![1, 0, 0, 0, 0, 0, 7, 0]).is_err());
    }

    #[test]
    fn states_are_found() {
        let message = Request::new(1, 0).number(8).number(4).number(2).finish();
        let event = || Event::take(&mut message.clone()).unwrap().unwrap();
        assert_eq!([2, 4, 8].map(|state| event().has_state(state)), [Ok(true), Ok(true), Ok(false)]);
    }

    #[test]
    fn names_are_in_their_places() {
        for (symbol, expected) in [
            ("slash", b'/'),
            ("at", b'@'),
            ("grave", b'`'),
            ("asciitilde", b'~'),
            ("Q", b'Q'),
            ("7", b'7'),
            ("nobreakspace", 0xA0),
            ("masculine", 0xBA),
            ("Ccedilla", 0xC7),
            ("ccedilla", 0xE7),
            ("ydiaeresis", 0xFF),
            ("U00E7", 0xE7),
            ("guillemetright", 0xBB),
        ] {
            assert_eq!(character(symbol), Some(expected), "{symbol}");
        }
        assert_eq!(["0xfe53", "dead_tilde", "a", "0x61"].map(accent), [Some(0x83), Some(0x83), None, None]);
        for symbol in ["0xfe51", "0xff1b", "0x1b", "dead_acute", "Escape", "U20AC", "NoSymbol", "U0007", ""] {
            assert_eq!(character(symbol), None, "{symbol}");
        }
    }

    const KEYBOARD: &str = r#"xkb_keymap {
xkb_keycodes "(unnamed)" {
	minimum = 8;
	<ESC>                = 9;
	<AE01>               = 10;
	<AC01>               = 38;
	<AC10>               = 47;
	<AC02> = 39;
	<FAR>                = 708;
	indicator 1 = "Caps Lock";
	alias <LatA>         = <AC01>;
};
xkb_symbols "(unnamed)" {
	name[1]="Portuguese (Brazil)";
	key <ESC>                {	[          Escape ] };
	key <AE01>               {	[ 1, exclam, onesuperior, exclamdown ] };
	key <AC01>               {
		type[1]= "ALPHABETIC",
		symbols[1]= [ a, A ],
		symbols[2]= [ q, Q ]
	};
	key <AC10>               {	[ ccedilla, Ccedilla ] };
	key <FAR>                {	[ x ] };
	key <AC02> {	[ 0x73, 0x53, 0xdf, 0x1001e9e ] };
	modifier_map Shift { <LFSH> };
};
};"#;

    #[test]
    fn keys_write_what_the_keyboard_says() {
        let characters = characters(KEYBOARD);
        let expected = [
            (1, [None, None]),
            (2, [Some(b'1'), Some(b'!')]),
            (31, [Some(b's'), Some(b'S')]),
            (30, [Some(b'a'), Some(b'A')]),
            (39, [Some(0xE7), Some(0xC7)]),
        ];
        for (position, written) in expected {
            assert_eq!(characters[position], written, "{position}");
        }
    }

    #[test]
    fn damaged_input_never_panics() {
        for_each_seed(2000, |random| {
            let mut keyboard = KEYBOARD.as_bytes().to_vec();
            for _ in 0..8 {
                let index = random.below(u32::try_from(keyboard.len()).unwrap()) as usize;
                keyboard[index] = b"<>[]{}=;, 9"[random.below(11) as usize];
            }
            let _ = characters(&String::from_utf8_lossy(&keyboard));
            let mut event = Request::new(1, 1).number(random.size()).number(random.size()).finish();
            let mut event = Event::take(&mut event).unwrap().unwrap();
            let _ = (event.array().map(<[u8]>::len), event.text(), event.number());
        });
    }
}
