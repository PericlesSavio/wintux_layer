//! Values read from texts, as `sscanf`, `atoi` and `strtod` do. Rules from Microsoft's documentation of them.

fn skip_spaces(text: &[u8]) -> usize {
    text.iter().take_while(|byte| matches!(byte, b' ' | 9..=13)).count()
}

/// How a whole number starts, after any spaces: whether it is negative, where its digits are, and its base. Base zero is
/// told by how it is written.
fn start_of_whole(text: &[u8], base: u32) -> (bool, usize, u32) {
    let mut at = skip_spaces(text);
    let is_negative = text.get(at) == Some(&b'-');
    at += usize::from(matches!(text.get(at), Some(b'-' | b'+')));
    let is_hexadecimal = matches!(text.get(at..), Some([b'0', b'x' | b'X', digit, ..]) if digit.is_ascii_hexdigit());
    let base = match base {
        0 | 16 if is_hexadecimal => {
            at += 2;
            16
        }
        0 if text.get(at) == Some(&b'0') => 8,
        0 => 10,
        base => base,
    };
    (is_negative, at, base)
}

/// A whole number at the start of a text, and where it ends. What does not fit goes around.
#[must_use]
pub fn whole(text: &[u8], base: u32) -> Option<(i64, usize)> {
    let (is_negative, at, base) = start_of_whole(text, base);
    let digits = text[at..].iter().map_while(|&byte| char::from(byte).to_digit(base));
    let (value, count) = digits.fold((0i64, 0), |(value, count), digit| {
        (value.wrapping_mul(base.into()).wrapping_add(digit.into()), count + 1)
    });
    (count > 0).then_some((if is_negative { value.wrapping_neg() } else { value }, at + count))
}

/// A whole number at the start of a text, without its sign, whether it is negative, and where it ends. What does not fit
/// is the highest number.
#[must_use]
pub fn whole_without_sign(text: &[u8], base: u32) -> Option<(u64, bool, usize)> {
    let (is_negative, at, base) = start_of_whole(text, base);
    let digits = text[at..].iter().map_while(|&byte| char::from(byte).to_digit(base));
    let (value, count) = digits.fold((0u64, 0), |(value, count), digit| {
        (value.saturating_mul(base.into()).saturating_add(digit.into()), count + 1)
    });
    (count > 0).then_some((value, is_negative, at + count))
}

/// A number with a point or an exponent at the start of a text, after any spaces, and where it ends.
#[must_use]
pub fn real(text: &[u8]) -> Option<(f64, usize)> {
    let start = skip_spaces(text);
    let digits = |at: usize| text[at..].iter().take_while(|byte| byte.is_ascii_digit()).count();
    let mut at = start + usize::from(matches!(text.get(start), Some(b'-' | b'+')));
    let mut count = digits(at);
    at += count;
    if text.get(at) == Some(&b'.') {
        let after = digits(at + 1);
        count += after;
        at += 1 + after;
    }
    if count == 0 {
        return None;
    }
    if matches!(text.get(at), Some(b'e' | b'E' | b'd' | b'D')) {
        let sign = at + 1 + usize::from(matches!(text.get(at + 1), Some(b'-' | b'+')));
        let size = if sign <= text.len() { digits(sign) } else { 0 };
        if size > 0 {
            at = sign + size;
        }
    }
    let number: String =
        text[start..at].iter().map(|&byte| if matches!(byte, b'd' | b'D') { 'e' } else { char::from(byte) }).collect();
    number.parse().ok().map(|value| (value, at))
}

