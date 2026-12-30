//! Brushes, regions, raster modes, ellipses and icons.

use super::*;

/// Rectangles that do not overlap.
pub type Region = Vec<[i32; 4]>;

pub const R2_COPYPEN: u32 = 13;

// ---- brushes --------------------------------------------------------------------------------

/// A brush ready to paint on a DC: a picture that repeats, where 0 is a pixel it leaves as it was.
pub struct Ink {
    w: i32,
    h: i32,
    px: Vec<u32>,
    org: (i32, i32),
}

impl Ink {
    pub fn solid(px: u32) -> Ink {
        Ink { w: 1, h: 1, px: vec![px], org: (0, 0) }
    }

    pub fn at(&self, x: i32, y: i32) -> u32 {
        if self.px.len() == 1 {
            return self.px[0];
        }
        let (x, y) = ((x - self.org.0).rem_euclid(self.w), (y - self.org.1).rem_euclid(self.h));
        self.px[(y * self.w + x) as usize]
    }

    pub fn fill(&self, buf: &mut Buf, [l, t, r, b]: [i32; 4]) {
        for y in t.max(0)..b.min(buf.h) {
            for x in l.max(0)..r.min(buf.w) {
                let p = self.at(x, y);
                if p != 0 {
                    buf.px[(y * buf.w + x) as usize] = p;
                }
            }
        }
    }
}

/// Whether a hatched brush draws a line at a point of its 8x8 cell.
fn hatched(style: u32, x: i32, y: i32) -> bool {
    match style {
        0 => y == 4,               // HS_HORIZONTAL
        1 => x == 4,               // HS_VERTICAL
        2 => x == y,               // HS_FDIAGONAL
        3 => x == 7 - y,           // HS_BDIAGONAL
        4 => x == 4 || y == 4,     // HS_CROSS
        _ => x == y || x == 7 - y, // HS_DIAGCROSS
    }
}

/// What a brush paints on a DC, whose colors it may take; `None` for the null brush.
pub(super) fn ink(paint: &Paint, dc: &Dc) -> Option<Ink> {
    let org = dc.brush_org;
    match paint {
        Paint::Nothing => None,
        Paint::Solid(c) => Some(Ink::solid(colorref_to_px(*c))),
        Paint::Hatch(style, c) => {
            let gap = if dc.transparent { 0 } else { colorref_to_px(dc.bk_color) };
            let line = colorref_to_px(*c);
            let px = (0..64).map(|i| if hatched(*style, i % 8, i / 8) { line } else { gap }).collect();
            Some(Ink { w: 8, h: 8, px, org })
        }
        Paint::Tile { w, h, px, mono } => {
            let (ink, back) = (colorref_to_px(dc.text_color), colorref_to_px(dc.bk_color));
            let color = |p: &u32| match (mono, p & 0xFF_FFFF) {
                (false, _) => *p,
                (true, 0) => ink,
                _ => back,
            };
            Some(Ink { w: *w, h: *h, px: px.iter().map(color).collect(), org })
        }
    }
}

/// FillRect: a rectangle, in pixels, painted with any brush.
pub fn fill_with_brush(hdc: u32, rect: [i32; 4], brush: u32) {
    let ink = {
        let g = GDI.lock().unwrap();
        match (lookup(&g, brush), g.dcs.get(&hdc)) {
            (Some(Obj::Brush(p)), Some(dc)) => ink(&p, dc),
            _ => None,
        }
    };
    if let Some(ink) = ink {
        with_dc_target(hdc, |px, w, h| ink.fill(&mut Buf { px, w, h }, rect));
    }
}

pub fn brush_org(hdc: u32) -> (i32, i32) {
    GDI.lock().unwrap().dcs.get(&hdc).map_or((0, 0), |d| d.brush_org)
}

/// SetBrushOrg: returns the previous origin.
pub fn set_brush_org(hdc: u32, x: i32, y: i32) -> (i32, i32) {
    let mut g = GDI.lock().unwrap();
    g.dcs.get_mut(&hdc).map_or((0, 0), |d| std::mem::replace(&mut d.brush_org, (x, y)))
}

// ---- raster modes ---------------------------------------------------------------------------

pub fn rop2_of(hdc: u32) -> u32 {
    GDI.lock().unwrap().dcs.get(&hdc).map_or(0, |d| d.rop2)
}

pub fn set_rop2(hdc: u32, mode: u32) -> u32 {
    let mut g = GDI.lock().unwrap();
    let Some(d) = g.dcs.get_mut(&hdc) else { return 0 };
    if (1..=16).contains(&mode) { std::mem::replace(&mut d.rop2, mode) } else { d.rop2 }
}

