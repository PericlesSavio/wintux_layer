//! Draws the triangles, lines and points of Direct3D, already placed on the screen, in colors of 16 or 32 bits:
//! with colors that change from corner to corner, one texture, depth, see-through parts and fog. Numbers of states are the ones
//! of Direct3D.

use std::marker::PhantomData;
use std::ops::Range;

/// A corner, where the game put it on the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Corner {
    pub x: f32,
    pub y: f32,
    /// From 0, the nearest, to 1.
    pub z: f32,
    /// One divided by how far it is, by which textures seem deep.
    pub near: f32,
    /// `0xAARRGGBB`.
    pub color: u32,
    /// Added to the color. Its highest part is how much is seen through the fog.
    pub shine: u32,
    /// The place in the texture, where 1 is its whole side.
    pub u: f32,
    pub v: f32,
}

#[derive(Clone)]
pub struct Texture {
    pub width: u32,
    pub height: u32,
    /// `0xAARRGGBB`, and all zero for the points that are not drawn with `has_key`.
    pub points: Vec<u32>,
}

/// Which points pass, when compared: `D3DCMPFUNC`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Compare(pub u32);

impl Compare {
    const ALWAYS: Self = Self(8);

    fn passes<T: Ord>(self, new: T, old: T) -> bool {
        match self.0 {
            1 => false,
            2 => new < old,
            3 => new == old,
            4 => new <= old,
            5 => new > old,
            6 => new != old,
            7 => new >= old,
            _ => true,
        }
    }
}

/// How the color, or how opaque it is, comes from two others: `D3DTEXTUREOP`, and which ones: `D3DTA`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mix {
    pub operation: u32,
    pub first: u32,
    pub second: u32,
}

impl Mix {
    /// Whether it is one that is drawn as it should.
    #[must_use]
    pub fn is_known(self) -> bool {
        const FACTOR: u32 = 3;
        let uses = |argument: u32| argument <= FACTOR;
        match self.operation {
            1 => true,
            2 => uses(self.first),
            3 => uses(self.second),
            4..=7 | 12 | 13 => uses(self.first) && uses(self.second),
            _ => false,
        }
    }
}

/// How textures go on after their side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Beyond {
    /// They start again. Only for sides that are powers of two.
    Again,
    /// Their last point goes on.
    Last,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub depth: Option<Compare>,
    pub writes_depth: bool,
    /// Points that are not opaque enough are not drawn.
    pub opaque: Option<(Compare, u8)>,
    /// How much of the new color and of the old one: `D3DBLEND`.
    pub blend: Option<(u32, u32)>,
    pub color: Mix,
    pub opacity: Mix,
    /// `D3DRENDERSTATE_TEXTUREFACTOR`.
    pub factor: u32,
    pub beyond: (Beyond, Beyond),
    /// Mixes the nearest four points of the texture.
    pub is_smooth: bool,
    pub has_key: bool,
    pub has_shine: bool,
    pub is_flat: bool,
    /// Textures seem deep, by `near`.
    pub is_deep: bool,
    /// 1 for none, 2 for the ones that turn as a clock, and 3 for the others: `D3DCULL`.
    pub hidden: u32,
    pub fog: Option<Fog>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog {
    pub color: u32,
    /// Where it starts and where nothing else is seen, by depth. Without them, `Corner::shine` says how much.
    pub depth: Option<(f32, f32)>,
}

/// A point of what is drawn on.
pub trait Point: Copy + Default {
    /// Its color, as `0x00RRGGBB`.
    fn wide(self) -> u32;
    fn narrow(color: u32) -> Self;
}

/// 5 bits of red, 6 of green and 5 of blue.
impl Point for u16 {
    fn wide(self) -> u32 {
        let color = u32::from(self);
        let (red, green, blue) = (color >> 11, color >> 5 & 0x3F, color & 0x1F);
        (red << 3 | red >> 2) << 16 | (green << 2 | green >> 4) << 8 | blue << 3 | blue >> 2
    }

    #[expect(clippy::cast_possible_truncation, reason = "each part is cut to its bits")]
    fn narrow(color: u32) -> Self {
        ((color >> 8 & 0xF800) | (color >> 5 & 0x07E0) | (color >> 3 & 0x001F)) as Self
    }
}

/// 8 bits of each one, and 8 that are not used.
impl Point for u32 {
    fn wide(self) -> u32 {
        self & 0xFF_FFFF
    }

    fn narrow(color: u32) -> Self {
        color & 0xFF_FFFF
    }
}

/// What is drawn on: rows of points and of their depth. Places given to it are always inside its size.
pub trait Canvas {
    type Error;
    type Point: Point;
    fn read(&mut self, x: u32, y: u32, row: &mut [Self::Point]) -> Result<(), Self::Error>;
    fn write(&mut self, x: u32, y: u32, row: &[Self::Point]) -> Result<(), Self::Error>;
    fn read_depth(&mut self, x: u32, y: u32, row: &mut [u16]) -> Result<(), Self::Error>;
    fn write_depth(&mut self, x: u32, y: u32, row: &[u16]) -> Result<(), Self::Error>;
}

/// The part of the canvas where drawing is allowed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    pub x: Range<u32>,
    pub y: Range<u32>,
}

/// What is done with the colors of each point, so many times that the way matters. Each part of a color is apart from
/// the others. Everyone must give the same results.
pub trait Arithmetic {
    /// The mix of four colors, with how much of each one, which together are 256.
    fn mixed(four: [u32; 4], shares: [u32; 4]) -> u32;
    /// Each part multiplied by the one of the other color, where 255 is all.
    fn product(first: u32, second: u32) -> u32;
    /// A color between two, where 0 is the first one and 256 would be the second one.
    fn between(first: u32, second: u32, place: u32) -> u32;
}

/// The way that works in every computer.
#[derive(Default)]
pub struct Plain;

/// Two parts of a color, with room for them to grow.
const PARTS: u32 = 0x00FF_00FF;

impl Arithmetic for Plain {
    fn mixed(four: [u32; 4], shares: [u32; 4]) -> u32 {
        let mix = |shift: u32| {
            let all = four.iter().zip(shares).map(|(point, share)| (point >> shift & PARTS) * share);
            all.sum::<u32>() >> 8 & PARTS
        };
        mix(0) | mix(8) << 8
    }

    fn product(first: u32, second: u32) -> u32 {
        each_part(|index| scaled(part(first, index), part(second, index))) | scaled(first >> 24, second >> 24) << 24
    }

    fn between(first: u32, second: u32, place: u32) -> u32 {
        let mix = |first: u32, second: u32| ((first & PARTS) * (256 - place) + (second & PARTS) * place) >> 8 & PARTS;
        mix(first, second) | mix(first >> 8, second >> 8) << 8
    }
}

