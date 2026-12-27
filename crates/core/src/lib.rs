//! Logic of WinTux Layer that needs neither `unsafe` code nor access to the system.

#![forbid(unsafe_code)]

pub mod adpcm;
pub mod avi;
pub mod bytes;
pub mod calendar;
pub mod cinepak;
pub mod command_line;
pub mod crypt;
pub mod cue;
pub mod cursor;
pub mod dialog;
pub mod edit;
pub mod exception;
pub mod film;
pub mod folders;
pub mod font;
pub mod format;
pub mod gdi;
pub mod grid;
pub mod heap;
pub mod icon;
pub mod indeo3;
pub mod ini;
pub mod input;
pub mod iso;
#[cfg(test)]
mod iso_writer;
pub mod keys;
pub mod known;
pub mod matrix;
pub mod menu;
pub mod message;
pub mod midi;
pub mod midi_stream;
pub mod mp3;
pub mod order;
pub mod path;
pub mod pattern;
pub mod pe;
pub mod pixels;
pub mod png;
pub mod pointer;
pub mod pulse;
#[cfg(test)]
mod random;
pub mod raster;
pub mod recent;
pub mod regions;
pub mod registry;
pub mod resources;
pub mod riff;
pub mod scan;
pub mod settings;
pub mod sound;
pub mod soundfont;
pub mod synth;
pub mod text;
pub mod text_box;
pub mod truetype;
pub mod uuid;
pub mod video;
pub mod view;
pub mod vp3;
pub mod wayland;
pub mod wmv9;
pub mod x11;
