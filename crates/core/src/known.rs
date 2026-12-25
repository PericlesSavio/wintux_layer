//! What is known of some games, which they need and cannot be found out. Games are known by the name of the
//! product that their program declares in its version.

use std::sync::LazyLock;

use crate::crypt::{Rc4, md5};
use crate::registry::{Registry, Value};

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

/// Whether the game takes its cursor farther than the mouse went, as `FastCursor` says.
#[must_use]
pub fn has_fast_cursor(product: &str) -> bool {
    product.trim() == "NightStone"
}

/// What the program that prepares a game writes in the registry, for the ones that do not start without it. That
/// program does not need to run: these are the choices that suit us, and the ones that it does write come first.
/// Arcturus draws by its own choice of device, which here is always the same one. Legend of the Ancient Dragon looks for
/// its films in the drive where it was installed, which here is always the first one, and Outlive for its folders.
/// The version of DirectX is there for every game, as in Windows: 8.1, the last one of which something is here. Total
/// Annihilation warns when it does not find it.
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
[HKEY_LOCAL_MACHINE\Software\Microsoft\DirectX]
"Version"="4.08.01.0881"
[HKEY_LOCAL_MACHINE\Software\Ancient Dragon]
"Install"="C:\\"
[HKEY_LOCAL_MACHINE\Software\Continuum Entertainment\Outlive]
"pathApp"="C:\\."
"pathCd"="C:\\."
"pathCdMusic"="C:\\Music"
"pathCdVideo"="C:\\Video"
"#;
    static SETTINGS: LazyLock<Registry> = LazyLock::new(|| Registry::from_text(TEXT).unwrap_or_default());
    &SETTINGS
}

/// The key that comes with a game, which its installer asks for and keeps hidden in the registry. The user writes it here
/// too: no key comes with this program.
#[derive(Clone, Copy, Debug)]
pub struct GameKey {
    /// Where the installer keeps it.
    pub path: &'static str,
    pub name: &'static str,
    /// What the game says of a wrong key.
    pub refusal: &'static str,
}

/// If the game is this product, and needs its key.
#[must_use]
pub fn game_key(product: &str) -> Option<GameKey> {
    (product.trim() == "Continuum Entertainment Outlive").then_some(GameKey {
        path: "hklm\\software\\continuum entertainment\\outlive",
        name: "data",
        refusal: "Invalid CD-Key",
    })
}

impl GameKey {
    /// The key as the installer of Outlive keeps it, from what the user wrote: 24 digits from 0 to F, in four groups. They
    /// are hidden by the serial number of the disk and the folder of the game. `None` if it is not like this; only the game
    /// knows whether it is right.
    #[must_use]
    pub fn hide(self, written: &str, serial: u32) -> Option<Value> {
        const BINARY: u32 = 3;
        const DIGITS: usize = 24;
        const SECRET: usize = 5;
        let is_apart = |letter: char| letter == '-' || letter.is_whitespace();
        let digits = written.chars().filter(|&letter| !is_apart(letter));
        let digits = digits.map(|letter| letter.to_digit(16).and_then(|digit| u8::try_from(digit).ok()));
        let digits = digits.collect::<Option<Vec<u8>>>().filter(|digits| digits.len() == DIGITS)?;
        let mut key: Vec<u8> = digits.chunks(2).map(|pair| pair[0] << 4 | pair[1]).collect();
        let folder = &settings().get(self.path, "pathApp")?.data;
        let hash = md5(&[&serial.to_le_bytes(), folder.strip_suffix(&[0])?].concat());
        // Windows 98 only takes 40 bits of it, and the others are zeros.
        let mut secret = [0; 16];
        secret[..SECRET].copy_from_slice(&hash[..SECRET]);
        Rc4::new(&secret)?.apply(&mut key);
        Some(Value { kind: BINARY, data: [&[0; 10][..], &key, &[0; 10]].concat() })
    }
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
        let version = settings().get(&join("hklm", "Software\\Microsoft\\DirectX"), "Version");
        assert_eq!(version.map(|value| value.data.as_slice()), Some(&b"4.08.01.0881\0"[..]));
        let path = join("hklm", "Software\\Ancient Dragon");
        assert_eq!(settings().get(&path, "Install").expect("known").data, b"C:\\\0");
    }

    #[test]
    fn folders_that_moved_are_known_by_where_they_were() {
        let moved = moved_folder(b"paths", b"MOVIEPATH", b".\\resources\\fmv").expect("known");
        assert_eq!((moved.product, moved.to), ("Cinematix Studios, Inc. Revenant", ".\\Disk2"));
        assert!(moved_folder(b"Paths", b"MoviePath", b".\\Movies").is_none());
        assert!(moved_folder(b"Paths", b"ImageryPath", b".\\Resources\\FMV").is_none());
    }

    #[test]
    fn keys_are_hidden_as_the_installer_does() {
        let key = game_key("Continuum Entertainment Outlive").expect("known");
        assert!(game_key("Outlaws").is_none());
        let hidden = key.hide(" 012345-6789ab-CDEF01-234567 ", 0x1998_0331).expect("24 digits");
        assert_eq!((hidden.kind, hidden.data.len()), (3, 32));
        // The digits are the ones that the game finds, by the same way.
        let mut secret = [0; 16];
        secret[..5].copy_from_slice(&md5(b"\x31\x03\x98\x19C:\\.")[..5]);
        let mut found = hidden.data[10..22].to_vec();
        Rc4::new(&secret).expect("a key").apply(&mut found);
        assert_eq!(found, b"\x01\x23\x45\x67\x89\xab\xcd\xef\x01\x23\x45\x67");
        for wrong in ["", "012345-6789ab-CDEF01-23456", "012345-6789ab-CDEF01-23456x", "012345-6789ab-CDEF01-2345678"] {
            assert!(key.hide(wrong, 1).is_none(), "{wrong}");
        }
    }

    #[test]
    fn discs_are_known_by_the_product() {
        assert_eq!(disc_name("Age of Empires"), Some("AOE"));
        assert_eq!(disc_name("Age of Empires Expansion"), None);
        assert_eq!(disc_name(""), None);
    }
}
