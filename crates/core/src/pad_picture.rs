//! The picture of a controller, where its buttons are chosen. The controls have the numbers of `pad::Keys`: the buttons,
//! then the ways of the cross and then the ones of each stick.

use crate::menu::{BACKGROUND, CHOSEN, FAINT};
use crate::pixels::Picture;

pub(crate) const WIDTH: u32 = 228;
pub(crate) const HEIGHT: u32 = 170;

/// Places are of the middle of what they tell.
#[derive(Clone, Copy)]
enum Area {
    /// All that is near a line from a point to another: a circle, when they are the same.
    Round {
        from: (f32, f32),
        to: (f32, f32),
        radius: f32,
    },
    Box {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
}

impl Area {
    /// How far a point is from its edge. Inside it is negative.
    #[expect(clippy::suboptimal_flops, reason = "there is no such instruction in the processors of the program")]
    fn distance(self, x: f32, y: f32) -> f32 {
        match self {
            Self::Round { from, to, radius } => {
                let (across, down) = (to.0 - from.0, to.1 - from.1);
                let long = across * across + down * down;
                let along = ((x - from.0) * across + (y - from.1) * down) / long.max(1.0);
                let along = along.clamp(0.0, 1.0);
                let (x, y) = (x - from.0 - across * along, y - from.1 - down * along);
                (x * x + y * y).sqrt() - radius
            }
            Self::Box { x: middle, y: center, width, height } => {
                ((x - middle).abs() - width / 2.0).max((y - center).abs() - height / 2.0)
            }
        }
    }
}

struct Piece {
    area: Area,
    control: Option<usize>,
    color: u32,
}

const BODY: u32 = 0x3A_3A3A;
const DARK: u32 = 0x24_2424;
const BUTTON: u32 = 0x5C_5C5C;

fn circle(x: f32, y: f32, radius: f32) -> Area {
    Area::Round { from: (x, y), to: (x, y), radius }
}

/// The letters of the four buttons, by their number, with where their middle is and their colors.
pub(crate) const LETTERS: [(&str, u32, u32, u32); 4] =
    [("A", 168, 75, 0x9D_BF5A), ("B", 185, 58, 0xD0_6A7E), ("X", 151, 58, 0x6F_B3CC), ("Y", 168, 41, 0xD6_C36A)];

/// Everything, from the back to the front.
fn pieces() -> Vec<Piece> {
    let body = [
        Area::Round { from: (60.0, 58.0), to: (168.0, 58.0), radius: 34.0 },
        Area::Round { from: (60.0, 78.0), to: (168.0, 78.0), radius: 34.0 },
        Area::Round { from: (48.0, 70.0), to: (30.0, 138.0), radius: 25.0 },
        Area::Round { from: (180.0, 70.0), to: (198.0, 138.0), radius: 25.0 },
    ];
    let wider = |area| match area {
        Area::Round { from, to, radius } => Area::Round { from, to, radius: radius + 1.5 },
        other @ Area::Box { .. } => other,
    };
    let plain = |area, color| Piece { area, control: None, color };
    let button = |control, area| Piece { area, control: Some(control), color: BUTTON };
    let mut pieces = vec![
        button(10, Area::Round { from: (54.0, 9.0), to: (72.0, 7.0), radius: 5.5 }),
        button(11, Area::Round { from: (174.0, 9.0), to: (156.0, 7.0), radius: 5.5 }),
        button(4, Area::Round { from: (44.0, 25.0), to: (84.0, 20.0), radius: 5.5 }),
        button(5, Area::Round { from: (184.0, 25.0), to: (144.0, 20.0), radius: 5.5 }),
    ];
    pieces.extend(body.map(|area| plain(wider(area), FAINT)));
    pieces.extend(body.map(|area| plain(area, BODY)));
    pieces.extend([
        plain(circle(60.0, 58.0, 20.0), DARK),
        button(16, circle(60.0, 43.0, 3.5)),
        button(17, circle(60.0, 73.0, 3.5)),
        button(18, circle(45.0, 58.0, 3.5)),
        button(19, circle(75.0, 58.0, 3.5)),
        button(8, circle(60.0, 58.0, 9.5)),
        plain(circle(138.0, 94.0, 17.0), DARK),
        button(20, circle(138.0, 81.0, 3.2)),
        button(21, circle(138.0, 107.0, 3.2)),
        button(22, circle(125.0, 94.0, 3.2)),
        button(23, circle(151.0, 94.0, 3.2)),
        button(9, circle(138.0, 94.0, 8.5)),
        plain(Area::Box { x: 90.0, y: 94.0, width: 42.0, height: 16.0 }, DARK),
        plain(Area::Box { x: 90.0, y: 94.0, width: 16.0, height: 42.0 }, DARK),
        plain(Area::Box { x: 90.0, y: 94.0, width: 12.0, height: 12.0 }, BUTTON),
        button(12, Area::Box { x: 90.0, y: 81.0, width: 12.0, height: 12.0 }),
        button(13, Area::Box { x: 90.0, y: 107.0, width: 12.0, height: 12.0 }),
        button(14, Area::Box { x: 77.0, y: 94.0, width: 12.0, height: 12.0 }),
        button(15, Area::Box { x: 103.0, y: 94.0, width: 12.0, height: 12.0 }),
        plain(circle(114.0, 40.0, 8.0), CHOSEN),
        button(6, Area::Round { from: (99.0, 62.0), to: (103.0, 62.0), radius: 4.0 }),
        button(7, Area::Round { from: (125.0, 62.0), to: (129.0, 62.0), radius: 4.0 }),
    ]);
    #[expect(clippy::cast_precision_loss, reason = "they are places of a small picture")]
    pieces.extend((0..).zip(LETTERS).map(|(control, (_, x, y, _))| Piece {
        area: circle(x as f32, y as f32, 9.5),
        control: Some(control),
        color: DARK,
    }));
    pieces
}

/// The middle of a dot.
#[expect(clippy::cast_precision_loss, reason = "it is a place of a small picture")]
fn middle(at: u32) -> f32 {
    at as f32 + 0.5
}

/// The control at a position of the picture.
pub(crate) fn control_at(x: u32, y: u32) -> Option<usize> {
    /// The smallest ones are easier to press than to see.
    const NEAR: f32 = 1.5;
    let distances =
        pieces().into_iter().filter_map(|piece| Some((piece.control?, piece.area.distance(middle(x), middle(y)))));
    let nearest = distances.min_by(|one, other| one.1.total_cmp(&other.1))?;
    (nearest.1 <= NEAR).then_some(nearest.0)
}

fn mix(under: u32, over: u32, part: f32) -> u32 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "between the two parts of the colors, which have 8 bits"
    )]
    let mixed = |shift: u32| {
        let [under, over] = [under, over].map(|color| (color >> shift & 0xFF) as f32);
        ((under + (over - under) * part) as u32) << shift
    };
    mixed(16) | mixed(8) | mixed(0)
}

