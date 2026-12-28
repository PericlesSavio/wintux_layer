//! OpenGL 1.1, as games of the time used it: what they choose, the shapes that they give corner by corner, and their
//! textures. It gives back what is to be painted, with the names and the numbers of Direct3D, as `raster` wants.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::matrix::{self, Matrix};
use crate::place::{Spot, View};
use crate::raster::{Beyond, Compare, Corner, Fog, Mix, Style, Texture};

// What games turn on and off.
const CULL_FACE: u32 = 0x0B44;
const FOG: u32 = 0x0B60;
const DEPTH_TEST: u32 = 0x0B71;
const ALPHA_TEST: u32 = 0x0BC0;
const BLEND: u32 = 0x0BE2;
const SCISSOR_TEST: u32 = 0x0C11;
const TEXTURE_2D: u32 = 0x0DE1;
const POLYGON_OFFSET_FILL: u32 = 0x8037;
/// `GL_DITHER`, `GL_NORMALIZE`, `GL_POINT_SMOOTH`, `GL_LINE_SMOOTH` and `GL_POLYGON_SMOOTH`: with or without them, the
/// picture is almost the same.
const SMALL_THINGS: [u32; 5] = [0x0BD0, 0x0BA1, 0x0B10, 0x0B20, 0x0B41];

// The errors.
const INVALID_ENUM: u32 = 0x0500;
const INVALID_VALUE: u32 = 0x0501;
const INVALID_OPERATION: u32 = 0x0502;
const STACK_OVERFLOW: u32 = 0x0503;
const STACK_UNDERFLOW: u32 = 0x0504;

/// The largest side of a texture.
pub const MAX_SIDE: u32 = 2048;
/// How deep the stacks go.
const DEEPEST: usize = 64;

/// The shapes, as `D3DPRIMITIVETYPE`.
const LINE_STRIP: u32 = 3;
const TRIANGLES: u32 = 4;
const TRIANGLE_STRIP: u32 = 5;
const TRIANGLE_FAN: u32 = 6;

/// A part of the screen: its corner, from the top, and its size.
pub type Part = [i32; 4];

/// Something to paint.
pub struct Batch {
    /// `D3DPRIMITIVETYPE`: points, lines or triangles, one after the other.
    pub kind: u32,
    pub corners: Vec<Corner>,
    pub texture: Option<Arc<Texture>>,
    pub style: Style,
    /// Nothing is drawn outside of it.
    pub part: Part,
}

impl Batch {
    fn is_like(&self, other: &Self) -> bool {
        let is_same_texture = match (&self.texture, &other.texture) {
            (None, None) => true,
            (Some(one), Some(other)) => Arc::ptr_eq(one, other),
            _ => false,
        };
        is_same_texture && self.kind == other.kind && self.part == other.part && self.style == other.style
    }
}

/// The parts of a texture that its format has. The others are as if it was white and opaque.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Base {
    Opacity,
    Light,
    LightOpacity,
    Intensity,
    Color,
    ColorOpacity,
}

impl Base {
    /// By `internalformat`, with the ones that say how many bits, which are only a wish.
    fn new(format: u32) -> Option<Self> {
        Some(match format {
            0x1906 | 0x803B..=0x803E => Self::Opacity,
            1 | 0x1909 | 0x803F..=0x8042 => Self::Light,
            2 | 0x190A | 0x8043..=0x8048 => Self::LightOpacity,
            0x8049..=0x804D => Self::Intensity,
            3 | 0x1907 | 0x2A10 | 0x804F..=0x8054 => Self::Color,
            4 | 0x1908 | 0x8055..=0x805B => Self::ColorOpacity,
            _ => return None,
        })
    }

    fn keep(self, [red, green, blue, opacity]: [u8; 4]) -> u32 {
        let [red, green, blue, opacity] = match self {
            Self::Opacity => [255, 255, 255, opacity],
            Self::Light => [red, red, red, 255],
            Self::LightOpacity => [red, red, red, opacity],
            Self::Intensity => [red; 4],
            Self::Color => [red, green, blue, 255],
            Self::ColorOpacity => [red, green, blue, opacity],
        };
        u32::from_le_bytes([blue, green, red, opacity])
    }

    fn has_opacity(self) -> bool {
        !matches!(self, Self::Light | Self::Color)
    }
}

/// How the points of a picture are in the memory of the game, by `format` and `type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Points {
    format: u32,
    bytes: usize,
}

impl Points {
    /// Only the ones of one byte for each part.
    #[must_use]
    pub fn new(format: u32, kind: u32) -> Option<Self> {
        const UNSIGNED_BYTE: u32 = 0x1401;
        let bytes = match format {
            0x1903 | 0x1906 | 0x1909 => 1,
            0x190A => 2,
            0x1907 | 0x80E0 => 3,
            0x1908 | 0x80E1 => 4,
            _ => return None,
        };
        (kind == UNSIGNED_BYTE).then_some(Self { format, bytes })
    }

    fn read(self, point: &[u8]) -> [u8; 4] {
        match (self.format, point) {
            (0x1906, &[opacity]) => [0, 0, 0, opacity],
            (0x1903, &[red]) => [red, 0, 0, 255],
            (_, &[light]) => [light, light, light, 255],
            (_, &[light, opacity]) => [light, light, light, opacity],
            (0x80E0, &[blue, green, red]) => [red, green, blue, 255],
            (_, &[red, green, blue]) => [red, green, blue, 255],
            (0x80E1, &[blue, green, red, opacity]) => [red, green, blue, opacity],
            (_, &[red, green, blue, opacity]) => [red, green, blue, opacity],
            _ => [0; 4],
        }
    }

