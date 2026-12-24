//! What is known of some games, which they need and cannot be found out. Games are known by the name of the
//! product that their program declares in its version.

use std::sync::LazyLock;

use crate::registry::Registry;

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

/// What the program that prepares a game writes in the registry, for the ones that do not start without it. That
/// program does not need to run: these are the choices that suit us, and the ones that it does write come first.
/// Arcturus draws by its own choice of device, which here is always the same one.
#[must_use]
pub fn settings() -> &'static Registry {
    const TEXT: &str = r#"REGEDIT4
[HKEY_LOCAL_MACHINE\Software\ProjectArcturus\Arcturus\Video Setup]
"IsFullScreenMode"=dword:00000001
"IsLowResTexture"=dword:00000000
"IsLowResSprite"=dword:00000000
"UseCompressedTexture"=dword:00000000
"Width"=dword:00000280
"Height"=dword:000001e0
"BitPerPixel"=dword:00000010
"FrameSkip"=dword:00000001
"ZBufferSort"=dword:00000000
"WFogRender"=dword:00000000
"Filtering"=dword:00000001
"SprFiltering"=dword:00000000
"TexelShift"=dword:00000000
"SingleDecal"=dword:00000000
"DeviceName"="RGB Emulation"
"GuidDevice"=hex(3):60,5c,66,a4,73,26,cf,11,a3,1a,00,aa,00,b9,33,56
"GuidDriver"=hex(3):00,00,00,00,00,00,00,00,00,00,00,00,00,00,00,00
[HKEY_LOCAL_MACHINE\Software\ProjectArcturus\Arcturus\Sound Setup]
"Use3DSound"=dword:00000000
"SoundDriver"=dword:00000000
"SoundOutput"=dword:00000000
"UseSound"=dword:00000001
"#;
    static SETTINGS: LazyLock<Registry> = LazyLock::new(|| Registry::from_text(TEXT).unwrap_or_default());
    &SETTINGS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::join;

    #[test]
    fn settings_are_read_by_the_path_of_their_key() {
        let path = join("hklm", "Software\\ProjectArcturus\\Arcturus\\Video Setup");
        assert!(settings().exists(&path));
        assert_eq!(settings().get(&path, "WIDTH").expect("known").data, 640_u32.to_le_bytes());
        assert_eq!(settings().get(&path, "GuidDevice").expect("known").data.len(), 16);
    }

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
