//! Regions that programs combine and paint, and the filling of closed areas.

use super::shapes::{Ink, ink, meet, without};
use super::*;

pub fn region_of(h: u32) -> Option<Region> {
    match lookup(&GDI.lock().unwrap(), h) {
        Some(Obj::Region(r)) => Some(r),
        _ => None,
    }
}

/// Changes a region; returns its kind (0: there is no such region).
pub fn set_region(h: u32, region: Region) -> u32 {
    match GDI.lock().unwrap().objs.get_mut(&h) {
        Some(Obj::Region(r)) => {
            *r = region;
            region_kind(r)
        }
        _ => 0,
    }
}

fn common(a: &Region, b: &Region) -> Region {
    a.iter().flat_map(|x| b.iter().filter_map(|y| meet(*x, *y))).collect()
}

fn difference(a: &Region, b: &Region) -> Region {
    b.iter().fold(a.clone(), |left, hole| without(&left, *hole))
}

/// CombineRgn: RGN_AND, RGN_OR, RGN_XOR, RGN_DIFF and RGN_COPY.
pub fn combine(a: &Region, b: &Region, mode: u32) -> Region {
    match mode {
        1 => common(a, b),
        2 => [a.clone(), difference(b, a)].concat(),
        3 => [difference(a, b), difference(b, a)].concat(),
        4 => difference(a, b),
        _ => a.clone(),
    }
}

pub fn shifted(region: &Region, dx: i32, dy: i32) -> Region {
    region.iter().map(|r| [r[0] + dx, r[1] + dy, r[2] + dx, r[3] + dy]).collect()
}

/// FrameRgn: the border of a region, `w` and `h` pixels thick.
pub fn border(region: &Region, w: i32, h: i32) -> Region {
    let inner = [(w, 0), (-w, 0), (0, h), (0, -h)]
        .iter()
        .fold(region.clone(), |left, (dx, dy)| common(&left, &shifted(region, *dx, *dy)));
    difference(region, &inner)
}

pub fn contains(region: &Region, x: i32, y: i32) -> bool {
    region.iter().any(|r| meet(*r, [x, y, x + 1, y + 1]).is_some())
}

/// The parts of line `y` inside a polygon (even-odd rule).
pub(super) fn polygon_line(pts: &[(i32, i32)], y: i32) -> Vec<(i32, i32)> {
    let mut xs: Vec<i32> = Vec::new();
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        if (a.1 <= y && b.1 > y) || (b.1 <= y && a.1 > y) {
            let along = (y - a.1) as i64 * (b.0 - a.0) as i64 / (b.1 - a.1) as i64;
            xs.push(a.0 + along as i32);
        }
    }
    xs.sort();
    xs.as_chunks().0.iter().map(|[from, to]| (*from, *to)).collect()
}

/// CreatePolygonRgn.
pub fn polygon_region(pts: &[(i32, i32)]) -> Region {
    let (Some(top), Some(bottom)) = (pts.iter().map(|p| p.1).min(), pts.iter().map(|p| p.1).max()) else {
        return Region::new();
    };
    let line = |y: i32| polygon_line(pts, y).into_iter().filter(|(a, b)| a < b).map(move |(a, b)| [a, y, b, y + 1]);
    (top..bottom).flat_map(line).collect()
}

/// What a brush, or the one selected when it is 0, paints on a DC.
fn ink_of(hdc: u32, brush: u32) -> Option<Ink> {
    let g = GDI.lock().unwrap();
    let dc = g.dcs.get(&hdc)?;
    match lookup(&g, if brush == 0 { dc.brush } else { brush }) {
        Some(Obj::Brush(p)) => ink(&p, dc),
        _ => None,
    }
}

/// PaintRgn and FillRgn.
pub fn fill_region(hdc: u32, region: &Region, brush: u32) -> u32 {
    let Some(ink) = ink_of(hdc, brush) else { return 0 };
    with_dc_target(hdc, |px, w, h| {
        let mut b = Buf { px, w, h };
        region.iter().for_each(|r| ink.fill(&mut b, *r));
    })
    .is_some() as u32
}

/// FloodFill: paints with the selected brush from a point until the border of a color (COLORREF).
pub fn flood_fill(hdc: u32, x: i32, y: i32, border: u32) -> u32 {
    flood(hdc, x, y, border, false)
}

/// Paints until a border of a color or, if `surface`, only over that color.
pub fn flood(hdc: u32, x: i32, y: i32, border: u32, surface: bool) -> u32 {
    let (Some(ink), border) = (ink_of(hdc, 0), colorref_to_px(border) & 0xFF_FFFF) else { return 0 };
    let region = clip_region(hdc);
    let done = with_dc_target(hdc, |px, w, h| {
        let open = |px: &[u32], x: i32, y: i32| (px[(y * w + x) as usize] & 0xFF_FFFF == border) == surface;
        if x < 0 || y < 0 || x >= w || y >= h || !open(px, x, y) || !contains(&region, x, y) {
            return false;
        }
        let mut seen = vec![false; px.len()];
        let mut left = vec![(x, y)];
        while let Some((x, y)) = left.pop() {
            if x < 0 || y < 0 || x >= w || y >= h || seen[(y * w + x) as usize] || !open(px, x, y) {
                continue;
            }
            seen[(y * w + x) as usize] = true;
            left.extend([(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)]);
        }
        for (i, p) in px.iter_mut().enumerate().filter(|(i, _)| seen[*i]) {
            let new = ink.at(i as i32 % w, i as i32 / w);
            if new != 0 {
                *p = new;
            }
        }
        true
    });
    done.unwrap_or(false) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(r: &Region) -> i32 {
        r.iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum()
    }

    #[test]
    fn regions_combine_without_overlap() {
        let (a, b) = (vec![[0, 0, 10, 10]], vec![[5, 5, 15, 15]]);
        let areas: Vec<i32> = (1..=5).map(|mode| area(&combine(&a, &b, mode))).collect();
        assert_eq!(areas, [25, 175, 150, 75, 100]);
        assert!(!contains(&combine(&a, &b, 3), 7, 7) && contains(&combine(&a, &b, 2), 14, 14));
    }

    #[test]
    fn borders_and_polygons() {
        assert_eq!(area(&border(&vec![[0, 0, 10, 8]], 2, 1)), 80 - 6 * 6);
        let triangle = polygon_region(&[(0, 0), (10, 10), (0, 10)]);
        assert!(contains(&triangle, 1, 8) && !contains(&triangle, 8, 1));
    }

    #[test]
    fn filling_stops_at_the_border() {
        let (hdc, bmp) = (CreateCompatibleDC(0), new_bitmap(9, 9));
        SelectObject(hdc, bmp);
        fill(hdc, [0, 0, 9, 9], 0xFF_FFFF);
        rectangle(hdc, [2, 2, 7, 7]); // black outline
        SelectObject(hdc, new_brush(Paint::Solid(0xFF)));
        assert_eq!(flood_fill(hdc, 4, 4, 0), 1);
        assert_eq!((GetPixel(hdc, 3, 3), GetPixel(hdc, 5, 5)), (0xFF, 0xFF));
        assert_eq!((GetPixel(hdc, 2, 2), GetPixel(hdc, 1, 1)), (0, 0xFF_FFFF));
        assert_eq!(flood_fill(hdc, 2, 2, 0), 0); // on the border itself
        DeleteDC(hdc);
    }
}
