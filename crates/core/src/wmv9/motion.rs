//! Points taken from the last frame, from a place that may be between points and out of the frame.

/// The points of a frame of one of the three kinds: light, and the two of color.
#[derive(Clone, Default)]
pub struct Points {
    pub width: usize,
    pub levels: Vec<u8>,
}

impl Points {
    pub fn new(width: usize, height: usize) -> Self {
        Self { width, levels: vec![0; width * height] }
    }

    /// Makes a square of points from their places, which start at 1.
    fn fill(&mut self, place: (usize, usize), size: usize, make: impl Fn(usize, usize) -> i32) {
        for y in 0..size {
            let start = (place.1 + y) * self.width + place.0;
            for (x, level) in self.levels[start..start + size].iter_mut().enumerate() {
                *level = to_level(make(x + 1, y + 1));
            }
        }
    }
}

/// How to find the points that are between others.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Blend {
    /// From the four around each one, along each direction.
    Cubic,
    /// From the two beside each one, in halves of a point.
    Half,
    /// The same, in quarters, as all colors.
    Quarter,
}

/// What does not change in a frame.
pub struct Source<'a> {
    pub points: &'a Points,
    /// The side of a macroblock: 16, or 8 for the colors.
    pub macroblock: usize,
    /// Another level for each one, when the light changed.
    pub levels: Option<&'a [u8; 256]>,
    /// 1 when the halves are rounded down, in one frame of each two.
    pub round: i32,
}

/// The most points that are needed: 16, with one before them and two after them.
const SIDE: usize = 19;

impl Source<'_> {
    /// Copies a square of this size to a place, from the same place moved by a motion, in quarters of a point.
    pub fn copy(&self, to: &mut Points, place: (usize, usize), size: usize, motion: [i32; 2], blend: Blend) {
        let part = motion.map(|motion| motion & 3);
        let area = self.find(place, size, motion);
        let round = self.round;
        let cell = |x: usize, y: usize| i32::from(area[y * SIDE + x]);
        match (blend, part) {
            (_, [0, 0]) => {
                for y in 0..size {
                    let start = (place.1 + y) * to.width + place.0;
                    let from = (y + 1) * SIDE + 1;
                    to.levels[start..start + size].copy_from_slice(&area[from..from + size]);
                }
            }
            (Blend::Cubic, [across, 0]) => {
                let (weights, shift) = cubic(across);
                let half = (1 << (shift - 1)) - round;
                to.fill(place, size, |x, y| (weigh(weights, |step| cell(x + step - 1, y)) + half) >> shift);
            }
            (Blend::Cubic, [0, down]) => {
                let (weights, shift) = cubic(down);
                let half = (1 << (shift - 1)) - 1 + round;
                to.fill(place, size, |x, y| (weigh(weights, |step| cell(x, y + step - 1)) + half) >> shift);
            }
            (Blend::Cubic, [across, down]) => {
                let (row_weights, row_shift) = cubic(across);
                let (weights, shift) = cubic(down);
                // What both would take off, less the 7 bits of the end.
                let first_shift = row_shift + shift - 7;
                let half = (1 << (first_shift - 1)) + round - 1;
                let mut between = [0; SIDE * SIDE];
                for y in 1..=size {
                    for x in 0..size + 3 {
                        let sum = weigh(weights, |step| cell(x, y + step - 1));
                        between[y * SIDE + x] = (sum + half) >> first_shift;
                    }
                }
                let between = &between;
                to.fill(place, size, |x, y| {
                    (weigh(row_weights, |step| between[y * SIDE + x + step - 1]) + 64 - round) >> 7
                });
            }
            (Blend::Half, [across, down]) => {
                let (right, below) = (usize::from(across >= 2), usize::from(down >= 2));
                if right + below == 2 {
                    to.fill(place, size, |x, y| {
                        (cell(x, y) + cell(x + 1, y) + cell(x, y + 1) + cell(x + 1, y + 1) + 2 - round) >> 2
                    });
                } else {
                    to.fill(place, size, |x, y| (cell(x, y) + cell(x + right, y + below) + 1 - round) >> 1);
                }
            }
            (Blend::Quarter, [across, down]) => to.fill(place, size, |x, y| {
                let row = |y| (4 - across) * cell(x, y) + across * cell(x + 1, y);
                ((4 - down) * row(y) + down * row(y + 1) + 8 - round) >> 4
            }),
        }
    }

    /// The points around the ones to copy, from the one before the first, in each direction.
    fn find(&self, place: (usize, usize), size: usize, motion: [i32; 2]) -> [u8; SIDE * SIDE] {
        let mut area = [0; SIDE * SIDE];
        let count = size + 3;
        // Not farther than one macroblock out of the frame.
        let limit = |place: usize, motion: i32, full: usize| {
            (place as i32 + (motion >> 2)).clamp(-(self.macroblock as i32), full as i32) - 1
        };
        let (width, height) = (self.points.width, self.points.levels.len() / self.points.width);
        let (left, top) = (limit(place.0, motion[0], width), limit(place.1, motion[1], height));
        // Out of the frame, its last points are repeated.
        let inside = |place: i32, full: usize| place.clamp(0, full as i32 - 1) as usize;
        for y in 0..count {
            let row = inside(top + y as i32, height) * width;
            let to = &mut area[y * SIDE..y * SIDE + count];
            if left >= 0 && left as usize + count <= width {
                let from = row + left as usize;
                to.copy_from_slice(&self.points.levels[from..from + count]);
            } else {
                for (x, level) in to.iter_mut().enumerate() {
                    *level = self.points.levels[row + inside(left + x as i32, width)];
                }
            }
        }
        if let Some(levels) = self.levels {
            area.iter_mut().for_each(|level| *level = levels[usize::from(*level)]);
        }
        area
    }
}

/// The weights of the four points around a place, in quarters, and the bits that they add.
fn cubic(part: i32) -> ([i32; 4], u32) {
    match part {
        1 => ([-4, 53, 18, -3], 6),
        2 => ([-1, 9, 9, -1], 4),
        _ => ([-3, 18, 53, -4], 6),
    }
}

fn weigh(weights: [i32; 4], cell: impl Fn(usize) -> i32) -> i32 {
    weights[0] * cell(0) + weights[1] * cell(1) + weights[2] * cell(2) + weights[3] * cell(3)
}

/// The colors of these rows of a frame, from its light and its two colors, which have half the points in each direction.
pub fn colors(planes: &[Points; 3], width: usize, rows: impl ExactSizeIterator<Item = usize>) -> Vec<[u8; 3]> {
    let [light, blue, red] = planes;
    let mut points = Vec::with_capacity(width * rows.len());
    for y in rows {
        let lights = &light.levels[y * light.width..][..width];
        let place = y / 2 * blue.width;
        let (blues, reds) = (&blue.levels[place..], &red.levels[place..]);
        points.extend(lights.iter().enumerate().map(|(x, &level)| color([level, blues[x / 2], reds[x / 2]])));
    }
    points
}

/// A color, from its light and how much blue and red it has.
pub fn color([light, blue, red]: [u8; 3]) -> [u8; 3] {
    // From the levels of television, 16 to 235, in parts of 65536.
    let light = (i32::from(light) - 16) * 76309 + 32768;
    let (blue, red) = (i32::from(blue) - 128, i32::from(red) - 128);
    [light + 104597 * red, light - 25675 * blue - 53279 * red, light + 132201 * blue].map(|color| to_level(color >> 16))
}

pub fn to_level(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}
