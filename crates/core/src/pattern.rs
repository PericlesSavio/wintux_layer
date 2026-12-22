//! Patterns of file names, such as `*.DAT`.

use crate::text::same_name;

pub fn matches(pattern: &str, name: &str) -> bool {
    // For Windows, a name without a dot has an empty extension: `*.*` finds everything and `*.` finds
    // only names without extension.
    if !name.contains('.')
        && let Some(stem) = pattern.strip_suffix(".*").or_else(|| pattern.strip_suffix('.'))
    {
        return matches_exactly(stem, name);
    }
    matches_exactly(pattern, name)
}

fn matches_exactly(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let same = |a: char, b: char| a == b || same_name(a.encode_utf8(&mut [0; 4]), b.encode_utf8(&mut [0; 4]));
    let (mut p, mut n) = (0, 0);
    // Where to resume, one character further, when the text after the last `*` does not fit.
    let mut retry = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                retry = Some((p + 1, n));
                p += 1;
            }
            Some(&wanted) if wanted == '?' || same(wanted, name[n]) => {
                p += 1;
                n += 1;
            }
            _ => {
                let Some((after_star, start)) = retry else { return false };
                retry = Some((after_star, start + 1));
                p = after_star;
                n = start + 1;
            }
        }
    }
    pattern[p..].iter().all(|&rest| rest == '*')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    #[test]
    fn common_patterns_find_what_windows_finds() {
        for (pattern, name, expected) in [
            ("*.dat", "SAVE1.DAT", true),
            ("*.dat", "save.data", false),
            ("save?.dat", "save1.dat", true),
            ("save?.dat", "save10.dat", false),
            ("*", "anything", true),
            ("*.*", "README", true),
            ("README.*", "readme", true),
            ("*.", "README", true),
            ("*.", "readme.txt", false),
            ("*a*b*", "xxaxxbxx", true),
            ("*a*b", "xxbxxa", false),
            ("", "a", false),
        ] {
            assert_eq!(matches(pattern, name), expected, "{pattern} on {name}");
        }
    }

    fn slow(pattern: &[u8], name: &[u8]) -> bool {
        match (pattern.first(), name.first()) {
            (None, None) => true,
            (Some(b'*'), _) => slow(&pattern[1..], name) || (!name.is_empty() && slow(pattern, &name[1..])),
            (Some(&wanted), Some(&found)) => (wanted == b'?' || wanted == found) && slow(&pattern[1..], &name[1..]),
            _ => false,
        }
    }

    #[test]
    fn random_patterns_agree_with_a_simple_version() {
        for_each_seed(20_000, |random| {
            let pattern: String =
                (0..random.below(7)).map(|_| ['a', 'b', '*', '?'][random.below(4) as usize]).collect();
            let name: String = (0..random.below(9)).map(|_| ['a', 'b'][random.below(2) as usize]).collect();
            assert_eq!(
                matches_exactly(&pattern, &name),
                slow(pattern.as_bytes(), name.as_bytes()),
                "{pattern} on {name}"
            );
        });
    }
}
