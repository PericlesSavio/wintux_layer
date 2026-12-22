//! What is around the program: the computer, the keyboard, the mouse, the sound and the timers.

use std::ffi::OsString;
use std::path::Path;

use crate::common::{compile_exe, compile_exe_with, empty_folder, settings_folder, wintux};
use crate::iso_writer;

/// Runs a program that ends with "ok", and returns what it left in the error output.
fn run(options: &[&str], program: &Path) -> String {
    let options = options.iter().map(OsString::from);
    let output = wintux(options.chain([program.into()]));
    let (answer, error) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success() && answer == "ok", "{answer} {error}");
    error.into_owned()
}

#[test]
fn computer_is_one_with_windows_98() {
    let program = compile_exe("system", &empty_folder("devices_system"));
    let report = run(&["--report"], &program);
    let expected = "Notes of the program for its authors:\n  a note\n";
    assert!(report.contains(expected), "{report}");
    for not_found in ["WIN.INI: [Game] Speed", "registry: hklm\\software\\game, value \"Speed\""] {
        assert!(report.contains(&format!("  {not_found}\n")), "{report}");
    }
}

#[test]
fn disc_is_a_second_drive_where_nothing_changes() {
    let folder = empty_folder("devices_disc");
    let program = compile_exe("disc", &folder);
    let disc = folder.join("cd");
    std::fs::create_dir_all(disc.join("Data")).unwrap();
    std::fs::write(disc.join("Data/install.exe"), "disc").unwrap();
    let report = run(&["--report", "--cd", disc.to_str().expect("plain name")], &program);
    let notes = ["another program, which is not supported yet: Editor.exe", "the name of the disc"];
    assert!(notes.iter().all(|note| report.contains(&format!("  {note}\n"))), "{report}");
    assert_eq!(std::fs::read(disc.join("Data/install.exe")).unwrap(), b"disc");
}

#[test]
fn image_of_a_disc_is_the_same_as_the_disc() {
    let folder = empty_folder("devices_image");
    let program = compile_exe("disc", &folder);
    let image = folder.join("game.iso");
    for is_joliet in [false, true] {
        std::fs::write(&image, iso_writer::write("GAME 1", &[("DATA/INSTALL.EXE", b"disc")], is_joliet)).unwrap();
        let output = wintux([OsString::from("--cd"), image.clone().into(), program.clone().into()]);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success() && output.stdout == b"GAME 1ok" && error.is_empty(), "{output:?}");
    }
    // The same disc as a copy with whole sectors, alone and through its sheet, which writes its name in another case.
    let mut whole = Vec::new();
    for (number, sector) in iso_writer::write("GAME 1", &[("DATA/INSTALL.EXE", b"disc")], true).chunks(2048).enumerate()
    {
        let start = whole.len();
        whole.extend([&[0][..], &[255; 10], &[0, 0, 2, u8::try_from(number).unwrap(), 1]].concat());
        whole.extend(sector);
        whole.resize(start + 2352, 0);
    }
    std::fs::write(folder.join("Game.BIN"), whole).unwrap();
    let sheet = folder.join("game.cue");
    std::fs::write(&sheet, "FILE \"GAME.bin\" BINARY\r\n  TRACK 01 MODE1/2352\r\n    INDEX 01 00:00:00\r\n").unwrap();
    for disc in [folder.join("Game.BIN"), sheet.clone()] {
        let output = wintux([OsString::from("--cd"), disc.into(), program.clone().into()]);
        assert!(output.status.success() && output.stdout == b"GAME 1ok" && output.stderr.is_empty(), "{output:?}");
    }
    let music = folder.join("music.cue");
    std::fs::write(&music, "FILE \"a.bin\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n").unwrap();
    for (disc, reason) in [
        ("/nonexistent", "No such file"),
        (program.to_str().unwrap(), "not the image of a CD-ROM"),
        (music.to_str().unwrap(), "only has music"),
    ] {
        let output = wintux(["--cd", disc, "game.exe"]);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && error.contains(disc) && error.contains(reason), "{error}");
    }
}