/// The controller, with one of its controls in another color.
pub(crate) fn draw(lit: Option<(usize, u32)>) -> Picture {
    let mut colors = vec![BACKGROUND; (WIDTH * HEIGHT) as usize];
    for piece in pieces() {
        let color = lit.filter(|lit| piece.control == Some(lit.0)).map_or(piece.color, |lit| lit.1);
        for (y, row) in (0..).zip(colors.as_chunks_mut::<{ WIDTH as usize }>().0) {
            for (x, dot) in (0..).zip(row) {
                // A dot at the edge is part of what is there, or the edges would be stairs.
                let part = (0.5 - piece.area.distance(middle(x), middle(y))).clamp(0.0, 1.0);
                if part > 0.0 {
                    *dot = mix(*dot, color, part);
                }
            }
        }
    }
    Picture { width: WIDTH, height: HEIGHT, colors }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pad::KEY_COUNT;

    #[test]
    fn each_control_is_there_once_and_is_lit_alone() {
        let plain = draw(None);
        for control in 0..KEY_COUNT {
            let lit = draw(Some((control, 0xFF_FFFF)));
            let changed = (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y)));
            let changed: Vec<(u32, u32)> = changed
                .filter(|(x, y)| lit.colors[(y * WIDTH + x) as usize] != plain.colors[(y * WIDTH + x) as usize])
                .collect();
            assert!(changed.len() > 20, "{control}: {}", changed.len());
            let white = changed.iter().filter(|(x, y)| lit.colors[(y * WIDTH + x) as usize] == 0xFF_FFFF);
            assert!(white.clone().all(|&(x, y)| control_at(x, y) == Some(control)), "{control}");
            assert!(white.count() > 15, "{control}");
        }
        assert_eq!((control_at(0, 0), control_at(114, 40)), (None, None));
    }

    #[test]
    fn nothing_is_cut_at_the_edges() {
        let picture = draw(None);
        let is_empty = |x: u32, y: u32| picture.colors[(y * WIDTH + x) as usize] == BACKGROUND;
        assert!((0..WIDTH).all(|x| is_empty(x, 0) && is_empty(x, HEIGHT - 1)));
        assert!((0..HEIGHT).all(|y| is_empty(0, y) && is_empty(WIDTH - 1, y)));
    }

    #[test]
    fn colors_are_mixed() {
        assert_eq!([0.0, 0.5, 1.0].map(|part| mix(0x00_2040, 0xFF_4000, part)), [0x00_2040, 0x7F_3020, 0xFF_4000]);
    }
}