/// The R2_ modes are, minus one, the truth table of the pen and the screen.
pub fn mix2(mode: u32, pen: u32, screen: u32) -> u32 {
    let table = mode - 1;
    let pick = |i: u32, p: u32, s: u32| if table >> i & 1 != 0 { p & s } else { 0 };
    0xFF00_0000 | pick(0, !pen, !screen) | pick(1, !pen, screen) | pick(2, pen, !screen) | pick(3, pen, screen)
}

/// Draws lines and shapes in the mode chosen with SetROP2. Each pixel counts once, however many times `f` paints it.
pub(super) fn draw_mixed(hdc: u32, f: impl FnOnce(&mut Buf)) {
    let mode = rop2_of(hdc);
    with_dc_target(hdc, |px, w, h| {
        if mode == R2_COPYPEN {
            return f(&mut Buf { px, w, h });
        }
        let mut drawn = vec![0; px.len()];
        f(&mut Buf { px: &mut drawn, w, h });
        for (d, p) in px.iter_mut().zip(drawn).filter(|(_, p)| *p != 0) {
            *d = mix2(mode, p, *d);
        }
    });
}

// ---- lines and ellipses ---------------------------------------------------------------------

/// The pixels of a line, both ends included (Bresenham).
pub fn line_points((mut x, mut y): (i32, i32), (x1, y1): (i32, i32), mut f: impl FnMut(i32, i32)) {
    let (dx, dy) = ((x1 - x).abs(), -(y1 - y).abs());
    let (sx, sy) = (if x < x1 { 1 } else { -1 }, if y < y1 { 1 } else { -1 });
    let mut err = dx + dy;
    loop {
        f(x, y);
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx
        }
        if e2 <= dx {
            err += dx;
            y += sy
        }
    }
}

/// The part of each line inside the ellipse that fits in w x h: from the first pixel to after the last one.
fn oval_lines(w: i32, h: i32) -> Vec<(i32, i32)> {
    let half = w as f64 / 2.0;
    let line = |y: i32| {
        let dy = (2 * y + 1 - h) as f64 / h as f64;
        let reach = half * (1.0 - dy * dy).max(0.0).sqrt();
        let (from, to) = ((half - reach - 0.5).ceil() as i32, (half + reach - 0.5).floor() as i32 + 1);
        // a very flat ellipse still has a pixel in its first and last lines
        if from < to { (from, to) } else { (((w - 1) / 2), (w / 2 + 1)) }
    };
    (0..h).map(line).collect()
}

/// CreateEllipticRgn: one rectangle for each line.
pub fn oval_region([l, t, r, b]: [i32; 4]) -> Region {
    let lines = oval_lines(r - l, b - t);
    lines.iter().enumerate().map(|(i, (from, to))| [l + from, t + i as i32, l + to, t + i as i32 + 1]).collect()
}

/// Arc, Pie and Chord go counterclockwise from the direction of the first point to that of the second.
#[derive(Clone, Copy, PartialEq)]
pub enum Oval {
    Whole,
    Arc((i32, i32), (i32, i32)),
    Pie((i32, i32), (i32, i32)),
    Chord((i32, i32), (i32, i32)),
}

/// Paints a shape given by its lines, outlined with the pen; only the points that are `shown`.
fn paint_lines(
    buf: &mut Buf,
    (l, t): (i32, i32),
    lines: &[(i32, i32)],
    (pen, brush): (Option<u32>, Option<&Ink>),
    shown: impl Fn(i32, i32) -> bool,
) {
    let inside = |x: i32, y: i32| lines.get(y as usize).is_some_and(|(from, to)| (*from..*to).contains(&x));
    for (y, &(from, to)) in (0..).zip(lines) {
        for x in (from..to).filter(|&x| shown(x, y)) {
            let edge = x == from || x == to - 1 || !inside(x, y - 1) || !inside(x, y + 1);
            let p = match (pen, brush) {
                (Some(c), _) if edge => c,
                (_, Some(ink)) => ink.at(l + x, t + y),
                _ => 0,
            };
            if p != 0 {
                buf.put(l + x, t + y, p);
            }
        }
    }
}

