//! Texts made from a model, as `wsprintf` does. Rules from Microsoft's documentation of that function.

/// Longest result of `wsprintf`, with its final zero, and longest field.
pub const MAX_SIZE: usize = 1024;

/// One of the values that come after the model: a number, or the address of a text.
pub trait Values {
    fn number(&mut self) -> Option<u32>;
    /// The text at the address in the next value.
    fn text(&mut self) -> Option<Vec<u8>>;
    /// The same for a text with `h` before its kind, whose characters have one byte in the functions of 16 bits.
    fn short_text(&mut self) -> Option<Vec<u8>> {
        self.text()
    }
    /// A number with a point, which `wsprintf` does not have.
    fn real(&mut self) -> Option<f64> {
        None
    }
}

/// Fills a model in, up to this many characters. `Err` has the part that is not supported, or that has no value.
pub fn fill(model: &[u8], values: &mut impl Values, limit: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut rest = model;
    while let [byte, after @ ..] = rest {
        rest = after;
        if *byte != b'%' {
            out.push(*byte);
            continue;
        }
        if let [b'%', after @ ..] = rest {
            out.push(b'%');
            rest = after;
            continue;
        }
        let start = rest;
        let bad = |rest: &[u8]| {
            let end = (start.len() - rest.len() + 1).min(start.len());
            format!("%{}", String::from_utf8_lossy(&start[..end]))
        };
        let (field, after) = Field::read(rest).map_err(bad)?;
        rest = after;
        out.extend(field.fill(values).ok_or_else(|| bad(rest))?);
    }
    out.truncate(limit);
    Ok(out)
}

/// What comes after a `%`.
struct Field {
    is_left: bool,
    /// What goes before a number that is not negative.
    plus: &'static str,
    has_prefix: bool,
    has_zeros: bool,
    width: usize,
    precision: Option<usize>,
    is_short: bool,
    kind: u8,
}

fn read_number(text: &[u8]) -> (usize, &[u8]) {
    let digits = text.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let (number, rest) = text.split_at(digits);
    let number = number.iter().fold(0usize, |all, digit| all.saturating_mul(10).saturating_add((digit - b'0').into()));
    // More would only be cut later.
    (number.min(MAX_SIZE), rest)
}

impl Field {
    /// Returns the field and what comes after it, or what comes from the point where it stops making sense.
    fn read(mut text: &[u8]) -> Result<(Self, &[u8]), &[u8]> {
        let mut plus = "";
        let (mut is_left, mut has_prefix, mut has_zeros, mut is_short) = (false, false, false, false);
        while let [flag @ (b'-' | b'#' | b'0' | b'+' | b' '), rest @ ..] = text {
            match flag {
                b'-' => is_left = true,
                b'#' => has_prefix = true,
                b'+' => plus = "+",
                b' ' if plus.is_empty() => plus = " ",
                b' ' => {}
                _ => has_zeros = true,
            }
            text = rest;
        }
        let (width, mut text) = read_number(text);
        let mut precision = None;
        if let [b'.', rest @ ..] = text {
            let (number, rest) = read_number(rest);
            (precision, text) = (Some(number), rest);
        }
        while let [size @ (b'h' | b'l'), rest @ ..] = text {
            is_short = *size == b'h';
            text = rest;
        }
        match text {
            [kind @ (b'c' | b'd' | b'i' | b's' | b'u' | b'x' | b'X' | b'p' | b'f' | b'e' | b'g'), rest @ ..] => {
                Ok((Self { is_left, plus, has_prefix, has_zeros, width, precision, is_short, kind: *kind }, rest))
            }
            _ => Err(text),
        }
    }

    fn write_real(&self, value: f64) -> String {
        let precision = self.precision.unwrap_or(6);
        // Three digits in the exponent, as in Windows.
        let with_exponent = |precision: usize| {
            let text = format!("{value:.precision$e}");
            let (digits, exponent) = text.split_once('e').unwrap_or((&text, "0"));
            let (sign, exponent) = exponent.strip_prefix('-').map_or(('+', exponent), |exponent| ('-', exponent));
            format!("{digits}e{sign}{exponent:0>3}")
        };
        if !value.is_finite() {
            return if value.is_nan() { "1.#QNAN" } else { "1.#INF" }.to_owned();
        }
        match self.kind {
            b'f' => format!("{value:.precision$}"),
            b'e' => with_exponent(precision),
            // The shortest of the two, with this many digits in all, and without the zeros at the end.
            _ => {
                let digits = precision.max(1);
                let rounded = format!("{value:.size$e}", size = digits - 1);
                let power = rounded.split_once('e').and_then(|(_, power)| power.parse::<i32>().ok()).unwrap_or(0);
                let clean = |text: &str| match text.contains('.') {
                    true if !self.has_prefix => text.trim_end_matches('0').trim_end_matches('.').to_owned(),
                    _ => text.to_owned(),
                };
                match usize::try_from(power) {
                    Ok(power) if power < digits => clean(&format!("{value:.size$}", size = digits - 1 - power)),
                    Err(_) if power >= -4 => {
                        let size = digits - 1 + usize::try_from(-power).unwrap_or(0);
                        clean(&format!("{value:.size$}"))
                    }
                    _ => {
                        let text = with_exponent(digits - 1);
                        let (digits, exponent) = text.split_once('e').unwrap_or((&text, "+000"));
                        format!("{}e{exponent}", clean(digits))
                    }
                }
            }
        }
    }