/// Reads values by a model. Each has the bytes to write where the program asked. Stops at the first that the text does
/// not have. `Err` has the part of the model that is not supported.
pub fn scan(text: &[u8], model: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    let (mut text, mut model, mut found) = (text, model, Vec::new());
    while let [byte, rest @ ..] = model {
        model = rest;
        if matches!(byte, b' ' | 9..=13) {
            text = &text[skip_spaces(text)..];
            continue;
        }
        if *byte != b'%' || rest.first() == Some(&b'%') {
            model = if *byte == b'%' { &rest[1..] } else { rest };
            match text.split_first() {
                Some((first, after)) if first == byte => text = after,
                _ => break,
            }
            continue;
        }
        let bad = |field: &[u8]| {
            let size = (rest.len() - field.len() + 1).min(rest.len());
            format!("%{}", String::from_utf8_lossy(&rest[..size]))
        };
        let is_ignored = model.first() == Some(&b'*');
        model = &model[usize::from(is_ignored)..];
        let digits = model.iter().take_while(|byte| byte.is_ascii_digit()).count();
        let width = whole(&model[..digits], 10).and_then(|(width, _)| usize::try_from(width).ok());
        model = &model[digits..];
        let sizes = model.iter().take_while(|byte| matches!(byte, b'h' | b'l')).count();
        let (is_short, is_long) = (model.starts_with(b"h"), model.starts_with(b"l"));
        model = &model[sizes..];
        let Some((&kind, after)) = model.split_first() else { return Err(bad(model)) };
        if kind != b'c' {
            text = &text[skip_spaces(text)..];
        }
        let part = &text[..width.unwrap_or(text.len()).min(text.len())];
        let base = match kind {
            b'd' | b'u' => Some(10),
            b'i' => Some(0),
            b'x' | b'X' => Some(16),
            b'o' => Some(8),
            _ => None,
        };
        let value = match (base, kind) {
            (Some(base), _) => whole(part, base)
                .map(|(value, size)| (value.to_le_bytes()[..if is_short { 2 } else { 4 }].to_vec(), size)),
            (None, b'f' | b'e' | b'g') => real(part).map(|(value, size)| {
                #[expect(clippy::cast_possible_truncation, reason = "a `float` has less precision")]
                let bytes = if is_long { value.to_le_bytes().to_vec() } else { (value as f32).to_le_bytes().to_vec() };
                (bytes, size)
            }),
            (None, b's') => {
                let size = part.iter().take_while(|byte| !matches!(byte, b' ' | 9..=13)).count();
                (size > 0).then(|| ([&part[..size], &[0]].concat(), size))
            }
            (None, b'c') => part.get(..width.unwrap_or(1)).map(|part| (part.to_vec(), part.len())),
            _ => return Err(bad(model)),
        };
        model = after;
        let Some((bytes, size)) = value else { break };
        text = &text[size..];
        if !is_ignored {
            found.push(bytes);
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    #[test]
    fn whole_numbers_end_where_their_digits_end() {
        assert_eq!(whole(b"  -42abc", 10), Some((-42, 5)));
        assert_eq!(whole(b"0x1F", 0), Some((31, 4)));
        assert_eq!(whole(b"0x", 0), Some((0, 1)));
        assert_eq!(whole(b"017", 0), Some((15, 3)));
        assert_eq!((whole(b"-", 10), whole(b"x", 10), whole(b"", 10)), (None, None, None));
        assert_eq!(whole_without_sign(b" -0x1Fz", 16), Some((31, true, 6)));
        assert_eq!(whole_without_sign(b"99999999999999999999999", 10), Some((u64::MAX, false, 23)));
    }

    #[test]
    fn real_numbers_may_have_a_point_and_an_exponent() {
        assert_eq!(real(b" 1.5e2x"), Some((150.0, 6)));
        assert_eq!(real(b"-.5"), Some((-0.5, 3)));
        assert_eq!(real(b"3."), Some((3.0, 2)));
        // An exponent without digits is not part of the number.
        assert_eq!(real(b"2e+"), Some((2.0, 1)));
        assert_eq!((real(b"."), real(b"e5"), real(b"")), (None, None, None));
    }

    #[test]
    fn models_tell_what_to_read() {
        let numbers = scan(b"12, 0x1f go 7", b"%d,%x %*s %hd").unwrap();
        assert_eq!(numbers, [12i32.to_le_bytes().to_vec(), 31i32.to_le_bytes().to_vec(), 7i16.to_le_bytes().to_vec()]);
        assert_eq!(scan(b"ab cd", b"%1s%c%s").unwrap(), [b"a\0".to_vec(), b"b".to_vec(), b"cd\0".to_vec()]);
        assert_eq!(scan(b"1.5 2.5", b"%f%lf").unwrap(), [1.5f32.to_le_bytes().to_vec(), 2.5f64.to_le_bytes().to_vec()]);
        assert_eq!(scan(b"5%6", b"%d%%%d").unwrap().len(), 2);
        assert_eq!(scan(b"5 x", b"%d %d").unwrap().len(), 1);
        assert_eq!(scan(b"5", b"%[0-9]"), Err("%[".to_owned()));
    }

    #[test]
    fn random_texts_never_panic() {
        for_each_seed(500, |random| {
            let mut make =
                |from: &[u8]| -> Vec<u8> { (0..random.below(12)).map(|_| from[random.below(12) as usize]).collect() };
            let (text, model) = (make(b"012 -+.exX,a"), make(b"%%%dxfsc*3h "));
            let _ = (scan(&text, &model), real(&text), whole(&text, 0));
        });
    }
}
