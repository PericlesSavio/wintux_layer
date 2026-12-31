//! For how long each game was played, in a file with one line for each: the seconds, a space and the path.

fn read_line(line: &str) -> Option<(u64, &str)> {
    let (seconds, path) = line.split_once(' ')?;
    Some((seconds.parse().ok()?, path))
}

/// The seconds of the game whose path `is_game` accepts. It may have more than one, by its links.
#[must_use]
pub fn of(text: &str, is_game: impl Fn(&str) -> bool) -> u64 {
    let lines = text.lines().filter_map(read_line).filter(|(_, path)| is_game(path));
    lines.fold(0, |sum, (seconds, _)| sum.saturating_add(seconds))
}

/// The text of the file after a game was played for some seconds more. `None` if its path does not fit in a line.
#[must_use]
pub fn add(text: &str, game: &str, seconds: u64) -> Option<String> {
    if game.contains(['\n', '\r']) {
        return None;
    }
    let total = of(text, |path| path == game).saturating_add(seconds);
    let others = text.lines().filter(|line| read_line(line).is_none_or(|(_, path)| path != game));
    let mut new: String = others.map(|line| format!("{line}\n")).collect();
    new.push_str(&format!("{total} {game}\n"));
    Some(new)
}

/// In hours and minutes, for people.
#[must_use]
pub fn shown(seconds: u64) -> String {
    match (seconds / 3600, seconds / 60 % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_of_each_game_grows_alone() {
        let text = add("", "/games/a b.exe", 50).unwrap();
        let text = add(&text, "/games/c.exe", 7).unwrap();
        let text = add(&text, "/games/a b.exe", 20).unwrap();
        assert_eq!(text, "7 /games/c.exe\n70 /games/a b.exe\n");
        assert_eq!(of(&text, |path| path.starts_with("/games/a")), 70);
        assert_eq!(of(&text, |_| true), 77);
        assert_eq!(of("", |_| true), 0);
    }

    #[test]
    fn strange_lines_stay_and_strange_paths_are_not_written() {
        assert_eq!(add("what\n-1 /a\n", "/a", 5).as_deref(), Some("what\n-1 /a\n5 /a\n"));
        assert_eq!(add("", "/a\n9 /b", 5), None);
        assert_eq!(of(&add(&format!("{} /a\n", u64::MAX), "/a", 5).unwrap(), |_| true), u64::MAX);
    }

    #[test]
    fn times_are_shown_in_hours_and_minutes() {
        for (seconds, expected) in
            [(0, "0 min"), (59, "0 min"), (3599, "59 min"), (3600, "1 h 0 min"), (444_300, "123 h 25 min")]
        {
            assert_eq!(shown(seconds), expected);
        }
    }
}
