//! Runs the programs compiled here.

use std::path::Path;
use std::process::{Output, Stdio};

use crate::common::{
    compile_dll, compile_dll_as, compile_exe, compile_exe_at, compile_movable_exe_at, empty_folder, wintux,
    wintux_command,
};

fn assert_ends(output: &Output, code: i32, text: &str) {
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!((output.status.code(), &*String::from_utf8_lossy(&output.stdout)), (Some(code), text), "{error}");
}

fn assert_refused(program: &Path, reason: &str) {
    let output = wintux([program]);
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{error}");
    assert!(error.contains(reason) && error.contains(&*program.to_string_lossy()), "{error}");
}

#[test]
fn program_writes_its_line_and_its_exit_code_is_returned() {
    let folder = empty_folder("run_print_line");
    let output = wintux([compile_exe("print_line", &folder)]);
    assert_ends(&output, 7, "hello from a test program\n");
    assert!(output.stderr.is_empty());
}

#[test]
fn value_returned_by_the_program_is_its_exit_code() {
    let folder = empty_folder("run_returns_value");
    assert_ends(&wintux([compile_exe("returns_value", &folder)]), 5, "");
}

#[test]
fn memory_is_as_the_program_expects() {
    let folder = empty_folder("run_memory_layout");
    assert_ends(&wintux([compile_exe("memory_layout", &folder)]), 0, "ok");
}

#[test]
fn program_built_for_a_high_address_runs_there() {
    let folder = empty_folder("run_high_address");
    assert_ends(&wintux([compile_exe_at(0x1000_0000, "memory_layout", &folder)]), 0, "ok");
}

#[test]
fn write_to_a_closed_output_does_not_kill_the_program() {
    let folder = empty_folder("run_closed_output");
    let mut child =
        wintux_command(&folder).arg(compile_exe("print_line", &folder)).stdout(Stdio::piped()).spawn().unwrap();
    drop(child.stdout.take());
    assert_eq!(child.wait().unwrap().code(), Some(7));
}

#[test]
fn missing_function_is_named_only_when_called() {
    let folder = empty_folder("run_missing_function");
    let program = compile_exe("uses_helper", &folder);
    let reason = "the program called helper.dll: helper_time, which is not implemented (from 0x00401";
    let output = wintux([&program]);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.code() == Some(1) && error.contains(reason), "{error}");
    // With the DLL, the call goes through it and stops at the function that the DLL needs.
    compile_dll("helper", &folder);
    let output = wintux([&program]);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.code() == Some(1) && error.contains("the program called winmm.dll: midiInGetNumDevs"),
        "{error}"
    );
    // The same where installers put the DLLs that games share.
    std::fs::create_dir_all(folder.join("WINDOWS/SYSTEM")).unwrap();
    std::fs::rename(folder.join("helper.dll"), folder.join("WINDOWS/SYSTEM/HELPER.DLL")).unwrap();
    let error = wintux([&program]).stderr;
    assert!(String::from_utf8_lossy(&error).contains("the program called winmm.dll: midiInGetNumDevs"));
}

#[test]
fn address_already_in_use_is_explained() {
    let folder = empty_folder("run_address_in_use");
    // Where `wintux` itself is.
    let program = compile_exe_at(0x0804_0000, "memory_layout", &folder);
    assert_refused(&program, "the address 0x8040000, which the program needs, is not available");
}

#[test]
fn dll_is_not_a_program() {
    let folder = empty_folder("run_dll");
    assert_refused(&compile_dll("helper", &folder), "this is a DLL");
}

#[test]
fn program_receives_its_arguments_and_its_paths() {
    let folder = empty_folder("run_arguments");
    let program = compile_exe("arguments", &folder);
    let output =
        wintux_command(&folder).current_dir("/").arg(program).args(["-w", "two words", "a\"b"]).output().unwrap();
    let expected = "\"C:\\arguments.exe\" -w \"two words\" \"a\\\"b\"\nC:\\arguments.exe\nC:\\";
    assert_ends(&output, 0, expected);
}

