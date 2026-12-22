//! Windows, DirectDraw and what appears on the screen.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::common::{compile_exe, empty_folder, read_picture, wintux};

#[test]
fn window_receives_its_messages() {
    let folder = empty_folder("screen_messages");
    let output = wintux([compile_exe("messages", &folder)]);
    let answer = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success() && answer == "ok", "{answer} {}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn drawing_in_8_bits_appears_on_the_screen() {
    let folder = empty_folder("screen_8_bits");
    let picture = folder.join("picture.png");
    let program = compile_exe("draws", &folder);
    let output = wintux([Path::new("--capture"), Path::new("15"), &picture, &program]);
    let answer = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success() && answer == "ok", "{answer} {}", String::from_utf8_lossy(&output.stderr));

    let (width, height, colors) = read_picture(&picture);
    assert_eq!((width, height), (640, 480));
    let palette = |index: u8| if index == 200 { [255; 3] } else { [index, 255 - index, index / 2] };
    // The value of the diagonal of the sprite, if this is the diagonal.
    let sprite = |x: usize, y: usize| (x == y).then(|| 200 + u8::try_from(x).expect("small"));
    for (position, color) in colors.into_iter().enumerate() {
        let (x, y) = (position % 640, position / 640);
        let value = match (x, y) {
            (100, 50) => 200,
            // The copy over itself moved this one pixel to the right.
            (101..105, 50..54) => sprite(x - 101, y - 50).unwrap_or(7),
            (110..114, 50..54) => sprite(x - 110, y - 50).unwrap_or(0),
            (200..208, 100..108) => sprite((x - 200) / 2, (y - 100) / 2).unwrap_or(7),
            _ => 7,
        };
        assert_eq!(color, palette(value), "at {x}, {y}");
    }
}

#[test]
fn drawing_in_16_bits_is_captured_while_the_game_runs() {
    let folder = empty_folder("screen_16_bits");
    let picture = folder.join("picture.png");
    let program = compile_exe("draws", &folder);
    let start = Instant::now();
    let output = wintux([Path::new("--capture"), Path::new("1"), &picture, &program, Path::new("16")]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
    assert!(start.elapsed() >= Duration::from_secs(1));
    let (width, height, colors) = read_picture(&picture);
    assert_eq!((width, height), (320, 240));
    for (position, color) in colors.into_iter().enumerate() {
        let expected = match (position % 320, position / 320) {
            (319, 0) => [0, 0, 255],
            (10..30, 20..40) => [0, 255, 0],
            _ => [255, 0, 0],
        };
        assert_eq!(color, expected, "at {position}");
    }
}

#[test]
fn program_that_shows_nothing_has_no_capture() {
    let folder = empty_folder("screen_nothing");
    let program = compile_exe("print_line", &folder);
    let picture = folder.join("picture.png");
    let output = wintux([Path::new("--capture"), Path::new("9"), &picture, &program]);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.code() == Some(7) && error.contains("no capture: nothing was on the screen"), "{error}");
    assert!(!picture.exists());
}

#[test]
fn without_a_screen_the_reason_is_told() {
    let folder = empty_folder("screen_absent");
    let output = wintux([compile_exe("draws", &folder), "16".into()]);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.code() == Some(1) && error.contains("there is no screen (DISPLAY is not set)"), "{error}");
}