/// The lines of a rectangle whose corners are quarters of an ellipse.
pub fn round_lines(w: i32, h: i32, corner_w: i32, corner_h: i32) -> Vec<(i32, i32)> {
    let (cw, ch) = (corner_w.min(w), corner_h.min(h));
    if cw < 2 || ch < 2 {
        return vec![(0, w); h as usize];
    }
    let corner = oval_lines(cw, ch);
    let line = |y: i32| {
        // lines in the middle have no corner
        let y = if y < ch / 2 { y } else { (y - (h - ch)).max(ch / 2) };
        let cut = corner[y as usize].0;
        (cut, w - cut)
    };
    (0..h).map(line).collect()
}

pub fn round_rectangle(hdc: u32, [l, t, r, b]: [i32; 4], corner_w: i32, corner_h: i32) -> u32 {
    let Some((brush, pen)) = style_of(hdc) else { return 0 };
    if r <= l || b <= t {
        return 0;
    }
    let lines = round_lines(r - l, b - t, corner_w, corner_h);
    let pen = pen.map(colorref_to_px);
    draw_mixed(hdc, |buf| paint_lines(buf, (l, t), &lines, (pen, brush.as_ref()), |_, _| true));
    1
}

/// Ellipse, Arc, Pie and Chord: filled with the brush and outlined with the pen.
pub fn oval(hdc: u32, [l, t, r, b]: [i32; 4], part: Oval) -> u32 {
    let (w, h) = (r - l, b - t);
    let Some((brush, pen)) = style_of(hdc) else { return 0 };
    if w <= 0 || h <= 0 {
        return 0;
    }
    let lines = oval_lines(w, h);
    // angles are measured on the circle the ellipse is a projection of
    let (cx, cy) = (l as f64 + w as f64 / 2.0, t as f64 + h as f64 / 2.0);
    let angle = |x: f64, y: f64| ((cy - y) / h as f64).atan2((x - cx) / w as f64);
    let turn = std::f64::consts::TAU;
    let ends = match part {
        Oval::Whole => None,
        Oval::Arc(a, b) | Oval::Pie(a, b) | Oval::Chord(a, b) => {
            let at = |p: (i32, i32)| angle(p.0 as f64, p.1 as f64);
            Some((at(a), at(b)))
        }
    };
    // the end of the ellipse at an angle, on the circle it is a projection of
    let side = |(from, to): (f64, f64), x: f64, y: f64| {
        let ((ax, ay), (bx, by)) = ((from.cos(), from.sin()), (to.cos(), to.sin()));
        (bx - ax) * (y - ay) - (by - ay) * (x - ax)
    };
    let shown = |x: i32, y: i32| {
        ends.is_none_or(|(from, to)| {
            if let Oval::Chord(..) = part {
                let (px, py) = ((x as f64 + 0.5) * 2.0 / w as f64 - 1.0, 1.0 - (y as f64 + 0.5) * 2.0 / h as f64);
                return from == to || side((from, to), px, py) <= 0.0;
            }
            let sweep = (to - from).rem_euclid(turn);
            sweep == 0.0 || (angle((l + x) as f64 + 0.5, (t + y) as f64 + 0.5) - from).rem_euclid(turn) <= sweep
        })
    };
    let pen = pen.map(colorref_to_px);
    let brush = brush.filter(|_| !matches!(part, Oval::Arc(..)));
    draw_mixed(hdc, |buf| {
        paint_lines(buf, (l, t), &lines, (pen, brush.as_ref()), shown);
        let rim = |a: f64| {
            let (x, y) = (cx + a.cos() * (w - 1) as f64 / 2.0, cy - a.sin() * (h - 1) as f64 / 2.0);
            (x.floor() as i32, y.floor() as i32)
        };
        if let (Some((from, to)), Some(c)) = (ends, pen) {
            let mut line = |a, b| line_points(a, b, |x, y| buf.put(x, y, c));
            match part {
                Oval::Pie(..) => {
                    let center = (cx.floor() as i32, cy.floor() as i32);
                    line(center, rim(from));
                    line(center, rim(to));
                }
                Oval::Chord(..) => line(rim(from), rim(to)),
                _ => {}
            }
        }
    });
    1
}

// ---- regions --------------------------------------------------------------------------------

pub(super) fn meet(a: [i32; 4], b: [i32; 4]) -> Option<[i32; 4]> {
    let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (r[0] < r[2] && r[1] < r[3]).then_some(r)
}

/// NULLREGION, SIMPLEREGION or COMPLEXREGION.
pub(super) fn region_kind(r: &Region) -> u32 {
    r.len().min(2) as u32 + 1
}

