//! What is known of some games, which they need and cannot be found out. Games are known by the name of the
//! product that their program declares in its version.

/// The name of the disc of a game, for a disc that is a folder: the name of an image is in it. Age of Empires plays
/// alone only with its disc, which it knows by this name.
#[must_use]
pub fn disc_name(product: &str) -> Option<&'static str> {
    const NAMES: [(&str, &str); 1] = [("Age of Empires", "AOE")];
    NAMES.iter().find(|(known, _)| *known == product).map(|&(_, name)| name)
}

/// A folder that a game reads in its `.ini` file, and the one where a version of the game has it instead: the product,
/// the section, the name, the folder that is read and the one to give in its place. The version of GOG of Revenant has
/// its videos in `Disk2`, a copy of its second disc, but its file still points to where the disc installed them.
pub struct MovedFolder {
    pub product: &'static str,
    pub to: &'static str,
}

/// The folder that may be given in place of the one that a game reads, if the game is this product. Letters are
/// compared without their case, as Windows does.
#[must_use]
pub fn moved_folder(section: &[u8], name: &[u8], value: &[u8]) -> Option<MovedFolder> {
    const MOVED: [(&str, &str, &str, &str, &str); 1] =
        [("Cinematix Studios, Inc. Revenant", "Paths", "MoviePath", ".\\Resources\\FMV", ".\\Disk2")];
    let same = |first: &[u8], second: &str| first.eq_ignore_ascii_case(second.as_bytes());
    MOVED
        .iter()
        .find(|(_, known_section, known_name, from, _)| {
            same(section, known_section) && same(name, known_name) && same(value, from)
        })
        .map(|&(product, .., to)| MovedFolder { product, to })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_that_moved_are_known_by_where_they_were() {
        let moved = moved_folder(b"paths", b"MOVIEPATH", b".\\resources\\fmv").expect("known");
        assert_eq!((moved.product, moved.to), ("Cinematix Studios, Inc. Revenant", ".\\Disk2"));
        assert!(moved_folder(b"Paths", b"MoviePath", b".\\Movies").is_none());
        assert!(moved_folder(b"Paths", b"ImageryPath", b".\\Resources\\FMV").is_none());
    }

    #[test]
    fn discs_are_known_by_the_product() {
        assert_eq!(disc_name("Age of Empires"), Some("AOE"));
        assert_eq!(disc_name("Age of Empires Expansion"), None);
        assert_eq!(disc_name(""), None);
    }
}
