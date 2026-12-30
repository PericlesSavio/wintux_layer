//! Programs of 16 bits. No compiler of today makes them, so a small one is written here byte by byte.

use std::path::{Path, PathBuf};

use crate::common::{empty_folder, wintux, wintux_command};

const HEADER: usize = 0x40;

/// A program in the NE format with one segment of code, which runs these instructions, and one of data with the stack.
fn write_program(folder: &Path, code: &[u8]) -> PathBuf {
    let mut file = vec![0; 0x100];
    let mut put = |at: usize, bytes: &[u8]| file[at..at + bytes.len()].copy_from_slice(bytes);
    let mut word = |at: usize, value: u16| put(HEADER + at, &value.to_le_bytes());
    word(0x04, 0x58); // the table of entries, which is empty
    word(0x0C, 0x02); // each instance has its own data
    word(0x0E, 2); // the segment of data
    word(0x12, 0x1000); // size of the stack
    word(0x16, 1); // starts in the segment 1
    word(0x1A, 2); // the stack is in the segment 2
    word(0x1C, 2); // segments
    word(0x22, 0x40); // the table of segments
    // No resources, no names, no imported modules.
    for (field, table) in [(0x24, 0x50), (0x26, 0x50), (0x28, 0x54), (0x2A, 0x54)] {
        word(field, table);
    }
    word(0x32, 4); // places in the file are counted in units of 16 bytes
    // Each segment: place, size in the file, flags and size in memory.
    let size = u16::try_from(code.len()).expect("the code is small");
    for (at, value) in [0x10, size, 0, size, 0, 0, 1, 0x100].into_iter().enumerate() {
        word(0x40 + at * 2, value);
    }
    put(0, b"MZ");
    put(0x3C, &[0x40]);
    put(HEADER, b"NE");
    file.extend(code);
    let path = folder.join("OLD.EXE");
    std::fs::write(&path, file).expect("the folder belongs to this test");
    path
}

/// `mov ax, 4C07h` and `int 21h`: ends with the code 7.
const ENDS_WITH_7: [u8; 5] = [0xB8, 0x07, 0x4C, 0xCD, 0x21];

#[test]
#[ignore = "runs 16-bit code on this computer"]
fn program_of_16_bits_runs_and_gives_its_exit_code() {
    let folder = empty_folder("win16_runs");
    let program = write_program(&folder, &ENDS_WITH_7);
    let picture = folder.join("picture.png");
    let output = wintux([Path::new("--capture"), Path::new("1"), &picture, &program]);
    assert_eq!(output.status.code(), Some(7), "{}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn check_tells_that_the_program_has_16_bits() {
    let folder = empty_folder("win16_check");
    let program = write_program(&folder, &ENDS_WITH_7);
    let output = wintux([Path::new("--check"), &program]);
    let report = String::from_utf8(output.stdout).unwrap();
    assert_eq!(report, "OLD.EXE (16 bits)\n\nNeeded from Windows: 0 functions, 0 missing.\n");
}

#[test]
fn disc_that_does_not_open_is_refused() {
    let folder = empty_folder("win16_disc");
    let program = write_program(&folder, &ENDS_WITH_7);
    let output = wintux([Path::new("--cd"), &folder.join("none.cue"), &program]);
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.code() == Some(1) && error.contains("none.cue"), "{error}");
}

#[test]
fn another_program_does_not_start_one_of_16_bits() {
    let folder = empty_folder("win16_child");
    let program = write_program(&folder, &ENDS_WITH_7);
    let mut command = wintux_command(&folder);
    let output = command.env("WINTUX_CHILD_FOLDER", &folder).arg(&program).output().expect("wintux runs");
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.code() == Some(1) && error.contains("16-bit"), "{error}");
}
