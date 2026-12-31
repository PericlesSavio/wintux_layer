//! What is around the program: the computer, the keyboard, the mouse, the sound and the timers.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::common::{compile_exe, compile_exe_with, empty_folder, settings_folder, wintux, wintux_with_data};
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
    // Our linker is newer than the ones of the time, whose programs are told that this is Windows XP, and it asks for a newer Windows.
    let mut bytes = std::fs::read(&program).unwrap();
    let header = u32::from_le_bytes(bytes[60..64].try_into().unwrap()) as usize;
    bytes[header + 26] = 6;
    bytes[header + 72] = 4;
    std::fs::write(&program, bytes).unwrap();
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
    let notes = ["another program: Editor.exe", "the name of the disc"];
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
    let whole = whole_sectors(&iso_writer::write("GAME 1", &[("DATA/INSTALL.EXE", b"disc")], true));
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

/// The sectors of an image with what a drive reads around them.
fn whole_sectors(image: &[u8]) -> Vec<u8> {
    let mut whole = Vec::new();
    for (number, sector) in image.chunks(2048).enumerate() {
        let start = whole.len();
        whole.extend([&[0][..], &[255; 10], &[0, 0, 2, u8::try_from(number).expect("a small image"), 1]].concat());
        whole.extend(sector);
        whole.resize(start + 2352, 0);
    }
    whole
}

/// A disc with data, and music in two tracks: one after the data in the same file, and one in another file.
fn disc_with_music(folder: &Path) -> (PathBuf, Vec<[i16; 2]>, Vec<[i16; 2]>) {
    const SECOND: usize = 44_100;
    let mut whole = whole_sectors(&iso_writer::write("MUSIC", &[("A.TXT", b"a")], false));
    let sectors = whole.len() / 2352;
    let second: Vec<[i16; 2]> = (0..SECOND)
        .map(|index| i16::try_from(index % 20_000 + 1).expect("small"))
        .map(|value| [value, -value])
        .collect();
    let third = vec![[2222, 1111]; SECOND];
    let bytes = |sound: &[[i16; 2]]| sound.iter().flatten().flat_map(|value| value.to_le_bytes()).collect::<Vec<u8>>();
    whole.extend(bytes(&second));
    std::fs::write(folder.join("game.bin"), whole).expect("written");
    std::fs::write(folder.join("MUSIC.BIN"), bytes(&third)).expect("written");
    let sheet = folder.join("game.cue");
    let index = format!("{:02}:{:02}:{:02}", sectors / 75 / 60, sectors / 75 % 60, sectors % 75);
    std::fs::write(
        &sheet,
        format!(
            "FILE \"game.bin\" BINARY\n TRACK 01 MODE1/2352\n  INDEX 01 00:00:00\n TRACK 02 AUDIO\n  PREGAP 00:02:00\n  \
             INDEX 01 {index}\nFILE \"music.bin\" BINARY\n TRACK 03 AUDIO\n  INDEX 01 00:00:00\n"
        ),
    )
    .expect("written");
    (sheet, second, third)
}

#[test]
fn music_of_the_disc_is_played_until_it_ends_or_stops() {
    const SECTOR: usize = 588;
    let folder = empty_folder("devices_music");
    let program = compile_exe("cd_music", &folder);
    let (sheet, second, third) = disc_with_music(&folder);
    let file = folder.join("sound.wav");
    run(&["--cd", sheet.to_str().unwrap(), "--capture", "15", file.to_str().unwrap()], &program);
    let file = std::fs::read(file).expect("the sound was saved");
    let sound: Vec<[i16; 2]> = file[44..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| [i16::from_le_bytes([b[0], b[1]]), i16::from_le_bytes([b[2], b[3]])])
        .collect();
    let start = sound.iter().position(|&moment| moment != [0; 2]).expect("some music");
    // From 45 sectors into the second track, through its end, to 30 sectors into the third.
    let first = [&second[45 * SECTOR..], &third[..30 * SECTOR]].concat();
    assert_eq!(sound[start..start + first.len()], first[..]);
    // Then from the start of the second, until it was stopped.
    let rest = &sound[start + first.len()..];
    let again = rest.iter().position(|&moment| moment != [0; 2]).expect("the music again");
    let length = rest[again..].iter().position(|&moment| moment == [0; 2]).expect("an end");
    assert!(length > SECTOR && rest[again..again + length] == second[..length], "{length}");
    assert!(rest[again + length..].iter().all(|&moment| moment == [0; 2]));
}