    /// Writes the points, `0x00RRGGBB`, as the game wants them.
    #[must_use]
    pub fn write(self, points: impl Iterator<Item = u32>) -> Vec<u8> {
        points
            .flat_map(|point| {
                let [blue, green, red, _] = point.to_le_bytes();
                let all = match self.format {
                    0x80E0 | 0x80E1 => [blue, green, red, 255],
                    0x1906 => [255; 4],
                    0x190A => [red, 255, 0, 0],
                    _ => [red, green, blue, 255],
                };
                all.into_iter().take(self.bytes)
            })
            .collect()
    }
}

/// How a picture is in the memory of the game: its size, its points, and bytes from one row to the next one.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub points: Points,
    row: usize,
    /// Bytes before the first point.
    pub start: usize,
}

impl Layout {
    /// All of its bytes. The last row has no more than its points.
    #[must_use]
    pub fn size(&self) -> usize {
        match self.height as usize {
            0 => 0,
            rows => self.row * (rows - 1) + self.width as usize * self.points.bytes,
        }
    }

    /// The bytes with the given points in their places. What is between the rows stays as it was.
    pub fn fill(&self, bytes: &mut [u8], points: &[u8]) {
        let width = (self.width as usize * self.points.bytes).max(1);
        for (row, points) in bytes.chunks_mut(self.row.max(1)).zip(points.chunks_exact(width)) {
            if let Some(row) = row.get_mut(..width) {
                row.copy_from_slice(points);
            }
        }
    }

    fn read(&self, bytes: &[u8]) -> Vec<[u8; 4]> {
        let width = self.width as usize * self.points.bytes;
        let rows = bytes.chunks(self.row.max(1)).take(self.height as usize);
        rows.filter_map(|row| row.get(..width))
            .flat_map(|row| row.chunks_exact(self.points.bytes).map(|point| self.points.read(point)))
            .collect()
    }
}

#[derive(Clone)]
struct Image {
    texture: Option<Arc<Texture>>,
    base: Base,
    beyond: (Beyond, Beyond),
    is_smooth: bool,
}

impl Default for Image {
    fn default() -> Self {
        Self { texture: None, base: Base::ColorOpacity, beyond: (Beyond::Again, Beyond::Again), is_smooth: true }
    }
}

/// Everything that `glPushAttrib` keeps.
#[derive(Clone)]
struct Choices {
    on: BTreeSet<u32>,
    color: [f32; 4],
    /// The same, as the corners keep it.
    packed_color: u32,
    place: [f32; 2],
    opaque: (Compare, u8),
    blend: (u32, u32),
    depth: Compare,
    writes_depth: bool,
    depths: (f32, f32),
    /// `GL_BACK`, and whether the front is what turns as a clock.
    hidden: u32,
    is_front_clockwise: bool,
    is_flat: bool,
    environment: u32,
    environment_color: u32,
    fog: Fogginess,
    viewport: Part,
    scissor: Part,
    clear_color: u32,
    clear_depth: f32,
    /// How much depth is added for what is over another thing.
    offset: f32,
    texture: u32,
    matrix_mode: usize,
}

#[derive(Clone, Copy)]
struct Fogginess {
    kind: u32,
    density: f32,
    start: f32,
    end: f32,
    color: u32,
}

impl Fogginess {
    /// How much is seen at this distance from the eye.
    fn clearness(&self, far: f32) -> f32 {
        const LINEAR: u32 = 0x2601;
        const SQUARED: u32 = 0x0801;
        let seen = match self.kind {
            LINEAR => (self.end - far) / (self.end - self.start),
            SQUARED => (-(self.density * far).powi(2)).exp(),
            _ => (-self.density * far).exp(),
        };
        if seen.is_nan() { 1.0 } else { seen.clamp(0.0, 1.0) }
    }
}

/// The shapes that a game draws with the corners in its memory: how many numbers, of which type, how many bytes from
/// one to the next one, and where.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Array {
    pub is_on: bool,
    pub count: u32,
    pub kind: u32,
    pub step: u32,
    pub from: u32,
}

impl Array {
    /// The bytes of each number.
    #[must_use]
    pub fn number_size(&self) -> u32 {
        match self.kind {
            0x1400 | 0x1401 => 1,
            0x1402 | 0x1403 => 2,
            0x140A => 8,
            _ => 4,
        }
    }

    /// The numbers of a corner. The ones of a color are from 0 to 1.
    #[must_use]
    pub fn read(&self, bytes: &[u8], is_color: bool) -> [f32; 4] {
        let mut numbers = [0.0, 0.0, 0.0, 1.0];
        let each = bytes.chunks_exact(self.number_size() as usize);
        for (number, bytes) in numbers.iter_mut().zip(each).take(self.count as usize) {
            *number = self.number(bytes, is_color);
        }
        numbers
    }

    #[expect(clippy::cast_possible_truncation, clippy::cast_precision_loss, reason = "a screen is small")]
    fn number(&self, bytes: &[u8], is_color: bool) -> f32 {
        let part = |number: f32, most: f32| if is_color { number / most } else { number };
        match (self.kind, bytes) {
            (0x1400, &[byte]) => part(byte.cast_signed().into(), 127.0),
            (0x1401, &[byte]) => part(byte.into(), 255.0),
            (0x1402, &[low, high]) => part(i16::from_le_bytes([low, high]).into(), 32767.0),
            (0x1403, &[low, high]) => part(u16::from_le_bytes([low, high]).into(), 65535.0),
            (0x1404, &[a, b, c, d]) => part(i32::from_le_bytes([a, b, c, d]) as f32, i32::MAX as f32),
            (0x1405, &[a, b, c, d]) => part(u32::from_le_bytes([a, b, c, d]) as f32, u32::MAX as f32),
            (0x1406, &[a, b, c, d]) => f32::from_le_bytes([a, b, c, d]),
            (0x140A, bytes) => bytes.try_into().map_or(0.0, |bytes| f64::from_le_bytes(bytes) as f32),
            _ => 0.0,
        }
    }
}

/// What `glClear` does: the color and the depth, and where.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clear {
    pub color: Option<u32>,
    pub depth: Option<f32>,
    pub part: Part,
}

