//! Puts on the screen the corners that a game gives in its world, and cuts what is behind the eye or too far.

use crate::matrix::Matrix;
use crate::raster::Corner;

/// A corner in the world, with its colors ready.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
    pub position: [f32; 3],
    pub color: u32,
    pub shine: u32,
    pub u: f32,
    pub v: f32,
}

/// From the world to the screen.
pub struct View {
    /// The world, the eye, and what it sees, one after the other.
    pub matrix: Matrix,
    /// What the viewport grows and moves after that: across, down and in depth.
    pub scale: [f32; 3],
    pub offset: [f32; 3],
    /// The corner of the viewport and its size.
    pub area: [f32; 4],
}

/// A corner before the division by how far it is, which is its last number.
#[derive(Clone, Copy)]
struct Seen {
    at: [f32; 4],
    color: u32,
    shine: u32,
    u: f32,
    v: f32,
}

fn parts(color: u32) -> [f32; 4] {
    color.to_le_bytes().map(f32::from)
}

#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "`as` keeps it in range")]
fn whole(parts: [f32; 4]) -> u32 {
    u32::from_le_bytes(parts.map(|part| (part + 0.5) as u8))
}

impl Seen {
    /// The corner at this share of the way to another one.
    fn toward(&self, other: &Self, share: f32) -> Self {
        let between = |from: f32, to: f32| from + (to - from) * share;
        let each = |from: [f32; 4], to: [f32; 4]| std::array::from_fn(|at| between(from[at], to[at]));
        Self {
            at: each(self.at, other.at),
            color: whole(each(parts(self.color), parts(other.color))),
            shine: whole(each(parts(self.shine), parts(other.shine))),
            u: between(self.u, other.u),
            v: between(self.v, other.v),
        }
    }

    /// How far inside it is of what is in front of the eye, of what is not too far, and of what is not too far to each
    /// side, where the numbers of the painting would not fit.
    fn inside(&self) -> [f32; 6] {
        const SIDES: f32 = 4.0;
        let [x, y, z, far] = self.at;
        [z, far - z, SIDES * far - x, SIDES * far + x, SIDES * far - y, SIDES * far + y]
    }

    fn is_inside(&self) -> bool {
        self.at[3] > 0.0 && self.inside().iter().all(|&inside| inside >= 0.0)
    }
}

/// The part of a shape between the nearest and the farthest depth, and not too far to the sides.
fn cut(shape: Vec<Seen>) -> Vec<Seen> {
    (0..6).fold(shape, |shape, side| {
        let mut kept = Vec::with_capacity(shape.len() + 1);
        for (at, corner) in shape.iter().enumerate() {
            let next = &shape[(at + 1) % shape.len()];
            let (here, there) = (corner.inside()[side], next.inside()[side]);
            if here >= 0.0 {
                kept.push(*corner);
            }
            // Always from the inside, so that a side that two shapes share is cut at exactly the same place.
            match (here >= 0.0, there >= 0.0) {
                (true, false) => kept.push(corner.toward(next, here / (here - there))),
                (false, true) => kept.push(next.toward(corner, there / (there - here))),
                _ => {}
            }
        }
        kept
    })
}

impl View {
    fn seen(&self, spot: &Spot) -> Seen {
        let [x, y, z] = spot.position;
        let moved = |column: usize| {
            let matrix = |row: usize| self.matrix[row * 4 + column];
            x * matrix(0) + y * matrix(1) + z * matrix(2) + matrix(3)
        };
        let far = moved(3);
        let [across, down, deep] = std::array::from_fn(|at| moved(at) * self.scale[at] + far * self.offset[at]);
        Seen { at: [across, down, deep, far], color: spot.color, shine: spot.shine, u: spot.u, v: spot.v }
    }

    fn on_screen(&self, seen: &Seen) -> Corner {
        let [x, y, z, far] = seen.at;
        let [left, top, width, height] = self.area;
        let near = 1.0 / far;
        Corner {
            x: left + (x * near + 1.0) * width / 2.0,
            y: top + (1.0 - y * near) * height / 2.0,
            z: z * near,
            near,
            color: seen.color,
            shine: seen.shine,
            u: seen.u,
            v: seen.v,
        }
    }

