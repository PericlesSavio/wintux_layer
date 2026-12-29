//! The screen: its size, and the surfaces and palettes that the game made with DirectDraw. The pixels are in the
//! memory of the game, which writes them by itself.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use wintux_core::pixels::{Format, Palette, Picture};

use crate::guest::{Address, BadAddress};
use crate::messages::Windows;
use crate::scene::Scene;

/// Each object is known by the address that the game has for it.
#[derive(Default)]
pub struct Display {
    pub mode: Mode,
    /// The window that covers the screen.
    pub window: u32,
    /// The game chose to be in a window, and not in the full screen: until it makes a screen with DirectDraw, its
    /// windows are drawn as if it did not use it.
    pub is_left_to_windows: bool,
    /// Every object of DirectDraw was released, but not the screen: another one can be made.
    pub is_screen_left: bool,
    /// How many times each `IDirectDraw` is in use.
    pub draws: BTreeMap<u32, u32>,
    pub surfaces: BTreeMap<u32, Surface>,
    pub palettes: BTreeMap<u32, GamePalette>,
    pub clippers: BTreeMap<u32, Clipper>,
    /// What is still to be painted on the surfaces.
    pub scene: Scene,
    /// How many times the game said that a picture was finished. It goes back to zero.
    pub flips: u32,
    /// What was on the screen when the game threw its surface away.
    last: Option<Picture>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub format: Format,
}

impl Default for Mode {
    /// The desktop of the time.
    fn default() -> Self {
        Self { width: 800, height: 600, format: Format::Rgb565 }
    }
}

pub struct GamePalette {
    pub users: u32,
    pub colors: Box<Palette>,
}

/// Says which part of the screen the game may draw on. Our window covers all of it, so nothing is ever cut.
pub struct Clipper {
    pub users: u32,
    pub window: u32,
}

#[derive(Clone)]
pub struct Surface {
    pub users: u32,
    pub width: u32,
    pub height: u32,
    pub format: Format,
    /// Where the pixels are.
    pub pixels: Address,
    /// Bytes from one row to the next one.
    pub pitch: u32,
    /// The pixels are in memory of the game, which it gives back by itself.
    pub is_lent: bool,
    pub capabilities: u32,
    /// The color that is not copied.
    pub key: Option<u32>,
    pub palette: Option<u32>,
    pub clipper: Option<u32>,
    pub is_locked: bool,
    /// The surfaces that take turns with this one on the screen.
    pub back: Vec<u32>,
    /// The surface with the depth of each point, which the game attached to this one.
    pub depth: Option<u32>,
    pub is_primary: bool,
    /// A new number each time that the picture may have changed.
    pub version: u64,
    /// What the game keeps with the surface, by a number that it chose. Only it knows what it means.
    pub notes: BTreeMap<[u8; 16], Vec<u8>>,
}

/// A number that no surface had before.
pub fn new_version() -> u64 {
    static LAST: Mutex<u64> = Mutex::new(0);
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    *last += 1;
    *last
}

/// Part of a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Which sides change places in a copy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mirror {
    pub left_right: bool,
    pub up_down: bool,
}

impl Surface {
    pub fn whole(&self) -> Area {
        Area { x: 0, y: 0, width: self.width, height: self.height }
    }

    /// The area between two corners, if it is inside.
    pub fn area(&self, [left, top, right, bottom]: [i32; 4]) -> Option<Area> {
        let part = |start: i32, end: i32, limit: u32| {
            let (start, end) = (u32::try_from(start).ok()?, u32::try_from(end).ok()?);
            (start < end && end <= limit).then(|| (start, end - start))
        };
        let (x, width) = part(left, right, self.width)?;
        let (y, height) = part(top, bottom, self.height)?;
        Some(Area { x, y, width, height })
    }

    pub fn address(&self, x: u32, y: u32) -> Result<Address, BadAddress> {
        self.pixels.after(y * self.pitch + x * self.format.bytes())
    }

    pub fn read(&self, area: Area) -> Result<Vec<u8>, BadAddress> {
        let row = (area.width * self.format.bytes()) as usize;
        let mut data = vec![0; row * area.height as usize];
        for (y, row) in (area.y..).zip(data.chunks_exact_mut(row)) {
            self.address(area.x, y)?.read(row)?;
        }
        Ok(data)
    }

    pub fn fill(&self, area: Area, value: u32) -> Result<(), BadAddress> {
        let mut row = vec![0; (area.width * self.format.bytes()) as usize];
        self.format.fill(&mut row, value);
        (area.y..area.y + area.height).try_for_each(|y| self.address(area.x, y)?.write(&row))
    }