/// Rows kept from one triangle to the next one.
#[derive(Default)]
pub struct Painter<P, A = Plain> {
    colors: Vec<P>,
    depths: Vec<u16>,
    arithmetic: PhantomData<A>,
    /// To compare the two ways of drawing.
    #[cfg(test)]
    is_slow: bool,
}

/// What changes along a triangle: depth, `near`, the place in the texture multiplied by it, the color and the shine.
const COUNT: usize = 12;
const DEPTH: usize = 0;
const NEAR: usize = 1;
const ACROSS: usize = 2;
const DOWN: usize = 3;
const COLOR: usize = 4;
const SHINE: usize = 8;
type Values = [f64; COUNT];

/// The four parts of a color, from the lowest one.
fn parts(color: u32) -> [f64; 4] {
    color.to_le_bytes().map(f64::from)
}

/// To a number with 16 bits after the point. What does not fit becomes the nearest one that does.
#[expect(clippy::cast_possible_truncation, reason = "`as` keeps it in range")]
fn fixed(value: f64) -> i32 {
    (value * 65536.0) as i32
}

/// The same, but what does not fit starts again, which changes nothing for sides that are powers of two.
#[expect(clippy::cast_possible_truncation, reason = "the highest bits are not wanted")]
fn turning(value: f64) -> i32 {
    ((value * 65536.0) as i64) as i32
}

/// The first point at or after this place, inside the limits.
#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "it is inside the limits")]
fn first_point(place: f64, limits: &Range<u32>) -> u32 {
    if place.is_nan() { limits.end } else { place.ceil().clamp(limits.start.into(), limits.end.into()) as u32 }
}

/// Multiplies two parts of colors, where 255 is all.
fn scaled(first: u32, second: u32) -> u32 {
    let product = first * second + 128;
    (product + (product >> 8)) >> 8
}

fn part(color: u32, index: u32) -> u32 {
    color >> (index * 8) & 0xFF
}

/// The color with each part changed, which must stay up to 255.
fn each_part(change: impl Fn(u32) -> u32) -> u32 {
    change(0) | change(1) << 8 | change(2) << 16
}

fn is_finite(corner: &Corner) -> bool {
    [corner.x, corner.y, corner.z, corner.near, corner.u, corner.v].iter().all(|value| value.is_finite())
}

impl<P: Point, A: Arithmetic> Painter<P, A> {
    /// The parts of a corner that change along the triangle, for a texture of this size.
    #[inline(always)]
    fn values(corner: &Corner, color: &Corner, texture: Option<&Texture>, is_deep: bool) -> Values {
        let near = if is_deep { f64::from(corner.near) } else { 1.0 };
        let (width, height) = texture.map_or((1, 1), |texture| (texture.width, texture.height));
        let mut values = [0.0; COUNT];
        values[DEPTH] = f64::from(corner.z);
        values[NEAR] = near;
        values[ACROSS] = f64::from(corner.u) * f64::from(width) * near;
        values[DOWN] = f64::from(corner.v) * f64::from(height) * near;
        values[COLOR..COLOR + 4].copy_from_slice(&parts(color.color));
        values[SHINE..SHINE + 4].copy_from_slice(&parts(color.shine));
        values
    }

    /// Draws a triangle. It is always part of who calls it, which may be made for a newer processor. A point is in it when its corner is, and the sides at the left and at the top belong to it.
    #[inline(always)]
    pub fn triangle<C: Canvas<Point = P>>(
        &mut self,
        canvas: &mut C,
        limits: &Limits,
        corners: [&Corner; 3],
        texture: Option<&Texture>,
        style: &Style,
    ) -> Result<(), C::Error> {
        if !corners.iter().all(|corner| is_finite(corner)) {
            return Ok(());
        }
        let place = |corner: &Corner| (f64::from(corner.x), f64::from(corner.y));
        let [(x0, y0), (x1, y1), (x2, y2)] = corners.map(place);
        let area = (x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0);
        // The screen goes down, so a positive area turns as a clock.
        if area == 0.0 || (style.hidden == 2 && area > 0.0) || (style.hidden == 3 && area < 0.0) {
            return Ok(());
        }
        let mut order = [(x0, y0), (x1, y1), (x2, y2)];
        order.sort_by(|first, second| first.1.total_cmp(&second.1));
        let [top, middle, bottom] = order;
        let rows = first_point(top.1, &limits.y)..first_point(bottom.1, &limits.y);
        if rows.is_empty() {
            return Ok(());
        }
        // Where every corner is as far, the texture is not deep, and there is nothing to divide.
        let is_deep = style.is_deep
            && corners.iter().all(|corner| corner.near > 0.0)
            && corners.iter().any(|corner| corner.near.to_bits() != corners[0].near.to_bits());
        let values = corners
            .map(|corner| Self::values(corner, if style.is_flat { corners[0] } else { corner }, texture, is_deep));
        let is_even = style.is_flat
            || corners.iter().all(|corner| corner.color == corners[0].color && corner.shine == corners[0].shine);
        let paint = Paint::new(texture, style, is_deep, is_even.then_some((corners[0].color, corners[0].shine)));
        // How much each value changes from a point to the next one, to the right and down.
        let right: Values = std::array::from_fn(|at| {
            ((values[1][at] - values[0][at]) * (y2 - y0) - (values[2][at] - values[0][at]) * (y1 - y0)) / area
        });
        let down: Values = std::array::from_fn(|at| {
            ((values[2][at] - values[0][at]) * (x1 - x0) - (values[1][at] - values[0][at]) * (x2 - x0)) / area
        });

        let side = |from: (f64, f64), to: (f64, f64), y: f64| from.0 + (to.0 - from.0) * (y - from.1) / (to.1 - from.1);
        for row in rows {
            let y = f64::from(row);
            let long = side(top, bottom, y);
            let short = if y < middle.1 { side(top, middle, y) } else { side(middle, bottom, y) };
            let start = first_point(long.min(short), &limits.x);
            let end = first_point(long.max(short), &limits.x);
            if start < end {
                let at = |at: usize, x: u32| values[0][at] + right[at] * (f64::from(x) - x0) + down[at] * (y - y0);
                self.row(canvas, start, row, end - start, &at, &paint)?;
            }
        }
        Ok(())
    }

    /// Whether everything is drawn point by point, to compare it with the quick ways.
    #[cfg(test)]
    fn is_slow(&self) -> bool {
        self.is_slow
    }

    #[cfg(not(test))]
    #[expect(clippy::unused_self, reason = "only the tests have it")]
    fn is_slow(&self) -> bool {
        false
    }

