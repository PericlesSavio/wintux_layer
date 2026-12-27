//! Runs the real executable, as a user would.

mod check;
mod command_line;
mod common;
mod devices;
#[path = "../../../core/src/iso_writer.rs"]
mod iso_writer;
mod run;
mod screen;
mod win16;
