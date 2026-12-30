//! Drawing primitives on 0xAARRGGBB buffers, used by the native controls.

pub const GRAY: u32 = 0xFFC0_C0C0;
pub const WHITE: u32 = 0xFFFF_FFFF;
pub const DARK: u32 = 0xFF80_8080;
pub const BLACK: u32 = 0xFF00_0000;

pub struct Buf<'a> {
    pub px: &'a mut [u32],
    pub w: i32,
    pub h: i32,
}

impl Buf<'_> {
    pub fn fill(&mut self, l: i32, t: i32, r: i32, b: i32, c: u32) {
        for y in t.max(0)..b.min(self.h) {
            for x in l.max(0)..r.min(self.w) {
                self.px[(y * self.w + x) as usize] = c;
            }
        }
    }

    /// Icon in the _NET_WM_ICON format, at the top left corner.
    pub fn icon(&mut self, data: &[u32]) {
        let w = data[0].max(1) as usize;
        for (i, &p) in data[2..].iter().enumerate().filter(|(_, p)| *p >> 24 != 0) {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            self.fill(x, y, x + 1, y + 1, p);
        }
    }

    /// 1 px outline with top/left color `tl` and bottom/right color `br`.
    pub fn frame(&mut self, l: i32, t: i32, r: i32, b: i32, tl: u32, br: u32) {
        self.fill(l, t, r - 1, t + 1, tl);
        self.fill(l, t, l + 1, b - 1, tl);
        self.fill(l, b - 1, r, b, br);
        self.fill(r - 1, t, r, b, br);
    }

    pub fn raised(&mut self, l: i32, t: i32, r: i32, b: i32) {
        self.frame(l, t, r, b, GRAY, BLACK);
        self.frame(l + 1, t + 1, r - 1, b - 1, WHITE, DARK);
    }

    /// Windows 3.x push button: a black outline with the corner pixels left out, then a white highlight on the top
    /// and left and a dark gray shadow two pixels thick on the bottom and right. A default button has a second
    /// outline. Pressed, the face is flat with a single dark line on the top and left.
    pub fn button_31(&mut self, w: i32, h: i32, pressed: bool, default: bool) {
        self.fill(0, 0, w, h, GRAY);
        let mut edge = 0;
        if default {
            self.outline_31(0, 0, w, h);
            edge = 1;
        }
        self.outline_31(edge, edge, w - edge, h - edge);
        let (l, t, r, b) = (edge + 1, edge + 1, w - edge - 1, h - edge - 1);
        if pressed {
            self.fill(l, t, r, t + 1, DARK);
            self.fill(l, t, l + 1, b, DARK);
        } else {
            self.fill(l, t, r - 1, t + 1, WHITE);
            self.fill(l, t, l + 1, b - 1, WHITE);
            self.fill(l + 1, b - 1, r, b, DARK);
            self.fill(r - 1, t + 1, r, b, DARK);
            self.fill(l + 2, b - 2, r - 1, b - 1, DARK);
            self.fill(r - 2, t + 2, r - 1, b - 1, DARK);
        }
    }

    /// Windows 95 radio button: a 12x12 sunken circle (dark and black on the top left, white and gray on the bottom
    /// right) with a white face and, when checked, a black dot. `(x, y)` is the top left corner.
    pub fn radio_95(&mut self, x: i32, y: i32, checked: bool) {
        for j in 0..12 {
            for i in 0..12 {
                let (dx, dy) = (i as f32 - 5.5, j as f32 - 5.5);
                let d = (dx * dx + dy * dy).sqrt();
                let top_left = dx + dy < 0.0;
                let c = if d > 5.9 {
                    continue;
                } else if d > 4.7 {
                    if top_left { DARK } else { WHITE }
                } else if d > 3.7 {
                    if top_left { BLACK } else { GRAY }
                } else if checked && d <= 2.3 {
                    BLACK
                } else {
                    WHITE
                };
                self.put(x + i, y + j, c);
            }
        }
    }

    /// Windows 3.x radio button: a 12x12 circle with a black outline, a white face and a black dot when checked.
    pub fn radio_31(&mut self, x: i32, y: i32, checked: bool) {
        for j in 0..12 {
            for i in 0..12 {
                let (dx, dy) = (i as f32 - 5.5, j as f32 - 5.5);
                let d = (dx * dx + dy * dy).sqrt();
                let c = if d > 5.9 {
                    continue;
                } else if d > 4.7 || checked && d <= 2.3 {
                    BLACK
                } else {
                    WHITE
                };
                self.put(x + i, y + j, c);
            }
        }
    }

    /// Windows 3.x check box: a 13x13 square with a black outline, a white face and an X when checked.
    pub fn checkbox_31(&mut self, x: i32, y: i32, checked: bool) {
        self.frame(x, y, x + 13, y + 13, BLACK, BLACK);
        self.fill(x + 1, y + 1, x + 12, y + 12, WHITE);
        if checked {
            for k in 0..9 {
                self.put(x + 2 + k, y + 2 + k, BLACK);
                self.put(x + 10 - k, y + 2 + k, BLACK);
            }
        }
    }

    pub fn put(&mut self, x: i32, y: i32, c: u32) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            self.px[(y * self.w + x) as usize] = c;
        }
    }

    /// 1 px black rectangle without its four corner pixels.
    fn outline_31(&mut self, l: i32, t: i32, r: i32, b: i32) {
        self.fill(l + 1, t, r - 1, t + 1, BLACK);
        self.fill(l + 1, b - 1, r - 1, b, BLACK);
        self.fill(l, t + 1, l + 1, b - 1, BLACK);
        self.fill(r - 1, t + 1, r, b - 1, BLACK);
    }

    pub fn sunken(&mut self, l: i32, t: i32, r: i32, b: i32) {
        self.frame(l, t, r, b, DARK, WHITE);
        self.frame(l + 1, t + 1, r - 1, b - 1, BLACK, GRAY);
    }

    pub fn text(&mut self, x: i32, y: i32, s: &[u8], color: u32) -> i32 {
        self.text_in(super::text::Face::System, x, y, s, color)
    }

    /// The dotted outline of the button that has the keyboard.
    pub fn dotted(&mut self, l: i32, t: i32, r: i32, b: i32) {
        for y in t..b {
            for x in l..r {
                if (x == l || x == r - 1 || y == t || y == b - 1) && (x + y) & 1 == 0 {
                    self.fill(x, y, x + 1, y + 1, BLACK);
                }
            }
        }
    }

    pub fn text_in(&mut self, face: super::text::Face, x: i32, y: i32, s: &[u8], color: u32) -> i32 {
        super::text::draw(self.px, self.w, self.h, x, y, s, color, face)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(w: i32, h: i32, pressed: bool, default: bool) -> Vec<u32> {
        let mut px = vec![0u32; (w * h) as usize];
        Buf { px: &mut px, w, h }.button_31(w, h, pressed, default);
        px
    }

    #[test]
    fn button_31_has_a_black_outline_without_corners() {
        let (w, h) = (20, 12);
        let px = button(w, h, false, false);
        let at = |x: i32, y: i32| px[(y * w + x) as usize];
        assert_eq!((at(0, 0), at(w - 1, 0), at(0, h - 1), at(w - 1, h - 1)), (GRAY, GRAY, GRAY, GRAY)); // corners
        assert!((1..w - 1).all(|x| at(x, 0) == BLACK && at(x, h - 1) == BLACK));
        assert!((1..h - 1).all(|y| at(0, y) == BLACK && at(w - 1, y) == BLACK));
    }

    #[test]
    fn button_31_raised_has_white_highlight_and_thick_shadow() {
        let (w, h) = (20, 12);
        let px = button(w, h, false, false);
        let at = |x: i32, y: i32| px[(y * w + x) as usize];
        assert_eq!((at(1, 1), at(5, 1), at(1, 5)), (WHITE, WHITE, WHITE));
        assert_eq!((at(5, h - 2), at(5, h - 3), at(w - 2, 5), at(w - 3, 5)), (DARK, DARK, DARK, DARK));
        assert_eq!(at(10, 5), GRAY); // face
    }

    #[test]
    fn button_31_pressed_is_flat_with_a_dark_top_and_left() {
        let (w, h) = (20, 12);
        let px = button(w, h, true, false);
        let at = |x: i32, y: i32| px[(y * w + x) as usize];
        assert_eq!((at(5, 1), at(1, 5), at(5, h - 2), at(w - 2, 5)), (DARK, DARK, GRAY, GRAY));
        assert!(!px.contains(&WHITE));
    }

    #[test]
    fn button_31_default_has_a_second_outline() {
        let (w, h) = (20, 12);
        let px = button(w, h, false, true);
        let at = |x: i32, y: i32| px[(y * w + x) as usize];
        assert_eq!((at(5, 0), at(5, 1), at(5, 2)), (BLACK, BLACK, WHITE));
        assert_eq!(at(2, 2), WHITE);
    }
}

