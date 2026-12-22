//! The command line that a program receives: a single text, which it splits by itself.

/// Joins the arguments so that Microsoft's C library gives them back unchanged.
/// Rules from "Parsing C command-line arguments": a quote needs a backslash before it, and backslashes only
/// need to be doubled when they come right before a quote.
pub fn join<'a>(program: &str, arguments: impl IntoIterator<Item = &'a str>) -> String {
    // The name of the program follows simpler rules: always between quotes, and it cannot contain one.
    let mut line = format!("\"{program}\"");
    for argument in arguments {
        line.push(' ');
        if !argument.is_empty() && !argument.contains([' ', '\t', '"']) {
            line.push_str(argument);
            continue;
        }
        line.push('"');
        let mut backslashes = 0;
        for character in argument.chars() {
            match character {
                '\\' => backslashes += 1,
                '"' => {
                    line.extend(std::iter::repeat_n('\\', backslashes + 1));
                    backslashes = 0;
                }
                _ => backslashes = 0,
            }
            line.push(character);
        }
        line.extend(std::iter::repeat_n('\\', backslashes));
        line.push('"');
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    /// Splits the arguments as the C library does, by the same rules.
    fn split(line: &str) -> Vec<String> {
        let mut arguments = Vec::new();
        let mut characters = line.chars().peekable();
        loop {
            while characters.next_if(|&character| character == ' ').is_some() {}
            if characters.peek().is_none() {
                return arguments;
            }
            let (mut argument, mut quoted) = (String::new(), false);
            while let Some(&character) = characters.peek() {
                if character == ' ' && !quoted {
                    break;
                }
                let mut backslashes = 0;
                while characters.next_if_eq(&'\\').is_some() {
                    backslashes += 1;
                }
                let quote = characters.next_if_eq(&'"').is_some();
                let kept = if quote { backslashes / 2 } else { backslashes };
                argument.extend(std::iter::repeat_n('\\', kept));
                match (quote, backslashes) {
                    (true, count) if count % 2 == 1 => argument.push('"'),
                    (true, _) => quoted = !quoted,
                    (false, 0) => argument.extend(characters.next()),
                    (false, _) => {}
                }
            }
            arguments.push(argument);
        }
    }

    #[test]
    fn arguments_are_quoted_only_when_needed() {
        assert_eq!(join("C:\\GAME.EXE", ["-w", "a b", ""]), r#""C:\GAME.EXE" -w "a b" """#);
        assert_eq!(join("G", ["C:\\a b\\", "\"x\""]), r#""G" "C:\a b\\" "\"x\"""#);
    }

    #[test]
    fn random_arguments_come_back_unchanged() {
        for_each_seed(20_000, |random| {
            let arguments: Vec<String> = (0..random.below(4))
                .map(|_| (0..random.below(7)).map(|_| ['a', ' ', '\\', '"'][random.below(4) as usize]).collect())
                .collect();
            let line = join("G", arguments.iter().map(String::as_str));
            assert_eq!(split(&line)[1..], arguments, "{line}");
        });
    }
}
