//! Logical coordinates: the origins, extents and mapping modes that a program chooses for a DC. Everything in `gdi`
//! takes pixels; the 16-bit functions convert their arguments with this first.

use super::{super::user, GDI};

pub const MM_TEXT: u32 = 1;
const MM_ISOTROPIC: u32 = 7;
const MM_ANISOTROPIC: u32 = 8;

type Pair = (i32, i32);

/// A point (x, y) of the program is at `(x - window origin) * viewport extent / window extent + viewport origin`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Map {
    pub mode: u32,
    pub window_org: Pair,
    pub window_ext: Pair,
    pub view_org: Pair,
    pub view_ext: Pair,
}

/// a * b / c, rounded to the nearest.
pub fn scale(a: i32, b: i32, c: i32) -> i32 {
    if b == c || c == 0 {
        return a;
    }
    let (n, c) = if c < 0 { (-(a as i64) * b as i64, -(c as i64)) } else { (a as i64 * b as i64, c as i64) };
    (2 * n + c).div_euclid(2 * c) as i32
}

impl Map {
    pub const TEXT: Map =
        Map { mode: MM_TEXT, window_org: (0, 0), window_ext: (1, 1), view_org: (0, 0), view_ext: (1, 1) };

    pub fn to_device(self, (x, y): Pair) -> Pair {
        let (w, h) = self.size_to_device((x - self.window_org.0, y - self.window_org.1));
        (w + self.view_org.0, h + self.view_org.1)
    }

    pub fn to_logical(self, (x, y): Pair) -> Pair {
        let (w, h) = self.size_to_logical((x - self.view_org.0, y - self.view_org.1));
        (w + self.window_org.0, h + self.window_org.1)
    }

    pub fn size_to_device(self, (w, h): Pair) -> Pair {
        (scale(w, self.view_ext.0, self.window_ext.0), scale(h, self.view_ext.1, self.window_ext.1))
    }

    pub fn size_to_logical(self, (w, h): Pair) -> Pair {
        (scale(w, self.window_ext.0, self.view_ext.0), scale(h, self.window_ext.1, self.view_ext.1))
    }

    /// The other modes have a fixed number of units to the inch, and their y axis points up.
    fn set_mode(&mut self, mode: u32) {
        let units = match mode {
            MM_TEXT => return (self.mode, self.window_ext, self.view_ext) = (mode, (1, 1), (1, 1)),
            2 | MM_ISOTROPIC => 254,
            3 => 2540,
            4 => 100,
            5 => 1000,
            6 => 1440,
            MM_ANISOTROPIC => return self.mode = mode,
            _ => return,
        };
        (self.mode, self.window_ext, self.view_ext) = (mode, (units, units), (96, -96));
    }

    /// Both axes of MM_ISOTROPIC have the same scale: the longer side of the viewport shrinks.
    fn keep_proportion(&mut self) {
        let ((wx, wy), (vx, vy)) = (self.window_ext, self.view_ext);
        let (across, down) =
            (vx.unsigned_abs() as u64 * wy.unsigned_abs() as u64, vy.unsigned_abs() as u64 * wx.unsigned_abs() as u64);
        if across > down {
            self.view_ext.0 = scale(vy.abs(), wx.abs(), wy.abs()).max(1) * vx.signum();
        } else if down > across {
            self.view_ext.1 = scale(vx.abs(), wy.abs(), wx.abs()).max(1) * vy.signum();
        }
    }
}

pub fn map_of(hdc: u32) -> Map {
    GDI.lock().unwrap().dcs.get(&hdc).map_or(Map::TEXT, |d| d.map)
}

/// Changes the mapping of a DC and returns what `f` returns (0 without the DC).
fn change<R: Default>(hdc: u32, f: impl FnOnce(&mut Map) -> R) -> R {
    GDI.lock().unwrap().dcs.get_mut(&hdc).map_or(R::default(), |d| f(&mut d.map))
}

pub fn set_map_mode(hdc: u32, mode: u32) -> u32 {
    change(hdc, |m| {
        let old = m.mode;
        m.set_mode(mode);
        old
    })
}