    /// The corners of a shape, `D3DPRIMITIVETYPE`, on the screen: as points, lines or triangles one after the other,
    /// with the kind that they have then. Lines and points that are not all in front of the eye are left out.
    #[must_use]
    pub fn place(&self, kind: u32, spots: &[Spot]) -> (u32, Vec<Corner>) {
        const LINES: u32 = 2;
        const LINE_STRIP: u32 = 3;
        const TRIANGLES: u32 = 4;
        const TRIANGLE_STRIP: u32 = 5;
        const TRIANGLE_FAN: u32 = 6;
        // Most shapes share corners, and most corners are inside.
        let all: Vec<(Seen, Option<Corner>)> = spots
            .iter()
            .map(|spot| {
                let seen = self.seen(spot);
                (seen, seen.is_inside().then(|| self.on_screen(&seen)))
            })
            .collect();
        let mut corners = Vec::with_capacity(all.len() * 3);
        let line = |corners: &mut Vec<Corner>, from: usize, to: usize| {
            corners.extend(all[from].1.zip(all[to].1).into_iter().flat_map(<[Corner; 2]>::from));
        };
        let triangle = |corners: &mut Vec<Corner>, shape: [usize; 3]| {
            if let [Some(first), Some(second), Some(third)] = shape.map(|at| all[at].1) {
                return corners.extend([first, second, third]);
            }
            let rest = cut(shape.map(|at| all[at].0).to_vec());
            let mut rest = rest.iter().map(|seen| self.on_screen(seen));
            if let Some((center, mut last)) = rest.next().zip(rest.next()) {
                for next in rest {
                    corners.extend([center, last, next]);
                    last = next;
                }
            }
        };
        let count = all.len();
        match kind {
            LINES => (1..count).step_by(2).for_each(|at| line(&mut corners, at - 1, at)),
            LINE_STRIP => (1..count).for_each(|at| line(&mut corners, at - 1, at)),
            TRIANGLES => (2..count).step_by(3).for_each(|at| triangle(&mut corners, [at - 2, at - 1, at])),
            // Every other one turns the other way.
            TRIANGLE_STRIP => (2..count).for_each(|at| {
                let turned = if at % 2 == 1 { [at - 2, at, at - 1] } else { [at - 2, at - 1, at] };
                triangle(&mut corners, turned);
            }),
            TRIANGLE_FAN => (2..count).for_each(|at| triangle(&mut corners, [0, at - 1, at])),
            _ => corners.extend(all.iter().filter_map(|(_, corner)| *corner)),
        }
        let new_kind = match kind {
            LINES | LINE_STRIP => LINES,
            TRIANGLES..=TRIANGLE_FAN => TRIANGLES,
            kind => kind,
        };
        (new_kind, corners)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matrix;

    /// Sees forward, from the depth 1, where depth is zero, up to 3, where it is one.
    fn view() -> View {
        let mut matrix = matrix::IDENTITY;
        (matrix[10], matrix[11], matrix[14], matrix[15]) = (1.5, 1.0, -1.5, 0.0);
        View { matrix, scale: [1.0; 3], offset: [0.0; 3], area: [100.0, 0.0, 200.0, 100.0] }
    }

    fn spot(x: f32, y: f32, z: f32) -> Spot {
        Spot { position: [x, y, z], color: 0xFF00_00FF, shine: 0xFF00_0000, u: z, v: 0.0 }
    }

    #[test]
    fn a_corner_farther_from_the_eye_is_nearer_to_the_middle() {
        let (kind, corners) = view().place(1, &[spot(1.0, 1.0, 1.0), spot(1.0, 1.0, 2.0), spot(0.0, 0.0, 3.0)]);
        let places: Vec<_> = corners.iter().map(|corner| (corner.x, corner.y, corner.z, corner.near)).collect();
        assert_eq!(kind, 1);
        assert_eq!(places[..2], [(300.0, 0.0, 0.0, 1.0), (250.0, 25.0, 0.75, 0.5)]);
        assert_eq!((places[2].0, places[2].1), (200.0, 50.0));
    }

    #[test]
    fn a_triangle_that_goes_behind_the_eye_is_cut_in_front_of_it() {
        let (_, corners) = view().place(4, &[spot(0.0, 0.0, 2.0), spot(1.0, 0.0, 2.0), spot(0.0, 0.0, -2.0)]);
        // Two triangles, with nothing nearer than the nearest depth, where the texture is a quarter of the way on.
        assert_eq!(corners.len(), 6);
        assert!(corners.iter().all(|corner| corner.z >= 0.0 && corner.near > 0.0 && corner.near <= 1.0));
        assert!(corners.iter().any(|corner| corner.u == 1.0));
        assert!(corners.iter().all(|corner| corner.color == 0xFF00_00FF));
    }

    #[test]
    fn a_side_that_two_triangles_share_is_cut_at_the_same_places() {
        let [a, b, c, d] = [(-90.0, -71.0), (93.0, -70.0), (95.0, 77.0), (-91.0, 73.0)].map(|(x, y)| spot(x, y, 2.3));
        let places = |shape: &[Spot]| -> Vec<_> {
            view().place(4, shape).1.iter().map(|corner| (corner.x.to_bits(), corner.y.to_bits())).collect()
        };
        let (first, second) = (places(&[a, b, c]), places(&[a, c, d]));
        // The two ends of the side in the middle, and nothing else.
        let mut both: Vec<_> = first.iter().filter(|place| second.contains(place)).collect();
        both.sort_unstable();
        both.dedup();
        assert_eq!(both.len(), 2);
    }

    #[test]
    fn what_is_all_behind_the_eye_or_too_far_is_not_drawn() {
        for z in [-1.0, 0.5, 9.0] {
            for kind in 1..=6 {
                assert!(view().place(kind, &[spot(0.0, 0.0, z); 6]).1.is_empty(), "{kind} at {z}");
            }
        }
    }

    #[test]
    fn strips_and_fans_become_triangles_that_turn_the_same_way() {
        let spots = [spot(0.0, 0.0, 2.0), spot(0.0, 1.0, 2.0), spot(1.0, 0.0, 2.0), spot(1.0, 1.0, 2.0)];
        let turn = |corners: &[Corner]| {
            let [a, b, c] = [corners[0], corners[1], corners[2]];
            (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y) > 0.0
        };
        let (kind, corners) = view().place(5, &spots);
        assert_eq!((kind, corners.len()), (4, 6));
        assert_eq!(turn(&corners[..3]), turn(&corners[3..]));
        assert_eq!(view().place(6, &spots).1.len(), 6);
        assert_eq!(view().place(3, &spots).1.len(), 6);
        assert!(view().place(6, &[]).1.is_empty());
    }
}
