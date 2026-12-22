//! The `.ini` files where old games keep their choices: sections in brackets, with `name=value` lines. Names are
//! found whatever their case, and what is changed keeps the rest of the file as it was.

/// A line that names a section: `[Name]`.
fn section_of(line: &[u8]) -> Option<&[u8]> {
    let line = line.trim_ascii();
    let inside = line.strip_prefix(b"[")?;
    let end = inside.iter().position(|&byte| byte == b']').unwrap_or(inside.len());
    Some(inside[..end].trim_ascii())
}

/// A line with a value: `name=value`. Comments start with `;`.
fn entry_of(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let line = line.trim_ascii();
    if line.starts_with(b";") || line.starts_with(b"[") {
        return None;
    }
    let equals = line.iter().position(|&byte| byte == b'=')?;
    Some((line[..equals].trim_ascii(), line[equals + 1..].trim_ascii()))
}

fn same(first: &[u8], second: &[u8]) -> bool {
    first.eq_ignore_ascii_case(second)
}

/// The lines of the sections with this name.
fn lines_of<'a>(text: &'a [u8], section: &'a [u8]) -> impl Iterator<Item = &'a [u8]> {
    let mut is_inside = false;
    text.split(|&byte| byte == b'\n').filter(move |line| match section_of(line) {
        Some(name) => {
            is_inside = same(name, section);
            false
        }
        None => is_inside,
    })
}

/// The names of the sections, in their order.
#[must_use]
pub fn sections(text: &[u8]) -> Vec<&[u8]> {
    text.split(|&byte| byte == b'\n').filter_map(section_of).collect()
}

/// The names in a section, in their order.
#[must_use]
pub fn names<'a>(text: &'a [u8], section: &'a [u8]) -> Vec<&'a [u8]> {
    lines_of(text, section).filter_map(entry_of).map(|(name, _)| name).collect()
}

/// The value of a name, without the quotes that may hold it, as Windows gives it.
#[must_use]
pub fn value<'a>(text: &'a [u8], section: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    let (_, value) = lines_of(text, section).filter_map(entry_of).find(|(found, _)| same(found, name))?;
    let quoted = |quote: u8| value.len() >= 2 && value.starts_with(&[quote]) && value.ends_with(&[quote]);
    Some(if quoted(b'"') || quoted(b'\'') { &value[1..value.len() - 1] } else { value })
}

/// The number at the start of a value, as Windows reads it: decimal, or hexadecimal after `0x`. Without one, zero.
#[must_use]
pub fn number(value: &[u8]) -> u32 {
    let (is_negative, digits) = match value {
        [b'-', rest @ ..] => (true, rest),
        _ => (false, value),
    };
    let (radix, digits) = match digits {
        [b'0', b'x' | b'X', rest @ ..] => (16, rest),
        _ => (10, digits),
    };
    let digits = digits.iter().map_while(|&byte| char::from(byte).to_digit(radix));
    let number = digits.fold(0_u32, |number, digit| number.wrapping_mul(radix).wrapping_add(digit));
    if is_negative { number.wrapping_neg() } else { number }
}

/// What a program asks to change.
#[derive(Clone, Copy, Debug)]
pub enum Change<'a> {
    Set { name: &'a [u8], value: &'a [u8] },
    Remove { name: &'a [u8] },
    RemoveSection,
}

