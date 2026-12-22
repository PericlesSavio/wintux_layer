//! Where the picture of the game is in the window, and what the mouse points to in it.

/// Where a picture goes in a window: as large as it fits, in the middle, with the shape of the screens of the time.
/// Even 320x200 was shown on them from side to side.
#[must_use]
pub fn place(width: u32, height: u32) -> (u32, u32, u32, u32) {
    let shown_width = width.min(height * 4 / 3).max(1);
    let shown_height = height.min(width * 3 / 4).max(1);
    ((width - shown_width.min(width)) / 2, (height - shown_height.min(height)) / 2, shown_width, shown_height)
}

/// How many times larger than 640x480 a window may be, with some of the screen left for what is around it.
#[must_use]
pub fn most_times((width, height): (u32, u32)) -> u32 {
    (width * 9 / 10 / 640).min(height * 9 / 10 / 480).max(1)
}

/// Which part of a picture shown by `place` is at a position of the window. Outside of it, the nearest one.
#[must_use]
pub fn picture_position(window: (u32, u32), picture: (u32, u32), x: i32, y: i32) -> (i32, i32) {
    let (left, top, width, height) = place(window.0, window.1);
    let scale = |at: i32, start: u32, shown: u32, size: u32| {
        let inside = (i64::from(at) - i64::from(start)) * i64::from(size) / i64::from(shown);
        i32::try_from(inside.clamp(0, i64::from(size.max(1)) - 1)).unwrap_or(0)
    };
    (scale(x, left, width, picture.0), scale(y, top, height, picture.1))
}

/// The first position of the window that shows a position of the picture: the opposite of `picture_position`.
#[must_use]
pub fn window_position(window: (u32, u32), picture: (u32, u32), x: i32, y: i32) -> (u32, u32) {
    let (left, top, width, height) = place(window.0, window.1);
    let scale = |at: i32, start: u32, shown: u32, size: u32| {
        let size = size.max(1);
        let inside = u64::from(u32::try_from(at).unwrap_or(0).min(size - 1)) * u64::from(shown);
        start + u32::try_from(inside.div_ceil(size.into())).unwrap_or(0)
    };
    (scale(x, left, width, picture.0), scale(y, top, height, picture.1))
}

/// Where the mouse went when it left the window from a position: outside, by the nearest edge.
#[must_use]
pub fn way_out((width, height): (u32, u32), x: i32, y: i32) -> (i32, i32) {
    let (right, bottom) = (width.cast_signed(), height.cast_signed());
    let ways = [(x, (-1, y)), (right - x, (right, y)), (y, (x, -1)), (bottom - y, (x, bottom))];
    ways.into_iter().min_by_key(|way| way.0).map_or((x, y), |way| way.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_keeps_the_shape_of_old_screens() {
        assert_eq!(place(1920, 1080), (240, 0, 1440, 1080));
        assert_eq!(place(1080, 1920), (0, 555, 1080, 810));
        assert_eq!(place(640, 480), (0, 0, 640, 480));
        assert_eq!(place(1, 1), (0, 0, 1, 1));
    }

    #[test]
    fn new_window_fits_in_the_screen() {
        for (screen, times) in [
            ((1920, 1080), 2),
            ((2560, 1440), 2),
            ((3840, 2160), 4),
            ((3840, 1080), 2),
            ((1080, 1920), 1),
            ((640, 480), 1),
        ] {
            assert_eq!(most_times(screen), times, "{screen:?}");
        }
    }

    #[test]
    fn mouse_points_to_what_is_shown() {
        let at = |x, y| picture_position((1920, 1080), (640, 480), x, y);
        assert_eq!([at(240, 0), at(960, 540), at(1679, 1079)], [(0, 0), (320, 240), (639, 479)]);
        assert_eq!([at(0, -5), at(1919, 2000)], [(0, 0), (639, 479)]);
        for (x, y) in (0..640).zip((0..480).cycle()) {
            let (left, top) = window_position((1920, 1080), (640, 480), x, y);
            assert_eq!(at(left.cast_signed(), top.cast_signed()), (x, y));
        }
    }

    #[test]
    fn mouse_leaves_by_the_nearest_edge() {
        let out = |x, y| way_out((640, 480), x, y);
        assert_eq!(
            [out(9, 100), out(630, 100), out(300, 12), out(300, 470)],
            [(-1, 100), (640, 100), (300, -1), (300, 480)]
        );
    }
}
