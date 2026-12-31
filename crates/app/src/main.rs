//! `wintux`: runs Windows games on Linux.

#[cfg(not(all(target_arch = "x86", not(target_feature = "sse"))))]
compile_error!("wintux shares its process with 32-bit code that does not align the stack: build it for i586");

mod api;
mod call;
mod calls;
mod capture;
mod check;
mod cli;
mod clock;
mod display;
mod exception;
mod file;
mod fixes;
mod folder;
mod graph;
mod guest;
mod heaps;
mod linux;
mod memory;
mod messages;
mod modules;
mod music;
mod pads;
mod report;
mod run;
mod scene;
mod sequencer;
mod settings;
mod signal;
mod sound;
mod sse2;
mod state;
mod stubs;
mod teb;
mod thread;
mod time_played;
mod timers;
mod win16;
mod window;

use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use cli::Command;

/// Exit code of a wrong command line.
const USAGE_ERROR: u8 = 2;

fn main() -> ExitCode {
    let text = match cli::parse(std::env::args_os().skip(1)) {
        Command::Version => format!("wintux {}\n", env!("CARGO_PKG_VERSION")),
        Command::Help => cli::HELP.to_owned(),
        Command::Run { program, arguments, options } => {
            let Err(error) = run::run(&program, &arguments, *options);
            eprintln!("wintux: {}: {error}", program.display());
            return ExitCode::FAILURE;
        }
        Command::Choose => {
            let Err(error) = run::choose_game(None);
            eprintln!("wintux: {error}\nTry 'wintux --help'.");
            return ExitCode::FAILURE;
        }
        Command::Check(program) => match check(&program) {
            Ok(report) => report,
            Err(error) => {
                eprintln!("wintux: {error}");
                return ExitCode::FAILURE;
            }
        },
        Command::Invalid(reason) => {
            eprintln!("wintux: {reason}\nTry 'wintux --help'.");
            return ExitCode::from(USAGE_ERROR);
        }
    };
    // The reader of the output may be gone, as in `wintux --help | head -1`.
    match io::stdout().write_all(text.as_bytes()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

fn check(program: &Path) -> Result<String, String> {
    if win16::is_program(program) {
        win16::check(program)
    } else {
        check::check(program).map(|report| report.to_string())
    }
}
