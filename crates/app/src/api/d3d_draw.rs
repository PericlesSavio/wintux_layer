//! Draws for Direct3D on the surfaces of DirectDraw, with the states that the game chose.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

use wintux_core::pixels::Format;
use wintux_core::raster::{Beyond, Compare, Corner, Fog, Limits, Mix, Point, Style, Texture};

use crate::api::com::{Failure, unsupported};
use crate::api::d3d::{self, Group};
use crate::display::{Area, Surface, new_version};
use crate::guest::Address;
use crate::scene::Drawing;
use crate::state;

/// What is kept from one drawing to the next one.
#[derive(Default)]
struct Kept {
    /// The device and its style, until the game changes a state.
    style: Option<(u32, Style)>,
    /// The textures by their surface, with the version of the picture that they were made from.
    textures: BTreeMap<u32, (u64, Arc<Texture>)>,
}

fn kept() -> MutexGuard<'static, Kept> {
    static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn forget_style() {
    kept().style = None;
}

/// Reads the states of a device. What we do not have is told in the report.
fn read_style(device: u32) -> Style {
    let render = |kind| d3d::state_of(device, Group::Render, kind);
    let stage = |kind| d3d::state_of(device, Group::Stage(0), kind);
    let mix = |kind| {
        let mix = Mix { operation: stage(kind), first: stage(kind + 1), second: stage(kind + 2) };
        if !mix.is_known() {
            unsupported(&format!("Direct3D: colors by the operation {}", mix.operation));
        }
        mix
    };
    let beyond = |kind| match stage(kind) {
        1 => Beyond::Again,
        3 => Beyond::Last,
        other => {
            unsupported(&format!("Direct3D: textures that go on by the way {other}"));
            Beyond::Again
        }
    };
    let is_on = |kind| render(kind) != 0;
    let number = |kind| f32::from_bits(render(kind));
    let fog = is_on(28).then(|| Fog {
        color: render(34),
        depth: match render(35) {
            0 => None,
            3 => Some((number(36), number(37))),
            other => {
                unsupported(&format!("Direct3D: fog of kind {other}"));
                Some((number(36), number(37)))
            }
        },
    });
    if d3d::state_of(device, Group::Stage(1), 1) != 1 && d3d::state_of(device, Group::Texture, 1) != 0 {
        unsupported("Direct3D: two textures at once");
    }
    Style {
        depth: is_on(7).then(|| Compare(render(23))),
        writes_depth: is_on(14),
        opaque: is_on(15).then(|| (Compare(render(25)), u8::try_from(render(24)).unwrap_or(u8::MAX))),
        blend: is_on(27).then(|| (render(19), render(20))),
        color: mix(1),
        opacity: mix(4),
        factor: render(60),
        beyond: (beyond(13), beyond(14)),
        is_smooth: stage(16) == 2,
        has_key: is_on(41),
        has_shine: is_on(29),
        is_flat: render(9) == 1,
        is_deep: is_on(4),
        hidden: render(22),
        fog,
    }
}

/// The part of the surface where a device may draw: its viewport, or all of it.
fn limits(viewport: u32, target: &Surface) -> Limits {
    let area = |kind| d3d::state_of(viewport, Group::Area, kind);
    let range = |start: u32, size: u32, limit: u32| {
        let end = if size == 0 { limit } else { start.saturating_add(size).min(limit) };
        start.min(end)..end
    };
    Limits { x: range(area(0), area(2), target.width), y: range(area(1), area(3), target.height) }
}

/// How the corners are in memory, by `D3DFVF`.
struct Layout {
    size: u32,
    color: Option<usize>,
    shine: Option<usize>,
    place: Option<usize>,
}

impl Layout {
    /// Only corners already on the screen.
    fn new(format: u32) -> Result<Self, Failure> {
        const POSITION: u32 = 0x00E;
        const ON_SCREEN: u32 = 0x004;
        const NORMAL: u32 = 0x010;
        const RESERVED: u32 = 0x020;
        const COLOR: u32 = 0x040;
        const SHINE: u32 = 0x080;
        if format & POSITION != ON_SCREEN || format & NORMAL != 0 || format >> 16 != 0 {
            return Err(unsupported(&format!("Direct3D: corners of the format {format:#x}")));
        }
        let mut size = 16;
        let mut take = |has: bool, bytes: usize| {
            let start = size;
            size += if has { bytes } else { 0 };
            has.then_some(start)
        };
        take(format & RESERVED != 0, 4);
        let color = take(format & COLOR != 0, 4);
        let shine = take(format & SHINE != 0, 4);
        let places = format >> 8 & 0xF;
        let place = take(places > 0, 8 * places as usize);
        Ok(Self { size: u32::try_from(size).unwrap_or(0), color, shine, place })
    }