/// What is left of a region without a rectangle.
pub(super) fn without(region: &Region, hole: [i32; 4]) -> Region {
    let mut out = Vec::new();
    for &rect in region {
        let Some([l, t, r, b]) = meet(rect, hole) else {
            out.push(rect);
            continue;
        };
        let parts =
            [[rect[0], rect[1], rect[2], t], [rect[0], b, rect[2], rect[3]], [rect[0], t, l, b], [r, t, rect[2], b]];
        out.extend(parts.into_iter().filter(|p| p[0] < p[2] && p[1] < p[3]));
    }
    out
}

/// The rectangle that contains a region.
fn bounds(region: &Region) -> [i32; 4] {
    region
        .iter()
        .copied()
        .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
        .unwrap_or([0; 4])
}

/// The clipping region of a DC: everything it draws on, when there is none.
pub fn clip_region(hdc: u32) -> Region {
    let clip = GDI.lock().unwrap().dcs.get(&hdc).and_then(|d| d.clip.clone());
    clip.unwrap_or_else(|| {
        let (w, h) = target_size(hdc);
        vec![[0, 0, w, h]]
    })
}

fn set_clip(hdc: u32, region: Region) -> u32 {
    let kind = region_kind(&region);
    GDI.lock().unwrap().dcs.get_mut(&hdc).map_or(0, |d| {
        d.clip = Some(region);
        kind
    })
}

/// IntersectClipRect.
pub fn clip_to(hdc: u32, rect: [i32; 4]) -> u32 {
    set_clip(hdc, clip_region(hdc).into_iter().filter_map(|r| meet(r, rect)).collect())
}

/// ExcludeClipRect.
pub fn clip_out(hdc: u32, rect: [i32; 4]) -> u32 {
    set_clip(hdc, without(&clip_region(hdc), rect))
}

/// GetClipBox: the rectangle around what can be drawn, and the kind of region.
pub fn clip_box(hdc: u32) -> ([i32; 4], u32) {
    let clip = clip_region(hdc);
    (bounds(&clip), region_kind(&clip))
}

/// RectVisible.
pub fn is_visible(hdc: u32, rect: [i32; 4]) -> bool {
    clip_region(hdc).into_iter().any(|r| meet(r, rect).is_some())
}

// ---- icons ----------------------------------------------------------------------------------