#[test]
fn argument_that_the_program_cannot_read_is_refused() {
    let folder = empty_folder("run_unknown_character");
    let output = wintux([compile_exe("returns_value", &folder).as_os_str(), "日本".as_ref()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("日本"));
}

#[test]
fn files_behave_as_in_windows() {
    let folder = empty_folder("run_files");
    let game = folder.join("game");
    std::fs::create_dir_all(game.join("Data")).unwrap();
    std::fs::create_dir_all(game.join("Ai")).unwrap();
    std::fs::write(game.join("Data/Map.dat"), "0123456789").unwrap();
    std::fs::write(game.join("Data/B.DAT"), "").unwrap();
    std::fs::write(game.join("Data/a.txt"), "").unwrap();
    // As on the disc of Age of Empires, where the installer names them "Sumeria Catapults.ai" and "Sumeria Scouts.ai".
    std::fs::write(game.join("Ai/ARCHER_1.AI"), "").unwrap();
    std::fs::write(game.join("Ai/SUMERI_2.AI"), "").unwrap();
    std::fs::write(game.join("Ai/SUMERI_1.AI"), "").unwrap();
    // The program must not reach it with "..".
    std::fs::write(folder.join("outside.txt"), "secret").unwrap();
    let output = wintux([compile_exe("files", &game)]);
    assert_ends(&output, 0, "ok");
    let error = String::from_utf8_lossy(&output.stderr);
    let told = "the game asks for 'C:\\Ai\\Sumeria Catapults.ai', and its folder has 'SUMERI_1.AI' instead";
    assert_eq!(error.matches(told).count(), 1, "{error}");
    assert_eq!(error.matches("wintux:").count(), 1, "{error}");
    assert_eq!(std::fs::read(game.join("Saves/Kept.sav")).unwrap(), b"kept");
    assert_eq!(std::fs::read(game.join("Data/Map.dat")).unwrap(), b"0123456789");
    assert!(!game.join("Save.dat").exists());
}

#[test]
fn memory_is_given_as_in_windows() {
    let folder = empty_folder("run_memory");
    assert_ends(&wintux([compile_exe("memory", &folder)]), 0, "ok");
}

#[test]
fn files_are_seen_in_memory() {
    let folder = empty_folder("run_maps_files");
    assert_ends(&wintux([compile_exe("maps_files", &folder)]), 0, "ok");
}

#[test]
fn old_ways_of_windows_still_work() {
    let folder = empty_folder("run_old_ways");
    assert_ends(&wintux([compile_exe("old_ways", &folder)]), 0, "ok");
    assert!(folder.join("WINDOWS").join("TEMP").is_dir());
}

#[test]
fn threads_run_together_and_wait_for_each_other() {
    let folder = empty_folder("run_threads");
    assert_ends(&wintux([compile_exe("threads", &folder)]), 42, "ok");
}

#[test]
fn float_precision_is_the_one_of_windows() {
    let folder = empty_folder("run_float");
    assert_ends(&wintux([compile_exe("float", &folder)]), 0, "ok");
}

#[test]
fn a_program_starts_another_and_waits_for_it() {
    let folder = empty_folder("run_starts");
    assert_ends(&wintux([compile_exe("starts", &folder)]), 3, "ok");
}

#[test]
fn exceptions_reach_the_handlers_of_the_program() {
    let folder = empty_folder("run_exceptions");
    let output = wintux([compile_exe("exceptions", &folder)]);
    assert_ends(&output, 3, "ok");
    // The errors that the program hid are told, with where it was: they may be why it stopped working.
    let error = String::from_utf8_lossy(&output.stderr);
    let saved = error.lines().find_map(|line| line.strip_prefix("wintux: the report was saved in "));
    let saved = std::fs::read_to_string(saved.expect("the report is saved")).unwrap();
    let (_, hidden) = saved.split_once("made it abandon something:\n").expect("the hidden errors are there");
    assert!(hidden.contains("writing 0x00000028") && hidden.contains("    eip 00401"), "{saved}");
}

#[test]
fn failure_that_nobody_handles_is_explained() {
    let folder = empty_folder("run_fails");
    let program = compile_exe("fails", &folder);
    for (way, reason) in [
        ("r", "access to invalid memory (0xc0000005) at 0x00401"),
        ("r", "reading 0x00000044"),
        ("s", "its stack is full or damaged"),
        ("c", "C++ exception (0xe06d7363)"),
        ("e", "its stack is full or damaged"),
        ("l", "its stack is full or damaged"),
        ("k", "critical section at an invalid address"),
    ] {
        let output = wintux([program.as_os_str(), way.as_ref()]);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.code().is_some_and(|code| code != 0 && code != 100),
            "{way}: {:?} {error}",
            output.status
        );
        assert!(error.contains(reason), "{way}: {error}");
        // Also in a file, for who did not see the terminal.
        let saved = error.lines().find_map(|line| line.strip_prefix("wintux: the report was saved in "));
        let saved = std::fs::read_to_string(saved.expect("the report is saved")).unwrap();
        // With who called what, which the stack still tells when it is full or was lost.
        let (has_registers, has_callers) = (saved.contains("  eip 00"), saved.contains(": 00401"));
        assert_eq!(has_registers, ["r", "c", "s", "e"].contains(&way), "{way}: {saved}");
        assert!(has_callers || !["s", "e"].contains(&way), "{way}: {saved}");
        assert!(saved.contains(reason) && saved.contains("--- wintux"), "{way}: {saved}");
    }
}

