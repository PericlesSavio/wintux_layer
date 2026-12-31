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
            (300..304, 100..104) => sprite(303 - x, y - 100).unwrap_or(7),
            (310..314, 100..104) => sprite(313 - x, 103 - y).unwrap_or(7),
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
    // The bitmap in memory: a copy of "Ag" on gray, and white from column 24 on. It is copied to three places, cut by
    // the corner of the screen in the second.
    let letters: Vec<_> = [(b'A', 0), (b'g', 8)]
        .iter()
        .flat_map(|&(letter, left)| Font::default().dots(letter).map(move |(x, y)| (left + x, y)))
        .collect();
    for (x, y) in (0..30).flat_map(|x| (0..16).map(move |y| (x, y))) {
        let color = if x >= 24 || letters.contains(&(x, y)) { 1 } else { 5 };
        set(200 + x, 100 + y, color);
        set(348 + x, 104 + y, color);
        if x >= 10 && y < 10 {
            set(x - 10, 470 + y, color);
        }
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
    // The line under the "H", which a `&` marks.
    (512..520).for_each(|x| set(x, 32, 1));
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
fn windows_are_drawn_without_direct_draw() {
    let folder = empty_folder("screen_without_ddraw");
    let picture = folder.join("picture.png");
    let program = compile_exe("without_ddraw", &folder);
    let output = wintux([Path::new("--capture"), Path::new("15"), &picture, &program]);
    let answer = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success() && answer == "ok", "{answer} {}", String::from_utf8_lossy(&output.stderr));
    let (width, height, colors) = read_picture(&picture);
    assert_eq!((width, height), (640, 480));
    // The window inside the main one starts at 120, 60. Outside of it, what matters is that nothing was drawn.
    let (black, red, green, blue, white) = ([0, 0, 0], [255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]);
    for ((x, y), color) in [
        ((119, 60), black),
        ((120, 60), blue),
        ((339, 169), blue),
        ((340, 169), black),
        ((130, 70), red),
        ((131, 70), green),
        ((130, 71), blue),
        ((131, 71), white),
        ((149, 79), red),
        ((150, 79), green),
        ((159, 89), white),
        ((160, 89), blue),
        ((170, 70), [255, 0, 255]),
        ((171, 71), white),
        ((180, 70), [255, 255, 0]),
        ((190, 70), green),
        ((200, 70), blue),
    ] {
        assert_eq!(colors[y * width + x], color, "at {x}, {y}");
    }
}

#[test]
fn only_the_window_of_the_game_is_shown_with_its_figures() {
    let folder = empty_folder("screen_figures");
    let picture = folder.join("picture.png");
    let program = compile_exe("figures", &folder);
    let output = wintux([Path::new("--capture"), Path::new("15"), &picture, &program]);
    let answer = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success() && answer == "ok", "{answer} {}", String::from_utf8_lossy(&output.stderr));
    let (width, height, colors) = read_picture(&picture);
    assert_eq!((width, height), (200, 150));
    let (black, red, green, blue, white) = ([0, 0, 0], [255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]);
    for ((x, y), color) in [
        // The rectangle, without its right and bottom.
        ((10, 10), red),
        ((29, 19), red),
        ((11, 11), blue),
        ((30, 19), black),
        // The ellipse.
        ((40, 10), black),
        ((50, 10), red),
        ((40, 20), red),
        ((50, 20), blue),
        // The polygon and the lines, without their last point.
        ((70, 20), red),
        ((74, 14), blue),
        ((88, 28), black),
        ((105, 10), red),
        ((110, 19), red),
        ((110, 20), black),
        ((120, 15), green),
        ((125, 15), black),
        ((145, 15), white),
        // The pictures.
        ((10, 40), red),
        ((29, 49), green),
        ((10, 50), blue),
        ((29, 59), white),
        ((45, 45), white),
    ] {
        assert_eq!(colors[y * width + x], color, "at {x}, {y}");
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

#[test]
fn picture_behind_a_screen_in_memory_stays_after_it_is_shown() {
    let folder = empty_folder("screen_in_memory");
    let output = wintux([
        Path::new("--capture"),
        Path::new("15"),
        &folder.join("a.png"),
        &compile_exe("screen_in_memory", &folder),
    ]);
    assert_eq!(
        (output.status.code(), &output.stdout[..]),
        (Some(0), &b"ok"[..]),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