#[cfg(test)]
mod radio_tests {
    use super::*;

    fn draw_with(f: impl Fn(&mut Buf)) -> Vec<u32> {
        let mut px = vec![GRAY; 14 * 14];
        f(&mut Buf { px: &mut px, w: 14, h: 14 });
        px
    }

    fn at(px: &[u32], x: i32, y: i32) -> u32 {
        px[(y * 14 + x) as usize]
    }

    #[test]
    fn radio_95_is_a_round_sunken_circle() {
        let px = draw_with(|b| b.radio_95(1, 1, false));
        // the four corners of its 12x12 box are not drawn: the circle leaves the background
        assert_eq!((at(&px, 1, 1), at(&px, 12, 1), at(&px, 1, 12), at(&px, 12, 12)), (GRAY, GRAY, GRAY, GRAY));
        // top left edge dark, bottom right edge white, face white
        assert_eq!((at(&px, 6, 1), at(&px, 1, 6)), (DARK, DARK));
        assert_eq!((at(&px, 6, 12), at(&px, 12, 6)), (WHITE, WHITE));
        assert_eq!(at(&px, 6, 6), WHITE);
        assert!(!px.contains(&0xFF12_3456));
    }

    #[test]
    fn radio_95_checked_has_a_centered_dot() {
        let off = draw_with(|b| b.radio_95(1, 1, false));
        let on = draw_with(|b| b.radio_95(1, 1, true));
        let black_off = off.iter().filter(|&&p| p == BLACK).count();
        let dot = on.iter().filter(|&&p| p == BLACK).count() - black_off;
        assert!((12..=21).contains(&dot), "dot of {dot} pixels");
        assert_eq!((at(&on, 6, 6), at(&on, 7, 7), at(&on, 5, 5)), (BLACK, BLACK, BLACK));
        // the dot is round: as wide as it is tall
        let cells: Vec<(i32, i32)> = (0..14)
            .flat_map(|y| (0..14).map(move |x| (x, y)))
            .filter(|&(x, y)| at(&on, x, y) == BLACK && at(&off, x, y) != BLACK)
            .collect();
        let (minx, maxx) = (cells.iter().map(|c| c.0).min().unwrap(), cells.iter().map(|c| c.0).max().unwrap());
        let (miny, maxy) = (cells.iter().map(|c| c.1).min().unwrap(), cells.iter().map(|c| c.1).max().unwrap());
        assert_eq!(maxx - minx, maxy - miny);
        assert_eq!((minx + maxx, miny + maxy), (13, 13)); // centered in the 12x12 box that starts at (1, 1)
    }

