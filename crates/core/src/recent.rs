//! The games that were played last, newest first: one path in each line of a file.

/// How many are kept.
pub const MOST: usize = 8;

/// The paths of a file of this list, without empty lines and repeated ones, up to `MOST`.
#[must_use]
pub fn read(text: &str) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if paths.len() < MOST && !paths.iter().any(|path| path == line) {
            paths.push(line.to_owned());
        }
    }
    paths
}

/// The text of the list after a game was played: it goes to the top, and the oldest leaves when there are too many.
#[must_use]
pub fn played(text: &str, path: &str) -> String {
    let mut paths = read(text);
    paths.retain(|other| other != path);
    paths.insert(0, path.to_owned());
    paths.truncate(MOST);
    paths.iter().map(|path| format!("{path}\n")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_game_played_goes_to_the_top() {
        let text = played("", "/games/a.exe");
        assert_eq!(text, "/games/a.exe\n");
        let text = played(&played(&text, "/games/b.exe"), "/games/a.exe");
        assert_eq!(read(&text), ["/games/a.exe", "/games/b.exe"]);
        let many: String = (0..20).map(|number| format!("/games/{number}.exe\n\n")).collect();
        let text = played(&many, "/games/new.exe");
        assert_eq!(text.lines().count(), MOST);
        assert_eq!(read(&text)[..2], ["/games/new.exe", "/games/0.exe"]);
        assert_eq!(read("/a\n/a\n  /b  \n"), ["/a", "/b"]);
    }
}