    /// Draws a line, with all its points but the last one.
    pub fn line<C: Canvas<Point = P>>(
        &mut self,
        canvas: &mut C,
        limits: &Limits,
        corners: [&Corner; 2],
        texture: Option<&Texture>,
        style: &Style,
    ) -> Result<(), C::Error> {
        if !corners.iter().all(|corner| is_finite(corner)) {
            return Ok(());
        }
        let place = |corner: &Corner| (f64::from(corner.x), f64::from(corner.y));
        let [from, to] = corners.map(place);
        let longest = (to.0 - from.0).abs().max((to.1 - from.1).abs());
        let is_deep = style.is_deep && corners.iter().all(|corner| corner.near > 0.0);
        let [first, second] = corners
            .map(|corner| Self::values(corner, if style.is_flat { corners[0] } else { corner }, texture, is_deep));
        let paint = Paint::new(texture, style, is_deep, None);
        // Lines far longer than any screen are not worth following.
        const LONGEST: f64 = 8192.0;
        let count = first_point(longest.min(LONGEST), &(1..u32::MAX));
        if from.1.to_bits() == to.1.to_bits() && !self.is_slow() {
            // Along a row, which is drawn at once. Some games tell the depth of a whole picture with lines like these.
            let [x, y] = [from.0, from.1].map(|place| (place - 0.5).ceil());
            let before = f64::from(count - 1);
            let start = if to.0 < from.0 { x - before } else { x };
            let columns = first_point(start, &limits.x)..first_point(start + before + 1.0, &limits.x);
            let row = first_point(y, &(0..u32::MAX));
            if y >= 0.0 && limits.y.contains(&row) && !columns.is_empty() {
                // Negative to the left.
                let length = if to.0 < from.0 { -longest } else { longest.max(1.0) };
                let at = |at: usize, point: u32| first[at] + (second[at] - first[at]) * (f64::from(point) - x) / length;
                self.row(canvas, columns.start, row, columns.end - columns.start, &at, &paint)?;
            }
            return Ok(());
        }
        for step in 0..count {
            let done = if longest == 0.0 { 0.0 } else { f64::from(step) / longest };
            let near_point = |from: f64, to: f64, limits: &Range<u32>| {
                let place = from + (to - from) * done;
                let point = first_point(place - 0.5, &(0..u32::MAX));
                (place >= -0.5 && limits.contains(&point)).then_some(point)
            };
            let x = near_point(from.0, to.0, &limits.x);
            if let Some((x, y)) = x.zip(near_point(from.1, to.1, &limits.y)) {
                let values: Values = std::array::from_fn(|at| first[at] + (second[at] - first[at]) * done);
                self.row(canvas, x, y, 1, &|at, _| values[at], &paint)?;
            }
        }
        Ok(())
    }

    /// Draws some points of a row. `at` gives one of the values at a place of the row.
    #[inline(always)]
    fn row<C: Canvas<Point = P>>(
        &mut self,
        canvas: &mut C,
        x: u32,
        y: u32,
        width: u32,
        at: &impl Fn(usize, u32) -> f64,
        paint: &Paint,
    ) -> Result<(), C::Error> {
        self.colors.resize(width as usize, P::default());
        self.depths.resize(width as usize, 0);
        canvas.read(x, y, &mut self.colors)?;
        let has_depth = paint.style.depth.is_some();
        if has_depth {
            canvas.read_depth(x, y, &mut self.depths)?;
        }
        let quick = paint.quick.as_ref().filter(|_| !self.is_slow());
        let mut steps = Steps::new(x..x + width, at, paint);
        let mut drawn = Drawn::default();
        // Along this many points a deep texture seems flat, so that there is one division for all of them.
        let flat = if paint.is_deep { 16 } else { width };
        let place = |x: u32| paint.place(at(NEAR, x), [at(ACROSS, x), at(DOWN, x)]);
        let mut start = 0;
        let mut now = place(x);
        while start < width {
            let end = width.min(start + flat);
            let next = if paint.texture.is_some() { place(x + end) } else { now };
            steps.set_places(now, next, start..end, paint);
            let range = start as usize..end as usize;
            let points = (&mut self.colors[range.clone()], &mut self.depths[range]);
            let start_step = start.cast_signed();
            match quick {
                Some(quick) => quick.draw::<P, A>(&steps, start_step, points, &mut drawn),
                None => paint.draw(&steps, start_step, points, &mut drawn),
            }
            start = end;
            now = next;
        }
        if drawn.colors {
            canvas.write(x, y, &self.colors)?;
        }
        if drawn.depths && has_depth {
            canvas.write_depth(x, y, &self.depths)?;
        }
        Ok(())
    }
}

/// What changed in a row.
#[derive(Default)]
struct Drawn {
    colors: bool,
    depths: bool,
}

/// Everything about a triangle or a line that does not change from a point to another.
struct Paint<'a> {
    texture: Option<&'a Texture>,
    style: &'a Style,
    is_deep: bool,
    /// The color and the shine, where they are the same everywhere.
    even: Option<(u32, u32)>,
    /// The quick way to draw it, if there is one.
    quick: Option<Quick<'a>>,
}

impl<'a> Paint<'a> {
    fn new(texture: Option<&'a Texture>, style: &'a Style, is_deep: bool, even: Option<(u32, u32)>) -> Self {
        Self { texture, style, is_deep, even, quick: Quick::new(texture, style, even) }
    }

    /// The place in the texture, from the values that change evenly along the triangle.
    fn place(&self, near: f64, places: [f64; 2]) -> [f64; 2] {
        // Half a point back, for the mix of the nearest four.
        let back = if self.style.is_smooth { 0.5 } else { 0.0 };
        // It may be outside of the triangle, where a texture that is deep could be behind.
        places.map(|place| if self.is_deep { place / near.max(1e-9) - back } else { place - back })
    }

    /// Draws points in any style, from the given step of the row.
    fn draw<P: Point>(&self, steps: &Steps, start: i32, (colors, depths): (&mut [P], &mut [u16]), drawn: &mut Drawn) {
        let style = self.style;
        for (step, (color, depth)) in (start..).zip(colors.iter_mut().zip(depths)) {
            let new_depth = steps.depth(step);
            if style.depth.is_some_and(|compare| !compare.passes(new_depth, *depth)) {
                continue;
            }
            if let Some(new) = shade(steps, step, new_depth, *color, self.texture, style) {
                *color = new;
                drawn.colors = true;
                if style.writes_depth {
                    *depth = new_depth;
                    drawn.depths = true;
                }
            }
        }
    }
}

/// The values at the start of a row, and how much they change from each point to the next one, with 16 bits after the
/// point.
struct Steps {
    start: [i32; COUNT],
    step: [i32; COUNT],
}

