//! The folders where the window opens and saves files.

use std::path::{Path, PathBuf};

/// The folder of the pictures, from the text of `~/.config/user-dirs.dirs`, or `~/Pictures` if it has none.
pub fn pictures(user_dirs: &str, home: &Path) -> PathBuf {
    let line = user_dirs.lines().find_map(|line| line.trim().strip_prefix("XDG_PICTURES_DIR="));
    let folder = line.map(|value| value.trim_matches('"')).map(|value| match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    });
    folder.filter(|folder| folder.is_absolute()).unwrap_or_else(|| home.join("Pictures"))
}

/// Where to start looking for a file: for a game, the folder above the one of `game`, so that the other games are
/// there too; for a disc, the folder of `disc`, else the one of the game.
pub fn start<'a>(game: Option<&'a Path>, disc: Option<&'a Path>, is_disc: bool) -> Option<&'a Path> {
    let in_game = game.and_then(Path::parent);
    if is_disc { disc.and_then(Path::parent).or(in_game) } else { in_game.and_then(Path::parent) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_where_the_user_said() {
        let home = Path::new("/home/ana");
        let user_dirs =
            "# made by xdg-user-dirs\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\n  XDG_PICTURES_DIR=\"$HOME/Imagens\"\n";
        assert_eq!(pictures(user_dirs, home), Path::new("/home/ana/Imagens"));
        assert_eq!(pictures("XDG_PICTURES_DIR=\"/data/photos\"", home), Path::new("/data/photos"));
        assert_eq!(pictures("XDG_PICTURES_DIR=\"$HOME\"", home), home);
        for without in ["", "XDG_DESKTOP_DIR=\"$HOME/Desktop\"", "XDG_PICTURES_DIR=\"photos\"", "XDG_PICTURES_DIR="] {
            assert_eq!(pictures(without, home), Path::new("/home/ana/Pictures"), "{without:?}");
        }
    }

    #[test]
    fn games_are_looked_for_beside_the_last_one_and_discs_beside_theirs() {
        let game = Some(Path::new("/games/StarCraft/StarCraft.exe"));
        let disc = Some(Path::new("/discs/starcraft.iso"));
        assert_eq!(start(game, disc, false), Some(Path::new("/games")));
        assert_eq!(start(game, disc, true), Some(Path::new("/discs")));
        assert_eq!(start(game, None, true), Some(Path::new("/games/StarCraft")));
        assert_eq!(start(None, disc, false), None);
        assert_eq!(start(None, None, true), None);
    }
}
