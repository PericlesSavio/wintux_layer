//! What Direct3D was asked to draw and is not painted yet. A whole scene is painted at once, by several processors of
//! the computer, each one with some rows of the screen: it is too much for one. `State::display` paints it before it
//! gives the surfaces to anyone, so nobody sees one that is not ready.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;

use wintux_core::pixels::Format;
use wintux_core::raster::{Arithmetic, Canvas, Corner, Limits, Painter, Plain, Point, Style, Texture};

use crate::display::Surface;
use crate::guest::{Address, BadAddress};
use crate::sse2::{self, Sse2};

/// Something to draw, with everything as it was when the game asked for it.
pub struct Drawing {
    /// The surfaces with the colors and with the depths.
    pub target: u32,
    pub depths: Option<u32>,
    pub limits: Limits,
    /// `D3DPRIMITIVETYPE`.
    pub kind: u32,
    pub corners: Vec<Corner>,
    pub texture: Option<Arc<Texture>>,
    pub style: Style,
}

#[derive(Default)]
pub struct Scene {
    drawings: Vec<Drawing>,
    corners: usize,
}

impl Scene {
    pub fn add(&mut self, drawing: Drawing, surfaces: &BTreeMap<u32, Surface>) {
        /// So that a game that never shows the scene does not fill the memory.
        const MOST_CORNERS: usize = 0x1_0000;
        let is_other = |last: &Drawing| last.target != drawing.target || last.depths != drawing.depths;
        if self.corners > MOST_CORNERS || self.drawings.last().is_some_and(is_other) {
            self.paint(surfaces);
        }
        self.corners += drawing.corners.len();
        self.drawings.push(drawing);
    }

    /// Paints everything that was added.
    pub fn paint(&mut self, surfaces: &BTreeMap<u32, Surface>) {
        self.corners = 0;
        let drawings = std::mem::take(&mut self.drawings);
        let Some(first) = drawings.first() else { return };
        let Some(colors) = surfaces.get(&first.target) else { return };
        let depths = first.depths.and_then(|depths| surfaces.get(&depths));
        if colors.format == Format::Rgb8888 {
            Self::paint_on::<u32>(&drawings, colors, depths);
        } else {
            Self::paint_on::<u16>(&drawings, colors, depths);
        }
    }

    fn paint_on<P: Point + Bytes>(drawings: &[Drawing], colors: &Surface, depths: Option<&Surface>) {
        /// For less than this many points, another thread takes longer to start than to paint.
        const WORTH_A_THREAD: f32 = 40_000.0;
        const MOST_THREADS: usize = 8;
        let points: f32 = drawings.iter().map(Drawing::size).sum();
        let most = thread::available_parallelism().map_or(1, usize::from).min(MOST_THREADS);
        // The quick way needs a stack that is aligned, and the one of this thread is of the game: it only waits.
        let is_quick = sse2::is_available();
        let others = if points < WORTH_A_THREAD { 0 } else { most - usize::from(!is_quick) };
        let next = AtomicU32::new(0);
        thread::scope(|scope| {
            let start = || {
                let work = || paint_rows_on_our_stack::<P>(drawings, colors, depths, &next);
                thread::Builder::new().spawn_scoped(scope, work).is_ok()
            };
            let started = (0..others).filter(|_| start()).count();
            // Without another thread, this one does everything.
            if !is_quick || started == 0 {
                paint_rows::<P, Plain>(drawings, colors, depths, &next);
            }
        });
    }
}

/// Paints some rows at a time, while there are any that no thread took.
#[inline(always)]
fn paint_rows<P: Point + Bytes, A: Arithmetic + Default>(
    drawings: &[Drawing],
    colors: &Surface,
    depths: Option<&Surface>,
    next: &AtomicU32,
) {
    /// Few, because some parts of the screen have much more to paint.
    const ROWS: u32 = 16;
    let mut painter = Painter::<P, A>::default();
    let mut screen = Screen { colors, depths, bytes: Vec::new(), points: PhantomData };
    loop {
        let top = next.fetch_add(ROWS, Ordering::Relaxed);
        if top >= colors.height {
            break;
        }
        for drawing in drawings {
            // Only a surface that is gone could fail, and there is nobody to tell.
            let _ = drawing.paint(&mut painter, &mut screen, &(top..top + ROWS));
        }
    }
}

/// The same, in the quickest way of this computer. Only for threads that are ours from their start.
#[expect(unsafe_code, reason = "it asks for SSE2, and knows that it is there")]
fn paint_rows_on_our_stack<P: Point + Bytes>(
    drawings: &[Drawing],
    colors: &Surface,
    depths: Option<&Surface>,
    next: &AtomicU32,
) {
    if sse2::is_available() {
        // SAFETY: the processor has these instructions, and the stack is aligned, since no game is below us in it.
        unsafe { paint_rows_quickly::<P>(drawings, colors, depths, next) };
    } else {
        paint_rows::<P, Plain>(drawings, colors, depths, next);
    }
}

/// The same with SSE2, which everything that becomes part of this function uses too.
#[target_feature(enable = "sse2")]
fn paint_rows_quickly<P: Point + Bytes>(
    drawings: &[Drawing],
    colors: &Surface,
    depths: Option<&Surface>,
    next: &AtomicU32,
) {
    paint_rows::<P, Sse2>(drawings, colors, depths, next);
}