/// Everything that a program chose, which OpenGL calls a context.
pub struct Context {
    /// The sides of the surface where it draws.
    size: [i32; 2],
    choices: Choices,
    kept_choices: Vec<Choices>,
    /// The ones of the world, of the eye and of the textures, each with the ones that it had before.
    matrices: [Vec<Matrix>; 3],
    images: BTreeMap<u32, Image>,
    /// The shape that is being given, and its corners.
    shape: Option<u32>,
    spots: Vec<Spot>,
    /// How the pictures of the game are in its memory, and the ones that it wants: bytes that each row is a multiple
    /// of, points in each row, and the ones and the rows before the first.
    pub unpack: [u32; 4],
    pub pack: [u32; 4],
    /// The corners, the colors and the places in the texture that the game has in its memory.
    pub arrays: [Array; 3],
    error: u32,
    ready: Vec<Batch>,
    corners: usize,
    unknown: Vec<String>,
}

/// To a number from 0 to 255. Not with `round`, which goes wrong with the precision that games give to the processor.
#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "`as` keeps it in range")]
fn byte(part: f32) -> u8 {
    (part.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn packed([red, green, blue, opacity]: [f32; 4]) -> u32 {
    u32::from_le_bytes([byte(blue), byte(green), byte(red), byte(opacity)])
}

fn parts(color: u32) -> [f32; 4] {
    let [blue, green, red, opacity] = color.to_le_bytes().map(|part| f32::from(part) / 255.0);
    [red, green, blue, opacity]
}

/// The part that is in both.
fn common([left, top, width, height]: Part, other: Part) -> Part {
    let (x, y) = (left.max(other[0]), top.max(other[1]));
    let end = |start: i32, size: i32, other_start: i32, other_size: i32| {
        start.saturating_add(size).min(other_start.saturating_add(other_size))
    };
    let (right, bottom) = (end(left, width, other[0], other[2]), end(top, height, other[1], other[3]));
    [x, y, (right - x).max(0), (bottom - y).max(0)]
}

impl Context {
    /// For a surface with these sides.
    #[must_use]
    pub fn new(width: i32, height: i32) -> Self {
        let whole = [0, 0, width, height];
        let choices = Choices {
            on: BTreeSet::new(),
            color: [1.0; 4],
            packed_color: u32::MAX,
            place: [0.0; 2],
            opaque: (Compare(8), 0),
            blend: (2, 1),
            depth: Compare(2),
            writes_depth: true,
            depths: (0.0, 1.0),
            hidden: 0x0405,
            is_front_clockwise: false,
            is_flat: false,
            environment: 0x2100,
            environment_color: 0,
            fog: Fogginess { kind: 0x0800, density: 1.0, start: 0.0, end: 1.0, color: 0 },
            viewport: whole,
            scissor: whole,
            clear_color: 0,
            clear_depth: 1.0,
            offset: 0.0,
            texture: 0,
            matrix_mode: 0,
        };
        Self {
            size: [width, height],
            choices,
            kept_choices: Vec::new(),
            matrices: std::array::from_fn(|_| vec![matrix::IDENTITY]),
            images: BTreeMap::new(),
            shape: None,
            spots: Vec::new(),
            unpack: [4, 0, 0, 0],
            pack: [4, 0, 0, 0],
            arrays: [Array::default(); 3],
            error: 0,
            ready: Vec::new(),
            corners: 0,
            unknown: Vec::new(),
        }
    }

    /// The surface has other sides now.
    pub fn resize(&mut self, width: i32, height: i32) {
        self.size = [width, height];
    }

    #[must_use]
    pub fn size(&self) -> [i32; 2] {
        self.size
    }

    /// Only the first error is kept, until the game asks for it.
    pub fn fail(&mut self, error: u32) {
        if self.error == 0 {
            self.error = error;
        }
    }

    pub fn take_error(&mut self) -> u32 {
        std::mem::take(&mut self.error)
    }

    /// What the game asked and does not exist here, for the report.
    pub fn take_unknown(&mut self) -> Vec<String> {
        std::mem::take(&mut self.unknown)
    }

    fn unknown(&mut self, what: &str, number: u32) {
        self.unknown.push(format!("OpenGL: {what} {number:#x}"));
    }

    /// What is ready to be painted, in the order in which it was given.
    pub fn take(&mut self) -> Vec<Batch> {
        self.corners = 0;
        std::mem::take(&mut self.ready)
    }

    /// How many corners wait to be painted.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.corners
    }

    pub fn turn(&mut self, what: u32, is_on: bool) {
        const KNOWN: [u32; 8] =
            [CULL_FACE, FOG, DEPTH_TEST, ALPHA_TEST, BLEND, SCISSOR_TEST, TEXTURE_2D, POLYGON_OFFSET_FILL];
        if is_on && !KNOWN.contains(&what) && !SMALL_THINGS.contains(&what) {
            self.unknown("glEnable", what);
        }
        if is_on {
            self.choices.on.insert(what);
        } else {
            self.choices.on.remove(&what);
        }
    }

    #[must_use]
    pub fn is_on(&self, what: u32) -> bool {
        self.choices.on.contains(&what)
    }

    pub fn push_choices(&mut self) {
        if self.kept_choices.len() < DEEPEST {
            self.kept_choices.push(self.choices.clone());
        } else {
            self.fail(STACK_OVERFLOW);
        }
    }

    pub fn pop_choices(&mut self) {
        match self.kept_choices.pop() {
            Some(choices) => self.choices = choices,
            None => self.fail(STACK_UNDERFLOW),
        }
    }

    /// The comparisons have the same order as `D3DCMPFUNC`.
    fn compare(&mut self, function: u32) -> Option<Compare> {
        if (0x0200..=0x0207).contains(&function) {
            return Some(Compare(function - 0x01FF));
        }
        self.fail(INVALID_ENUM);
        None
    }

    pub fn choose_opaque(&mut self, function: u32, reference: f32) {
        if let Some(compare) = self.compare(function) {
            self.choices.opaque = (compare, byte(reference));
        }
    }

    pub fn choose_depth(&mut self, function: u32) {
        if let Some(compare) = self.compare(function) {
            self.choices.depth = compare;
        }
    }

    pub fn write_depth(&mut self, writes: bool) {
        self.choices.writes_depth = writes;
    }

    pub fn choose_depths(&mut self, nearest: f32, farthest: f32) {
        self.choices.depths = (nearest.clamp(0.0, 1.0), farthest.clamp(0.0, 1.0));
    }

    /// How the new color and the old one are mixed.
    pub fn choose_blend(&mut self, source: u32, target: u32) {
        let number = |kind| match kind {
            0 => Some(1),
            1 => Some(2),
            // As `D3DBLEND`, in the same order.
            0x0300..=0x0308 => Some(kind - 0x0300 + 3),
            _ => None,
        };
        match (number(source), number(target)) {
            (Some(source), Some(target)) => self.choices.blend = (source, target),
            _ => self.fail(INVALID_ENUM),
        }
    }

    pub fn choose_hidden(&mut self, face: u32) {
        self.choices.hidden = face;
    }

    pub fn choose_front(&mut self, turn: u32) {
        const CLOCKWISE: u32 = 0x0900;
        self.choices.is_front_clockwise = turn == CLOCKWISE;
    }

    pub fn choose_shade(&mut self, kind: u32) {
        const FLAT: u32 = 0x1D00;
        self.choices.is_flat = kind == FLAT;
    }

    /// `glPolygonMode`: only filled ones exist here.
    pub fn choose_polygon(&mut self, kind: u32) {
        const FILL: u32 = 0x1B02;
        if kind != FILL {
            self.unknown("glPolygonMode", kind);
        }
    }

    /// Only the part that does not depend on how inclined the shape is.
    pub fn choose_offset(&mut self, factor: f32, units: f32) {
        self.choices.offset = (factor + units) / 65535.0;
    }

    /// OpenGL counts the rows from the bottom, and we count them from the top.
    fn turned_over(&self, [x, y, width, height]: Part) -> Part {
        [x, self.size[1].saturating_sub(y.saturating_add(height)), width, height]
    }

    pub fn choose_viewport(&mut self, part: Part) {
        if part[2] < 0 || part[3] < 0 {
            return self.fail(INVALID_VALUE);
        }
        self.choices.viewport = self.turned_over(part);
    }

    pub fn choose_scissor(&mut self, part: Part) {
        if part[2] < 0 || part[3] < 0 {
            return self.fail(INVALID_VALUE);
        }
        self.choices.scissor = self.turned_over(part);
    }

    /// As the game gave it, from the bottom.
    #[must_use]
    pub fn viewport(&self) -> Part {
        self.turned_over(self.choices.viewport)
    }

    pub fn choose_clear_color(&mut self, color: [f32; 4]) {
        self.choices.clear_color = packed(color);
    }

    pub fn choose_clear_depth(&mut self, depth: f32) {
        self.choices.clear_depth = depth.clamp(0.0, 1.0);
    }

    /// What must be cleared, by the bits that the game gives.
    #[must_use]
    pub fn clear(&self, bits: u32) -> Clear {
        const COLOR: u32 = 0x4000;
        const DEPTH: u32 = 0x0100;
        Clear {
            color: (bits & COLOR != 0).then_some(self.choices.clear_color),
            depth: (bits & DEPTH != 0 && self.choices.writes_depth).then_some(self.choices.clear_depth),
            part: self.allowed([0, 0, self.size[0], self.size[1]]),
        }
    }

    fn allowed(&self, part: Part) -> Part {
        let part = common(part, [0, 0, self.size[0], self.size[1]]);
        if self.is_on(SCISSOR_TEST) { common(part, self.choices.scissor) } else { part }
    }

    /// `glFog`, with one number or with four, by which only the color is given.
    pub fn choose_fog(&mut self, what: u32, values: [f32; 4]) {
        let fog = &mut self.choices.fog;
        match what {
            // The number of the kind is small enough to be exact.
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "`as` keeps it in range")]
            0x0B65 => fog.kind = values[0] as u32,
            0x0B62 => fog.density = values[0],
            0x0B63 => fog.start = values[0],
            0x0B64 => fog.end = values[0],
            0x0B66 => fog.color = packed(values),
            _ => self.unknown("glFog", what),
        }
    }

    /// How the color of the texture and the one of the corner are mixed.
    pub fn choose_environment(&mut self, what: u32, values: [f32; 4]) {
        const MODE: u32 = 0x2200;
        const COLOR: u32 = 0x2201;
        match what {
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "`as` keeps it in range")]
            MODE => self.choices.environment = values[0] as u32,
            COLOR => self.choices.environment_color = packed(values),
            _ => self.unknown("glTexEnv", what),
        }
    }

    pub fn choose_matrix(&mut self, mode: u32) {
        match mode {
            0x1700..=0x1702 => self.choices.matrix_mode = (mode - 0x1700) as usize,
            _ => self.fail(INVALID_ENUM),
        }
    }

    fn stack(&mut self) -> &mut Vec<Matrix> {
        &mut self.matrices[self.choices.matrix_mode]
    }

    fn top(&self, which: usize) -> Matrix {
        self.matrices[which].last().copied().unwrap_or(matrix::IDENTITY)
    }

    /// The matrix of the world, 0, of the eye, 1, or of the textures, 2.
    #[must_use]
    pub fn matrix(&self, which: usize) -> Matrix {
        self.top(which.min(2))
    }

    pub fn load_matrix(&mut self, matrix: Matrix) {
        if let Some(top) = self.stack().last_mut() {
            *top = matrix;
        }
    }

    /// The new one happens before the ones that were there.
    pub fn multiply_matrix(&mut self, matrix: &Matrix) {
        if let Some(top) = self.stack().last_mut() {
            *top = matrix::multiply(matrix, top);
        }
    }

    pub fn push_matrix(&mut self) {
        let top = self.top(self.choices.matrix_mode);
        if self.stack().len() < DEEPEST {
            self.stack().push(top);
        } else {
            self.fail(STACK_OVERFLOW);
        }
    }

    pub fn pop_matrix(&mut self) {
        if self.stack().len() > 1 {
            self.stack().pop();
        } else {
            self.fail(STACK_UNDERFLOW);
        }
    }

    pub fn translate(&mut self, by: [f32; 3]) {
        let mut matrix = matrix::IDENTITY;
        matrix[12..15].copy_from_slice(&by);
        self.multiply_matrix(&matrix);
    }

    pub fn scale(&mut self, by: [f32; 3]) {
        let mut matrix = matrix::IDENTITY;
        (matrix[0], matrix[5], matrix[10]) = (by[0], by[1], by[2]);
        self.multiply_matrix(&matrix);
    }

    /// Turns around an axis, by an angle in degrees.
    pub fn rotate(&mut self, angle: f32, axis: [f32; 3]) {
        let length = axis.iter().map(|part| part * part).sum::<f32>().sqrt();
        if length == 0.0 {
            return;
        }
        let [x, y, z] = axis.map(|part| part / length);
        let (sine, cosine) = angle.to_radians().sin_cos();
        let rest = 1.0 - cosine;
        self.multiply_matrix(&[
            x * x * rest + cosine,
            y * x * rest + z * sine,
            x * z * rest - y * sine,
            0.0,
            x * y * rest - z * sine,
            y * y * rest + cosine,
            y * z * rest + x * sine,
            0.0,
            x * z * rest + y * sine,
            y * z * rest - x * sine,
            z * z * rest + cosine,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
        ]);
    }

    /// Sees a box: left, right, bottom, top, nearest and farthest.
    #[expect(clippy::cast_possible_truncation, reason = "matrices have this precision here")]
    pub fn see_box(&mut self, [left, right, bottom, top, near, far]: [f64; 6]) {
        if left == right || bottom == top || near == far {
            return self.fail(INVALID_VALUE);
        }
        let mut matrix = matrix::IDENTITY;
        matrix[0] = (2.0 / (right - left)) as f32;
        matrix[5] = (2.0 / (top - bottom)) as f32;
        matrix[10] = (-2.0 / (far - near)) as f32;
        matrix[12] = (-(right + left) / (right - left)) as f32;
        matrix[13] = (-(top + bottom) / (top - bottom)) as f32;
        matrix[14] = (-(far + near) / (far - near)) as f32;
        self.multiply_matrix(&matrix);
    }

    /// Sees as an eye: the same numbers, where the first four are at the nearest distance.
    #[expect(clippy::cast_possible_truncation, reason = "matrices have this precision here")]
    pub fn see_deep(&mut self, [left, right, bottom, top, near, far]: [f64; 6]) {
        if left == right || bottom == top || near == far || near <= 0.0 || far <= 0.0 {
            return self.fail(INVALID_VALUE);
        }
        let mut matrix = [0.0; 16];
        matrix[0] = (2.0 * near / (right - left)) as f32;
        matrix[5] = (2.0 * near / (top - bottom)) as f32;
        matrix[8] = ((right + left) / (right - left)) as f32;
        matrix[9] = ((top + bottom) / (top - bottom)) as f32;
        matrix[10] = (-(far + near) / (far - near)) as f32;
        matrix[11] = -1.0;
        matrix[14] = (-2.0 * far * near / (far - near)) as f32;
        self.multiply_matrix(&matrix);
    }

    /// Numbers for new textures, which no texture has.
    pub fn new_textures(&mut self, count: u32) -> Vec<u32> {
        let mut next = 1;
        (0..count)
            .map(|_| {
                while self.images.contains_key(&next) {
                    next += 1;
                }
                self.images.insert(next, Image::default());
                next
            })
            .collect()
    }

    pub fn delete_texture(&mut self, texture: u32) {
        self.images.remove(&texture);
        if self.choices.texture == texture {
            self.choices.texture = 0;
        }
    }

    pub fn bind_texture(&mut self, texture: u32) {
        self.choices.texture = texture;
        self.images.entry(texture).or_default();
    }

    #[must_use]
    pub fn is_texture(&self, texture: u32) -> bool {
        texture != 0 && self.images.contains_key(&texture)
    }

    #[must_use]
    pub fn bound_texture(&self) -> u32 {
        self.choices.texture
    }

    fn image(&mut self) -> &mut Image {
        self.images.entry(self.choices.texture).or_default()
    }

    /// How the texture goes on after its sides, and whether its points are mixed.
    pub fn choose_texture(&mut self, what: u32, value: u32) {
        const LINEAR: u32 = 0x2601;
        let beyond = match value {
            0x2901 => Beyond::Again,
            _ => Beyond::Last,
        };
        match what {
            0x2800 => self.image().is_smooth = value == LINEAR,
            0x2802 => self.image().beyond.0 = beyond,
            0x2803 => self.image().beyond.1 = beyond,
            // The smaller levels are not used, and nothing else changes the picture.
            _ => {}
        }
    }

    /// `glPixelStore`, for the pictures that the game gives and for the ones that it wants.
    pub fn choose_store(&mut self, what: u32, value: u32) {
        let place = |first: u32| match what - first {
            5 => Some(0),
            2 => Some(1),
            4 => Some(2),
            3 => Some(3),
            _ => None,
        };
        let number = match what {
            0x0CF0..=0x0CF5 => place(0x0CF0).map(|place| &mut self.unpack[place]),
            0x0D00..=0x0D05 => place(0x0D00).map(|place| &mut self.pack[place]),
            _ => None,
        };
        if let Some(number) = number {
            *number = value;
        }
    }

    /// Where the points of a picture of the game are. `None` when we do not know its points, or it is too large.
    pub fn layout(&mut self, size: (u32, u32), (format, kind): (u32, u32), is_given: bool) -> Option<Layout> {
        let Some(points) = Points::new(format, kind) else {
            self.unknown("a picture with points of the format", format);
            self.fail(INVALID_ENUM);
            return None;
        };
        let (width, height) = size;
        let [multiple, row, points_before, rows_before] = if is_given { self.unpack } else { self.pack };
        if width > MAX_SIDE || height > MAX_SIDE || row > 4 * MAX_SIDE || points_before.max(rows_before) > MAX_SIDE {
            self.fail(INVALID_VALUE);
            return None;
        }
        let row = if row == 0 { width } else { row.max(width) } as usize * points.bytes;
        let row = row.next_multiple_of(multiple.clamp(1, 8) as usize);
        let start = rows_before as usize * row + points_before as usize * points.bytes;
        Some(Layout { width, height, points, row, start })
    }

    /// Gives a picture to the texture. Without the bytes, only its size, and it starts black.
    pub fn give_picture(&mut self, internal: u32, layout: &Layout, bytes: Option<&[u8]>) {
        let Some(base) = Base::new(internal) else {
            self.unknown("a texture of the format", internal);
            return self.fail(INVALID_VALUE);
        };
        let (width, height) = (layout.width, layout.height);
        if width == 0 || height == 0 {
            self.image().texture = None;
            return;
        }
        if !width.is_power_of_two() || !height.is_power_of_two() {
            return self.fail(INVALID_VALUE);
        }
        let mut points: Vec<u32> = bytes
            .map(|bytes| layout.read(bytes).into_iter().map(|point| base.keep(point)).collect())
            .unwrap_or_default();
        points.resize((width * height) as usize, base.keep([0; 4]));
        let image = self.image();
        image.base = base;
        image.texture = Some(Arc::new(Texture { width, height, points }));
    }

    /// Changes a part of the picture of the texture.
    pub fn give_part(&mut self, (x, y): (u32, u32), layout: &Layout, bytes: &[u8]) {
        let image = self.image();
        let base = image.base;
        let inside = |texture: &Texture| {
            x.saturating_add(layout.width) <= texture.width && y.saturating_add(layout.height) <= texture.height
        };
        let Some(texture) = image.texture.as_mut().filter(|texture| inside(texture)) else {
            return self.fail(INVALID_VALUE);
        };
        // What is still to be painted keeps the picture as it was.
        let texture = Arc::make_mut(texture);
        let points = layout.read(bytes);
        let width = (layout.width as usize).max(1);
        for (row, points) in (y..).zip(points.chunks_exact(width)) {
            let start = (row * texture.width + x) as usize;
            if let Some(row) = texture.points.get_mut(start..start + width) {
                row.iter_mut().zip(points).for_each(|(old, &new)| *old = base.keep(new));
            }
        }
    }

    pub fn choose_color(&mut self, color: [f32; 4]) {
        self.choices.color = color;
        self.choices.packed_color = packed(color);
    }

    #[must_use]
    pub fn color(&self) -> [f32; 4] {
        self.choices.color
    }

    pub fn choose_place(&mut self, u: f32, v: f32) {
        self.choices.place = [u, v];
    }

    /// Starts a shape: `GL_POINTS` and the others, up to `GL_POLYGON`.
    pub fn begin(&mut self, shape: u32) {
        if self.shape.is_some() {
            return self.fail(INVALID_OPERATION);
        }
        if shape > 9 {
            return self.fail(INVALID_ENUM);
        }
        self.shape = Some(shape);
        self.spots.clear();
    }

    pub fn corner(&mut self, position: [f32; 3]) {
        /// So that a program that never ends a shape does not fill the memory.
        const MOST: usize = 0x10_0000;
        if self.shape.is_some() && self.spots.len() < MOST {
            let [u, v] = self.choices.place;
            self.spots.push(Spot { position, color: self.choices.packed_color, shine: 0xFF00_0000, u, v });
        }
    }

    /// Ends the shape, which is then ready to be painted.
    pub fn end(&mut self) {
        let Some(shape) = self.shape.take() else { return self.fail(INVALID_OPERATION) };
        let mut spots = std::mem::take(&mut self.spots);
        self.draw(shape, &mut spots);
        self.spots = spots;
    }

    fn draw(&mut self, shape: u32, spots: &mut Vec<Spot>) {
        const QUADS: u32 = 7;
        let kind = match shape {
            0 | 1 => shape + 1,
            2 => {
                spots.extend(spots.first().copied());
                LINE_STRIP
            }
            3 => LINE_STRIP,
            5 | 8 => TRIANGLE_STRIP,
            6 | 9 => TRIANGLE_FAN,
            _ => TRIANGLES,
        };
        if shape == QUADS {
            *spots = spots.as_chunks::<4>().0.iter().flat_map(|&[a, b, c, d]| [a, b, c, a, c, d]).collect();
        }
        let world = self.top(0);
        self.finish_spots(&world, spots);
        #[expect(clippy::cast_precision_loss, reason = "screens are small")]
        let area = self.choices.viewport.map(|side| side as f32);
        // The depth of OpenGL is from -1 to 1.
        let view = View {
            matrix: matrix::multiply(&world, &self.top(1)),
            scale: [1.0, 1.0, 0.5],
            offset: [0.0, 0.0, 0.5],
            area,
        };
        let (kind, mut corners) = view.place(kind, spots);
        if corners.is_empty() {
            return;
        }
        let (nearest, farthest) = self.choices.depths;
        let offset = if self.is_on(POLYGON_OFFSET_FILL) { self.choices.offset } else { 0.0 };
        for corner in &mut corners {
            corner.z = (nearest + corner.z * (farthest - nearest) + offset).clamp(0.0, 1.0);
        }
        let image = self.is_on(TEXTURE_2D).then(|| self.images.get(&self.choices.texture)).flatten();
        let texture = image.and_then(|image| image.texture.clone());
        let style = self.style(image.filter(|_| texture.is_some()));
        self.corners += corners.len();
        let batch = Batch { kind, corners, texture, style, part: self.allowed(self.choices.viewport) };
        match self.ready.last_mut() {
            Some(last) if last.is_like(&batch) => last.corners.extend(batch.corners),
            _ => self.ready.push(batch),
        }
    }

    /// The fog, which is thicker far from the eye, and the matrix of the textures.
    fn finish_spots(&self, world: &Matrix, spots: &mut [Spot]) {
        if self.is_on(FOG) {
            for spot in spots.iter_mut() {
                let far = matrix::moved(spot.position, world)[2].abs();
                spot.shine = u32::from(byte(self.choices.fog.clearness(far))) << 24;
            }
        }
        let turn = self.top(2);
        if turn != matrix::IDENTITY {
            for spot in spots {
                [spot.u, spot.v, _] = matrix::moved([spot.u, spot.v, 0.0], &turn);
            }
        }
    }

    fn style(&self, image: Option<&Image>) -> Style {
        const FIRST: Mix = Mix { operation: 2, first: 0, second: 0 };
        const TEXTURE: Mix = Mix { operation: 2, first: 2, second: 0 };
        const BOTH: Mix = Mix { operation: 4, first: 2, second: 0 };
        const DECAL: Mix = Mix { operation: 13, first: 2, second: 0 };
        const ADDED: Mix = Mix { operation: 7, first: 2, second: 0 };
        let choices = &self.choices;
        let (color, opacity) = match image {
            None => (FIRST, FIRST),
            Some(image) => match choices.environment {
                0x1E01 if image.base == Base::Opacity => (FIRST, TEXTURE),
                0x1E01 => (TEXTURE, if image.base.has_opacity() { TEXTURE } else { FIRST }),
                0x2101 => (DECAL, FIRST),
                0x0104 => (ADDED, BOTH),
                _ => (BOTH, BOTH),
            },
        };
        let is_back = choices.hidden != 0x0404;
        let hidden = match (self.is_on(CULL_FACE), is_back == choices.is_front_clockwise) {
            (false, _) => 1,
            // The back turns the other way than the front.
            (true, false) => 2,
            (true, true) => 3,
        };
        Style {
            depth: self.is_on(DEPTH_TEST).then_some(choices.depth),
            writes_depth: self.is_on(DEPTH_TEST) && choices.writes_depth,
            opaque: self.is_on(ALPHA_TEST).then_some(choices.opaque),
            blend: self.is_on(BLEND).then_some(choices.blend),
            color,
            opacity,
            factor: choices.environment_color,
            beyond: image.map_or((Beyond::Last, Beyond::Last), |image| image.beyond),
            is_smooth: image.is_some_and(|image| image.is_smooth),
            has_key: false,
            has_shine: false,
            is_flat: choices.is_flat,
            is_deep: true,
            hidden,
            fog: self.is_on(FOG).then_some(Fog { color: choices.fog.color, depth: None }),
        }
    }

    /// The numbers of a state, for `glGet`. `None` for the ones that we do not have.
    #[must_use]
    pub fn numbers(&self, what: u32) -> Option<Vec<f64>> {
        let choices = &self.choices;
        let of = |values: &[f32]| values.iter().map(|&value| value.into()).collect();
        Some(match what {
            // The color, the depths, the viewport, the matrices, and the color of the clearing.
            0x0B00 => of(&choices.color),
            0x0B70 => of(&[choices.depths.0, choices.depths.1]),
            0x0B72 => vec![choices.writes_depth.into()],
            0x0BA0 => vec![(choices.matrix_mode + 0x1700) as f64],
            0x0BA2 => self.viewport().map(f64::from).to_vec(),
            0x0BA3..=0x0BA5 => vec![self.matrices[(what - 0x0BA3) as usize].len() as f64],
            0x0BA6..=0x0BA8 => of(&self.top((what - 0x0BA6) as usize)),
            0x0C22 => of(&parts(choices.clear_color)),
            // The largest lights, planes, texture, stacks and viewport.
            0x0D31 => vec![8.0],
            0x0D32 => vec![6.0],
            0x0D33 => vec![MAX_SIDE.into()],
            0x0D35 | 0x0D36 | 0x0D38 | 0x0D39 | 0x0D3B => vec![DEEPEST as f64],
            0x0D3A => vec![MAX_SIDE.into(); 2],
            // The bits of the colors, of the depth and of the others, which do not exist.
            0x0D52..=0x0D54 => vec![8.0],
            0x0D56 => vec![16.0],
            0x0C31 | 0x0D55 | 0x0D57 | 0x0D58..=0x0D5B => vec![0.0],
            // The multiples of the rows of the pictures that the game gives, and of the ones that it wants.
            0x0CF5 => vec![self.unpack[0].into()],
            0x0D05 => vec![self.pack[0].into()],
            // Two pictures, one shown and the other drawn.
            0x0C32 => vec![1.0],
            0x8069 => vec![choices.texture.into()],
            CULL_FACE | FOG | DEPTH_TEST | ALPHA_TEST | BLEND | SCISSOR_TEST | TEXTURE_2D => {
                vec![self.is_on(what).into()]
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RGB: (u32, u32) = (0x1907, 0x1401);

    fn square(context: &mut Context) {
        context.begin(7);
        for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            context.choose_place((x + 1.0) / 2.0, (y + 1.0) / 2.0);
            context.corner([x, y, 0.0]);
        }
        context.end();
    }

    #[test]
    fn square_covers_the_viewport_from_the_bottom() {
        let mut context = Context::new(100, 80);
        context.choose_viewport([10, 0, 40, 20]);
        square(&mut context);
        let batches = context.take();
        assert_eq!((batches.len(), batches[0].kind, batches[0].corners.len()), (1, TRIANGLES, 6));
        assert_eq!(batches[0].part, [10, 60, 40, 20]);
        let first = &batches[0].corners[0];
        assert_eq!((first.x, first.y, first.z), (10.0, 80.0, 0.5));
        assert_eq!(context.viewport(), [10, 0, 40, 20]);
    }

    #[test]
    fn shapes_with_the_same_choices_are_painted_together() {
        let mut context = Context::new(8, 8);
        square(&mut context);
        square(&mut context);
        context.turn(BLEND, true);
        square(&mut context);
        let batches = context.take();
        assert_eq!(batches.iter().map(|batch| batch.corners.len()).collect::<Vec<_>>(), [12, 6]);
        assert!(context.take().is_empty());
    }

    #[test]
    fn last_matrix_given_happens_first() {
        let mut context = Context::new(8, 8);
        context.translate([1.0, 0.0, 0.0]);
        context.scale([2.0, 2.0, 2.0]);
        assert_eq!(matrix::moved([1.0, 0.0, 0.0], &context.matrix(0)), [3.0, 0.0, 0.0]);
        context.push_matrix();
        context.load_matrix(matrix::IDENTITY);
        context.rotate(90.0, [0.0, 0.0, 2.0]);
        let [x, y, z] = matrix::moved([1.0, 0.0, 0.0], &context.matrix(0));
        assert!(x.abs() < 1e-6 && (y - 1.0).abs() < 1e-6 && z == 0.0);
        context.pop_matrix();
        assert_eq!(matrix::moved([1.0, 0.0, 0.0], &context.matrix(0)), [3.0, 0.0, 0.0]);
        context.pop_matrix();
        assert_eq!(context.take_error(), STACK_UNDERFLOW);
        assert_eq!(context.take_error(), 0);
    }

    #[test]
    fn eye_sees_the_nearest_and_the_farthest_distances_at_the_ends_of_the_depth() {
        let mut context = Context::new(2, 2);
        context.choose_matrix(0x1701);
        context.see_deep([-1.0, 1.0, -1.0, 1.0, 1.0, 100.0]);
        context.choose_matrix(0x1700);
        context.choose_depths(0.0, 0.5);
        context.begin(0);
        context.corner([0.0, 0.0, -1.0]);
        context.corner([0.0, 0.0, -100.0]);
        // Behind the eye.
        context.corner([0.0, 0.0, 5.0]);
        context.end();
        let depths: Vec<f32> = context.take()[0].corners.iter().map(|corner| corner.z).collect();
        assert!(depths.len() == 2 && depths[0].abs() < 1e-4 && (depths[1] - 0.5).abs() < 1e-4, "{depths:?}");
    }

    #[test]
    fn rows_of_a_picture_start_at_a_multiple() {
        let mut context = Context::new(8, 8);
        let layout = context.layout((1, 2), RGB, true).unwrap();
        assert_eq!(layout.size(), 7);
        context.bind_texture(5);
        context.give_picture(3, &layout, Some(&[1, 2, 3, 9, 4, 5, 6]));
        let points = |context: &Context| context.images[&5].texture.as_ref().unwrap().points.clone();
        assert_eq!(points(&context), [0xFF01_0203, 0xFF04_0506]);
        let part = context.layout((1, 1), RGB, true).unwrap();
        context.give_part((0, 1), &part, &[7, 8, 9]);
        assert_eq!(points(&context), [0xFF01_0203, 0xFF07_0809]);
        context.give_part((1, 1), &part, &[7, 8, 9]);
        assert_eq!(context.take_error(), INVALID_VALUE);
    }

    #[test]
    fn textures_have_only_the_parts_of_their_format() {
        let color = [10, 20, 30, 40];
        assert_eq!(Base::new(4).unwrap().keep(color), 0x280A_141E);
        assert_eq!(Base::new(3).unwrap().keep(color), 0xFF0A_141E);
        assert_eq!(Base::new(0x1906).unwrap().keep(color), 0x28FF_FFFF);
        assert_eq!(Base::new(0x8049).unwrap().keep(color), 0x0A0A_0A0A);
        assert_eq!(Base::new(0x9999), None);
    }

    #[test]
    fn choices_come_back() {
        let mut context = Context::new(8, 8);
        context.push_choices();
        context.turn(FOG, true);
        context.choose_color([0.0; 4]);
        context.pop_choices();
        assert!(!context.is_on(FOG));
        assert_eq!(context.color(), [1.0; 4]);
    }

    #[test]
    fn back_of_a_shape_is_what_turns_the_other_way() {
        let mut context = Context::new(8, 8);
        assert_eq!(context.style(None).hidden, 1);
        context.turn(CULL_FACE, true);
        assert_eq!(context.style(None).hidden, 2);
        context.choose_hidden(0x0404);
        assert_eq!(context.style(None).hidden, 3);
        context.choose_front(0x0900);
        assert_eq!(context.style(None).hidden, 2);
    }

    #[test]
    fn clearing_stays_inside_the_scissor() {
        let mut context = Context::new(100, 80);
        context.choose_scissor([90, 70, 50, 50]);
        assert_eq!(context.clear(0x4000).part, [0, 0, 100, 80]);
        context.turn(SCISSOR_TEST, true);
        let clear = context.clear(0x4100);
        assert_eq!((clear.color, clear.depth, clear.part), (Some(0), Some(1.0), [90, 0, 10, 10]));
    }

    #[test]
    fn numbers_of_the_memory_of_the_game_are_read_by_their_type() {
        let array = |count, kind| Array { is_on: true, count, kind, step: 0, from: 0 };
        assert_eq!(array(4, 0x1401).read(&[255, 0, 0, 0], true), [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(array(2, 0x1402).read(&[1, 0, 255, 255], false), [1.0, -1.0, 0.0, 1.0]);
        assert_eq!(array(1, 0x1406).read(&2.5f32.to_le_bytes(), false), [2.5, 0.0, 0.0, 1.0]);
        assert_eq!(array(1, 0x140A).read(&2.5f64.to_le_bytes(), false), [2.5, 0.0, 0.0, 1.0]);
    }
}
