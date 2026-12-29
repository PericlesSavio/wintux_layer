//! Runs a game without a screen and without sound, and saves what it would show or play.

#![deny(unsafe_code)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use wintux_core::input::Input;
use wintux_core::png;

use crate::clock;
use crate::graph;
use crate::pads;
use crate::report;
use crate::state;

/// What to save, and when if the game does not end before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    pub after: Duration,
    pub file: PathBuf,
}

/// What the user would do, and when.
pub type Script = Vec<(Duration, Input)>;

/// Follows the script and ends the game when the time comes.
pub fn start(capture: &Capture, script: Script) -> std::io::Result<()> {
    let after = capture.after;
    // The game may only look for controllers when it starts.
    if script.iter().any(|(_, input)| matches!(input, Input::Pad { .. })) {
        pads::connect_scripted();
    }
    let start = Instant::now();
    std::thread::Builder::new().stack_size(0x4_0000).spawn(move || {
        let wait_until = |at| std::thread::sleep((start + at).saturating_duration_since(Instant::now()));
        for (at, input) in script.into_iter().take_while(|(at, _)| *at < after) {
            wait_until(at);
            if let Input::Pad { control, is_down } = input {
                pads::press(control, is_down);
                continue;
            }
            let mode = state::get().display().mode;
            let edges = [mode.width, mode.height].map(|size| (0, size.cast_signed() - 1));
            let mut windows = state::get().windows();
            windows.edges = Some(edges);
            windows.receive(input, clock::milliseconds());
        }
        wait_until(after);
        report::end(0)
    })?;
    Ok(())
}

/// Saves the sound, when the name of the file ends with `.wav`, or the picture. `end` calls it, whatever the reason to end.
pub fn save(capture: &Capture) -> Result<(), String> {
    let is_sound = capture.file.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("wav"));
    let data = if is_sound {
        report::attempt(|| state::get().try_sound()).and_then(|sound| sound.file()).ok_or("the game played no sound")?
    } else {
        let mut picture = state::get().try_display().and_then(|display| display.picture());
        if let Some(picture) = picture.as_mut()
            && let Some(mut graphs) = state::get().try_graphs()
            && let Some(windows) = state::get().try_windows()
            && let Some(mode) = state::get().try_display().map(|display| display.mode)
        {
            graph::show_film(picture, mode, &mut graphs, &windows);
        }
        // With the cursor of the game, as the window shows it.
        let drawn = state::get().try_windows().and_then(|windows| windows.drawn_cursor());
        if let (Some(picture), Some((cursor, position))) = (picture.as_mut(), drawn) {
            cursor.draw(picture, position);
        }
        let view = state::get().try_windows().and_then(|windows| state::get().try_display()?.view(&windows));
        if let (Some(whole), Some(view)) = (&picture, view) {
            picture = Some(whole.part(view.x, view.y, view.width, view.height));
        }
        png::encode(&picture.ok_or("nothing was on the screen")?)
    };
    std::fs::write(&capture.file, data).map_err(|error| format!("{}: {error}", capture.file.display()))
}