#[test]
fn music_of_the_disc_is_played_with_commands_of_text() {
    const SECTOR: usize = 588;
    let folder = empty_folder("devices_music_text");
    let program = compile_exe("cd_music_text", &folder);
    let (sheet, second, third) = disc_with_music(&folder);
    let file = folder.join("sound.wav");
    run(&["--cd", sheet.to_str().unwrap(), "--capture", "15", file.to_str().unwrap()], &program);
    let file = std::fs::read(file).expect("the sound was saved");
    let sound: Vec<[i16; 2]> = file[44..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| [i16::from_le_bytes([b[0], b[1]]), i16::from_le_bytes([b[2], b[3]])])
        .collect();
    let start = sound.iter().position(|&moment| moment != [0; 2]).expect("some music");
    let played = [&second[45 * SECTOR..], &third[..30 * SECTOR]].concat();
    assert_eq!(sound[start..start + played.len()], played[..]);
}

fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&id[..], &u32::try_from(body.len()).expect("small").to_le_bytes(), body].concat()
}

/// A SoundFont bank with one instrument: a square wave of 20 samples at 44100 a second, on the left, that loops,
/// and sounds as recorded at the key 69.
fn square_bank() -> Vec<u8> {
    let named = |name: &[u8], size: usize, rest: &[u8]| {
        let mut record = name.to_vec();
        record.resize(size - rest.len(), 0);
        record.extend(rest);
        record
    };
    let numbers = |values: &[u16]| values.iter().flat_map(|value| value.to_le_bytes()).collect::<Vec<_>>();
    let presets =
        [named(b"Square", 38, &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]), named(b"EOP", 38, &[0; 18])]
            .concat();
    let mut presets = presets;
    presets[38 + 24] = 1;
    let mut sample = b"Square".to_vec();
    sample.resize(20, 0);
    for number in [0u32, 200, 0, 200, 44_100] {
        sample.extend(number.to_le_bytes());
    }
    sample.extend([69, 0, 0, 0, 1, 0]);
    let tables = [
        chunk(b"phdr", &presets),
        chunk(b"pbag", &numbers(&[0, 0, 1, 0])),
        chunk(b"pmod", &[0; 10]),
        chunk(b"pgen", &numbers(&[41, 0, 0, 0])),
        chunk(b"inst", &[named(b"Square", 22, &[0, 0]), named(b"EOI", 22, &[1, 0])].concat()),
        chunk(b"ibag", &numbers(&[0, 0, 3, 0])),
        chunk(b"imod", &[0; 10]),
        chunk(b"igen", &numbers(&[17, (-500i16).cast_unsigned(), 54, 1, 53, 0, 0, 0])),
        chunk(b"shdr", &[sample, vec![0; 46]].concat()),
    ]
    .concat();
    let samples: Vec<u8> =
        (0..246).flat_map(|index| if index % 20 < 10 { 8000i16 } else { -8000 }.to_le_bytes()).collect();
    let lists = [
        chunk(b"LIST", &[&b"sdta"[..], &chunk(b"smpl", &samples)].concat()),
        chunk(b"LIST", &[&b"pdta"[..], &tables].concat()),
    ]
    .concat();
    chunk(b"RIFF", &[&b"sfbk"[..], &lists].concat())
}

/// A song of 300 milliseconds with a note of 200 at its start, at a second for each of its 100 ticks.
fn song() -> Vec<u8> {
    let track = [
        0x00, 0xFF, 0x51, 0x03, 0x0F, 0x42, 0x40, // a second for each beat
        0x00, 0xB0, 0x07, 0x7F, // the whole volume
        0x00, 0x90, 0x45, 0x7F, 0x14, 0x80, 0x45, 0x00, // the note
        0x0A, 0xFF, 0x2F, 0x00,
    ];
    let mut data = b"MThd\0\0\0\x06\0\0\0\x01\0\x64MTrk".to_vec();
    data.extend(u32::try_from(track.len()).expect("small").to_be_bytes());
    data.extend(track);
    data
}