/// The text after a change. A new section goes at the end, and a new name after the last one of its section.
#[must_use]
pub fn change(text: &[u8], section: &[u8], change: Change) -> Vec<u8> {
    let end_of_line: &[u8] =
        if text.is_empty() || text.windows(2).any(|pair| pair == b"\r\n") { b"\r\n" } else { b"\n" };
    let mut lines: Vec<Vec<u8>> = text.split_inclusive(|&byte| byte == b'\n').map(<[u8]>::to_vec).collect();
    let entry = |name: &[u8], value: &[u8]| [name, b"=", value, end_of_line].concat();
    let start = lines.iter().position(|line| section_of(line).is_some_and(|name| same(name, section)));
    let Some(start) = start else {
        if let Change::Set { name, value } = change {
            if let Some(last) = lines.last_mut().filter(|last| !last.ends_with(b"\n")) {
                last.extend_from_slice(end_of_line);
            }
            lines.push([b"[", section, b"]", end_of_line].concat());
            lines.push(entry(name, value));
        }
        return lines.concat();
    };
    let after = lines[start + 1..].iter().position(|line| section_of(line).is_some());
    let end = after.map_or(lines.len(), |after| start + 1 + after);
    let found = |name: &[u8]| {
        let is_it = |line: &Vec<u8>| entry_of(line).is_some_and(|(found, _)| same(found, name));
        lines[start + 1..end].iter().position(is_it).map(|at| start + 1 + at)
    };
    match change {
        Change::RemoveSection => drop(lines.drain(start..end)),
        Change::Remove { name } => {
            if let Some(at) = found(name) {
                lines.remove(at);
            }
        }
        Change::Set { name, value } => match found(name) {
            Some(at) => lines[at] = entry(name, value),
            None => {
                let last = (start..end).rev().find(|&at| !lines[at].trim_ascii().is_empty()).unwrap_or(start);
                if !lines[last].ends_with(b"\n") {
                    lines[last].extend_from_slice(end_of_line);
                }
                lines.insert(last + 1, entry(name, value));
            }
        },
    }
    lines.concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &[u8] = b"; Revenant\r\n[Display]\r\nSoftware3D = Yes\r\nWidth=640\r\n\r\n[Paths]\r\nMoviePath=\".\\Resources\\FMV\"\r\n";

    #[test]
    fn values_are_found_whatever_their_case() {
        assert_eq!(sections(FILE), [&b"Display"[..], b"Paths"]);
        assert_eq!(names(FILE, b"display"), [&b"Software3D"[..], b"Width"]);
        assert_eq!(value(FILE, b"DISPLAY", b"software3d"), Some(&b"Yes"[..]));
        assert_eq!(value(FILE, b"Paths", b"MoviePath"), Some(&b".\\Resources\\FMV"[..]));
        assert_eq!(value(FILE, b"Paths", b"Width"), None);
        assert_eq!(value(FILE, b"Sound", b"Width"), None);
        // A comment is not a value.
        assert_eq!(value(b"[A]\n;b=1\n", b"A", b";b"), None);
    }

    #[test]
    fn numbers_are_read_as_windows_does() {
        for (text, number) in [(&b"640"[..], 640), (b"0x1F", 31), (b"12px", 12), (b"Yes", 0), (b"", 0)] {
            assert_eq!(super::number(text), number);
        }
        assert_eq!(super::number(b"-2").cast_signed(), -2);
    }

    #[test]
    fn changes_keep_the_rest() {
        let set = |text: &[u8], section: &[u8], name: &[u8], value: &[u8]| {
            String::from_utf8(change(text, section, Change::Set { name, value })).unwrap()
        };
        let text = set(FILE, b"display", b"WIDTH", b"800");
        assert_eq!(text, String::from_utf8_lossy(FILE).replace("Width=640", "WIDTH=800"));
        let text = set(FILE, b"Display", b"Height", b"480");
        assert_eq!(text, String::from_utf8_lossy(FILE).replace("Width=640\r\n", "Width=640\r\nHeight=480\r\n"));
        let text = set(FILE, b"Sound", b"Volume", b"9");
        assert_eq!(text, format!("{}[Sound]\r\nVolume=9\r\n", String::from_utf8_lossy(FILE)));
        // A file without an end of line keeps its own kind of them.
        assert_eq!(set(b"[A]\nb=1", b"A", b"c", b"2"), "[A]\nb=1\nc=2\n");
        assert_eq!(set(b"", b"A", b"b", b"1"), "[A]\r\nb=1\r\n");
        let removed = change(FILE, b"Display", Change::Remove { name: b"width" });
        assert_eq!(removed, String::from_utf8_lossy(FILE).replace("Width=640\r\n", "").as_bytes());
        let removed = change(FILE, b"paths", Change::RemoveSection);
        assert_eq!(removed, &FILE[..FILE.len() - b"[Paths]\r\nMoviePath=\".\\Resources\\FMV\"\r\n".len()]);
        assert_eq!(change(FILE, b"None", Change::RemoveSection), FILE);
    }
}
