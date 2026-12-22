//! The cursors that programs make from a bitmap of one bit for each point, as Windows draws them over the screen.

use crate::pixels::Picture;

/// What a point of a cursor does to the point of the screen under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Point {
    Clear,
    /// A color as `0x00RRGGBB`.
    Color(u32),
    /// The opposite color of the one that is there.
    Invert,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub width: u32,
    pub height: u32,
    /// The point that points, from the corner.
    pub hot: (u32, u32),
    points: Vec<Point>,
}

const BLACK: u32 = 0;
const WHITE: u32 = 0xFF_FFFF;

impl Cursor {
    /// From a mask twice as tall as the cursor, with `row` bytes in each row: its upper half says which points of the
    /// screen stay, and the lower half which ones change. `None` when the data is too short or the size is odd.
    #[must_use]
    pub fn from_mask(width: u32, height: u32, row: usize, data: &[u8], hot: (u32, u32)) -> Option<Self> {
        if !height.is_multiple_of(2) || row * 8 < width as usize || data.len() < row * height as usize {
            return None;
        }
        let half = height / 2;
        let bit = |x: u32, y: u32| data[y as usize * row + x as usize / 8] & (0x80 >> (x % 8)) != 0;
        let points = (0..half)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|(x, y)| match (bit(x, y), bit(x, y + half)) {
                (true, false) => Point::Clear,
                (true, true) => Point::Invert,
                (false, false) => Point::Color(BLACK),
                (false, true) => Point::Color(WHITE),
            })
            .collect();
        Some(Self { width, height: half, hot, points })
    }

    /// Draws it with its point that points at `x` and `y`. What is outside of the picture is cut.
    pub fn draw(&self, picture: &mut Picture, (x, y): (i32, i32)) {
        let left = i64::from(x) - i64::from(self.hot.0);
        let top = i64::from(y) - i64::from(self.hot.1);
        for (index, point) in self.points.iter().enumerate() {
            let index = index as u64;
            let width = u64::from(self.width);
            let (column, row) = (left + (index % width) as i64, top + (index / width) as i64);
            let (Ok(column), Ok(row)) = (u32::try_from(column), u32::try_from(row)) else { continue };
            if column >= picture.width || row >= picture.height {
                continue;
            }
            let at = row as usize * picture.width as usize + column as usize;
            match *point {
                Point::Clear => {}
                Point::Color(color) => picture.colors[at] = color,
                Point::Invert => picture.colors[at] ^= WHITE,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_of_cursors_say_what_stays_changes_and_is_painted() {
        // Two by two, each row in two bytes: the upper half keeps the right column, the lower one sets the bottom row.
        let data = [0x40, 0, 0x40, 0, 0, 0, 0xC0, 0];
        let cursor = Cursor::from_mask(2, 4, 2, &data, (1, 1)).expect("a whole mask");
        let mut picture = Picture { width: 3, height: 3, colors: vec![0x12_3456; 9] };
        cursor.draw(&mut picture, (2, 2));
        let mut wanted = vec![0x12_3456; 9];
        (wanted[4], wanted[7], wanted[8]) = (BLACK, WHITE, 0x12_3456 ^ WHITE);
        assert_eq!(picture.colors, wanted);
        // Cut at the corner.
        cursor.draw(&mut picture, (0, 0));
        assert_eq!(picture.colors[0], 0x12_3456 ^ WHITE);
        assert!(Cursor::from_mask(2, 4, 2, &data[..7], (0, 0)).is_none());
        assert!(Cursor::from_mask(2, 3, 2, &data, (0, 0)).is_none());
    }
}
