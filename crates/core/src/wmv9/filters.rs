//! What hides the edges of the blocks: between the ones that are whole, before they are drawn, and in all the frame.

use super::Grid;
use super::blocks::Split;
use super::motion::Points;

/// Blends the edges between whole blocks that are together: first the ones side by side, then one over the other.
pub fn blend(grid: &Grid, blocks: &mut [[i16; 64]]) {
    // Between two points in each block, and from one row or column to the next one.
    for (is_across, step, along) in [(true, 1, 8), (false, 8, 1)] {
        let before = if is_across { 1 } else { grid.width };
        for y in usize::from(!is_across)..grid.height {
            for x in usize::from(is_across)..grid.width {
                let index = y * grid.width + x;
                let is_other_whole = if is_across { grid.at(x - 1, y).is_whole } else { grid.at(x, y - 1).is_whole };
                if !(grid.at(x, y).is_whole && is_other_whole) {
                    continue;
                }
                let (first, second) = blocks.split_at_mut(index);
                let (first, second) = (&mut first[index - before], &mut second[0]);
                for line in 0..8 {
                    let start = line * along;
                    let places = [start + 6 * step, start + 7 * step];
                    let values = [first[places[0]], first[places[1]], second[start], second[start + step]];
                    let [a, b, c, d] = values.map(i32::from);
                    let (outer, inner) = (a - d, a - d + b - c);
                    let (more, less) = if line % 2 == 0 { (4, 3) } else { (3, 4) };
                    first[places[0]] = ((a * 8 - outer + more) >> 3) as i16;
                    first[places[1]] = ((b * 8 - inner + less) >> 3) as i16;
                    second[start] = ((c * 8 + inner + more) >> 3) as i16;
                    second[start + step] = ((d * 8 + outer + less) >> 3) as i16;
                }
            }
        }
    }
}

/// Smooths the edges in the frame that the levels, or different motions, made: the lying ones first.
pub fn smooth(grid: &Grid, points: &mut Points, quantizer: i32) {
    let width = points.width;
    // The bits of the quarters of a block, from the last one: below on the right, below on the left, above on the
    // right and above on the left.
    for is_lying in [true, false] {
        let (step, across, move_back) = if is_lying { (1, width, 2) } else { (width, 1, 1) };
        // The half of an edge that is farther from the start of the block, and the nearer one.
        let halves = if is_lying { [(1, 4), (2, 0)] } else { [(1, 4), (4, 0)] };
        for y in 0..grid.height {
            for x in 0..grid.width {
                let is_inside = if is_lying { y + 1 < grid.height } else { x + 1 < grid.width };
                if !is_inside {
                    continue;
                }
                let block = grid.at(x, y);
                let next = if is_lying { grid.at(x, y + 1) } else { grid.at(x + 1, y) };
                let start = y * 8 * width + x * 8 + 8 * across;
                let is_whole = block.is_whole || next.is_whole || block.motion != next.motion;
                let quarters = block.quarters | next.quarters >> move_back;
                for (quarter, along) in halves {
                    if is_whole || quarters & quarter != 0 {
                        smooth_edge(&mut points.levels, start + along * step, step, across, quantizer);
                    }
                }
            }
        }
        for y in 0..grid.height {
            for x in 0..grid.width {
                let block = grid.at(x, y);
                let is_cut = match block.split {
                    Split::Quarters => true,
                    Split::Rows => is_lying,
                    Split::Columns => !is_lying,
                    _ => false,
                };
                if !is_cut {
                    continue;
                }
                let start = y * 8 * width + x * 8 + 4 * across;
                for (quarter, along) in halves {
                    // Any of the two quarters that the edge divides.
                    if block.quarters & (quarter | quarter << move_back) != 0 {
                        smooth_edge(&mut points.levels, start + along * step, step, across, quantizer);
                    }
                }
            }
        }
    }
}

/// Four points along an edge. The third one tells whether to go on with the others.
fn smooth_edge(levels: &mut [u8], start: usize, step: usize, across: usize, quantizer: i32) {
    if smooth_point(levels, start + 2 * step, across, quantizer) {
        for place in [0, 1, 3] {
            smooth_point(levels, start + place * step, across, quantizer);
        }
    }
}

fn smooth_point(levels: &mut [u8], place: usize, across: usize, quantizer: i32) -> bool {
    let line: [i32; 8] = std::array::from_fn(|index| i32::from(levels[place + index * across - 4 * across]));
    // How much the points from one bend, as if there was an edge in the middle of the four.
    let bend = |at: usize| (2 * (line[at] - line[at + 3]) - 5 * (line[at + 1] - line[at + 2]) + 4) >> 3;
    let middle = bend(2);
    if middle.abs() >= quantizer {
        return false;
    }
    let around = bend(0).abs().min(bend(4).abs());
    let most = (line[3] - line[4]).abs() / 2;
    if around >= middle.abs() || most == 0 {
        return false;
    }
    // The change goes against the bend, and only when it brings the two points together.
    let change = (5 * (middle.abs() - around)) >> 3;
    let change = change.min(most) * -middle.signum();
    if change.signum() == (line[3] - line[4]).signum() {
        levels[place - across] = super::motion::to_level(line[3] - change);
        levels[place] = super::motion::to_level(line[4] + change);
    }
    true
}