    fn fill(&self, values: &mut impl Values) -> Option<Vec<u8>> {
        let (sign, mut body) = match self.kind {
            b's' => {
                let mut text = if self.is_short { values.short_text()? } else { values.text()? };
                text.truncate(self.precision.unwrap_or(MAX_SIZE));
                (Vec::new(), text)
            }
            // A zero is not written at all.
            b'c' => {
                (Vec::new(), vec![values.number()?.to_le_bytes()[0]].into_iter().filter(|&byte| byte != 0).collect())
            }
            b'p' => (Vec::new(), format!("{:08X}", values.number()?).into_bytes()),
            b'f' | b'e' | b'g' => {
                let value = values.real()?;
                let sign = if value.is_sign_negative() { "-" } else { self.plus };
                (sign.as_bytes().to_vec(), self.write_real(value.abs()).into_bytes())
            }
            kind => {
                let value = values.number()?;
                let value = match (self.is_short, kind) {
                    (false, _) => value,
                    (true, b'd' | b'i') => (value.cast_signed() << 16 >> 16).cast_unsigned(),
                    (true, _) => value & 0xFFFF,
                };
                let is_negative = matches!(kind, b'd' | b'i') && value.cast_signed() < 0;
                let (sign, digits) = match kind {
                    b'x' => (if self.has_prefix { "0x" } else { "" }, format!("{value:x}")),
                    b'X' => (if self.has_prefix { "0X" } else { "" }, format!("{value:X}")),
                    b'd' | b'i' if !is_negative => (self.plus, value.to_string()),
                    _ if is_negative => ("-", value.cast_signed().unsigned_abs().to_string()),
                    _ => ("", value.to_string()),
                };
                (
                    sign.as_bytes().to_vec(),
                    format!("{digits:0>width$}", width = self.precision.unwrap_or(1)).into_bytes(),
                )
            }
        };
        let missing = self.width.saturating_sub(sign.len() + body.len());
        if self.has_zeros && !self.is_left {
            body.splice(..0, std::iter::repeat_n(b'0', missing));
        }
        let mut all = sign;
        all.extend(body);
        let missing = self.width.saturating_sub(all.len());
        if self.is_left {
            all.extend(std::iter::repeat_n(b' ', missing));
        } else {
            all.splice(..0, std::iter::repeat_n(b' ', missing));
        }
        Some(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    struct List<'a>(&'a [u32]);

    impl Values for List<'_> {
        fn number(&mut self) -> Option<u32> {
            let (&first, rest) = self.0.split_first()?;
            self.0 = rest;
            Some(first)
        }

        /// Here each number is a text with that many letters.
        fn text(&mut self) -> Option<Vec<u8>> {
            Some((b'a'..=b'z').cycle().take(self.number()? as usize).collect())
        }
    }

    fn fill_text(model: &str, values: &[u32]) -> Result<String, String> {
        fill(model.as_bytes(), &mut List(values), MAX_SIZE - 1).map(|text| String::from_utf8_lossy(&text).into_owned())
    }

    #[test]
    fn every_kind_of_field_is_written() {
        for (model, value, expected) in [
            ("100%% %s.", 3, "100% abc."),
            ("[%5s]", 2, "[   ab]"),
            ("[%-5s]", 2, "[ab   ]"),
            ("[%.2s]", 4, "[ab]"),
            ("%c", 0x41, "A"),
            ("%d", u32::MAX, "-1"),
            ("%i", 12, "12"),
            ("%u", u32::MAX, "4294967295"),
            ("%ld", 7, "7"),
            ("%hd", 0x1_FFFE, "-2"),
            ("%hu", 0x1_FFFE, "65534"),
            ("%08lX", 0xBEEF, "0000BEEF"),
            ("%#x", 0xBEEF, "0xbeef"),
            ("%05d", u32::MAX, "-0001"),
            ("%.3d", 5, "005"),
            ("%-4u|", 5, "5   |"),
        ] {
            assert_eq!(fill_text(model, &[value]).as_deref(), Ok(expected), "{model}");
        }
    }

    #[test]
    fn unknown_fields_and_missing_values_are_told() {
        assert_eq!(fill_text("a %5q b", &[1]), Err("%5q".to_owned()));
        assert_eq!(fill_text("%", &[1]), Err("%".to_owned()));
        assert!(fill_text("%d %d", &[1]).is_err());
    }

    #[test]
    fn random_models_never_panic_nor_pass_the_limit() {
        for_each_seed(20_000, |random| {
            let pieces = ["%", "-", "0", "9999999999", "#", ".", "5", "h", "l", "d", "s", "x", "c", "a", "%%"];
            let model: String = (0..random.below(12)).map(|_| pieces[random.below(15) as usize]).collect();
            let values = [random.below(2000), 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
            if let Ok(text) = fill(model.as_bytes(), &mut List(&values), MAX_SIZE - 1) {
                assert!(text.len() < MAX_SIZE);
            }
        });
    }
}
