//! Installers made with Inno Setup, such as the ones of GOG: how they are known, and which program of what they
//! installed is the game.

use crate::registry::{Registry, Value};

/// Where the identity of an installer is, in its resources: before the files that it brings.
pub const HEAD: usize = 0x10_0000;

/// Installs without windows and without questions.
pub const SILENT: [&str; 3] = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"];

/// Whether a program is one of these installers, from its first `HEAD` bytes.
#[must_use]
pub fn is_inno(head: &[u8]) -> bool {
    const IDENTITY: &[u8] = b"JR.Inno.Setup";
    head.windows(IDENTITY.len()).any(|part| part == IDENTITY)
}

/// The folders of what was installed, as the installers write them in the registry.
#[must_use]
pub fn installed_folders(registry: &Registry) -> Vec<String> {
    const UNINSTALL: &str = r"hklm\software\microsoft\windows\currentversion\uninstall";
    let keys = (0..).map_while(|index| registry.child(UNINSTALL, index));
    let folder = |key| registry.get(&format!(r"{UNINSTALL}\{key}"), "Inno Setup: App Path");
    let written = |value: &Value| crate::text::decode(&value.data).trim_end_matches('\0').to_owned();
    keys.filter_map(folder).map(written).collect()
}

/// The program that opens the game, from the file `goggame-*.info` of GOG, in the folder of the game.
#[must_use]
pub fn gog_program(info: &str) -> Option<String> {
    let task = info.split('{').find(|task| task.contains("\"isPrimary\": true"))?;
    let path = task.split_once("\"path\": \"")?.1.split_once('"')?.0;
    Some(path.replace(r"\\", r"\"))
}

/// The one that looks like the game, among the programs of its folder: names with their sizes. It is the largest one
/// that is not known to be something else.
#[must_use]
pub fn likely_game(programs: &[(String, u64)]) -> Option<&str> {
    const OTHERS: [&str; 9] =
        ["unins", "setup", "install", "autorun", "config", "launcher", "register", "directx", "update"];
    let is_other = |name: &str| OTHERS.iter().any(|other| name.to_lowercase().contains(other));
    let games = programs.iter().filter(|(name, _)| !is_other(name));
    games.max_by_key(|(_, size)| *size).map(|(name, _)| name.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installer_is_known_by_its_identity() {
        assert!(is_inno(b"MZ...name=\"JR.Inno.Setup\"..."));
        assert!(!is_inno(b"MZ...Inno..."));
        assert!(!is_inno(b""));
    }

    #[test]
    fn folder_is_the_one_in_the_registry() {
        let text = "REGEDIT4\n\n[HKEY_LOCAL_MACHINE\\software\\microsoft\\windows\\currentversion\\uninstall\\a_is1]\n\
                    \"inno setup: app path\"=\"C:\\\\GOG Games\\\\A\"\n\n\
                    [HKEY_LOCAL_MACHINE\\software\\microsoft\\windows\\currentversion\\uninstall\\other]\n";
        let registry = Registry::from_text(text).expect("it is right");
        assert_eq!(installed_folders(&registry), ["C:\\GOG Games\\A"]);
        assert!(installed_folders(&Registry::default()).is_empty());
    }

    #[test]
    fn program_of_gog_is_the_primary_one() {
        let info = r#"{ "playTasks": [ { "name": "Manual", "path": "Manual.pdf" },
            { "isPrimary": true, "name": "Game", "path": "DOSBOX\\dosbox.exe" } ] }"#;
        assert_eq!(gog_program(info).as_deref(), Some(r"DOSBOX\dosbox.exe"));
        assert_eq!(gog_program("{ \"isPrimary\": true"), None);
    }

    #[test]
    fn game_is_the_largest_program_that_is_not_a_tool() {
        let programs =
            [("unins000.exe", 9), ("GCT Setup.exe", 8), ("anox.exe", 5), ("dparse.exe", 2)].map(|(a, b)| (a.into(), b));
        assert_eq!(likely_game(&programs), Some("anox.exe"));
        assert_eq!(likely_game(&programs[..2]), None);
    }
}