impl Steps {
    #[inline(always)]
    fn new(row: Range<u32>, at: &impl Fn(usize, u32) -> f64, paint: &Paint) -> Self {
        let mut steps = Self { start: [0; COUNT], step: [0; COUNT] };
        let count = (row.end - row.start).cast_signed();
        let mut set = |index: usize, limit: f64, scale: f64| {
            let inside = |x: u32| fixed((at(index, x) * scale).clamp(0.0, limit));
            let (from, to) = (inside(row.start), inside(row.end));
            steps.start[index] = from;
            steps.step[index] = (to - from) / count;
        };
        // One bit less, so that it fits.
        set(DEPTH, 32767.5, 32767.5);
        if let Some((color, shine)) = paint.even {
            for (index, part) in (COLOR..).zip(color.to_le_bytes().into_iter().chain(shine.to_le_bytes())) {
                steps.start[index] = i32::from(part) << 16;
            }
        } else {
            let has_shine = paint.style.has_shine || paint.style.fog.is_some();
            for index in COLOR..if has_shine { COUNT } else { SHINE } {
                set(index, 255.0, 1.0);
            }
        }
        steps
    }

    /// The places in the texture along some steps of the row, from the ones at both ends.
    #[inline(always)]
    fn set_places(&mut self, from: [f64; 2], to: [f64; 2], steps: Range<u32>, paint: &Paint) {
        let count = f64::from(steps.end - steps.start);
        for (at, beyond) in [paint.style.beyond.0, paint.style.beyond.1].into_iter().enumerate() {
            let step = fixed((to[at] - from[at]) / count);
            let first = if beyond == Beyond::Again { turning(from[at]) } else { fixed(from[at]) };
            self.step[ACROSS + at] = step;
            self.start[ACROSS + at] = first.wrapping_sub(step.wrapping_mul(steps.start.cast_signed()));
        }
    }

    fn at(&self, index: usize, step: i32) -> i32 {
        self.start[index].wrapping_add(self.step[index].wrapping_mul(step))
    }

    fn depth(&self, step: i32) -> u16 {
        u16::try_from(self.at(DEPTH, step) >> 15).unwrap_or(u16::MAX)
    }

    /// A color, of the four values from `index`.
    fn color(&self, index: usize, step: i32) -> u32 {
        let part = |offset: usize| (self.at(index + offset, step) >> 16).cast_unsigned() & 0xFF;
        part(0) | part(1) << 8 | part(2) << 16 | part(3) << 24
    }
}

/// The styles that games use for almost everything, drawn with as few decisions for each point as we can. The result
/// is the same of `Paint::draw`.
struct Quick<'a> {
    points: &'a [u32],
    /// The sides of the texture, less one, and whether it starts again after them.
    across: (u32, bool),
    down: (u32, bool),
    is_smooth: bool,
    has_key: bool,
    /// The color that the one of the texture is multiplied by, if it is the same everywhere.
    tint: Option<u32>,
    /// Whether the color is only the one of the texture, multiplied by nothing.
    is_plain: bool,
    /// Whether how opaque a point is comes from the texture and from the color.
    opacity: (bool, bool),
    /// Points less opaque than this are not drawn.
    least_opaque: u32,
    /// How each point is mixed with the old one.
    blend: Option<(u32, u32)>,
    /// Points that are farther than the old ones are not drawn.
    has_depth: bool,
    /// Only points as far as the old ones are drawn: another layer over the same shape.
    is_layer: bool,
    writes_depth: bool,
    fog: Option<Fog>,
}

/// `D3DBLEND` for what is seen through as much as it is not opaque.
const SEE_THROUGH: (u32, u32) = (5, 6);
/// `D3DBLEND` for light over what is there: the old color multiplied by the new one.
const LIGHT: (u32, u32) = (1, 3);

impl<'a> Quick<'a> {
    fn new(texture: Option<&'a Texture>, style: &Style, even: Option<(u32, u32)>) -> Option<Self> {
        let is_product = |mix: Mix| mix.operation == 4 && matches!((mix.first, mix.second), (2, 0) | (0, 2));
        let opacity = match style.opacity {
            _ if texture.is_none() => (false, true),
            mix if is_product(mix) => (true, true),
            Mix { operation: 1, .. } | Mix { operation: 2, first: 0, .. } => (false, true),
            Mix { operation: 2, first: 2, .. } => (true, false),
            _ => return None,
        };
        let least_opaque = match style.opaque {
            None | Some((Compare::ALWAYS, _)) => 0,
            Some((Compare(5), limit)) => u32::from(limit) + 1,
            Some((Compare(7), limit)) => limit.into(),
            _ => return None,
        };
        let (has_depth, is_layer) = match style.depth {
            None | Some(Compare::ALWAYS) => (false, false),
            Some(Compare(3)) => (true, true),
            Some(Compare(4)) => (true, false),
            _ => return None,
        };
        let has_shine = style.has_shine && even.is_none_or(|(_, shine)| shine & 0xFF_FFFF != 0);
        let is_plain = texture.is_some() && matches!(style.color, Mix { operation: 2, first: 2, .. });
        if (texture.is_some() && !is_plain && !is_product(style.color)) || has_shine {
            return None;
        }
        // Without a texture, it is the same as a white one.
        let (points, width, height): (&[u32], _, _) =
            texture.map_or((&[u32::MAX], 1, 1), |texture| (&texture.points, texture.width, texture.height));
        if width == 0 || height == 0 || points.len() < width as usize * height as usize {
            return None;
        }
        // All of the new one and nothing of the old one is no mix.
        let blend = style.blend.filter(|&kinds| kinds != (2, 1));
        let blend = blend.map(|kinds| if kinds.0 == 12 { SEE_THROUGH } else { kinds });
        // Where the color of the corners changes nothing, any one will do, and one that is the same everywhere is quick.
        let is_untinted = is_plain && least_opaque == 0 && blend.is_none_or(|kinds| kinds == LIGHT);
        let side = |side: u32, beyond| (side - 1, beyond == Beyond::Again && side.is_power_of_two());
        Some(Self {
            points,
            across: side(width, style.beyond.0),
            down: side(height, style.beyond.1),
            is_smooth: style.is_smooth && texture.is_some(),
            has_key: style.has_key && texture.is_some(),
            tint: if is_untinted { Some(u32::MAX) } else { even.map(|(color, _)| color) },
            is_plain,
            opacity,
            least_opaque,
            blend,
            has_depth,
            is_layer,
            writes_depth: style.writes_depth,
            fog: style.fog,
        })
    }

    #[inline(always)]
    fn draw<P: Point, A: Arithmetic>(
        &self,
        steps: &Steps,
        start: i32,
        points: (&mut [P], &mut [u16]),
        drawn: &mut Drawn,
    ) {
        // With textures that start again on both sides, there is less to do.
        match (self.is_smooth, self.across.1 && self.down.1) {
            (false, false) => self.draw_as::<P, A, false, false>(steps, start, points, drawn),
            (false, true) => self.draw_as::<P, A, false, true>(steps, start, points, drawn),
            (true, false) => self.draw_as::<P, A, true, false>(steps, start, points, drawn),
            (true, true) => self.draw_as::<P, A, true, true>(steps, start, points, drawn),
        }
    }

