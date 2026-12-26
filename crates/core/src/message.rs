//! Messages made from a model, as `FormatMessage` does, and the ones of the errors of Windows. Rules from Microsoft's
//! documentation of that function.

/// How a message is made.
#[derive(Clone, Copy, Debug, Default)]
pub struct Rules {
    /// Leaves the places of the values as they are written, such as `%1`.
    pub keeps_places: bool,
    /// Only `%n` ends a line, and the ends of lines of the model become spaces.
    pub joins_lines: bool,
}

/// Fills a model in. `value` gives the text of a value by its number, counted from 1, and by its kind, as `sprintf`
/// has it. `Err` has the part that makes no sense or that has no value.
pub fn fill(
    model: &[u8],
    rules: Rules,
    mut value: impl FnMut(usize, &[u8]) -> Option<Vec<u8>>,
) -> Result<Vec<u8>, String> {
    const END: &[u8] = b"\r\n";
    let mut out = Vec::new();
    let mut rest = model;
    while let [byte, after @ ..] = rest {
        rest = after;
        match (byte, rest) {
            (b'\r', [b'\n', after @ ..]) => {
                rest = after;
                out.extend_from_slice(if rules.joins_lines { b" " } else { END });
                continue;
            }
            (b'\r' | b'\n', _) => {
                out.extend_from_slice(if rules.joins_lines { b" " } else { END });
                continue;
            }
            (b'%', _) => {}
            _ => {
                out.push(*byte);
                continue;
            }
        }
        let [kind, after @ ..] = rest else { return Err("%".to_owned()) };
        match kind {
            b'0' => break,
            b'n' => out.extend_from_slice(END),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            _ if rules.keeps_places => out.extend([b'%', *kind]),
            b'1'..=b'9' => {
                let (number, kind, after) = read_place(rest).ok_or_else(|| told(rest))?;
                out.extend(value(number, kind).ok_or_else(|| told(rest))?);
                rest = after;
                continue;
            }
            _ => out.push(*kind),
        }
        rest = after;
    }
    Ok(out)
}

fn told(rest: &[u8]) -> String {
    format!("%{}", String::from_utf8_lossy(&rest[..rest.len().min(8)]))
}

/// The number of a value, of one or two digits, its kind, which comes between two `!`, and what comes after it.
fn read_place(text: &[u8]) -> Option<(usize, &[u8], &[u8])> {
    let digits = text.iter().take(2).take_while(|byte| byte.is_ascii_digit()).count();
    let (number, rest) = text.split_at(digits);
    let number = number.iter().fold(0, |all, digit| all * 10 + usize::from(digit - b'0'));
    let [b'!', kind @ ..] = rest else { return Some((number, b"s", rest)) };
    let end = kind.iter().position(|&byte| byte == b'!')?;
    Some((number, &kind[..end], &kind[end + 1..]))
}

/// What an error of Windows means, in words of our own. A code of COM may have one of these errors inside.
#[must_use]
pub fn of_error(code: u32) -> Option<&'static str> {
    const FROM_WINDOWS: u32 = 0x8007;
    let code = if code >> 16 == FROM_WINDOWS { code & 0xFFFF } else { code };
    Some(match code {
        0 => "It worked.",
        1 => "The function does not exist.",
        2 => "The file was not found.",
        3 => "The folder was not found.",
        4 => "Too many files are open.",
        5 => "Access was denied.",
        6 => "The handle is not valid.",
        8 | 14 => "There is not enough memory.",
        13 => "The data is not valid.",
        15 => "The drive was not found.",
        18 => "There are no more files.",
        19 => "The disc is protected against writing.",
        21 => "The drive is not ready.",
        24 => "The size is wrong.",
        31 => "The device does not work.",
        32 => "The file is in use by another program.",
        33 => "This part of the file is in use by another program.",
        38 => "The end of the file was reached.",
        50 => "This is not supported.",
        80 => "The file already exists.",
        87 => "A parameter is wrong.",
        112 => "The disc is full.",
        120 => "This function is not supported.",
        122 => "The place for the data is too small.",
        123 => "The name is not valid.",
        126 => "The library was not found.",
        127 => "The function was not found in the library.",
        183 => "It already exists.",
        193 => "This is not a program for Windows.",
        206 => "The name is too long.",
        234 => "There is more data.",
        259 => "There are no more items.",
        267 => "The name is not the one of a folder.",
        487 => "The address is not valid.",
        998 => "The program has no access to this memory.",
        1114 => "The library failed to start.",
        1155 => "No program opens files of this kind.",
        1400 => "The window does not exist.",
        0x8000_4001 => "This is not implemented.",
        0x8000_4002 => "This interface is not supported.",
        0x8000_4005 => "It failed, for a reason that is not known.",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    fn made(model: &str, keeps_places: bool, joins_lines: bool) -> Result<String, String> {
        let value = |number: usize, kind: &[u8]| {
            (number < 4).then(|| format!("<{number}{}>", String::from_utf8_lossy(kind)).into_bytes())
        };
        let made = fill(model.as_bytes(), Rules { keeps_places, joins_lines }, value);
        made.map(|text| String::from_utf8_lossy(&text).into_owned())
    }

    #[test]
    fn values_go_to_their_places() {
        assert_eq!(made("%2, %1!-5d!.", false, false).as_deref(), Ok("<2s>, <1-5d>."));
        assert_eq!(made("%2, %1!-5d!.", true, false).as_deref(), Ok("%2, %1!-5d!."));
        assert_eq!(made("%1!d", false, false), Err("%1!d".to_owned()));
        assert_eq!(made("%12", false, false), Err("%12".to_owned()));
        assert_eq!(made("a%", false, false), Err("%".to_owned()));
    }

    #[test]
    fn lines_end_as_in_windows() {
        assert_eq!(made("a\nb\rc\r\nd%ne", false, false).as_deref(), Ok("a\r\nb\r\nc\r\nd\r\ne"));
        assert_eq!(made("a\nb\rc\r\nd%ne", false, true).as_deref(), Ok("a b c d\r\ne"));
        assert_eq!(made("100%%%0 and more", false, false).as_deref(), Ok("100%"));
    }

    #[test]
    fn errors_have_their_text_also_inside_the_codes_of_com() {
        assert_eq!(of_error(2), of_error(0x8007_0002));
        assert!(of_error(2).is_some() && of_error(99_999).is_none());
    }

    #[test]
    fn random_models_never_panic() {
        for_each_seed(20_000, |random| {
            let pieces = ["%", "1", "9", "0", "!", "n", "\r", "\n", "s", "é"];
            let model: String = (0..random.below(12)).map(|_| pieces[random.below(10) as usize]).collect();
            let _ = made(&model, random.below(2) == 0, random.below(2) == 0);
        });
    }
}