#[test]
fn saved_disc_is_there_the_next_time() {
    let folder = empty_folder("devices_saved");
    let program = compile_exe("disc", &folder);
    let (image, link) = (folder.join("game.iso"), folder.join("link.exe"));
    std::fs::write(&image, iso_writer::write("SAVED", &[("DATA/INSTALL.EXE", b"disc")], false)).unwrap();
    std::os::unix::fs::symlink(&program, &link).unwrap();
    let play = |options: &[&str], program: &Path| {
        let output = wintux(options.iter().map(OsString::from).chain([program.into()]));
        (String::from_utf8(output.stdout).unwrap(), String::from_utf8(output.stderr).unwrap())
    };
    // Only this test writes in the settings.
    let settings = settings_folder().join("wintux/games.conf");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let other = "[/other.exe]\ncd = /other.iso\n";
    std::fs::write(&settings, other).unwrap();
    let place = settings.to_str().unwrap();

    assert_eq!(play(&[], &program), ("drives".to_owned(), String::new()));
    let (answer, error) = play(&["--cd", image.to_str().unwrap(), "--save"], &program);
    assert!(answer == "SAVEDok" && error.contains(place), "{answer} {error}");
    let written = std::fs::read_to_string(&settings).unwrap();
    assert_eq!(written, format!("{other}\n[{}]\ncd = {}\n", program.display(), image.display()));
    // Another setting does not change this one.
    let (answer, error) = play(&["--window", "--save"], &program);
    assert!(answer == "SAVEDok" && error.contains(place), "{answer} {error}");
    let written = std::fs::read_to_string(&settings).unwrap();
    let section = format!("[{}]\nwindow = yes\ncd = {}\n", program.display(), image.display());
    assert_eq!(written, format!("{other}\n{section}"));
    for program in [&program, &link] {
        let (answer, error) = play(&[], program);
        assert!(answer == "SAVEDok" && error.contains(&format!("{place}, line 6")), "{answer} {error}");
    }

    // The fix of the menu, for games whose installer wrote where the disc is.
    std::fs::write(&settings, format!("{other}\n{section}disc-in-registry = yes\n")).unwrap();
    let (answer, error) = play(&[], &program);
    assert!(answer == "SAVEDfixedok", "{answer} {error}");
    std::fs::write(&settings, format!("{other}\n{section}disc-in-registry = no\n")).unwrap();
    assert_eq!(play(&[], &program).0, "SAVEDok");

    // The fix turns on by itself when a game asks for its disc after looking for its path, but not if the user said no.
    let asks = compile_exe("asks_disc", &folder);
    let disc = ["--cd", image.to_str().unwrap()];
    assert_eq!(play(&[], &asks).0, "gave up");
    assert_eq!(play(&disc, &asks).0, "found");
    let written = std::fs::read_to_string(&settings).unwrap();
    assert!(written.ends_with(&format!("[{}]\ndisc-in-registry = yes\n", asks.display())), "{written}");
    std::fs::write(&settings, format!("[{}]\ndisc-in-registry = no\n", asks.display())).unwrap();
    assert_eq!(play(&disc, &asks).0, "gave up");
    std::fs::write(&settings, format!("{other}\n{section}")).unwrap();

    std::fs::remove_file(&image).unwrap();
    let (answer, error) = play(&[], &program);
    assert!(answer == "drives" && error.contains(&format!("{place}, line 6: the disc")), "{answer} {error}");
}

#[test]
fn texts_are_made_and_converted() {
    run(&[], &compile_exe("texts", &empty_folder("devices_texts")));
}

