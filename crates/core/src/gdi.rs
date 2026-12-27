//! What the drawing functions of Windows (GDI) need without the memory of the game.

use crate::pixels::{Format, Palette};

/// A color as programs give it: `0x00bbggrr`, or `0x0100nnnn` for the color `nnnn` of the palette.
pub type ColorRef = u32;

const PALETTE_INDEX: u32 = 0x0100_0000;

/// The value of a pixel with this color. With a palette, the nearest of its colors. A number that the palette does not
/// have is its first color, as in `clNone` of Delphi, `0x1FFFFFFF`, which is black.
#[must_use]
pub fn pixel(color: ColorRef, format: Format, palette: &Palette) -> u32 {
    let index = (color & PALETTE_INDEX != 0).then(|| {
        let index = (color & 0xFFFF) as usize;
        if index < palette.len() { index } else { 0 }
    });
    let [red, green, blue, _] = match index {
        Some(index) if format != Format::Indexed => {
            let [blue, green, red, _] = palette[index].to_le_bytes();
            [red, green, blue, 0]
        }
        _ => color.to_le_bytes(),
    };
    match (format, index) {
        (Format::Indexed, Some(index)) => u32::try_from(index).unwrap_or(0),
        (Format::Indexed, _) => {
            let colors = palette.iter().map(|color| {
                let [blue, green, red, _] = color.to_le_bytes();
                [red, green, blue]
            });
            nearest(colors, [red, green, blue]).unwrap_or(0)
        }
        (Format::Rgb565, _) => u32::from(red >> 3) << 11 | u32::from(green >> 2) << 5 | u32::from(blue >> 3),
        (Format::Rgb555, _) => u32::from(red >> 3) << 10 | u32::from(green >> 3) << 5 | u32::from(blue >> 3),
        (Format::Rgb888 | Format::Rgb8888, _) => u32::from_le_bytes([blue, green, red, 0]),
        // What GDI draws is opaque.
        (Format::Argb8888, _) => u32::from_le_bytes([blue, green, red, 0xFF]),
        (Format::Argb1555, _) => 0x8000 | u32::from(red >> 3) << 10 | u32::from(green >> 3) << 5 | u32::from(blue >> 3),
        (Format::Argb4444, _) => 0xF000 | u32::from(red >> 4) << 8 | u32::from(green >> 4) << 4 | u32::from(blue >> 4),
    }
}

