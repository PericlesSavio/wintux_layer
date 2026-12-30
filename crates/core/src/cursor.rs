//! The cursors that programs make from a bitmap of one bit for each point, as Windows draws them over the screen.

use crate::bytes::u32_at;
use crate::pixels::Picture;
use crate::riff::{self, Wanted};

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

    /// From a `.cur` file, or from the first picture of an `.ani` one, which is not moved. Only of two colors.
    #[must_use]
    pub fn from_file(data: &[u8]) -> Option<Self> {
        const ICON: u32 = u32::from_le_bytes(*b"icon");
        const PICTURES: u32 = u32::from_le_bytes(*b"fram");
        const CURSOR: u32 = 2 << 16;
        const HEADER: u32 = 40;
        const PALETTE: u32 = 8;
        let all = u32::try_from(data.len()).ok()?;
        let data = if let Some((_, inside)) = riff::find(data, 0, all, Wanted::Riff(u32::from_le_bytes(*b"ACON"))) {
            let (pictures, first) = riff::find(data, inside, all, Wanted::List(PICTURES))?;
            let (icon, start) = riff::find(data, first, pictures.end(), Wanted::Named(ICON))?;
            data.get(start as usize..icon.end() as usize)?
        } else {
            data
        };
        if u32_at(data, 0).ok()? != CURSOR {
            return None;
        }
        let (hot, picture) = (u32_at(data, 10).ok()?, u32_at(data, 18).ok()?);
        let [width, height, shape] = [4, 8, 12].map(|place| u32_at(data, picture.saturating_add(place)).unwrap_or(0));
        // One plane, of one bit for each point.
        if !(1..=256).contains(&width) || !(2..=512).contains(&height) || shape != 0x1_0001 {
            return None;
        }
        // From the lowest row to the highest, the colors and then the mask: the opposite of the other way.
        let row = width.div_ceil(32) as usize * 4;
        let rows = data.get(picture.checked_add(HEADER + PALETTE)? as usize..)?.get(..row * height as usize)?;
        let rows: Vec<u8> = rows.chunks_exact(row).rev().flatten().copied().collect();
        Self::from_mask(width, height, row, &rows, (hot & 0xFFFF, hot >> 16))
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

    /// A cursor of 32 x 2, whose upper row is painted black and whose lower one stays, in a file `.cur`.
    fn file() -> Vec<u8> {
        let mut data = vec![0, 0, 2, 0, 1, 0, 32, 2, 0, 0, 7, 0, 1, 0, 64, 0, 0, 0, 22, 0, 0, 0];
        for number in [40_u32, 32, 4, 0x1_0001, 0, 0, 0, 0, 0, 0, 0, 0xFF_FFFF, 0, 0, u32::MAX, 0] {
            data.extend(number.to_le_bytes());
        }
        data
    }

    #[test]
    fn reads_files_of_cursors() {
        let data = file();
        let cursor = Cursor::from_file(&data).expect("a whole file");
        assert_eq!((cursor.width, cursor.height, cursor.hot), (32, 2, (7, 1)));
        assert_eq!((cursor.points[0], cursor.points[32]), (Point::Color(BLACK), Point::Clear));
        // The same one as the picture of a file that moves.
        let piece = |name: &[u8], inside: &[u8]| {
            let size = u32::try_from(inside.len()).expect("a small piece");
            [name, &size.to_le_bytes(), inside].concat()
        };
        let pictures = piece(b"LIST", &[&b"fram"[..], &piece(b"icon", &data)].concat());
        let moving = piece(b"RIFF", &[&b"ACON"[..], &piece(b"anih", &[0; 36]), &pictures].concat());
        assert_eq!(Cursor::from_file(&moving), Some(cursor));
        for end in 0..moving.len() {
            assert_eq!(Cursor::from_file(&moving[..end]), None);
        }
    }
}
