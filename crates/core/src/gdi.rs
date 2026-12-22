//! What the drawing functions of Windows (GDI) need without the memory of the game.

use crate::pixels::{Format, Palette};

/// A color as programs give it: `0x00bbggrr`, or `0x0100nnnn` for the color `nnnn` of the palette.
pub type ColorRef = u32;

const PALETTE_INDEX: u32 = 0x0100_0000;

/// The value of a pixel with this color. With a palette, the nearest of its colors.
#[must_use]
pub fn pixel(color: ColorRef, format: Format, palette: &Palette) -> u32 {
    let [red, green, blue, kind] = color.to_le_bytes();
    match format {
        Format::Indexed if u32::from(kind) << 24 == PALETTE_INDEX => color & 0xFF,
        Format::Indexed => {
            let colors = palette.iter().map(|color| {
                let [blue, green, red, _] = color.to_le_bytes();
                [red, green, blue]
            });
            nearest(colors, [red, green, blue]).unwrap_or(0)
        }
        Format::Rgb565 => u32::from(red >> 3) << 11 | u32::from(green >> 2) << 5 | u32::from(blue >> 3),
        // What GDI draws is opaque.
        Format::Argb4444 => 0xF000 | u32::from(red >> 4) << 8 | u32::from(green >> 4) << 4 | u32::from(blue >> 4),
    }
}

/// The number of the color, of red, green and blue, that is nearest to this one; the first, when two are as near.
pub fn nearest(colors: impl Iterator<Item = [u8; 3]>, color: [u8; 3]) -> Option<u32> {
    let distance = |other: [u8; 3]| (0..3).map(|part| u32::from(color[part].abs_diff(other[part])).pow(2)).sum::<u32>();
    let found = colors.enumerate().min_by_key(|&(_, other)| distance(other));
    found.and_then(|(index, _)| u32::try_from(index).ok())
}

/// The dots of a line, without its last one, as Windows draws it.
#[must_use]
pub fn line((x0, y0): (i32, i32), (x1, y1): (i32, i32)) -> Vec<(i32, i32)> {
    let (dx, dy) = (x0.abs_diff(x1), y0.abs_diff(y1));
    let (step_x, step_y) = ((x1 - x0).signum(), (y1 - y0).signum());
    let steps = dx.max(dy);
    let (long, short) = (i64::from(steps), i64::from(dx.min(dy)));
    let mut points = Vec::with_capacity(steps as usize);
    let (mut x, mut y, mut error) = (x0, y0, long / 2);
    for _ in 0..steps {
        points.push((x, y));
        error -= short;
        let is_crossing = error < 0;
        if is_crossing {
            error += long;
        }
        if dx >= dy {
            x += step_x;
            y += if is_crossing { step_y } else { 0 };
        } else {
            y += step_y;
            x += if is_crossing { step_x } else { 0 };
        }
    }
    points
}

/// `TA_UPDATECP`: the text starts at the current position of the context, and moves it.
pub const UPDATE_POSITION: u32 = 1;
const RIGHT: u32 = 2;
const CENTER: u32 = 6;
const BOTTOM: u32 = 8;
const BASELINE: u32 = 24;

/// Where a text of this size starts to be drawn, from the point that its alignment (`SetTextAlign`) refers to, and
/// where the current position goes after it, when the text moves it.
#[must_use]
pub fn place_text(
    align: u32,
    (x, y): (i32, i32),
    (width, height): (i32, i32),
    ascent: i32,
) -> ((i32, i32), (i32, i32)) {
    let left = match align & CENTER {
        CENTER => x - width / 2,
        RIGHT => x - width,
        _ => x,
    };
    let top = match align & BASELINE {
        BASELINE => y - ascent,
        BOTTOM => y - height,
        _ => y,
    };
    // A centered text leaves the position where it was.
    let next = match align & CENTER {
        CENTER => x,
        RIGHT => x - width,
        _ => x + width,
    };
    ((left, top), (next, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_placed_by_their_alignment() {
        let size = (40, 12);
        assert_eq!(place_text(0, (100, 50), size, 9), ((100, 50), (140, 50)));
        assert_eq!(place_text(CENTER | UPDATE_POSITION, (100, 50), size, 9), ((80, 50), (100, 50)));
        assert_eq!(place_text(RIGHT | BOTTOM, (100, 50), size, 9), ((60, 38), (60, 50)));
        assert_eq!(place_text(BASELINE, (100, 50), size, 9), ((100, 41), (140, 50)));
    }

    #[test]
    fn colors_become_pixels() {
        let mut palette = [0; 256];
        palette[3] = 0x00FF_0000;
        palette[7] = 0x0000_FF00;
        // Red and almost green, as `0x00bbggrr`; then the color 9 of the palette.
        assert_eq!(pixel(0x0000_00FF, Format::Indexed, &palette), 3);
        assert_eq!(pixel(0x0000_F000, Format::Indexed, &palette), 7);
        assert_eq!(pixel(0x0100_0009, Format::Indexed, &palette), 9);
        assert_eq!(pixel(0x0000_0000, Format::Indexed, &palette), 0);
        assert_eq!(pixel(0x00FF_FFFF, Format::Rgb565, &palette), 0xFFFF);
        assert_eq!(pixel(0x0000_00FF, Format::Rgb565, &palette), 0xF800);
        assert_eq!(pixel(0x0000_FF00, Format::Rgb565, &palette), 0x07E0);
        assert_eq!(pixel(0x0012_34FF, Format::Argb4444, &palette), 0xFF31);
    }

    #[test]
    fn lines_leave_out_their_last_dot() {
        assert_eq!(line((0, 0), (3, 0)), [(0, 0), (1, 0), (2, 0)]);
        assert_eq!(line((2, 5), (2, 2)), [(2, 5), (2, 4), (2, 3)]);
        assert_eq!(line((0, 0), (4, 2)), [(0, 0), (1, 0), (2, 1), (3, 1)]);
        assert_eq!(line((4, 2), (0, 0)), [(4, 2), (3, 2), (2, 1), (1, 1)]);
        assert_eq!(line((1, 1), (1, 1)), []);
    }
}