#[test]
fn midi_songs_are_played_with_a_bank_of_instruments() {
    let folder = empty_folder("devices_midi");
    let program = compile_exe("midi_music", &folder);
    std::fs::write(folder.join("song.mid"), song()).unwrap();
    let data = folder.join("data");
    std::fs::create_dir_all(data.join("soundfonts")).unwrap();
    std::fs::write(data.join("soundfonts/default.sf2"), square_bank()).unwrap();
    let file = folder.join("sound.wav");
    let output =
        wintux_with_data(&data, [OsString::from("--capture"), "15".into(), file.clone().into(), program.into()]);
    let (answer, error) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success() && answer == "ok", "{answer} {error}");
    let file = std::fs::read(file).expect("the sound was saved");
    let sound: Vec<[i16; 2]> = file[44..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| [i16::from_le_bytes([b[0], b[1]]), i16::from_le_bytes([b[2], b[3]])])
        .collect();
    let start = sound.iter().position(|&moment| moment != [0; 2]).expect("some music");
    // The note, on the left: 200 milliseconds of a square of 2205 a second, then silence.
    let length = sound[start..].iter().position(|&moment| moment == [0; 2]).expect("an end");
    assert!((8800..8900).contains(&length), "{length}");
    let note = &sound[start..start + length];
    assert!(note.iter().all(|moment| moment[1] == 0) && note.iter().any(|moment| moment[0] > 2000));
    let crossings = note.windows(2).filter(|pair| (pair[0][0] > 0) != (pair[1][0] > 0)).count();
    assert!((875..=890).contains(&crossings), "{crossings}");
    // Again, until it was stopped, which is a part of the note.
    let rest = &sound[start + length..];
    let again = rest.iter().position(|&moment| moment != [0; 2]).expect("the song again");
    let second = rest[again..].iter().position(|&moment| moment == [0; 2]).expect("an end");
    assert!(second < 4410, "{second}");
}

#[test]
fn midi_streams_play_their_parts_and_tell_the_program() {
    let folder = empty_folder("devices_midi_stream");
    let program = compile_exe("midi_stream", &folder);
    let data = folder.join("data");
    std::fs::create_dir_all(data.join("soundfonts")).unwrap();
    std::fs::write(data.join("soundfonts/default.sf2"), square_bank()).unwrap();
    let file = folder.join("sound.wav");
    let output =
        wintux_with_data(&data, [OsString::from("--capture"), "15".into(), file.clone().into(), program.into()]);
    let (answer, error) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success() && answer == "ok", "{answer} {error}");
    let file = std::fs::read(file).expect("the sound was saved");
    let left: Vec<i16> = file[44..].as_chunks::<4>().0.iter().map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    // The note of the stream: 100 milliseconds, and its short release.
    let start = left.iter().position(|&value| value != 0).expect("some music");
    let length = left[start..].iter().position(|&value| value == 0).expect("an end");
    assert!((4350..4500).contains(&length), "{length}");
    assert!(left[start..start + length].iter().any(|&value| value > 1000));
    // Then the note sent at once, until the pause; the note that was taken back is never heard.
    let rest = &left[start + length..];
    let again = rest.iter().position(|&value| value != 0).expect("the second note");
    let second = rest[again..].iter().position(|&value| value == 0).expect("an end");
    assert!((3000..6000).contains(&second), "{second}");
    assert!(rest[again + second..].iter().all(|&value| value == 0));
}