impl Drawing {
    /// About how many points it has: the ones of the rectangle around it, which for a line may have no height.
    fn size(&self) -> f32 {
        let side = |place: fn(&Corner) -> f32, limits: &Range<u32>| {
            #[expect(clippy::cast_precision_loss, reason = "screens are small")]
            let inside = |value: f32| value.clamp(limits.start as f32, limits.end as f32);
            let places = self.corners.iter().map(place);
            inside(places.clone().fold(f32::MIN, f32::max)) - inside(places.fold(f32::MAX, f32::min))
        };
        side(|corner| corner.x, &self.limits.x).max(1.0) * side(|corner| corner.y, &self.limits.y).max(1.0)
    }

    /// Paints the part of it that is in these rows.
    #[inline(always)]
    fn paint<P: Point + Bytes, A: Arithmetic>(
        &self,
        painter: &mut Painter<P, A>,
        screen: &mut Screen<P>,
        rows: &Range<u32>,
    ) -> Result<(), BadAddress> {
        const POINTS: u32 = 1;
        const LINES: u32 = 2;
        const LINE_STRIP: u32 = 3;
        const TRIANGLES: u32 = 4;
        const TRIANGLE_STRIP: u32 = 5;
        const TRIANGLE_FAN: u32 = 6;
        let Self { corners, style, .. } = self;
        let texture = self.texture.as_deref();
        let y = self.limits.y.start.max(rows.start)..self.limits.y.end.min(rows.end);
        if y.is_empty() {
            return Ok(());
        }
        let limits = &Limits { x: self.limits.x.clone(), y };
        let mut line = |from: &Corner, to: &Corner| painter.line(screen, limits, [from, to], texture, style);
        match self.kind {
            POINTS => corners.iter().try_for_each(|corner| line(corner, corner)),
            LINES => corners.as_chunks::<2>().0.iter().try_for_each(|[from, to]| line(from, to)),
            LINE_STRIP => corners.array_windows::<2>().try_for_each(|[from, to]| line(from, to)),
            TRIANGLES => corners.as_chunks::<3>().0.iter().try_for_each(|[first, second, third]| {
                painter.triangle(screen, limits, [first, second, third], texture, style)
            }),
            // Every other one turns the other way.
            TRIANGLE_STRIP => corners.array_windows::<3>().enumerate().try_for_each(|(at, [first, second, third])| {
                let turned = if at % 2 == 0 { [first, second, third] } else { [first, third, second] };
                painter.triangle(screen, limits, turned, texture, style)
            }),
            TRIANGLE_FAN => corners.split_first().map_or(Ok(()), |(center, around)| {
                around.array_windows::<2>().try_for_each(|[second, third]| {
                    painter.triangle(screen, limits, [center, second, third], texture, style)
                })
            }),
            _ => Ok(()),
        }
    }
}

/// The surfaces where a device draws, in the memory of the game.
struct Screen<'a, P> {
    colors: &'a Surface,
    depths: Option<&'a Surface>,
    bytes: Vec<u8>,
    points: PhantomData<P>,
}

/// A number as it is in memory.
trait Bytes: Copy {
    const SIZE: usize;
    fn read(bytes: &[u8]) -> Self;
    fn write(self, bytes: &mut [u8]);
}

impl Bytes for u16 {
    const SIZE: usize = 2;

    fn read(bytes: &[u8]) -> Self {
        bytes.try_into().map_or(0, Self::from_le_bytes)
    }

    fn write(self, bytes: &mut [u8]) {
        bytes.copy_from_slice(&self.to_le_bytes());
    }
}

impl Bytes for u32 {
    const SIZE: usize = 4;

    fn read(bytes: &[u8]) -> Self {
        bytes.try_into().map_or(0, Self::from_le_bytes)
    }

    fn write(self, bytes: &mut [u8]) {
        bytes.copy_from_slice(&self.to_le_bytes());
    }
}

impl<P> Screen<'_, P> {
    fn read_row<T: Bytes>(&mut self, from: Address, row: &mut [T]) -> Result<(), BadAddress> {
        self.bytes.resize(row.len() * T::SIZE, 0);
        from.read(&mut self.bytes)?;
        for (number, bytes) in row.iter_mut().zip(self.bytes.chunks_exact(T::SIZE)) {
            *number = T::read(bytes);
        }
        Ok(())
    }

    fn write_row<T: Bytes>(&mut self, to: Address, row: &[T]) -> Result<(), BadAddress> {
        self.bytes.resize(row.len() * T::SIZE, 0);
        for (number, bytes) in row.iter().zip(self.bytes.chunks_exact_mut(T::SIZE)) {
            number.write(bytes);
        }
        to.write(&self.bytes)
    }
}

impl<P: Point + Bytes> Canvas for Screen<'_, P> {
    type Error = BadAddress;
    type Point = P;

    fn read(&mut self, x: u32, y: u32, row: &mut [P]) -> Result<(), BadAddress> {
        self.read_row(self.colors.address(x, y)?, row)
    }

    fn write(&mut self, x: u32, y: u32, row: &[P]) -> Result<(), BadAddress> {
        self.write_row(self.colors.address(x, y)?, row)
    }

    fn read_depth(&mut self, x: u32, y: u32, row: &mut [u16]) -> Result<(), BadAddress> {
        self.read_row(self.depths.ok_or(BadAddress)?.address(x, y)?, row)
    }

    fn write_depth(&mut self, x: u32, y: u32, row: &[u16]) -> Result<(), BadAddress> {
        self.write_row(self.depths.ok_or(BadAddress)?.address(x, y)?, row)
    }
}
