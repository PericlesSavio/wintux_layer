//! Runs the real executable and checks what the user sees.

use crate::common::wintux;

#[test]
fn version_goes_to_standard_output() {
    let output = wintux(["--version"]);
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), format!("wintux {}\n", env!("CARGO_PKG_VERSION")));
    assert!(output.stderr.is_empty());
}

#[test]
fn without_a_program_there_must_be_a_screen() {
    let output = wintux([""; 0]);
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.code() == Some(1) && error.contains("DISPLAY"), "{error}");
}

#[test]
fn help_lists_the_options() {
    let output = wintux(["--help"]);
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    assert!(help.contains("--check") && help.contains("--version"), "{help}");
}

#[test]
fn wrong_option_fails_and_explains_on_standard_error() {
    let output = wintux(["--nope"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8(output.stderr).unwrap().contains("--nope"));
}