#[test]
fn registry_is_kept_beside_the_game() {
    let folder = empty_folder("devices_registry");
    let program = compile_exe("registry", &folder);
    let session = || {
        let output = wintux([program.as_os_str()]);
        (String::from_utf8_lossy(&output.stdout).into_owned(), String::from_utf8_lossy(&output.stderr).into_owned())
    };
    assert_eq!(session(), ("1".to_owned(), String::new()));
    assert_eq!(session(), ("2".to_owned(), String::new()));
    let file = folder.join("wintux.reg");
    let text = std::fs::read_to_string(&file).expect("kept");
    assert!(text.ends_with("[HKEY_LOCAL_MACHINE\\software\\maker\\game]\n\"sessions\"=dword:00000002\n"), "{text}");
    assert!(!folder.join("wintux.reg.new").exists());
    // A file that the user changed, and one that is not a registry, which stays as it is.
    std::fs::write(&file, text.replace("dword:00000002", "dword:00000006")).unwrap();
    assert_eq!(session().0, "7");
    std::fs::write(&file, "not a registry").unwrap();
    let (answer, error) = session();
    assert!(answer == "1" && error.contains("wintux.reg, line 1: not a registry"), "{answer} {error}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "not a registry");
}

#[test]
fn what_is_hidden_with_a_key_is_shown_with_it() {
    run(&[], &compile_exe("secrets", &empty_folder("devices_secrets")));
}

#[test]
fn old_surfaces_become_newer_and_a_scene_of_direct3d_7_is_drawn() {
    let folder = empty_folder("devices_old_surfaces");
    let picture = folder.join("screen.png");
    run(&["--capture", "15", picture.to_str().unwrap()], &compile_exe("old_surfaces", &folder));
}

#[test]
fn old_library_of_c_has_what_the_later_one_has() {
    run(&[], &compile_exe("old_library", &empty_folder("devices_old_library")));
}

#[test]
fn c_library_has_what_mingw_needs() {
    run(&[], &compile_exe("mingw", &empty_folder("devices_mingw")));
}

#[test]
fn small_functions_and_variables_of_each_thread_work() {
    run(&[], &compile_exe("small_ways", &empty_folder("devices_small_ways")));
}

#[test]
fn a_game_made_with_mfc_has_what_it_asks_for() {
    run(&[], &compile_exe("mfc_ways", &empty_folder("devices_mfc_ways")));
}

#[test]
fn lobby_of_direct_play_says_that_it_did_not_start_the_game() {
    let program = compile_exe("lobby", &empty_folder("devices_lobby"));
    let report = run(&["--report"], &program);
    assert!(report.contains("  COM class 805a6c6c7a3ecf119cbb00805f5e5bb0\n"), "{report}");
    // The user is told when the game tries to reach other computers, and not when it plays alone.
    assert_eq!(report.matches("WinTux Layer").count(), 2, "in the terminal and in the report: {report}");
}

#[test]
fn direct3d_makes_what_a_game_that_draws_by_itself_needs() {
    run(&[], &compile_exe("direct3d", &empty_folder("devices_direct3d")));
}

#[test]
fn direct3d_of_directx_5_finds_its_devices_and_draws_with_a_texture() {
    run(&[], &compile_exe("direct3d5", &empty_folder("devices_direct3d5")));
}

#[test]
fn direct3d_draws_a_scene_and_a_film_that_cannot_be_played_ends() {
    let report = run(&["--report"], &compile_exe("scene", &empty_folder("devices_scene")));
    assert!(report.contains("  amstream.dll: a player for the film a.avi\n"), "{report}");
}

#[test]
fn the_c_library_of_visual_cpp_2013_has_what_ogg_vorbis_needs() {
    run(&[], &compile_exe("c_library", &empty_folder("devices_c_library")));
}

#[test]
fn the_c_library_of_windows_starts_programs_and_has_its_try() {
    let program = compile_exe("windows_library", &empty_folder("devices_windows_library"));
    let output = wintux([program.as_path(), Path::new("a b"), Path::new("c")]);
    assert_eq!(String::from_utf8_lossy(&output.stdout), "ok", "{}", String::from_utf8_lossy(&output.stderr));
}

/// Its answers were compared with the ones of Wine 11.23, where the same program passes.
#[test]
fn small_functions_give_the_answers_of_windows() {
    run(&[], &compile_exe("exact", &empty_folder("devices_exact")));
}

#[test]
fn the_c_library_of_windows_98_works_whatever_the_precision_of_the_program() {
    run(&[], &compile_exe("visual_c6", &empty_folder("devices_visual_c6")));
}

#[test]
fn choices_are_kept_in_ini_files() {
    let folder = empty_folder("devices_profiles");
    let program = compile_exe("profiles", &folder);
    let file = folder.join("Game.ini");
    std::fs::write(&file, "; Game\r\n[Display]\r\nWidth = 640\r\n\r\n[Paths]\r\nMovies=\".\\Movies\"\r\n").unwrap();
    let report = run(&["--report"], &program);
    assert!(report.contains("  WIN.INI: [Game] Mode\n"), "{report}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "; Game\r\n[Display]\r\nWidth = 640\r\nHeight=480\r\n\r\n");
    // A name alone is in the folder of Windows.
    assert_eq!(std::fs::read_to_string(folder.join("WINDOWS/Alone.ini")).unwrap(), "[Sound]\r\nVolume=0x10\r\n");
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
    // The programs of a folder share its registry, where the other one wrote: this one starts as a new game.
    std::fs::remove_file(folder.join("wintux.reg")).unwrap();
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

#[test]
fn direct3d_8_draws_in_16_and_32_bits() {
    let folder = empty_folder("devices_direct3d8");
    let picture = folder.join("picture.png");
    run(&["--capture", "15", picture.to_str().unwrap()], &compile_exe("direct3d8", &folder));
}

#[test]
fn opengl_draws_and_gives_the_screen_back() {
    let folder = empty_folder("devices_opengl");
    let picture = folder.join("picture.png");
    run(&["--capture", "15", picture.to_str().unwrap()], &compile_exe("opengl", &folder));
}

#[test]
fn programs_of_windows_xp_use_texts_of_16_bits() {
    run(&[], &compile_exe("wide", &empty_folder("devices_wide")));
}

#[test]
fn fonts_of_the_game_and_identifiers_are_given() {
    // Liberation Sans, with another name of the same length: `Kiberation Sans`.
    let mut font = include_bytes!("../../../../assets/fonts/LiberationSans-Regular.ttf").to_vec();
    let name: Vec<u8> = "Liberation".encode_utf16().flat_map(u16::to_be_bytes).collect();
    let places: Vec<usize> = (0..font.len() - name.len()).filter(|&at| font[at..].starts_with(&name)).collect();
    places.into_iter().for_each(|at| font[at + 1] = b'K');
    let folder = empty_folder("devices_own_font");
    std::fs::create_dir(folder.join("Fonts")).unwrap();
    std::fs::write(folder.join("Fonts/Own.TTF"), font).unwrap();
    std::fs::write(folder.join("Fonts/Bad.ttf"), "nothing").unwrap();
    run(&[], &compile_exe("own_font", &folder));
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
    // A menu that opens with two commands, the second one checked, and a command that is grayed.
    let text = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let menu = units(
        &[
            &[0, 0, 0x10][..],
            &text("File"),
            &[0, 101],
            &text("New"),
            &[0x88, 102],
            &text("Sound"),
            &[0x81, 200],
            &text("Exit"),
        ]
        .concat(),
    );
    let resources: [(&str, u16, &[u8]); 5] =
        [("6", 2, &units(&group)), ("9", 7, &shortcuts), ("16", 1, &version), ("4", 5, &menu), ("CODE", 202, b"data!")];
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
fn programs_made_with_delphi_find_what_they_need() {
    let folder = empty_folder("devices_delphi");
    let picture = folder.join("picture.png");
    run(&["--capture", "15", picture.to_str().unwrap()], &compile_exe("delphi", &folder));
}

#[test]
fn dialog_box_is_answered_by_its_buttons() {
    let folder = empty_folder("devices_dialogs");
    let units = |text: &str| text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    // The box: its style, with a font, four items (the default button is not the first), where and how large, then no menu, no class and its title.
    let mut template = [0x80C8_00C0u32.to_le_bytes(), [0; 4]].concat();
    template.extend([4, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0]);
    template.extend(units("Disc"));
    template.extend([8, 0]);
    template.extend(units("MS Sans Serif"));
    let button = 0x80;
    // The last one is a list that sorts its texts.
    for (style, id, class, text) in [
        (0x5001_0000u32, 2u16, button, "&Quit"),
        (0x5001_0001, 1, button, "OK"),
        (0x5002_0000, 1000, 0x82u16, "?"),
        (0x5001_0002, 1002, 0x83, ""),
    ] {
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
fn menus_boxes_pictures_and_sounds_of_authoring_tools_work() {
    let folder = empty_folder("devices_authoring");
    let units = |text: &str| text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    // A box without a font, a menu and a class: a field, a check box and a button.
    let mut template = [0x80C8_0080u32.to_le_bytes(), [0; 4]].concat();
    template.extend([3, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0]);
    template.extend(units("Record"));
    for (style, id, class, text) in
        [(0x5001_0000u32, 100u16, 0x81u16, "Name"), (0x5001_0003, 101, 0x80, "Loud"), (0x5001_0001, 1, 0x80, "OK")]
    {
        template.resize(template.len().next_multiple_of(4), 0);
        template.extend(style.to_le_bytes());
        template.extend([0; 12]);
        template.extend(id.to_le_bytes());
        template.extend(0xFFFFu16.to_le_bytes());
        template.extend(class.to_le_bytes());
        template.extend(units(text));
        template.extend([0, 0]);
    }
    // A picture of 3x2 with 4 bits and two colors, white and red.
    let mut picture: Vec<u8> =
        [40u32, 3, 2, 4 << 16 | 1, 0, 0, 0, 0, 2, 0].iter().flat_map(|word| word.to_le_bytes()).collect();
    picture.extend([0xFF, 0xFF, 0xFF, 0, 0, 0, 0xFF, 0, 0x10, 0x10, 0, 0, 0, 0, 0, 0]);
    let file = folder.join("authoring.res");
    write_resources(&file, &[("2", 98, &picture), ("5", 5, &template)]);
    let program = compile_exe_with(file.to_str().expect("plain name"), "authoring", &folder);
    let error = run(&["--report"], &program);
    assert!(error.contains("another program: OTHER.EXE"), "{error}");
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

#[test]
fn network_is_down_and_other_things_are_not_there() {
    let report = run(&["--report"], &compile_exe("network", &empty_folder("devices_network")));
    assert!(report.contains("  wsock32.dll: socket, as the network is down\n"), "{report}");
}

#[test]
fn keyboard_and_mouse_are_read_as_lists_of_changes() {
    let folder = empty_folder("devices_keyboard");
    let program = compile_exe("keyboard", &folder);
    let picture = folder.join("picture.png");
    let options = [
        "--report",
        "--capture",
        "15",
        picture.to_str().expect("plain name"),
        "--input",
        "0.5:a 0.7:left-arrow 1.2:20x30 1.5:left",
    ];
    let output = wintux(options.iter().map(OsString::from).chain([program.into()]));
    let (answer, error) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(answer == "ok" && error.contains("input property 2, with 0"), "{answer} {error}");
}

/// A piece of a `RIFF` file, or a `LIST` of pieces.
fn piece(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut all = id.to_vec();
    all.extend(u32::try_from(data.len()).expect("small").to_le_bytes());
    all.extend(data);
    if data.len() % 2 == 1 {
        all.push(0);
    }
    all
}

fn pieces(kind: &[u8; 4], inside: &[Vec<u8>]) -> Vec<u8> {
    piece(b"LIST", &[kind.to_vec(), inside.concat()].concat())
}

#[test]
fn videos_are_read_and_decompressed() {
    let folder = empty_folder("devices_video");
    let program = compile_exe("video", &folder);
    let mut pictures = b"vidsCRAM".to_vec();
    pictures.resize(56, 0);
    let mut sound = b"auds".to_vec();
    sound.resize(56, 0);
    // 8 by 4 points of 8 bits, with 256 colors, the sixth one 1, 2, 3.
    let mut format: Vec<u8> = [40, 8, 4, 1 | 8 << 16, u32::from_le_bytes(*b"CRAM"), 0, 0, 0, 256, 0]
        .iter()
        .flat_map(|number: &u32| number.to_le_bytes())
        .collect();
    let mut colors = vec![0; 1024];
    colors[20..23].copy_from_slice(&[1, 2, 3]);
    format.extend(colors);
    let wave = [1, 0, 1, 0, 0x22, 0x56, 0, 0, 0x22, 0x56, 0, 0, 1, 0, 8, 0];
    let headers = pieces(
        b"hdrl",
        &[
            piece(b"avih", &[0; 56]),
            pieces(b"strl", &[piece(b"strh", &pictures), piece(b"strf", &format)]),
            pieces(b"strl", &[piece(b"strh", &sound), piece(b"strf", &wave)]),
        ],
    );
    // A block of color 5 and one of color 6; then the first block stays, and the second becomes 7.
    let movie = pieces(
        b"movi",
        &[
            piece(b"00dc", &[5, 0x80, 6, 0x80]),
            piece(b"01wb", b"ab"),
            piece(b"00dc", &[1, 0x84, 7, 0x80]),
            piece(b"01wb", b"c"),
        ],
    );
    let file = piece(b"RIFF", &[b"AVI ".to_vec(), headers, movie].concat());
    std::fs::write(folder.join("movie.avi"), file).unwrap();
    let output = wintux([program]);
    let (answer, error) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(answer == "ok" && output.status.success(), "{answer} {error}");
}

/// The first position where `count` moments have this value, and how many do after it.
fn find(sound: &[[i16; 2]], value: [i16; 2], count: usize) -> Option<(usize, usize)> {
    let start = sound.windows(count).position(|moments| moments.iter().all(|&moment| moment == value))?;
    Some((start, sound[start..].iter().take_while(|&&moment| moment == value).count()))
}

#[test]
fn compressed_music_is_played_by_direct_show() {
    let folder = empty_folder("devices_graph");
    std::fs::create_dir(folder.join("MUSIC")).unwrap();
    std::fs::write(folder.join("MUSIC/A.MP3"), include_bytes!("../../../core/src/mp3/tone.mp3")).unwrap();
    let program = compile_exe("graph_music", &folder);
    let file = folder.join("sound.wav");
    run(&["--capture", "15", file.to_str().expect("plain name")], &program);
    let file = std::fs::read(file).expect("the sound was saved");
    let sides = file[44..].as_chunks::<4>().0.iter().map(|b| [[b[0], b[1]], [b[2], b[3]]].map(i16::from_le_bytes));
    let sound: Vec<[i16; 2]> = sides.collect();
    let loudest = |sound: &[[i16; 2]], side: usize| sound.iter().map(|moment| moment[side]).max().unwrap_or(0);
    // The first time ends with the last moment that is loud at the right side.
    let end = sound.iter().rposition(|moment| moment[1] > 1000).expect("the first time") + 1000;
    let (first, second) = sound.split_at(end);
    assert!((8000..8500).contains(&loudest(first, 0)) && (4000..4300).contains(&loudest(first, 1)));
    assert!((800..850).contains(&loudest(second, 0)) && loudest(second, 1) == 0, "{}", loudest(second, 0));
}

#[test]
fn a_film_plays_its_sound_and_the_screen_has_32_bits() {
    let folder = empty_folder("devices_film");
    let program = compile_exe("plays_film", &folder);
    let header = |kind: &[u8; 8]| [kind.as_slice(), &[0; 48]].concat();
    let numbers = |numbers: &[u32]| numbers.iter().flat_map(|number| number.to_le_bytes()).collect::<Vec<u8>>();
    let picture = numbers(&[40, 8, 4, 1 | 24 << 16, u32::from_le_bytes(*b"VP31"), 0, 0, 0, 0, 0]);
    let wave = numbers(&[1 | 2 << 16, 44_100, 176_400, 4 | 16 << 16]);
    let headers = pieces(
        b"hdrl",
        &[
            piece(b"avih", &[0; 56]),
            pieces(b"strl", &[piece(b"strh", &header(b"vidsVP31")), piece(b"strf", &picture)]),
            pieces(b"strl", &[piece(b"strh", &header(b"auds\0\0\0\0")), piece(b"strf", &wave)]),
        ],
    );
    // A tenth of a second, with 1000 at the left side and -500 at the right one.
    let sound = [1000i16, -500].map(i16::to_le_bytes).concat().repeat(4410);
    let movie = pieces(b"movi", &[piece(b"00dc", &[1, 2]), piece(b"01wb", &sound)]);
    std::fs::write(folder.join("film.avi"), piece(b"RIFF", &[b"AVI ".to_vec(), headers, movie].concat())).unwrap();
    let file = folder.join("sound.wav");
    let report = run(&["--report", "--capture", "15", file.to_str().expect("plain name")], &program);
    assert!(report.contains("  DirectShow, the picture of film.avi\n"), "{report}");
    let file = std::fs::read(file).expect("the sound was saved");
    let sides = file[44..].as_chunks::<4>().0.iter().map(|b| [[b[0], b[1]], [b[2], b[3]]].map(i16::from_le_bytes));
    let sound: Vec<[i16; 2]> = sides.collect();
    assert_eq!(find(&sound, [1000, -500], 100).map(|(_, count)| count), Some(4410));
}

#[test]
fn a_film_plays_by_the_name_of_its_player_and_its_place_reaches_the_end() {
    let folder = empty_folder("devices_mci_film");
    let program = compile_exe("mci_film", &folder);
    let numbers = |numbers: &[u32]| numbers.iter().flat_map(|number| number.to_le_bytes()).collect::<Vec<u8>>();
    // Thirty frames in each second.
    let header = |kind: &[u8; 8], rate: u32| [kind.as_slice(), &[0; 12], &numbers(&[1, rate]), &[0; 28]].concat();
    let picture = numbers(&[40, 16, 16, 1 | 24 << 16, u32::from_le_bytes(*b"IV32"), 0, 0, 0, 0, 0]);
    let wave = numbers(&[1 | 2 << 16, 44_100, 176_400, 4 | 16 << 16]);
    let headers = pieces(
        b"hdrl",
        &[
            piece(b"avih", &[0; 56]),
            pieces(b"strl", &[piece(b"strh", &header(b"vidsIV32", 30)), piece(b"strf", &picture)]),
            pieces(b"strl", &[piece(b"strh", &header(b"auds\0\0\0\0", 44_100)), piece(b"strf", &wave)]),
        ],
    );
    // Shorter than the picture.
    let sound = piece(b"01wb", &[0; 4 * 2000]);
    let movie = pieces(b"movi", &[piece(b"00dc", &[]), piece(b"00dc", &[]), piece(b"00dc", &[]), sound]);
    std::fs::write(folder.join("film.jad"), piece(b"RIFF", &[b"AVI ".to_vec(), headers, movie].concat())).unwrap();
    run(&[], &program);
}

#[test]
fn sounds_are_played_by_mci() {
    let folder = empty_folder("devices_mci_wave");
    let program = compile_exe("mci_wave", &folder);
    // A fifth of a second, always at the same height.
    let samples: Vec<u8> = [1000_i16; 2 * 8820].iter().flat_map(|sample| sample.to_le_bytes()).collect();
    let format = [1 | 2 << 16, 44_100, 176_400, 4 | 16 << 16_u32].map(u32::to_le_bytes).concat();
    let pieces = [b"WAVE".to_vec(), piece(b"fmt ", &format), piece(b"data", &samples)].concat();
    std::fs::write(folder.join("song.wav"), piece(b"RIFF", &pieces)).unwrap();
    let file = folder.join("sound.wav");
    run(&["--capture", "15", file.to_str().expect("plain name")], &program);
    let file = std::fs::read(file).expect("the sound was saved");
    let heard = file[44..].as_chunks::<4>().0.iter().filter(|&&moment| moment == [0xE8, 3, 0xE8, 3]).count();
    // The whole sound, then 50 milliseconds of it, and whatever was heard before the last ones were stopped.
    assert!((8820 + 2205..8820 + 2205 + 4410).contains(&heard), "{heard}");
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
    // Then the same, with all the sounds ten times lower.
    let quiet = &sound[end + 5..];
    let start = quiet.iter().position(|&moment| moment != [0; 2]).expect("the quiet one");
    let length =
        quiet[start..].iter().take_while(|moment| (99..=101).contains(&moment[0]) && moment[0] == moment[1]).count();
    assert!((3990..=4005).contains(&length), "{length} {:?}", &quiet[start..start + 3]);
    assert!(quiet[start + length + 5..].iter().all(|&moment| moment == [0; 2]));
}

#[test]
fn blocks_of_wave_out_play_one_after_the_other() {
    let folder = empty_folder("devices_wave_out");
    let program = compile_exe("wave_out", &folder);
    let file = folder.join("sound.wav");
    run(&["--capture", "5", file.to_str().expect("plain name")], &program);
    let file = std::fs::read(file).expect("the sound was saved");
    let sound: Vec<[i16; 2]> = file[44..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| [i16::from_le_bytes([bytes[0], bytes[1]]), i16::from_le_bytes([bytes[2], bytes[3]])])
        .collect();
    // 2000 frames of each, at twice the rate: 4000 moments, and one between the two. The device has half of its volume
    // on the left, and all the waves have half on the right.
    let (first, length) = find(&sound, [250; 2], 100).expect("the first block");
    assert!((3998..=4000).contains(&length), "{length}");
    let (second, length) = find(&sound, [-350; 2], 100).expect("the second block");
    assert!(second - first - 4000 <= 2 && (3998..=4000).contains(&length), "{first} {second} {length}");
    // The long one is stopped after about 50 milliseconds, or less when the computer is busy, far before its end.
    let (_, length) = find(&sound, [300; 2], 100).expect("the long block");
    assert!((400..20_000).contains(&length), "{length}");
}

#[test]
fn program_without_sound_has_no_capture_of_it() {
    let folder = empty_folder("devices_silence");
    let program = compile_exe("print_line", &folder);
    let output = wintux([Path::new("--capture"), Path::new("9"), &folder.join("sound.wav"), &program]);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.code() == Some(7) && error.contains("no capture: the game played no sound"), "{error}");
}

#[test]
fn controller_is_the_joystick_of_the_game() {
    let folder = empty_folder("devices_joystick");
    let program = compile_exe("joystick", &folder);
    let picture = folder.join("none.png");
    let play = |script: &str| {
        let options = ["--capture", "15", picture.to_str().expect("plain name"), "--input", script];
        wintux(options.iter().map(std::ffi::OsStr::new).chain([program.as_os_str()]))
    };
    // Pressed for long enough to be seen in both ways.
    let left = (0..20).map(|step| format!("{}:pad-left", 2.0 + f64::from(step) * 0.08));
    let script = left.fold("1:pad-b".to_owned(), |script, step| script + " " + &step);
    let output = play(&script);
    assert!(String::from_utf8_lossy(&output.stdout).ends_with("ok"), "{output:?}");
    // Without a controller in the script there is none, whatever is connected to the computer.
    assert_eq!(play("1:enter").status.code(), Some(7));
}