    #[inline(always)]
    fn draw_as<P: Point, A: Arithmetic, const SMOOTH: bool, const AGAIN: bool>(
        &self,
        steps: &Steps,
        start: i32,
        (colors, depths): (&mut [P], &mut [u16]),
        drawn: &mut Drawn,
    ) {
        let inside = |place: i32, (last, again): (u32, bool)| {
            if AGAIN || again { place.cast_unsigned() & last } else { u32::try_from(place).unwrap_or(0).min(last) }
        };
        let point = |x: u32, y: u32| self.points.get((y * (self.across.0 + 1) + x) as usize).copied().unwrap_or(0);
        let (mut x, mut y, mut z) = (steps.at(ACROSS, start), steps.at(DOWN, start), steps.at(DEPTH, start));
        for (step, (color, depth)) in (start..).zip(colors.iter_mut().zip(depths)) {
            let (across, down) = (x, y);
            let new_depth = u16::try_from(z >> 15).unwrap_or(u16::MAX);
            x = x.wrapping_add(steps.step[ACROSS]);
            y = y.wrapping_add(steps.step[DOWN]);
            z = z.wrapping_add(steps.step[DEPTH]);
            if self.has_depth && (new_depth > *depth || self.is_layer && new_depth != *depth) {
                continue;
            }
            let (left, top) = (inside(across >> 16, self.across), inside(down >> 16, self.down));
            let from = if SMOOTH {
                let (right, bottom) = (inside((across >> 16) + 1, self.across), inside((down >> 16) + 1, self.down));
                let four = [point(left, top), point(right, top), point(left, bottom), point(right, bottom)];
                smooth::<A>(four, across, down, self.has_key)
            } else {
                point(left, top)
            };
            if self.has_key && from == 0 {
                continue;
            }
            let tint = self.tint.unwrap_or_else(|| steps.color(COLOR, step));
            let opaque = match self.opacity {
                (true, true) => scaled(from >> 24, tint >> 24),
                (true, false) => from >> 24,
                _ => tint >> 24,
            };
            if opaque < self.least_opaque {
                continue;
            }
            drawn.colors = true;
            if self.writes_depth {
                *depth = new_depth;
                drawn.depths = true;
            }
            let is_seen_through = self.blend == Some(SEE_THROUGH);
            if is_seen_through && opaque == 0 {
                continue;
            }
            let new = if self.is_plain || tint & 0xFF_FFFF == 0xFF_FFFF {
                from & 0xFF_FFFF
            } else {
                A::product(from, tint) & 0xFF_FFFF
            };
            let new = self.fog.map_or(new, |fog| through_fog::<A>(fog, new, steps, step, new_depth));
            *color = P::narrow(match self.blend {
                None => new,
                Some(LIGHT) => A::product(new, color.wide()) & 0xFF_FFFF,
                Some(_) if is_seen_through && opaque == 255 => new,
                Some(kinds) => blend::<A>(opaque << 24 | new, color.wide(), kinds),
            });
        }
    }
}

impl Texture {
    fn point(&self, x: i32, y: i32, beyond: (Beyond, Beyond)) -> u32 {
        let inside = |place: i32, side: u32, beyond| {
            if beyond == Beyond::Again && side.is_power_of_two() {
                place.cast_unsigned() & (side - 1)
            } else {
                u32::try_from(place).unwrap_or(0).min(side - 1)
            }
        };
        let (x, y) = (inside(x, self.width, beyond.0), inside(y, self.height, beyond.1));
        self.points.get((y * self.width + x) as usize).copied().unwrap_or(0)
    }

    /// The color at a place with 16 bits after the point.
    fn color(&self, x: i32, y: i32, style: &Style) -> u32 {
        let (left, top) = (x >> 16, y >> 16);
        if !style.is_smooth {
            return self.point(left, top, style.beyond);
        }
        let four = [(left, top), (left + 1, top), (left, top + 1), (left + 1, top + 1)];
        smooth::<Plain>(four.map(|(x, y)| self.point(x, y, style.beyond)), x, y, style.has_key)
    }
}

/// The color among four points of a texture, by the part after the point of the place. With a color that is not drawn,
/// which is zero, the nearest one decides.
#[inline(always)]
fn smooth<A: Arithmetic>(mut four: [u32; 4], x: i32, y: i32, has_key: bool) -> u32 {
    let (across, down) = ((x >> 8 & 0xFF).cast_unsigned(), (y >> 8 & 0xFF).cast_unsigned());
    if has_key && four.contains(&0) {
        let nearest = four[usize::from(across >= 128) + 2 * usize::from(down >= 128)];
        if nearest == 0 {
            return 0;
        }
        // Points that are not drawn would darken the others.
        four = four.map(|point| if point == 0 { nearest } else { point });
    }
    let last = (across * down) >> 8;
    A::mixed(four, [256 + last - across - down, across - last, down - last, last])
}

/// The new color of a point, or nothing if it stays as it is.
fn shade<P: Point>(
    steps: &Steps,
    step: i32,
    depth: u16,
    old: P,
    texture: Option<&Texture>,
    style: &Style,
) -> Option<P> {
    let color = steps.color(COLOR, step);
    let mut result = match texture {
        None => color,
        Some(texture) => {
            let from = texture.color(steps.at(ACROSS, step), steps.at(DOWN, step), style);
            if style.has_key && from == 0 {
                return None;
            }
            mix(color, from, style)
        }
    };
    if let Some((compare, limit)) = style.opaque
        && compare != Compare::ALWAYS
        && !compare.passes(result >> 24, limit.into())
    {
        return None;
    }
    if style.has_shine {
        let shine = steps.color(SHINE, step);
        if shine & 0xFF_FFFF != 0 {
            result = result & 0xFF00_0000 | each_part(|index| (part(result, index) + part(shine, index)).min(255));
        }
    }
    if let Some(fog) = style.fog {
        result = result & 0xFF00_0000 | through_fog::<Plain>(fog, result, steps, step, depth);
    }
    Some(P::narrow(style.blend.map_or(result, |kinds| blend::<Plain>(result, old.wide(), kinds))))
}

/// The color of a point behind the fog.
#[inline(always)]
fn through_fog<A: Arithmetic>(fog: Fog, color: u32, steps: &Steps, step: i32, depth: u16) -> u32 {
    let clear = match fog.depth {
        Some((start, end)) => clearness(depth, start, end),
        None => (steps.at(SHINE + 3, step) >> 16).cast_unsigned() & 0xFF,
    };
    A::between(fog.color, color, clear + (clear >> 7)) & 0xFF_FFFF
}

