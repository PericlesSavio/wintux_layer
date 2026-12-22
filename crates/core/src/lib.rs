//! Logic of WinTux Layer that needs neither `unsafe` code nor access to the system.

#![forbid(unsafe_code)]

pub mod bytes;
pub mod command_line;
pub mod cue;
pub mod dialog;
pub mod exception;
pub mod format;
pub mod heap;
pub mod input;
pub mod iso;
#[cfg(test)]
mod iso_writer;
pub mod menu;
pub mod order;
pub mod path;
pub mod pattern;
pub mod pe;
pub mod pixels;
pub mod png;
pub mod pulse;
#[cfg(test)]
mod random;
pub mod regions;
pub mod registry;
pub mod resources;
pub mod settings;
pub mod sound;
pub mod text;
pub mod view;
pub mod wayland;
pub mod x11;
