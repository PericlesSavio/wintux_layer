//! `wintux --check` on programs compiled here, whose imports are known from their source.

use std::path::Path;

use crate::common::{compile_dll, compile_exe, empty_folder, wintux};

fn check(program: &Path) -> String {
    let output = wintux([Path::new("--check"), program]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).expect("the report is UTF-8")
}

#[test]
fn lists_exactly_the_functions_of_the_program() {
    let folder = empty_folder("check_print_line");
    let expected = "\
print_line.exe

Needed from Windows: 3 functions, 0 missing.

kernel32.dll (3)
  ExitProcess
  GetStdHandle
  WriteFile
";
    assert_eq!(check(&compile_exe("print_line", &folder)), expected);
}

#[test]
fn follows_a_dll_of_the_game_folder_whatever_its_case() {
    let folder = empty_folder("check_own_dll");
    let program = compile_exe("uses_helper", &folder);
    std::fs::rename(compile_dll("helper", &folder), folder.join("Helper.DLL")).unwrap();
    let expected = "\
uses_helper.exe

DLLs in the game folder:
  helper.dll

Needed from Windows: 2 functions, 1 missing.

kernel32.dll (1)
  ExitProcess

winmm.dll (1)
  midiOutGetNumDevs  (missing)
";
    assert_eq!(check(&program), expected);
}

#[test]
fn dll_that_is_absent_counts_as_part_of_windows() {
    let folder = empty_folder("check_absent_dll");
    let report = check(&compile_exe("uses_helper", &folder));
    assert!(report.contains("helper.dll (1)\n  helper_time  (missing)\n"), "{report}");
}

#[test]
fn damaged_dll_does_not_hide_the_rest() {
    let folder = empty_folder("check_damaged_dll");
    let program = compile_exe("uses_helper", &folder);
    std::fs::write(folder.join("helper.dll"), "MZ").unwrap();
    let report = check(&program);
    assert!(report.contains("helper.dll (not read: "), "{report}");
    assert!(report.contains("ExitProcess"), "{report}");
}

#[test]
fn unreadable_program_fails_with_its_name_and_the_reason() {
    let folder = empty_folder("check_unreadable");
    let text_file = folder.join("readme.exe");
    std::fs::write(&text_file, "just text").unwrap();
    for (program, reason) in [(text_file, "not a Windows program"), (folder.join("absent.exe"), "No such file")] {
        let output = wintux([Path::new("--check"), &program]);
        let error = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(error.contains(reason) && error.contains(&*program.to_string_lossy()), "{error}");
    }
}