/// How much is seen at a depth, up to 255, with fog that starts at one and hides everything at another.
#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "`as` keeps it in range")]
fn clearness(depth: u16, start: f32, end: f32) -> u32 {
    if end <= start {
        return 255;
    }
    ((end - f32::from(depth) / 65535.0) / (end - start) * 255.0).clamp(0.0, 255.0) as u32
}

/// The color of the vertices with the one of the texture.
fn mix(color: u32, texture: u32, style: &Style) -> u32 {
    let choose = |argument: u32| match argument {
        2 => texture,
        3 => style.factor,
        _ => color,
    };
    let operate = |mix: Mix, index: u32| {
        let (first, second) = (part(choose(mix.first), index), part(choose(mix.second), index));
        match mix.operation {
            1 => part(color, index),
            3 => second,
            4 => scaled(first, second),
            5 => (scaled(first, second) * 2).min(255),
            6 => (scaled(first, second) * 4).min(255),
            7 => (first + second).min(255),
            kind @ (12 | 13) => {
                let opaque = if kind == 12 { color } else { texture } >> 24;
                scaled(first, opaque) + scaled(second, 255 - opaque)
            }
            _ => first,
        }
    };
    // Most of what games draw.
    const MULTIPLIED: Mix = Mix { operation: 4, first: 2, second: 0 };
    let opacity = operate(style.opacity, 3) << 24;
    if style.color == MULTIPLIED && color & 0xFF_FFFF == 0xFF_FFFF {
        return opacity | texture & 0xFF_FFFF;
    }
    opacity | each_part(|index| operate(style.color, index).min(255))
}

