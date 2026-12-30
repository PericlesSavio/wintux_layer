//! DISPLAY.DRV: the two functions of the screen driver that a program was seen to call by itself, instead of asking GDI.

use crate::api::{Call, Impl};
use crate::gui::gdi::mix2;
use crate::gui::palette;
use crate::user::{rdu16, wr32};

/// A color as programs give it (red in the low byte) from 0xRRGGBB, or the other way around.
fn swapped(color: u32) -> u32 {
    (color & 0xFF) << 16 | color & 0xFF00 | color >> 16 & 0xFF
}

/// ColorInfo(device, color, physical): the physical color nearest to a color; or, without a place for it, the color of
/// a physical one.
fn color_info(c: &mut Call) -> u32 {
    let (color, to) = (c.l(1), c.ptr(2));
    if !palette::enabled() {
        if to != 0 {
            // SAFETY: the program gives a double word.
            unsafe { wr32(to, color & 0xFF_FFFF) };
        }
        return color & 0xFF_FFFF;
    }
    let index = if to == 0 { color & 0xFF } else { palette::nearest(0, swapped(color)) };
    if to != 0 {
        // SAFETY: as above.
        unsafe { wr32(to, index) };
    }
    let [r, g, b, _] = palette::screen_entries(index as usize, 1)[0];
    u32::from_le_bytes([r, g, b, 0])
}

/// Where a pixel is in a picture in memory of 256 colors, which starts with: type (0), width, height, bytes in each
/// line, planes and bits (one byte each) and where its pixels are.
fn pixel_at(device: u32, x: i16, y: i16) -> Option<u32> {
    if device == 0 {
        return None;
    }
    // SAFETY: the program gives the picture.
    let field = |at: u32| unsafe { rdu16(device + at) };
    let inside = (0..field(2) as i32).contains(&(x as i32)) && (0..field(4) as i32).contains(&(y as i32));
    if field(0) != 0 || field(8) != 0x0801 || !inside {
        return None;
    }
    let bits = crate::cpu::ldt::linear(field(12), 0)? + field(10) as u32;
    Some(bits + y as u32 * field(6) as u32 + x as u32)
}

/// Pixel(device, x, y, physical color, drawing mode): draws a pixel, or gives its color when there is no mode.
fn pixel(c: &mut Call) -> u32 {
    const OUTSIDE: u32 = 0x8000_0000;
    let Some(at) = pixel_at(c.ptr(0), c.w(1) as i16, c.w(2) as i16) else { return OUTSIDE };
    let at = at as usize as *mut u8;
    // SAFETY: inside the picture.
    unsafe {
        if c.ptr(4) == 0 {
            return at.read() as u32;
        }
        let mode = rdu16(c.ptr(4)).clamp(1, 16) as u32;
        at.write(mix2(mode, c.l(3), at.read() as u32) as u8);
    }
    1
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "DISPLAY", name: "ORD2", sig: "plp", f: color_info },
    Impl { module: "DISPLAY", name: "ORD9", sig: "pwwlp", f: pixel },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_of_a_picture_in_memory() {
        let sel = crate::kernel::global_alloc(64).unwrap();
        let picture: [u16; 7] = [0, 5, 3, 6, 0x0801, 20, sel];
        let device = picture.as_ptr() as usize as u32;
        let bits = crate::cpu::ldt::linear(sel, 20).unwrap();
        assert_eq!(pixel_at(device, 4, 2), Some(bits + 16));
        assert_eq!((pixel_at(device, 5, 0), pixel_at(device, 0, -1), pixel_at(0, 0, 0)), (None, None, None));
    }

    #[test]
    fn colors_change_their_order() {
        assert_eq!((swapped(0x12_3456), swapped(0x56_3412)), (0x56_3412, 0x12_3456));
    }
}