    /// Copies from another surface with the same format, or from this one, stretching if the sizes differ.
    pub fn copy(
        &self,
        to: Area,
        source: &Self,
        from: Area,
        key: Option<u32>,
        mirror: Mirror,
    ) -> Result<(), BadAddress> {
        // All of it before writing: the two may be the same place.
        let mut data = source.read(from)?;
        let from_row = (from.width * source.format.bytes()) as usize;
        if mirror.left_right {
            data.chunks_exact_mut(from_row).for_each(|row| source.format.mirror(row));
        }
        let mut row = vec![0; (to.width * self.format.bytes()) as usize];
        for y in 0..to.height {
            let start = (y * from.height / to.height) as usize * from_row;
            let target = self.address(to.x, to.y + if mirror.up_down { to.height - 1 - y } else { y })?;
            if key.is_some() {
                target.read(&mut row)?;
            }
            self.format.copy(&mut row, &data[start..start + from_row], key);
            target.write(&row)?;
        }
        Ok(())
    }
}

impl Display {
    /// Whether the screen is the one of DirectDraw, and not of the windows.
    pub fn is_of_direct_draw(&self) -> bool {
        !self.draws.is_empty() && !self.is_left_to_windows
    }

    /// What is on the screen now, or was there last. `None` when nothing was ever shown.
    pub fn picture(&self) -> Option<Picture> {
        let Some(surface) = self.surfaces.values().find(|surface| surface.is_primary) else { return self.last.clone() };
        let palette = surface.palette.and_then(|palette| self.palettes.get(&palette));
        let palette = palette.map_or([0; 256], |palette| *palette.colors);
        let data = surface.read(surface.whole()).ok()?;
        let colors = surface.format.colors(&data, &palette).collect();
        Some(Picture { width: surface.width, height: surface.height, colors })
    }

    /// The part of the screen that the user sees, when it is not all: a game that only draws with GDI, in one window
    /// smaller than the desktop, is seen without the empty desktop around it.
    pub fn view(&self, windows: &Windows) -> Option<Area> {
        // Smaller ones are messages, or windows that are still opening.
        const SMALLEST: (u32, u32) = (160, 120);
        if self.is_of_direct_draw() {
            return None;
        }
        let screen = self.surfaces.values().find(|surface| surface.is_primary)?;
        let area = screen.area(windows.only_place()?)?;
        (area.width >= SMALLEST.0 && area.height >= SMALLEST.1 && area != screen.whole()).then_some(area)
    }

    /// Keeps the picture before its surface disappears.
    pub fn keep_picture(&mut self) {
        self.last = self.picture();
    }

    /// Shows the next surface. The pixels change places, so that the game keeps the same objects. `None` when there
    /// is no other surface. The only one behind a screen in the memory of the computer is copied, as DirectDraw does
    /// there: the game may correct only what changes in the next picture, such as Return to Krondor.
    pub fn flip(&mut self, front: u32) -> Option<()> {
        let back = self.surfaces.get(&front)?.back.clone();
        if let [only] = back[..]
            && let (Some(screen), Some(next)) = (self.surfaces.get(&front), self.surfaces.get(&only))
            && next.is_in_memory()
        {
            screen.copy(screen.whole(), next, next.whole(), None, Mirror::default()).ok()?;
            self.flips = self.flips.wrapping_add(1);
            return Some(());
        }
        let mut free = self.surfaces.get(&front)?.pixels;
        let last = *back.last()?;
        // What was on the screen goes to the end of the line.
        for handle in std::iter::once(last).chain(back.iter().rev().skip(1).copied()).chain([front]) {
            let surface = self.surfaces.get_mut(&handle)?;
            std::mem::swap(&mut surface.pixels, &mut free);
        }
        self.flips = self.flips.wrapping_add(1);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surface(pixels: u32, back: Vec<u32>) -> Surface {
        Surface {
            users: 1,
            width: 6,
            height: 4,
            format: Format::Indexed,
            pixels: Address(pixels),
            pitch: 8,
            is_lent: false,
            capabilities: 0,
            key: None,
            palette: None,
            clipper: None,
            is_locked: false,
            back,
            depth: None,
            is_primary: false,
            version: 0,
            notes: BTreeMap::new(),
        }
    }

    #[test]
    fn flip_shows_each_surface_in_turn() {
        let surfaces = [(1, surface(10, vec![2, 3])), (2, surface(20, vec![])), (3, surface(30, vec![]))].into();
        let mut display = Display { surfaces, ..Display::default() };
        let mut turns = Vec::new();
        for _ in 0..3 {
            display.flip(1).unwrap();
            turns.push([1, 2, 3].map(|handle| display.surfaces[&handle].pixels.0));
        }
        assert_eq!(turns, [[20, 30, 10], [30, 10, 20], [10, 20, 30]]);
        assert_eq!((display.flip(2), display.flips), (None, 3));
    }

    #[test]
    fn area_must_be_inside_the_surface() {
        let surface = surface(0, vec![]);
        assert_eq!(surface.pitch, 8);
        assert_eq!(surface.area([1, 2, 6, 4]), Some(Area { x: 1, y: 2, width: 5, height: 2 }));
        for corners in [[-1, 0, 2, 2], [0, 0, 7, 1], [0, 0, 1, 5], [2, 0, 2, 1], [3, 0, 1, 1]] {
            assert_eq!(surface.area(corners), None, "{corners:?}");
        }
    }
}