/// The new color over the old one, each multiplied by what the game chose: `D3DBLEND`.
#[inline(always)]
fn blend<A: Arithmetic>(new: u32, old: u32, (source, target): (u32, u32)) -> u32 {
    let opaque = new >> 24;
    // Two of them choose for both.
    let (source, target) = match source {
        12 => (5, 6),
        13 => (6, 5),
        _ => (source, target),
    };
    if (source, target) == SEE_THROUGH {
        return A::between(old, new, opaque + (opaque >> 7)) & 0xFF_FFFF;
    }
    if (source, target) == LIGHT {
        return A::product(old, new) & 0xFF_FFFF;
    }
    each_part(|index| {
        let (new, old) = (part(new, index), part(old, index));
        // The screen is always opaque.
        let factor = |kind| match kind {
            1 | 8 | 11 => 0,
            3 => new,
            4 => 255 - new,
            5 => opaque,
            6 => 255 - opaque,
            9 => old,
            10 => 255 - old,
            _ => 255,
        };
        (scaled(new, factor(source)) + scaled(old, factor(target))).min(255)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDE: u32 = 16;

    struct Page {
        colors: Vec<u16>,
        depths: Vec<u16>,
    }

    impl Page {
        fn new() -> Self {
            Self { colors: vec![0; (SIDE * SIDE) as usize], depths: vec![u16::MAX; (SIDE * SIDE) as usize] }
        }

        fn at(&self, x: u32, y: u32) -> u16 {
            self.colors[(y * SIDE + x) as usize]
        }

        fn count(&self) -> usize {
            self.colors.iter().filter(|&&color| color != 0).count()
        }
    }

    fn range(x: u32, y: u32, count: usize) -> Range<usize> {
        let start = (y * SIDE + x) as usize;
        start..start + count
    }

    impl Canvas for Page {
        type Error = ();
        type Point = u16;
        fn read(&mut self, x: u32, y: u32, row: &mut [u16]) -> Result<(), ()> {
            row.copy_from_slice(&self.colors[range(x, y, row.len())]);
            Ok(())
        }
        fn write(&mut self, x: u32, y: u32, row: &[u16]) -> Result<(), ()> {
            self.colors[range(x, y, row.len())].copy_from_slice(row);
            Ok(())
        }
        fn read_depth(&mut self, x: u32, y: u32, row: &mut [u16]) -> Result<(), ()> {
            row.copy_from_slice(&self.depths[range(x, y, row.len())]);
            Ok(())
        }
        fn write_depth(&mut self, x: u32, y: u32, row: &[u16]) -> Result<(), ()> {
            self.depths[range(x, y, row.len())].copy_from_slice(row);
            Ok(())
        }
    }

    const PLAIN: Style = Style {
        depth: None,
        writes_depth: false,
        opaque: None,
        blend: None,
        color: Mix { operation: 4, first: 2, second: 0 },
        opacity: Mix { operation: 4, first: 2, second: 0 },
        factor: 0,
        beyond: (Beyond::Again, Beyond::Again),
        is_smooth: false,
        has_key: false,
        has_shine: false,
        is_flat: false,
        is_deep: true,
        hidden: 1,
        fog: None,
    };

    fn limits() -> Limits {
        Limits { x: 0..SIDE, y: 0..SIDE }
    }

    /// A square of two triangles, from one place to another, with the whole texture.
    fn square(
        page: &mut Page,
        from: f32,
        to: f32,
        change: impl Fn(&mut Corner),
        texture: Option<&Texture>,
        style: &Style,
    ) {
        let corners = [(from, from), (to, from), (from, to), (to, to)].map(|(x, y)| {
            let part = |place: f32| (place - from) / (to - from);
            let mut corner = Corner { x, y, near: 1.0, color: u32::MAX, u: part(x), v: part(y), ..Corner::default() };
            change(&mut corner);
            corner
        });
        let mut painter = Painter::<_, Plain>::default();
        for triangle in [[0, 1, 2], [2, 1, 3]] {
            painter.triangle(page, &limits(), triangle.map(|at| &corners[at]), texture, style).expect("inside");
        }
    }

    /// Two by two: red, green, blue and white.
    fn colors() -> Texture {
        Texture { width: 2, height: 2, points: vec![0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0xFFFF_FFFF] }
    }

    #[test]
    fn the_quick_way_draws_the_same_as_the_other_one() {
        // Colors that change, with parts that are seen through and one that is not drawn.
        let points = (0..64_u32).map(|at| if at % 7 == 0 { 0 } else { at.wrapping_mul(0x0935_3B17) | 0x0100_0000 });
        let texture = Texture { width: 8, height: 8, points: points.collect() };
        let choices = |number: u32, count: u32| {
            (0..count).scan(number, |left, _| {
                let bit = *left % 2 == 1;
                *left /= 2;
                Some(bit)
            })
        };
        for number in 0..8192 {
            let [
                is_smooth,
                has_key,
                has_depth,
                is_even,
                is_deep,
                ends,
                has_limit,
                has_opacity,
                first,
                second,
                is_plain,
                is_layer,
                has_fog,
            ] = choices(number, 13).collect::<Vec<_>>()[..]
            else {
                unreachable!("thirteen choices")
            };
            let blends = [
                if has_fog { Some((2, 1)) } else { None },
                Some((5, 6)),
                Some((5, 2)),
                Some(if is_layer { (1, 3) } else { (12, 1) }),
            ];
            let blend = blends[usize::from(first) + 2 * usize::from(second)];
            let style = Style {
                depth: has_depth.then_some(Compare(if is_layer { 3 } else { 4 })),
                writes_depth: true,
                color: if is_plain { Mix { operation: 2, first: 2, second: 0 } } else { PLAIN.color },
                opaque: has_limit.then_some((Compare(5), 60)),
                blend,
                opacity: if has_opacity { PLAIN.opacity } else { Mix { operation: 2, first: 2, second: 0 } },
                beyond: (if ends { Beyond::Last } else { Beyond::Again }, Beyond::Again),
                is_smooth,
                has_key,
                fog: has_fog.then_some(Fog { color: 0x20_80C0, depth: is_plain.then_some((0.3, 0.8)) }),
                ..PLAIN
            };
            let corners = [(-3.0, 1.0, 0.9), (14.5, 3.0, 0.2), (4.0, 15.5, 0.5)].map(|(x, y, z)| Corner {
                x,
                y,
                z,
                near: if is_deep { 1.0 - z } else { 1.0 },
                color: if is_even { 0xC0FF_8040 } else { 0xFF00_0000 | (z * 65535.0).to_bits() },
                shine: if is_even { 0x9000_0000 } else { x.to_bits() & 0xFF00_0000 },
                u: x / 9.0,
                v: y / 5.0,
            });
            let draw = |is_quick: bool| {
                let mut page = Page::new();
                page.colors.iter_mut().zip(0_u16..).for_each(|(color, at)| *color = at.wrapping_mul(771));
                page.depths.fill(0x9000);
                let [first, second, third] = &corners;
                let mut painter = Painter { is_slow: !is_quick, ..Painter::<_, Plain>::default() };
                if is_layer {
                    // The same shape is already there, but for some points.
                    let below = Style { depth: Some(Compare::ALWAYS), writes_depth: true, ..PLAIN };
                    painter.triangle(&mut page, &limits(), [first, second, third], None, &below).expect("inside");
                    page.depths.iter_mut().step_by(3).for_each(|depth| *depth ^= 1);
                }
                painter.triangle(&mut page, &limits(), [first, second, third], Some(&texture), &style).expect("inside");
                (page.colors, page.depths)
            };
            assert!(draw(true) == draw(false), "{style:?}");
        }
    }

    #[test]
    fn two_triangles_share_a_side_without_a_gap_or_a_point_drawn_twice() {
        let mut page = Page::new();
        let half = Style { blend: Some((5, 2)), ..PLAIN };
        square(&mut page, 2.0, 10.0, |corner| corner.color = 0x40FF_FFFF, None, &half);
        assert_eq!(page.count(), 64);
        let first = page.at(2, 2);
        assert!((2..10).all(|y| (2..10).all(|x| page.at(x, y) == first)));
        // Only what is inside of the limits.
        let mut page = Page::new();
        square(&mut page, -100.0, 5.0, |_| (), None, &PLAIN);
        assert_eq!(page.count(), 25);
        square(&mut page, -1e30, 1e30, |_| (), None, &PLAIN);
        square(&mut page, f32::NAN, 5.0, |_| (), None, &PLAIN);
    }

    #[test]
    fn only_the_side_that_the_game_wants_is_drawn() {
        for (hidden, count) in [(1, 64), (2, 0), (3, 64)] {
            let mut page = Page::new();
            square(&mut page, 0.0, 8.0, |_| (), None, &Style { hidden, ..PLAIN });
            assert_eq!(page.count(), count, "{hidden}");
        }
    }

    #[test]
    fn textures_are_stretched_and_start_again_or_go_on() {
        let mut page = Page::new();
        square(&mut page, 0.0, 4.0, |_| (), Some(&colors()), &PLAIN);
        let row = |page: &Page, y| [0, 1, 2, 3].map(|x| page.at(x, y));
        assert_eq!(row(&page, 1), [0xF800, 0xF800, 0x07E0, 0x07E0]);
        assert_eq!(row(&page, 2), [0x001F, 0x001F, 0xFFFF, 0xFFFF]);
        let twice = |corner: &mut Corner| (corner.u, corner.v) = (corner.u * 2.0, corner.v * 2.0);
        square(&mut page, 0.0, 4.0, twice, Some(&colors()), &PLAIN);
        assert_eq!(row(&page, 0), [0xF800, 0x07E0, 0xF800, 0x07E0]);
        let last = Style { beyond: (Beyond::Last, Beyond::Last), ..PLAIN };
        square(&mut page, 0.0, 4.0, twice, Some(&colors()), &last);
        assert_eq!(row(&page, 0), [0xF800, 0x07E0, 0x07E0, 0x07E0]);
    }

    #[test]
    fn the_mix_of_the_nearest_points_is_between_them() {
        let two = Texture { width: 2, height: 1, points: vec![0xFF00_0000, 0xFFFF_FFFF] };
        let style = Style { is_smooth: true, beyond: (Beyond::Last, Beyond::Last), ..PLAIN };
        let mut page = Page::new();
        square(&mut page, 0.0, 16.0, |_| (), Some(&two), &style);
        let row: Vec<u16> = (0..16).map(|x| page.at(x, 3) & 0x1F).collect();
        assert!(row.is_sorted() && row[0] == 0 && row[15] == 31 && (12..=18).contains(&row[8]), "{row:?}");
    }

    #[test]
    fn far_parts_of_a_deep_texture_are_smaller() {
        let mut page = Page::new();
        // The right side is three times as far.
        let far = |corner: &mut Corner| {
            if corner.x > 0.0 {
                corner.near = 1.0 / 3.0;
            }
        };
        let two = Texture { width: 2, height: 1, points: vec![0xFFFF_0000, 0xFF00_FF00] };
        square(&mut page, 0.0, 16.0, far, Some(&two), &PLAIN);
        // The middle of the texture is at three quarters of the way.
        assert_eq!((page.at(11, 5), page.at(13, 5)), (0xF800, 0x07E0));
        square(&mut page, 0.0, 16.0, far, Some(&two), &Style { is_deep: false, ..PLAIN });
        assert_eq!((page.at(7, 5), page.at(8, 5)), (0xF800, 0x07E0));
    }

    #[test]
    fn what_is_behind_is_not_drawn_and_depth_is_kept_only_if_asked() {
        let deep = Style { depth: Some(Compare(4)), writes_depth: true, ..PLAIN };
        let mut page = Page::new();
        let draw = |page: &mut Page, z: f32, color: u32, style: &Style| {
            square(page, 0.0, 4.0, |corner| (corner.z, corner.color) = (z, color), None, style);
            page.at(1, 1)
        };
        assert_eq!(draw(&mut page, 0.5, 0xFFFF_0000, &deep), 0xF800);
        assert_eq!(draw(&mut page, 0.6, 0xFF00_FF00, &deep), 0xF800);
        assert_eq!(draw(&mut page, 0.4, 0xFF00_FF00, &Style { writes_depth: false, ..deep }), 0x07E0);
        assert_eq!(draw(&mut page, 0.45, 0xFF00_00FF, &deep), 0x001F);
        assert!((29_480..29_500).contains(&page.depths[0]));
        assert_eq!(draw(&mut page, 1.0, 0xFFFF_0000, &PLAIN), 0xF800);
        // The farthest is as far as what was cleared.
        let mut page = Page::new();
        assert_eq!(draw(&mut page, 1.0, 0xFFFF_0000, &deep), 0xF800);
    }

    #[test]
    fn points_with_the_key_or_not_opaque_enough_are_left_out() {
        let mut points = colors();
        points.points[0] = 0;
        points.points[1] = 0x2000_FF00;
        for (style, count) in [
            (PLAIN, 12),
            (Style { has_key: true, ..PLAIN }, 12),
            (Style { opaque: Some((Compare(7), 0x40)), ..PLAIN }, 8),
            (Style { has_key: true, is_smooth: true, beyond: (Beyond::Last, Beyond::Last), ..PLAIN }, 12),
        ] {
            let mut page = Page::new();
            square(&mut page, 0.0, 4.0, |_| (), Some(&points), &style);
            assert_eq!(page.count(), count, "{style:?}");
        }
    }

    #[test]
    fn colors_are_blended_with_what_was_there() {
        for (kinds, color, expected) in [
            ((5, 6), 0x80FF_FFFF, 0x0010),
            ((2, 2), 0xFF00_0008, 0x0001),
            ((1, 3), 0xFF00_0000, 0x0000),
            ((1, 2), 0xFFFF_FFFF, 0x0000),
            ((12, 1), 0xFFFF_FFFF, 0x001F),
        ] {
            let mut page = Page::new();
            square(&mut page, 0.0, 4.0, |corner| corner.color = color, None, &Style { blend: Some(kinds), ..PLAIN });
            assert_eq!(page.at(1, 1) & 0x1F, expected, "{kinds:?}");
        }
    }

    #[test]
    fn fog_hides_what_is_far() {
        let fog = Fog { color: 0x00FF_0000, depth: Some((0.5, 1.0)) };
        let style = Style { fog: Some(fog), ..PLAIN };
        let mut page = Page::new();
        for (z, expected) in [(0.2, 0xFFFF), (1.0, 0xF800)] {
            square(&mut page, 0.0, 4.0, |corner| corner.z = z, None, &style);
            assert_eq!(page.at(1, 1), expected);
        }
        // By the corners.
        let style = Style { fog: Some(Fog { depth: None, ..fog }), ..PLAIN };
        square(&mut page, 0.0, 4.0, |corner| corner.shine = 0xFF00_0000, None, &style);
        assert_eq!(page.at(1, 1), 0xFFFF);
        square(&mut page, 0.0, 4.0, |_| (), None, &style);
        assert_eq!(page.at(1, 1), 0xF800);
    }

    #[test]
    fn colors_change_along_a_triangle_unless_it_is_flat() {
        let blue = |corner: &mut Corner| corner.color = if corner.x > 0.0 { 0xFF00_00FF } else { 0xFF00_0000 };
        let mut page = Page::new();
        square(&mut page, 0.0, 16.0, blue, None, &PLAIN);
        let row: Vec<u16> = (0..16).map(|x| page.at(x, 9)).collect();
        assert!(row.is_sorted() && row[0] == 0 && row[15] >= 28, "{row:?}");
        square(&mut page, 0.0, 16.0, blue, None, &Style { is_flat: true, ..PLAIN });
        assert_eq!(page.count(), 0);
        let shine = Style { has_shine: true, ..PLAIN };
        square(&mut page, 0.0, 16.0, |corner| (corner.color, corner.shine) = (0xFF00_0000, 0xFF), None, &shine);
        assert_eq!(page.at(4, 4), 0x001F);
    }

    #[test]
    fn lines_have_all_their_points_but_the_last_one() {
        let mut page = Page::new();
        let corner = |x, y| Corner { x, y, near: 1.0, color: u32::MAX, ..Corner::default() };
        let mut painter = Painter::<_, Plain>::default();
        painter.line(&mut page, &limits(), [&corner(2.0, 3.0), &corner(6.0, 3.0)], None, &PLAIN).expect("inside");
        assert_eq!((page.count(), page.at(2, 3), page.at(6, 3)), (4, 0xFFFF, 0));
        painter.line(&mut page, &limits(), [&corner(-9.0, -9.0), &corner(90.0, 90.0)], None, &PLAIN).expect("inside");
        assert_eq!((page.count(), page.at(0, 0), page.at(15, 15)), (19, 0xFFFF, 0xFFFF));
        painter.line(&mut page, &limits(), [&corner(9.0, 0.0), &corner(9.0, 0.0)], None, &PLAIN).expect("inside");
        assert_eq!(page.at(9, 0), 0xFFFF);
    }

    #[test]
    fn a_line_along_a_row_is_the_same_as_its_points_one_by_one() {
        let style = Style { depth: Some(Compare(4)), writes_depth: true, is_deep: false, ..PLAIN };
        for (from, to, y) in [(2.0, 9.0, 3.0), (9.0, 2.0, 3.4), (-5.3, 30.0, 0.0), (12.7, 3.2, 14.6), (5.0, 5.0, 5.0)] {
            let corner = |x: f32, z, color| Corner { x, y, z, near: 1.0, color, ..Corner::default() };
            let corners = [&corner(from, 0.25, 0xFF20_4060), &corner(to, 0.5, 0xFFE0_C0A0)];
            let draw = |is_slow: bool| {
                let mut page = Page::new();
                let mut painter = Painter { is_slow, ..Painter::<_, Plain>::default() };
                painter.line(&mut page, &limits(), corners, None, &style).expect("inside");
                page
            };
            let (quick, slow) = (draw(false), draw(true));
            for (at, (first, second)) in quick.colors.iter().zip(&slow.colors).enumerate() {
                assert_eq!(*first == 0, *second == 0, "{from} to {to}, {y}: point {at}");
            }
            // Each point is counted from the start of the row, which may differ by the last bit.
            let far = quick.depths.iter().zip(&slow.depths).map(|(first, second)| first.abs_diff(*second)).max();
            assert!(far <= Some(1), "{from} to {to}: {far:?}");
        }
        let nowhere = Corner { x: 1.0, y: 40.0, ..Corner::default() };
        let mut page = Page::new();
        let end = Corner { x: 9.0, ..nowhere };
        Painter::<_, Plain>::default().line(&mut page, &limits(), [&nowhere, &end], None, &PLAIN).expect("inside");
        assert_eq!(page.count(), 0);
    }
}