/// DrawIcon: the pixels outside the icon's own shape are inverted by its colors, which are mostly black there.
pub fn draw_icon(hdc: u32, x: i32, y: i32, icon: u32) -> u32 {
    let Some(i) = cursor::icon_of(icon) else { return 0 };
    with_dc_target(hdc, |px, w, h| {
        let mut b = Buf { px, w, h };
        i.paint(&mut b, x, y);
    })
    .is_some() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raster_modes_follow_their_truth_tables() {
        let (p, d) = (0xFF0F_0F0F, 0xFF33_3333);
        let is = |mode: u32, color: u32| assert_eq!(mix2(mode, p, d), 0xFF00_0000 | color, "mode {mode}");
        is(1, 0); // R2_BLACK
        is(6, 0xCC_CCCC); // R2_NOT
        is(7, 0x3C_3C3C); // R2_XORPEN
        is(9, 0x03_0303); // R2_MASKPEN
        is(11, 0x33_3333); // R2_NOP
        is(13, 0x0F_0F0F); // R2_COPYPEN
        is(15, 0x3F_3F3F); // R2_MERGEPEN
        is(16, 0xFF_FFFF); // R2_WHITE
    }

    #[test]
    fn a_hole_leaves_the_four_sides() {
        let left = without(&vec![[0, 0, 10, 10]], [2, 3, 5, 6]);
        let area = |r: &Region| r.iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum::<i32>();
        assert_eq!(area(&left), 100 - 9);
        assert_eq!(bounds(&left), [0, 0, 10, 10]);
        assert!(left.iter().all(|r| meet(*r, [2, 3, 5, 6]).is_none()));
        assert_eq!(without(&left, [0, 0, 10, 10]), Region::new());
        assert_eq!((region_kind(&vec![]), region_kind(&vec![[0; 4]]), region_kind(&left)), (1, 2, 3));
    }

    #[test]
    fn ellipses_are_symmetric_and_fill_their_box() {
        for (w, h) in [(1, 1), (2, 7), (9, 9), (40, 12), (33, 100)] {
            let lines = oval_lines(w, h);
            assert_eq!(lines.iter().map(|l| l.0).min(), Some(0), "{w}x{h}");
            assert_eq!(lines.iter().map(|l| l.1).max(), Some(w));
            assert!(lines.iter().all(|&(a, b)| a < b && a == w - b), "{w}x{h}: {lines:?}");
            assert!(lines.iter().eq(lines.iter().rev()));
        }
    }

    #[test]
    fn round_corners_only_cut_the_corners() {
        let lines = round_lines(20, 12, 6, 6);
        assert!(lines[0].0 > 0 && lines[11].0 == lines[0].0);
        assert!(lines[3..9].iter().all(|l| *l == (0, 20)), "{lines:?}");
        assert_eq!(round_lines(5, 5, 9, 9), oval_lines(5, 5));
    }

    /// A 12x12 picture selected in a DC, drawn by `f`, as the colors 0xRRGGBB of its pixels.
    fn picture(f: impl FnOnce(u32)) -> Vec<u32> {
        let (hdc, bmp) = (CreateCompatibleDC(0), new_bitmap(12, 12));
        SelectObject(hdc, bmp);
        fill(hdc, [0, 0, 12, 12], 0xFF_FFFF);
        f(hdc);
        let px = with_dc_target(hdc, |px, _, _| px.iter().map(|p| p & 0xFF_FFFF).collect()).unwrap();
        DeleteDC(hdc);
        DeleteObject(bmp);
        px
    }

    #[test]
    fn a_pie_covers_only_its_quarter() {
        let px = picture(|hdc| {
            SelectObject(hdc, new_brush(Paint::Solid(0xFF))); // red
            SelectObject(hdc, STOCK_BASE + 8); // NULL_PEN
            // counterclockwise from the right to the top: the top right quarter
            oval(hdc, [0, 0, 12, 12], Oval::Pie((12, 6), (6, 0)));
        });
        for (i, &p) in px.iter().enumerate() {
            let (x, y) = (i % 12, i / 12);
            assert!(p == 0xFF_FFFF || p == 0xFF_0000 && x >= 6 && y < 6, "({x}, {y})");
        }
        assert_eq!(px[4 * 12 + 8], 0xFF_0000);
    }

    #[test]
    fn a_chord_is_the_piece_cut_by_a_line() {
        let px = picture(|hdc| {
            SelectObject(hdc, new_brush(Paint::Solid(0xFF)));
            SelectObject(hdc, STOCK_BASE + 8); // NULL_PEN
            // from the right to the top: only what is outside the line between them
            oval(hdc, [0, 0, 12, 12], Oval::Chord((12, 6), (6, 0)));
        });
        assert_eq!((px[2 * 12 + 9], px[5 * 12 + 6], px[8 * 12 + 4]), (0xFF_0000, 0xFF_FFFF, 0xFF_FFFF));
    }

    #[test]
    fn a_shape_inverted_twice_disappears() {
        let px = picture(|hdc| {
            set_rop2(hdc, 6); // R2_NOT
            for _ in 0..2 {
                rectangle(hdc, [1, 1, 9, 7]);
                polygon(hdc, &[(2, 2), (10, 3), (5, 11)]);
                oval(hdc, [3, 3, 12, 12], Oval::Whole);
            }
        });
        assert!(px.iter().all(|&p| p == 0xFF_FFFF));
    }

    #[test]
    fn a_clipped_blit_changes_only_what_is_inside_the_region() {
        let px = picture(|hdc| {
            clip_to(hdc, [2, 5, 6, 7]);
            assert_eq!(StretchBlt(hdc, 4, 4, 4, 8, 0, 0, 0, 0, 0, 0x42), 1); // BLACKNESS
        });
        let black: Vec<usize> = (0..144).filter(|&i| px[i] == 0).collect();
        assert_eq!(black, [5 * 12 + 4, 5 * 12 + 5, 6 * 12 + 4, 6 * 12 + 5]);
    }

    #[test]
    fn clipping_and_hatches_leave_the_rest_alone() {
        let px = picture(|hdc| {
            clip_out(hdc, [0, 0, 12, 6]);
            assert_eq!(clip_box(hdc), ([0, 6, 12, 12], 2));
            assert!(!is_visible(hdc, [3, 3, 5, 5]));
            SetBkMode(hdc, 1);
            let brush = new_brush(Paint::Hatch(0, 0)); // black horizontal lines at y = 4, 12...
            fill_with_brush(hdc, [0, 0, 12, 12], brush);
            set_brush_org(hdc, 0, 3);
            fill_with_brush(hdc, [0, 0, 12, 12], brush);
        });
        let black: Vec<usize> = (0..12).filter(|y| px[y * 12] == 0).collect();
        assert_eq!(black, [7]);
    }
}