    fn read(&self, bytes: &[u8]) -> Corner {
        let number =
            |at: usize| bytes.get(at..at + 4).and_then(|bytes| bytes.try_into().ok()).map_or(0, u32::from_le_bytes);
        let real = |at| f32::from_bits(number(at));
        Corner {
            x: real(0),
            y: real(4),
            z: real(8),
            near: real(12),
            color: self.color.map_or(u32::MAX, number),
            shine: self.shine.map_or(0xFF00_0000, number),
            u: self.place.map_or(0.0, real),
            v: self.place.map_or(0.0, |at| real(at + 4)),
        }
    }
}

/// More than any game of the time draws at once.
const MAX_CORNERS: u32 = 0x1_0000;

/// Where the corners are, and their format, which is `D3DFVF`.
pub struct Corners {
    pub format: u32,
    pub from: Address,
    pub count: u32,
    /// Bytes from one to the next one. Without it, only what the format needs.
    pub size: Option<u32>,
}

/// Numbers of 16 bits that tell which corners to draw, where the first corner has the number `first`.
pub struct Order {
    pub from: Address,
    pub count: u32,
    pub first: u32,
}

fn read_corners(corners: &Corners) -> Result<Vec<Corner>, Failure> {
    const MAX_SIZE: u32 = 256;
    let layout = Layout::new(corners.format)?;
    let size = corners.size.unwrap_or(layout.size);
    if corners.count > MAX_CORNERS || !(layout.size..=MAX_SIZE).contains(&size) {
        return Err(Failure::INVALID_PARAMETERS);
    }
    let mut bytes = vec![0; (corners.count * size) as usize];
    corners.from.read(&mut bytes)?;
    Ok(bytes.chunks_exact(size as usize).map(|corner| layout.read(corner)).collect())
}

/// The corners in the order that the game gives.
fn in_order(corners: &[Corner], order: &Order) -> Result<Vec<Corner>, Failure> {
    // Each one may be used many times.
    const MOST: u32 = 6 * MAX_CORNERS;
    if order.count > MOST {
        return Err(Failure::INVALID_PARAMETERS);
    }
    let mut bytes = vec![0; order.count as usize * 2];
    order.from.read(&mut bytes)?;
    let places = bytes.as_chunks::<2>().0.iter().map(|bytes| u32::from(u16::from_le_bytes(*bytes)));
    let corner = |place: u32| corners.get(place.checked_sub(order.first)? as usize).copied();
    places.map(|place| corner(place).ok_or(Failure::INVALID_PARAMETERS)).collect()
}

