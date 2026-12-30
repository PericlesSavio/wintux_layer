//! What the windows of X11 and of Wayland have in common: the scale, and the rows that must be sent again.

use std::time::Duration;

/// How long a new window waits before it is shown, so that it appears already painted.
pub const MAP_DELAY: Duration = Duration::from_millis(40);
/// The window manager's own idea of a position only counts when ours has been still for this long.
pub const SETTLE: Duration = Duration::from_millis(250);

/// First and last+1 rows that differ between two images of the same size.
pub fn changed_rows(old: &[u32], new: &[u32], w: usize) -> Option<std::ops::Range<usize>> {
    let differs = |y: &usize| old[y * w..(y + 1) * w] != new[y * w..(y + 1) * w];
    let h = new.len() / w;
    let first = (0..h).find(differs)?;
    let last = (first..h).rev().find(differs)?;
    Some(first..last + 1)
}

/// How many times larger everything is shown, in halves: 3 is one and a half.
#[derive(Clone, Copy)]
pub struct Scale(i32);

impl Scale {
    pub fn new(times: f32) -> Scale {
        Scale(((times * 2.0).round() as i32).clamp(2, 8))
    }

    /// From pixels of the program to real ones. Rounded up, so that `down` gives the same number back.
    pub fn up(self, v: i32) -> i32 {
        (v * self.0 + 1).div_euclid(2)
    }

    pub fn down(self, v: i32) -> i32 {
        (v * 2).div_euclid(self.0)
    }

    /// The next whole number, for pictures of two colors.
    pub fn whole(self) -> usize {
        (self.0 as usize).div_ceil(2)
    }

    /// The two pixels of the program that make the real pixel `at` of a line with `len`. They are only different where
    /// one ends in the middle: mixing them keeps all the strokes of the letters with the same weight.
    fn sources(self, at: usize, len: usize) -> (usize, usize) {
        let s = self.0 as usize;
        let (pair, part) = (at / s * 2, at % s);
        let (a, b) = match (part * 2 + 1).cmp(&s) {
            std::cmp::Ordering::Less => (pair, pair),
            std::cmp::Ordering::Equal => (pair, pair + 1),
            std::cmp::Ordering::Greater => (pair + 1, pair + 1),
        };
        (a.min(len - 1), b.min(len - 1))
    }

    /// The lines `rows` of a picture `w` pixels wide, enlarged, and the first real line that they change.
    pub fn rows(self, px: &[u32], w: usize, rows: std::ops::Range<usize>) -> (usize, Vec<u32>) {
        let h = px.len() / w;
        // pairs of lines share a real one
        let (start, end) = (rows.start / 2 * 2, rows.end.next_multiple_of(2).min(h));
        let (first, last) = (self.up(start as i32) as usize, self.up(end as i32) as usize);
        let columns: Vec<_> = (0..self.up(w as i32) as usize).map(|x| self.sources(x, w)).collect();
        let mut out: Vec<u32> = Vec::with_capacity((last - first) * columns.len());
        let mut before = None;
        for y in first..last {
            let (a, b) = self.sources(y, h);
            if before == Some((a, b)) {
                out.extend_from_within(out.len() - columns.len()..);
                continue;
            }
            before = Some((a, b));
            let (up, low) = (&px[a * w..(a + 1) * w], &px[b * w..(b + 1) * w]);
            out.extend(columns.iter().map(|&(l, r)| mix(mix(up[l], up[r]), mix(low[l], low[r]))));
        }
        (first, out)
    }
}

/// Color halfway between two.
fn mix(a: u32, b: u32) -> u32 {
    (a & b) + ((a ^ b) >> 1 & 0x7F7F_7F7F)
}

/// Each point of a picture `w` points wide as a square of `scale`.
pub fn enlarge(points: &[bool], w: usize, scale: usize) -> Vec<bool> {
    let rows = points.chunks_exact(w).flat_map(|row| std::iter::repeat_n(row, scale));
    rows.flat_map(|row| row.iter().flat_map(|p| std::iter::repeat_n(*p, scale))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changed_rows_are_sent() {
        let old = [0u32; 12];
        let mut new = old;
        assert_eq!(changed_rows(&old, &new, 3), None);
        (new[4], new[8]) = (1, 1);
        assert_eq!(changed_rows(&old, &new, 3), Some(1..3));
    }

    #[test]
    fn positions_survive_every_scale() {
        for scale in [1.0, 1.5, 2.0, 2.5, 3.0, 4.0].map(Scale::new) {
            assert!((-50..50).all(|v| scale.down(scale.up(v)) == v));
        }
    }

    #[test]
    fn half_scales_mix_the_pixel_in_the_middle() {
        let scale = Scale::new(1.5);
        assert_eq!(scale.rows(&[0, 0xFE, 4], 3, 0..1), (0, [0, 0x7F, 0xFE, 4, 4].repeat(2)));
        // only the pair of the line that changed
        assert_eq!(scale.rows(&[1, 1, 0, 8, 1], 1, 3..4), (3, vec![0, 0, 4, 4, 8, 8]));
        assert_eq!(Scale::new(2.0).rows(&[1, 2], 2, 0..1), (0, [1, 1, 2, 2].repeat(2)));
    }

    #[test]
    fn cursors_grow_with_the_scale() {
        assert_eq!(enlarge(&[true, false], 2, 2), [true, true, false, false, true, true, false, false]);
    }
}