/// Writes a file `.res`, which the linker puts in the program. Each resource has its kind, its name and its data.
#[expect(clippy::unwrap_used, reason = "only a test")]
fn write_resources(file: &Path, resources: &[(&str, u16, &[u8])]) {
    let mut out = Vec::new();
    let mut add = |kind: &str, name: u16, data: &[u8]| {
        let mut ids = match kind.parse::<u16>() {
            Ok(number) => vec![0xFFFF, number],
            Err(_) => kind.encode_utf16().chain([0]).collect(),
        };
        ids.extend([0xFFFF, name]);
        ids.resize(ids.len().next_multiple_of(2), 0);
        // The sizes of the data and of this header, the names, and then the version, the flags and the language.
        out.extend(u32::try_from(data.len()).unwrap().to_le_bytes());
        out.extend(u32::try_from(8 + ids.len() * 2 + 16).unwrap().to_le_bytes());
        out.extend(ids.iter().flat_map(|id| id.to_le_bytes()));
        out.extend([0, 0, 0, 0, 0, 0, 0x16, 0x04, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    };
    // The format starts with an empty one.
    add("0", 0, &[]);
    resources.iter().for_each(|&(kind, name, data)| add(kind, name, data));
    std::fs::write(file, out).unwrap();
}

#[test]
fn program_uses_what_it_carries_and_its_window() {
    let folder = empty_folder("devices_carries");
    let units = |units: &[u16]| units.iter().flat_map(|unit| unit.to_le_bytes()).collect::<Vec<u8>>();
    // The group of the texts 16 to 31, where only the number 19 is not empty.
    let mut group = vec![0; 19];
    group.splice(3..4, [3, 0x4F, 0x6C, 0xE1]);
    // `Ctrl` with `S`, and F1, which is the last one.
    let shortcuts = units(&[0x09, 0x53, 0x9C4, 0, 0x81, 0x70, 5, 0]);
    // The start of `VS_FIXEDFILEINFO`: a signature, the version of the structure and the one of the file.
    let mut version = vec![0; 92];
    for (at, number) in [(40, 0xFEEF_04BD), (44, 0x1_0000), (48, 0x1_0002), (52, 0x3_0004_u32)] {
        version[at..at + 4].copy_from_slice(&number.to_le_bytes());
    }
    let file = folder.join("carries.res");
    let resources: [(&str, u16, &[u8]); 4] =
        [("6", 2, &units(&group)), ("9", 7, &shortcuts), ("16", 1, &version), ("CODE", 202, b"data!")];
    write_resources(&file, &resources);
    let program = compile_exe_with(file.to_str().expect("plain name"), "carries", &folder);
    let picture = folder.join("picture.png");
    let options = ["--report", "--capture", "15", picture.to_str().expect("plain name")];
    let script = ["--input", "0.8:s 1:ctrl 1.03:s"];
    let output = wintux(options.iter().chain(&script).map(OsString::from).chain([program.into()]));
    let (answer, report) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(answer == "ok", "{answer} {report}");
    assert!(report.contains("  resource Number(203) of the kind Text(\"CODE\")\n"), "{report}");
}

#[test]
fn dialog_box_is_answered_by_its_buttons() {
    let folder = empty_folder("devices_dialogs");
    let units = |text: &str| text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    // The box: its style, with a font, three items (the default button is not the first), where and how large, then no menu, no class and its title.
    let mut template = [0x80C8_00C0u32.to_le_bytes(), [0; 4]].concat();
    template.extend([3, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0]);
    template.extend(units("Disc"));
    template.extend([8, 0]);
    template.extend(units("MS Sans Serif"));
    for (style, id, class, text) in
        [(0x5001_0000u32, 2u16, 0x80u16, "&Quit"), (0x5001_0001, 1, 0x80, "OK"), (0x5002_0000, 1000, 0x82, "?")]
    {
        template.resize(template.len().next_multiple_of(4), 0);
        template.extend(style.to_le_bytes());
        template.extend([0; 12]);
        template.extend(id.to_le_bytes());
        template.extend([0xFF, 0xFF]);
        template.extend(class.to_le_bytes());
        template.extend(units(text));
        template.extend([0, 0]);
    }
    let file = folder.join("dialogs.res");
    write_resources(&file, &[("5", 5, &template)]);
    let program = compile_exe_with(file.to_str().expect("plain name"), "dialogs", &folder);
    let error = run(&["--report"], &program);
    // What the box says, with the text that the program gave it, told once while it repeats.
    assert_eq!(error.matches("the program says: Disc: DISC.DAT\n").count(), 1, "{error}");
    assert!(error.contains("\n  Disc: DISC.DAT (2 times in a row)\n"), "{error}");
}

#[test]
fn keyboard_and_mouse_reach_the_window() {
    let folder = empty_folder("devices_input");
    let program = compile_exe("input", &folder);
    let picture = folder.join("picture.png");
    let options = ["--capture", "15", picture.to_str().expect("plain name")];
    let script = ["--input", "0.5:a 0.7:left-arrow 0.9:20x30 1.1:left 1.3:right"];
    let output = wintux(options.iter().chain(&script).map(OsString::from).chain([program.into()]));
    let (answer, error) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    // The program draws nothing, so there is no picture.
    assert!(answer == "ok" && error.contains("the program says: Game: No disc"), "{answer} {error}");
}

/// The first position where `count` moments have this value, and how many do after it.
fn find(sound: &[[i16; 2]], value: [i16; 2], count: usize) -> Option<(usize, usize)> {
    let start = sound.windows(count).position(|moments| moments.iter().all(|&moment| moment == value))?;
    Some((start, sound[start..].iter().take_while(|&&moment| moment == value).count()))
}

#[test]
fn volume_changes_all_the_sounds() {
    let folder = empty_folder("devices_volume");
    let program = compile_exe("plays", &folder);
    let play = |options: &[&str]| {
        let file = folder.join("sound.wav");
        run(&[&["--capture", "15", file.to_str().expect("plain name")], options].concat(), &program);
        let file = std::fs::read(file).expect("the sound was saved");
        let sound = file[44..].as_chunks::<2>().0.iter().map(|&value| i16::from_le_bytes(value));
        sound.max().expect("some sound")
    };
    // The loudest moment has 1100.
    assert_eq!([play(&["--volume", "50%"]), play(&["--mute"])], [550, 0]);
}

#[test]
fn sounds_play_together_and_timers_call_the_program() {
    const SECOND: usize = 44_100;
    let folder = empty_folder("devices_plays");
    let program = compile_exe("plays", &folder);
    let file = folder.join("sound.wav");
    run(&["--capture", "15", file.to_str().expect("plain name")], &program);

    let file = std::fs::read(file).expect("the sound was saved");
    let size = u32::from_le_bytes(file[40..44].try_into().expect("four bytes")) as usize;
    assert_eq!((&file[..4], &file[8..16], &file[36..40]), (&b"RIFF"[..], &b"WAVEfmt "[..], &b"data"[..]));
    assert_eq!(file.len(), 44 + size);
    let sound: Vec<[i16; 2]> = file[44..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| [i16::from_le_bytes([bytes[0], bytes[1]]), i16::from_le_bytes([bytes[2], bytes[3]])])
        .collect();
    // First one alone, then with the copy: 20 decibels less, and 20 more on the left.
    let (alone, _) = find(&sound, [1000; 2], SECOND / 10).expect("one sound");
    let (both, _) = find(&sound, [1010, 1100], SECOND / 10).expect("two sounds");
    assert!(sound[..alone].iter().all(|&moment| moment == [0; 2]) && alone < both, "{alone} {both}");
    // Half of the speed is twice the time: 2000 moments become 4000.
    let end = sound.iter().rposition(|&moment| moment == [1000; 2]).expect("one sound again");
    let length = sound[..=end].iter().rev().take_while(|&&moment| moment == [1000; 2]).count();
    assert!((3990..=4000 + SECOND / 5).contains(&length), "{length}");
    assert!(sound[end + 5..].iter().all(|&moment| moment == [0; 2]));
}

#[test]
fn program_without_sound_has_no_capture_of_it() {
    let folder = empty_folder("devices_silence");
    let program = compile_exe("print_line", &folder);
    let output = wintux([Path::new("--capture"), Path::new("9"), &folder.join("sound.wav"), &program]);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.code() == Some(7) && error.contains("no capture: the game played no sound"), "{error}");
}
