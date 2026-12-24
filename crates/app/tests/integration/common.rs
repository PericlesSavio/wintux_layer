//! Compiles the small Windows programs of `tests/programs`. They need no Windows library:
//! the Rust toolchain brings the linker and `raw-dylib` describes the imports.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// An empty folder for one test, inside Cargo's `target`.
pub fn empty_folder(test: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    if folder.exists() {
        std::fs::remove_dir_all(&folder).expect("the folder belongs to this test");
    }
    std::fs::create_dir_all(&folder).expect("Cargo's temporary folder is writable");
    folder
}

pub fn compile_exe(program: &str, folder: &Path) -> PathBuf {
    compile_exe_at(0x40_0000, program, folder)
}

/// Compiles a program with more options for the linker.
pub fn compile_exe_with(options: &str, program: &str, folder: &Path) -> PathBuf {
    let file = folder.join(program).with_extension("exe");
    compile(program, "bin", &format!("/subsystem:console /fixed /base:0x400000 {options}"), &file);
    file
}

/// Compiles a program that only runs at the address `base`.
pub fn compile_exe_at(base: u32, program: &str, folder: &Path) -> PathBuf {
    let file = folder.join(program).with_extension("exe");
    compile(program, "bin", &format!("/subsystem:console /fixed /base:{base:#x}"), &file);
    file
}

/// Compiles a program that prefers the address `base` and can be moved.
pub fn compile_movable_exe_at(base: u32, program: &str, folder: &Path) -> PathBuf {
    let file = folder.join(program).with_extension("exe");
    compile(program, "bin", &format!("/subsystem:console /fixed:no /dynamicbase /base:{base:#x}"), &file);
    file
}

pub fn compile_dll(program: &str, folder: &Path) -> PathBuf {
    compile_dll_as(program, program, "", folder)
}

/// Compiles a DLL with another name or with more options for the linker.
pub fn compile_dll_as(program: &str, name: &str, options: &str, folder: &Path) -> PathBuf {
    let file = folder.join(name).with_extension("dll");
    compile(program, "cdylib", &format!("/noimplib {options}"), &file);
    file
}

fn compile(program: &str, kind: &str, link_options: &str, file: &Path) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs").join(program).with_extension("rs");
    let output = Command::new("rustc")
        .args(["--edition=2024", "--target=i686-pc-windows-msvc", "-Dwarnings", "-Copt-level=2", "-Cpanic=abort"])
        .args(["-Clinker=rust-lld", "--crate-type", kind, "-C"])
        .arg(format!("link-args=/entry:start /nodefaultlib {link_options}"))
        .arg("-o")
        .args([file, &source])
        .output()
        .expect("rustc runs");
    assert!(output.status.success(), "{program}: {}", String::from_utf8_lossy(&output.stderr));
}

/// Where `wintux` looks for the settings of the user during the tests.
pub fn settings_folder() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("settings")
}

/// Where `wintux` saves its reports during the tests.
pub fn reports_folder() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("state")
}

/// Runs `wintux`, for 20 seconds at most: a program that never ends must not stay behind.
pub fn wintux(arguments: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>) -> Output {
    wintux_with_data(&Path::new(env!("CARGO_TARGET_TMPDIR")).join("data"), arguments)
}

/// Runs `wintux` with a folder of data of its own, where it looks for a bank of instruments.
pub fn wintux_with_data(data: &Path, arguments: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>) -> Output {
    wintux_command(data).args(arguments).output().expect("timeout is part of every Linux")
}

/// `wintux`, still without arguments, away from the settings and the screen of who runs the tests.
pub fn wintux_command(data: &Path) -> Command {
    let mut command = Command::new("timeout");
    // Nor the instruments of the computer.
    command.env("XDG_DATA_HOME", data).env("XDG_DATA_DIRS", data.join("system"));
    // No test may open a window on the screen of who runs it.
    command.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
    // Nor use the settings of who runs it.
    command.env("XDG_CONFIG_HOME", settings_folder());
    command.env("XDG_STATE_HOME", reports_folder());
    // Portuguese of Brazil, whatever the computer uses.
    command.env("LC_ALL", "pt_BR.UTF-8");
    // Three hours behind the universal time, whatever the computer uses.
    command.env("TZ", "TEST3");
    command.args(["20", env!("CARGO_BIN_EXE_wintux")]);
    command
}

/// Reads a picture that `wintux` saved: its width, its height and its colors as `[red, green, blue]`.
pub fn read_picture(file: &Path) -> (usize, usize, Vec<[u8; 3]>) {
    let file = std::fs::read(file).expect("the picture was saved");
    let number = |at: usize| u32::from_be_bytes(file[at..at + 4].try_into().expect("four bytes")) as usize;
    let (width, height) = (number(16), number(20));
    // After the header, whose size never changes, comes the data: two bytes and then pieces, each one with 5 bytes
    // that say if it is the last one and its size.
    let mut data = Vec::new();
    let mut at = 33 + 8 + 2;
    loop {
        let size = usize::from(u16::from_le_bytes([file[at + 1], file[at + 2]]));
        data.extend(&file[at + 5..at + 5 + size]);
        if file[at] == 1 {
            break;
        }
        at += 5 + size;
    }
    let rows = data.chunks_exact(1 + width * 3);
    let colors = rows.flat_map(|row| row[1..].as_chunks::<3>().0.iter().copied()).collect();
    (width, height, colors)
}