/// Draws what the corners say: `D3DPRIMITIVETYPE`.
pub fn draw(device: u32, kind: u32, corners: Corners, order: Option<Order>) -> Result<(), Failure> {
    if !(1..=6).contains(&kind) {
        return Err(Failure::INVALID_PARAMETERS);
    }
    let mut corners = read_corners(&corners)?;
    if let Some(order) = order {
        corners = in_order(&corners, &order)?;
    }
    let target = d3d::state_of(device, Group::Target, 0);
    // A device without viewports is its own one.
    let viewport = match d3d::state_of(device, Group::Viewport, 0) {
        0 => device,
        viewport => viewport,
    };
    let texture = d3d::surface_of(d3d::state_of(device, Group::Texture, 0));

    let mut kept = kept();
    let kept = &mut *kept;
    let style = match &kept.style {
        Some((owner, style)) if *owner == device => *style,
        _ => {
            let style = read_style(device);
            kept.style = Some((device, style));
            style
        }
    };
    let mut display = state::get().display_to_draw();
    let display = &mut *display;
    if let Some(target) = display.surfaces.get_mut(&target) {
        target.version = new_version();
    }
    let (handle, target) = (target, display.surfaces.get(&target).ok_or(Failure::INVALID_OBJECT)?);
    if !matches!(target.format, Format::Rgb565 | Format::Rgb8888) {
        return Err(unsupported("Direct3D: drawing on a surface without 16 or 32 bits"));
    }
    let depths = target.depth.filter(|depths| {
        let depths = display.surfaces.get(depths);
        depths.is_some_and(|depths| depths.width >= target.width && depths.height >= target.height)
    });
    let style = Style { depth: style.depth.filter(|_| depths.is_some()), ..style };
    if let Some((handle, surface)) = texture.and_then(|handle| Some((handle, display.surfaces.get(&handle)?))) {
        let is_new = kept.textures.get(&handle).is_none_or(|(version, _)| *version != surface.version);
        if is_new || surface.is_locked {
            // It may have been drawn too.
            display.scene.paint(&display.surfaces);
            // The ones of surfaces that are gone go too.
            kept.textures.retain(|handle, _| display.surfaces.contains_key(handle));
            kept.textures.insert(handle, (surface.version, Arc::new(read_texture(surface)?)));
        }
    }
    let style =
        Style { has_key: style.has_key && has_key(texture.and_then(|handle| display.surfaces.get(&handle))), ..style };
    let texture = texture.and_then(|handle| kept.textures.get(&handle)).map(|(_, texture)| Arc::clone(texture));
    let limits = limits(viewport, target);
    display.scene.add(Drawing { target: handle, depths, limits, kind, corners, texture, style }, &display.surfaces);
    Ok(())
}

fn has_key(texture: Option<&Surface>) -> bool {
    texture.is_some_and(|texture| texture.key.is_some())
}

fn read_texture(surface: &Surface) -> Result<Texture, Failure> {
    let data = surface.read(surface.whole())?;
    if surface.format == Format::Indexed {
        return Err(unsupported("Direct3D: textures with a palette"));
    }
    let points = surface.format.texels(&data, &[0; 256], surface.key);
    Ok(Texture { width: surface.width, height: surface.height, points })
}

/// Fills parts of the surface of a device with a color, of their depth, or of both. Only inside of its viewport, and
/// all of it without areas.
pub fn clear(
    (device, viewport): (u32, u32),
    areas: Option<(Address, u32)>,
    what: u32,
    color: u32,
    depth: f32,
) -> Result<(), Failure> {
    const COLOR: u32 = 1;
    const DEPTH: u32 = 2;
    const MAX_AREAS: u32 = 1024;
    let target = d3d::state_of(device, Group::Target, 0);
    let wanted = match areas {
        None => vec![[0, 0, i32::MAX, i32::MAX]],
        Some((areas, count)) => (0..count.min(MAX_AREAS))
            .map(|index| Ok(areas.after(index * 16)?.read_numbers::<4>()?.map(u32::cast_signed)))
            .collect::<Result<Vec<_>, Failure>>()?,
    };
    let mut display = state::get().display();
    if let Some(target) = display.surfaces.get_mut(&target) {
        target.version = new_version();
    }
    let target = display.surfaces.get(&target).ok_or(Failure::INVALID_OBJECT)?;
    let depths = target.depth.and_then(|depth| display.surfaces.get(&depth));
    let limits = limits(viewport, target);
    for [left, top, right, bottom] in wanted {
        let inside = |place: i32, limits: &std::ops::Range<u32>| {
            u32::try_from(place).unwrap_or(0).clamp(limits.start, limits.end)
        };
        let (x, y) = (inside(left, &limits.x), inside(top, &limits.y));
        let (width, height) = (inside(right, &limits.x).saturating_sub(x), inside(bottom, &limits.y).saturating_sub(y));
        if width == 0 || height == 0 {
            continue;
        }
        let area = Area { x, y, width, height };
        if what & COLOR != 0 {
            let is_wide = target.format == Format::Rgb8888;
            target.fill(area, if is_wide { u32::narrow(color) } else { u16::narrow(color).into() })?;
        }
        if what & DEPTH != 0
            && let Some(depths) = depths.filter(|depths| x + width <= depths.width && y + height <= depths.height)
        {
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "it is inside the range")]
            let far = (depth.clamp(0.0, 1.0) * 65535.0) as u32;
            depths.fill(area, far)?;
        }
    }
    Ok(())
}