/// Combines what is drawn, what is there and the brush, byte by byte, as a raster operation of Windows says: the third
/// byte of its number has the result for each combination of their bits.
#[must_use]
pub fn combine(operation: u32, pattern: u8, source: u8, there: u8) -> u8 {
    let table = operation >> 16;
    (0..8).fold(0, |result, combination: u8| {
        if table >> combination & 1 == 0 {
            return result;
        }
        let part = |value: u8, bit: u8| if combination >> bit & 1 == 1 { value } else { !value };
        result | part(pattern, 2) & part(source, 1) & part(there, 0)
    })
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

/// The dots of the lines that go through all the points and back to the first one.
#[must_use]
pub fn closed_line(points: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let next = points.iter().cycle().skip(1);
    let mut dots: Vec<_> = points.iter().zip(next).flat_map(|(&from, &to)| line(from, to)).collect();
    if dots.is_empty() {
        dots.extend(points.first());
    }
    dots
}

/// The inside of a polygon, as rows with their left, line and right: each line that is crossed changes sides.
#[must_use]
pub fn polygon(points: &[(i32, i32)]) -> Vec<[i32; 3]> {
    let lines = || points.iter().zip(points.iter().cycle().skip(1));
    // Larger ones have nothing more to show on any screen.
    let limit = |y: i32| y.clamp(-0x4000, 0x4000);
    let top = limit(points.iter().map(|point| point.1).min().unwrap_or(0));
    let bottom = limit(points.iter().map(|point| point.1).max().unwrap_or(0));
    let mut rows = Vec::new();
    for y in top..bottom {
        let mut crossings: Vec<i64> = lines()
            .filter(|(from, to)| (from.1 <= y) != (to.1 <= y))
            .map(|(from, to)| {
                let [x0, y0, x1, y1] = [from.0, from.1, to.0, to.1].map(i64::from);
                x0 + (i64::from(y) - y0) * (x1 - x0) / (y1 - y0)
            })
            .collect();
        crossings.sort_unstable();
        for pair in crossings.as_chunks::<2>().0 {
            let [left, right] = pair.map(|x| i32::try_from(x).unwrap_or(0));
            rows.push([left, y, right]);
        }
    }
    rows
}

/// The dots inside the ellipse that fills a rectangle, as rows with their left, line and right.
#[must_use]
pub fn ellipse([left, top, right, bottom]: [i32; 4]) -> Vec<[i32; 3]> {
    const MOST: i64 = 0x4000;
    let (width, height) = (i64::from(right) - i64::from(left), i64::from(bottom) - i64::from(top));
    if !(1..=MOST).contains(&width) || !(1..=MOST).contains(&height) {
        return Vec::new();
    }
    // Twice the distance from the middle to the middle of each dot, so that all are whole numbers.
    let is_inside = |x: i64, down: i64| {
        (2 * x + 1 - width).pow(2) * height.pow(2) + down.pow(2) * width.pow(2) <= (width * height).pow(2)
    };
    (top..bottom)
        .zip(0i64..)
        .filter_map(|(y, row)| {
            let down = 2 * row + 1 - height;
            let start = (0..=width / 2).find(|&x| is_inside(x, down))?;
            let start = i32::try_from(start).ok()?;
            Some([left + start, y, right - start])
        })
        .collect()
}

/// The dots at the edge of a figure without holes, which has one row in each line.
#[must_use]
pub fn outline(rows: &[[i32; 3]]) -> Vec<(i32, i32)> {
    let mut dots = Vec::new();
    for (index, &[left, y, right]) in rows.iter().enumerate() {
        let near = |other: Option<usize>| {
            other.and_then(|other| rows.get(other)).map_or((right, right), |row| (row[0], row[2]))
        };
        let (above, below) = (near(index.checked_sub(1)), near(Some(index + 1)));
        let (inner_left, inner_right) = (above.0.max(below.0), above.1.min(below.1));
        dots.extend(
            (left..right)
                .filter(|&x| x == left || x == right - 1 || x < inner_left || x >= inner_right)
                .map(|x| (x, y)),
        );
    }
    dots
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
    fn raster_operations_combine_bits() {
        let all = |operation| combine(operation, 0b1111_0000, 0b1100_1100, 0b1010_1010);
        // Copy, and, or, exclusive or, the opposite of what is there, black, white and only the brush.
        let operations =
            [0x00CC_0020, 0x0088_00C6, 0x00EE_0086, 0x0066_0046, 0x0055_0009, 0x42, 0x00FF_0062, 0x00F0_0021];
        assert_eq!(operations.map(all), [0xCC, 0x88, 0xEE, 0x66, 0x55, 0, 0xFF, 0xF0]);
    }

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
        // The color of the palette for a screen without one, and a number that it does not have.
        assert_eq!(pixel(0x0100_0003, Format::Rgb888, &palette), 0x00FF_0000);
        assert_eq!(pixel(0x1FFF_FFFF, Format::Rgb888, &palette), 0);
        assert_eq!(pixel(0x1FFF_FFFF, Format::Indexed, &palette), 0);
    }

    #[test]
    fn lines_leave_out_their_last_dot() {
        assert_eq!(line((0, 0), (3, 0)), [(0, 0), (1, 0), (2, 0)]);
        assert_eq!(line((2, 5), (2, 2)), [(2, 5), (2, 4), (2, 3)]);
        assert_eq!(line((0, 0), (4, 2)), [(0, 0), (1, 0), (2, 1), (3, 1)]);
        assert_eq!(line((4, 2), (0, 0)), [(4, 2), (3, 2), (2, 1), (1, 1)]);
        assert_eq!(line((1, 1), (1, 1)), []);
    }

    #[test]
    fn figures_have_an_inside_and_an_edge() {
        assert_eq!(polygon(&[(0, 0), (4, 0), (4, 3), (0, 3)]), [[0, 0, 4], [0, 1, 4], [0, 2, 4]]);
        // The two halves of a figure that crosses itself.
        assert_eq!(polygon(&[(0, 0), (8, 0), (0, 4), (8, 4)])[0], [0, 0, 8]);
        assert_eq!(polygon(&[(1, 1), (5, 1)]), [[0; 3]; 0]);
        let circle = ellipse([10, 20, 14, 24]);
        assert_eq!(circle, [[11, 20, 13], [10, 21, 14], [10, 22, 14], [11, 23, 13]]);
        let edge = [(11, 20), (12, 20), (10, 21), (13, 21), (10, 22), (13, 22), (11, 23), (12, 23)];
        assert_eq!(outline(&circle), edge);
        assert_eq!(ellipse([5, 5, 5, 9]), [[0; 3]; 0]);
        assert_eq!(closed_line(&[(0, 0), (2, 0), (2, 2), (0, 2)]).len(), 8);
        assert_eq!(closed_line(&[(3, 3), (3, 3)]), [(3, 3)]);
    }
}