#[test]
fn dlls_are_loaded_moved_and_told_about_threads() {
    let folder = empty_folder("run_dlls");
    let program = compile_exe("dlls", &folder);
    compile_dll("chain", &folder);
    let by_number = "/export:by_number=twice,@50,NONAME";
    for name in ["library", "other", "refuses"] {
        compile_dll_as("library", name, by_number, &folder);
    }
    compile_dll_as("library", "fixed", "/fixed", &folder);
    std::fs::write(folder.join("damaged.dll"), "MZ").unwrap();
    std::fs::create_dir(folder.join("Plugins")).unwrap();
    std::fs::rename(folder.join("other.dll"), folder.join("Plugins/Other.DLL")).unwrap();
    // Told about the end: the one that was freed, the one that refused to start and the one that stayed.
    assert_ends(&wintux([program]), 0, "[free][free]ok[end]");
}

#[test]
fn dll_that_refuses_to_start_stops_the_program() {
    let folder = empty_folder("run_dll_refuses");
    let program = compile_exe("dlls", &folder);
    compile_dll("chain", &folder);
    // Without the library, what `chain` calls while starting does not exist.
    let output = wintux([&program]);
    assert!(String::from_utf8_lossy(&output.stderr).contains("called library.dll: twice"));
    compile_dll("library", &folder);
    std::fs::write(folder.join("refuse.txt"), "").unwrap();
    let output = wintux([&program]);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.code() == Some(1) && error.contains("library.dll refused to start"), "{error}");
}

#[test]
fn heaps_give_and_take_memory() {
    let folder = empty_folder("run_heaps");
    assert_ends(&wintux([compile_exe("heaps", &folder)]), 0, "ok");
}

#[test]
fn program_with_its_table_can_run_at_another_address() {
    let folder = empty_folder("run_moved");
    // Where `wintux` itself is.
    let program = compile_movable_exe_at(0x0804_0000, "memory_layout", &folder);
    assert_ends(&wintux([program]), 0, "ok");
}

#[test]
fn report_explains_what_happened() {
    let folder = empty_folder("run_report");
    let program = compile_exe("looks_for", &folder);
    let output = wintux([std::path::Path::new("--report"), &program]);
    let report = String::from_utf8_lossy(&output.stderr);
    assert_ends(&output, 1, "");
    for line in [
        "\nEnd: the program called user32.dll: LockWorkStation, which is not implemented (from 0x00401",
        "\n  0x00400000 C:\\looks_for.exe\n",
        "\n  user32.dll: LockWorkStation\n",
        "\n  C:\\WINDOWS\\SYSTEM\\kernel32.dll: Nothing\n",
        "\n  absent.dll: not found\n",
        "\nLast calls to Windows, of 5:\n",
        "kernel32.dll: LoadLibraryA(0x40",
        "kernel32.dll: SetLastError(0x4d2) from 0x00401",
    ] {
        assert!(report.contains(line), "{line}\n{report}");
    }
    // Without the option there is only the reason, and where the report was saved.
    let error = String::from_utf8_lossy(&wintux([&program]).stderr).into_owned();
    assert_eq!(error.lines().count(), 2, "{error}");
    let saved = error.lines().nth(1).and_then(|line| line.strip_prefix("wintux: the report was saved in "));
    // It has the last calls too, without the ones that games make all the time.
    let saved = std::fs::read_to_string(saved.expect("the report is saved")).unwrap();
    assert!(saved.contains("kernel32.dll: LoadLibraryA(0x40") && saved.contains(" (looks_for.exe+0x1"), "{saved}");
    assert!(!saved.contains("SetLastError") && saved.contains("\nSession:\n  time: 0:00:0"), "{saved}");
}