/// SetWindowOrg or SetViewportOrg: returns the previous origin. `relative`: OffsetWindowOrg, OffsetViewportOrg.
pub fn set_org(hdc: u32, window: bool, (x, y): Pair, relative: bool) -> Pair {
    change(hdc, |m| {
        let org = if window { &mut m.window_org } else { &mut m.view_org };
        let new = if relative { (org.0 + x, org.1 + y) } else { (x, y) };
        std::mem::replace(org, new)
    })
}

/// SetWindowExt or SetViewportExt, which only the two free modes obey: returns the previous extent.
pub fn set_ext(hdc: u32, window: bool, (x, y): Pair) -> Pair {
    change(hdc, |m| {
        let free = matches!(m.mode, MM_ISOTROPIC | MM_ANISOTROPIC) && x != 0 && y != 0;
        let ext = if window { &mut m.window_ext } else { &mut m.view_ext };
        let old = *ext;
        if free {
            *ext = (x, y);
            if m.mode == MM_ISOTROPIC {
                m.keep_proportion();
            }
        }
        old
    })
}

/// Size in pixels of the picture or window a DC draws on.
pub fn target_size(hdc: u32) -> Pair {
    let screen = (user::desktop_w() as i32, user::desktop_h() as i32);
    let of = super::GDI.lock().unwrap().dcs.get(&hdc).map(|d| (d.hwnd, d.bitmap));
    let size = of.and_then(|(hwnd, bitmap)| match bitmap {
        0 => user::buf_size(hwnd),
        _ => super::bitmap_size(bitmap).map(|(w, h, _)| (w, h)),
    });
    size.unwrap_or(screen)
}

pub fn to_device(hdc: u32, x: i32, y: i32) -> Pair {
    map_of(hdc).to_device((x, y))
}

/// The rectangle in pixels, with the left and top sides first even when an axis is inverted.
pub fn rect_to_device(hdc: u32, [l, t, r, b]: [i32; 4]) -> [i32; 4] {
    let map = map_of(hdc);
    if map == Map::TEXT {
        return [l, t, r, b];
    }
    let ((x0, y0), (x1, y1)) = (map.to_device((l, t)), map.to_device((r, b)));
    [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]
}

pub fn rect_to_logical(hdc: u32, [l, t, r, b]: [i32; 4]) -> [i32; 4] {
    let map = map_of(hdc);
    let ((l, t), (r, b)) = (map.to_logical((l, t)), map.to_logical((r, b)));
    [l, t, r, b]
}

/// Position and size (x, y, width, height) in pixels; the size is negative where an axis is inverted.
pub fn area_to_device(hdc: u32, x: i32, y: i32, w: i32, h: i32) -> [i32; 4] {
    let map = map_of(hdc);
    let ((x, y), (w, h)) = (map.to_device((x, y)), map.size_to_device((w, h)));
    [x, y, w, h]
}

/// A size in pixels as the program measures it.
pub fn size_to_logical(hdc: u32, w: i32, h: i32) -> Pair {
    let (w, h) = map_of(hdc).size_to_logical((w, h));
    (w.abs(), h.abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_and_extents_place_a_point() {
        let mut m = Map::TEXT;
        assert_eq!(m.to_device((7, -3)), (7, -3));
        m.window_org = (10, 20);
        m.view_org = (1, 2);
        assert_eq!(m.to_device((10, 20)), (1, 2));
        m.set_mode(MM_ANISOTROPIC);
        (m.window_ext, m.view_ext) = ((100, 100), (50, -200));
        assert_eq!(m.to_device((110, 120)), (51, -198));
        assert_eq!(m.to_logical((51, -198)), (110, 120));
    }

    #[test]
    fn twips_are_1440_to_the_inch_and_go_up() {
        let mut m = Map::TEXT;
        m.set_mode(6);
        assert_eq!(m.to_device((1440, 720)), (96, -48));
        m.set_mode(MM_TEXT);
        assert_eq!(m.to_device((1440, 720)), (1440, 720));
    }

    #[test]
    fn isotropic_keeps_the_proportion() {
        let mut m = Map::TEXT;
        m.set_mode(MM_ISOTROPIC);
        (m.window_ext, m.view_ext) = ((100, 100), (300, -200));
        m.keep_proportion();
        assert_eq!(m.view_ext, (200, -200));
    }
}
