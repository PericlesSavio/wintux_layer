//! Windows, DirectDraw and what appears on the screen.

use std::path::Path;
use std::time::{Duration, Instant};

use wintux_core::font::Font;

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
fn text_and_lines_of_gdi_are_drawn_on_the_screen() {
    let folder = empty_folder("screen_gdi");
    let picture = folder.join("picture.png");
    let program = compile_exe("writes", &folder);
    let output = wintux([Path::new("--capture"), Path::new("15"), &picture, &program]);
    let answer = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success() && answer == "ok", "{answer} {}", String::from_utf8_lossy(&output.stderr));

    // The numbers of the colors, as the program drew them, and then the colors.
    let (width, height) = (640, 480);
    let mut expected = vec![5; width * height];
    let mut set = |x: u32, y: u32, color| expected[y as usize * width + x as usize] = color;
    (0..40).for_each(|x| (0..20).for_each(|y| set(x, y, 0)));
    for (letter, left) in [(b'A', 100), (b'g', 108)] {
        Font::default().dots(letter).for_each(|(x, y)| set(left + x, 100 + y, 1));
    }
    // Centered at 290 and moved by the viewport (10, 5).
    for (letter, left) in [(b'H', 292), (b'i', 300)] {
        Font::default().dots(letter).for_each(|(x, y)| set(left + x, 400 + y, 1));
    }
    // "Hi" in the middle of its rectangle, and "Hello" cut at the right side of its one.
    for (letter, left, top, right) in [(b'H', 512, 18, 640), (b'i', 520, 18, 640)]
        .into_iter()
        .chain(b"Hello".iter().copied().zip((490..).step_by(8)).map(|(letter, left)| (letter, left, 10, 520)))
    {
        Font::default().dots(letter).filter(|&(x, _)| left + x < right).for_each(|(x, y)| set(left + x, top + y, 1));
    }
    (100..117).for_each(|x| (200..232).for_each(|y| set(x, y, 4)));
    Font::asked(32, 0, 700).dots(b'W').for_each(|(x, y)| set(100 + x, 200 + y, 1));
    (50..110).for_each(|x| set(x, 300, 2));
    // The box to write in: white, its black letters one dot from the left and in the middle, and the caret after
    // them, which turns white into the color 254.
    (300..400).for_each(|x| (150..170).for_each(|y| set(x, y, 1)));
    for (letter, left) in [(b'J', 301), (b'a', 309)] {
        Font::default().dots(letter).for_each(|(x, y)| set(left + x, 152 + y, 0));
    }
    (152..168).for_each(|y| set(317, y, 5));
    let colors = [[0, 0, 0], [255, 255, 255], [255, 0, 0], [0, 255, 0], [0, 0, 255], [100, 100, 100]];

    let (found_width, found_height, found) = read_picture(&picture);
    assert_eq!((found_width, found_height), (width, height));
    for (position, (found, expected)) in found.into_iter().zip(expected).enumerate() {
        assert_eq!(found, colors[expected], "at {}, {}", position % width, position / width);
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