    #[test]
    fn radio_31_has_a_black_outline_and_a_white_face() {
        let px = draw_with(|b| b.radio_31(1, 1, true));
        assert_eq!(at(&px, 1, 1), GRAY); // corner left out
        assert_eq!((at(&px, 6, 1), at(&px, 1, 6), at(&px, 6, 12), at(&px, 12, 6)), (BLACK, BLACK, BLACK, BLACK));
        assert_eq!(at(&px, 6, 6), BLACK); // checked: dot
        assert_eq!(at(&px, 4, 4), WHITE);
    }

    #[test]
    fn checkbox_31_is_an_outlined_square_with_an_x() {
        let off = draw_with(|b| b.checkbox_31(0, 0, false));
        let on = draw_with(|b| b.checkbox_31(0, 0, true));
        assert_eq!((at(&off, 0, 0), at(&off, 12, 12), at(&off, 6, 0)), (BLACK, BLACK, BLACK));
        assert_eq!(at(&off, 6, 6), WHITE);
        assert_eq!(
            (at(&on, 6, 6), at(&on, 2, 2), at(&on, 10, 2), at(&on, 2, 10), at(&on, 10, 10)),
            (BLACK, BLACK, BLACK, BLACK, BLACK)
        );
        assert_eq!(at(&on, 6, 3), WHITE);
    }
}
