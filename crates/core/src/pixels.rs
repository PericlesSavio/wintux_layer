//! Pixels as old games store them, and the pictures that people can see.

/// How a pixel is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// One byte: the number of a color in the palette.
    Indexed,
    /// Two bytes: 5 bits of red, 6 of green and 5 of blue.
    Rgb565,
    /// Two bytes: 4 bits of how opaque it is, then of red, green and blue. Only for surfaces that games draw from;
    /// the screen has no such mode.
    Argb4444,
    /// Two bytes: one bit for opaque or not, then 5 of red, of green and of blue. Also only to draw from.
    Argb1555,
    /// Two bytes: 5 bits of red, of green and of blue. Only for bitmaps in memory, as the two below.
    Rgb555,
    /// Three bytes: blue, green and red.
    Rgb888,
    /// Four bytes: blue, green, red and one that is not used.
    Rgb8888,
    /// Four bytes: blue, green, red and how opaque it is. Only to draw from.
    Argb8888,
}

/// Colors as `0x00RRGGBB`.
pub type Palette = [u32; 256];

/// Takes numbers of colors out of bytes that keep several of them, of 1 or 4 bits each, the first one in the highest
/// bits. The first `skipped` ones are left out.
pub fn unpack(bits: u32, skipped: u32, bytes: &[u8], numbers: &mut [u8]) {
    for (number, place) in numbers.iter_mut().zip(skipped..) {
        let byte = bytes.get((place * bits / 8) as usize).copied().unwrap_or(0);
        *number = byte >> (8 - bits - place * bits % 8) & ((1 << bits) - 1);
    }
}

/// The way back, which leaves the other numbers of the bytes as they are.
pub fn pack(bits: u32, skipped: u32, numbers: &[u8], bytes: &mut [u8]) {
    for (number, place) in numbers.iter().zip(skipped..) {
        let Some(byte) = bytes.get_mut((place * bits / 8) as usize) else { return };
        let (shift, mask) = (8 - bits - place * bits % 8, (1 << bits) - 1);
        *byte = *byte & !(mask << shift) | (number & mask) << shift;
    }
}

/// Something to show, with colors as `0x00RRGGBB`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub colors: Vec<u32>,
}

impl Picture {
    /// Only this part, which must be inside.
    #[must_use]
    pub fn part(&self, x: u32, y: u32, width: u32, height: u32) -> Self {
        let rows = self.colors.chunks_exact(self.width.max(1) as usize).skip(y as usize).take(height as usize);
        let colors = rows.flat_map(|row| row.iter().skip(x as usize).take(width as usize)).copied().collect();
        Self { width, height, colors }
    }

    /// Puts another picture over a place of this one: left, top, width and height. It is stretched to the place, and
    /// what is outside of this one is cut.
    pub fn stretch(&mut self, other: &Self, [left, top, width, height]: [i32; 4]) {
        if width <= 0 || height <= 0 || other.colors.is_empty() {
            return;
        }
        // From each point of the place to the one of the other picture.
        let from = |point: u32, start: i32, size: i32, whole: u32| {
            let inside = i64::from(point) - i64::from(start);
            let place = (0..i64::from(size)).contains(&inside).then(|| inside * i64::from(whole) / i64::from(size))?;
            usize::try_from(place).ok()
        };
        let columns: Vec<Option<usize>> = (0..self.width).map(|x| from(x, left, width, other.width)).collect();
        for (y, row) in (0..).zip(self.colors.chunks_exact_mut(self.width.max(1) as usize)) {
            let Some(other_y) = from(y, top, height, other.height) else { continue };
            let other = &other.colors[other_y * other.width as usize..][..other.width as usize];
            for (color, x) in row.iter_mut().zip(&columns) {
                if let Some(x) = *x {
                    *color = other[x];
                }
            }
        }
    }

    /// Puts another picture over this one, with its corner at `x` and `y`. What is outside of this one is cut.
    pub fn put(&mut self, other: &Self, x: u32, y: u32) {
        let width = other.width.min(self.width.saturating_sub(x)) as usize;
        for row in 0..other.height.min(self.height.saturating_sub(y)) {
            let to = ((y + row) * self.width + x) as usize;
            let from = (row * other.width) as usize;
            self.colors[to..to + width].copy_from_slice(&other.colors[from..from + width]);
        }
    }
}

impl Format {
    pub fn from_bits(bits: u32) -> Option<Self> {
        match bits {
            8 => Some(Self::Indexed),
            16 => Some(Self::Rgb565),
            _ => None,
        }
    }

    pub fn bytes(self) -> u32 {
        match self {
            Self::Indexed => 1,
            Self::Rgb565 | Self::Argb4444 | Self::Argb1555 | Self::Rgb555 => 2,
            Self::Rgb888 => 3,
            Self::Rgb8888 | Self::Argb8888 => 4,
        }
    }

    fn pixel(self, bytes: &[u8]) -> u32 {
        match (self, bytes) {
            (Self::Indexed, &[value]) => value.into(),
            (Self::Rgb565 | Self::Argb4444 | Self::Argb1555 | Self::Rgb555, &[low, high]) => {
                u16::from_le_bytes([low, high]).into()
            }
            (Self::Rgb888, &[blue, green, red]) | (Self::Rgb8888, &[blue, green, red, _]) => {
                u32::from_le_bytes([blue, green, red, 0])
            }
            (Self::Argb8888, &[blue, green, red, opaque]) => u32::from_le_bytes([blue, green, red, opaque]),
            _ => 0,
        }
    }

    /// Fills a row with one value.
    pub fn fill(self, row: &mut [u8], value: u32) {
        let bytes = value.to_le_bytes();
        for pixel in row.chunks_exact_mut(self.bytes() as usize) {
            pixel.copy_from_slice(&bytes[..self.bytes() as usize]);
        }
    }

    /// Turns a row around, from left to right.
    pub fn mirror(self, row: &mut [u8]) {
        // The bytes of each pixel are turned around twice, and stay in their order.
        row.reverse();
        row.chunks_exact_mut(self.bytes() as usize).for_each(<[u8]>::reverse);
    }

    /// Copies a row into another one, stretching it if the sizes differ. Pixels with the value `key` stay as they are.
    pub fn copy(self, to: &mut [u8], from: &[u8], key: Option<u32>) {
        if key.is_none() && to.len() == from.len() {
            to.copy_from_slice(from);
            return;
        }
        let size = self.bytes() as usize;
        let (to_width, from_width) = (to.len() / size, from.len() / size);
        for (x, pixel) in to.chunks_exact_mut(size).enumerate() {
            let start = x * from_width / to_width * size;
            let source = &from[start..start + size];
            if key != Some(self.pixel(source)) {
                pixel.copy_from_slice(source);
            }
        }
    }

    /// The points of a texture, as `0xAARRGGBB`, with how opaque each one is. The ones with the value `key` are all
    /// zero.
    pub fn texels(self, data: &[u8], palette: &Palette, key: Option<u32>) -> Vec<u32> {
        let values = data.chunks_exact(self.bytes() as usize).map(|bytes| self.pixel(bytes));
        self.colors(data, palette)
            .zip(values)
            .map(|(color, value)| {
                let opaque = match self {
                    Self::Argb4444 => (value >> 12) * 0x11,
                    Self::Argb1555 => (value >> 15) * 0xFF,
                    Self::Argb8888 => value >> 24,
                    _ => 0xFF,
                };
                if Some(value) == key { 0 } else { opaque << 24 | color }
            })
            .collect()
    }

    /// The colors of a row.
    pub fn colors(self, row: &[u8], palette: &Palette) -> impl Iterator<Item = u32> {
        row.chunks_exact(self.bytes() as usize).map(move |bytes| match (self, self.pixel(bytes)) {
            (Self::Indexed, index) => palette[index as usize],
            (Self::Rgb565, value) => {
                // The highest bits are repeated in the lowest ones, so that the maximum becomes 255.
                let wide = |value: u32, bits: u32| value << (8 - bits) | value >> (2 * bits - 8);
                wide(value >> 11, 5) << 16 | wide(value >> 5 & 0x3F, 6) << 8 | wide(value & 0x1F, 5)
            }
            (Self::Rgb555 | Self::Argb1555, value) => {
                let wide = |value: u32| value << 3 | value >> 2;
                wide(value >> 10 & 0x1F) << 16 | wide(value >> 5 & 0x1F) << 8 | wide(value & 0x1F)
            }
            (Self::Rgb888 | Self::Rgb8888, value) => value,
            (Self::Argb8888, value) => value & 0xFF_FFFF,
            // How opaque it is is left out; each part of 4 bits becomes one of 8 by being repeated.
            (Self::Argb4444, value) => {
                ((value >> 8 & 0xF) * 0x11_0000) | ((value >> 4 & 0xF) * 0x1100) | ((value & 0xF) * 0x11)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_of_few_bits_share_their_bytes() {
        let mut numbers = [0; 3];
        unpack(4, 1, &[0x12, 0x34], &mut numbers);
        assert_eq!(numbers, [2, 3, 4]);
        unpack(1, 6, &[0b10, 0b1000_0000], &mut numbers);
        assert_eq!(numbers, [1, 0, 1]);
        let mut bytes = [0x12, 0x34];
        pack(4, 1, &[0xA, 0xB], &mut bytes);
        assert_eq!(bytes, [0x1A, 0xB4]);
        pack(1, 7, &[1, 0], &mut bytes);
        assert_eq!(bytes, [0x1B, 0x34]);
    }

    #[test]
    fn colors_use_the_whole_range() {
        let mut palette = [0; 256];
        (0..).zip(&mut palette).for_each(|(index, color)| *color = index * 0x01_0101);
        assert_eq!(Format::Indexed.colors(&[0, 7, 255], &palette).collect::<Vec<_>>(), [0, 0x07_0707, 0xFF_FFFF]);
        let row: Vec<u8> = [0xFFFFu16, 0xF800, 0x07E0, 0x001F, 0x8410].iter().flat_map(|v| v.to_le_bytes()).collect();
        let colors: Vec<u32> = Format::Rgb565.colors(&row, &palette).collect();
        assert_eq!(colors, [0xFF_FFFF, 0xFF_0000, 0x00_FF00, 0x00_00FF, 0x84_8284]);
        let row: Vec<u8> = [0xFFFFu16, 0x0F00, 0x80F0, 0x000F, 0x1234].iter().flat_map(|v| v.to_le_bytes()).collect();
        let colors: Vec<u32> = Format::Argb4444.colors(&row, &palette).collect();
        assert_eq!(colors, [0xFF_FFFF, 0xFF_0000, 0x00_FF00, 0x00_00FF, 0x22_3344]);
    }

    #[test]
    fn points_of_textures_have_how_opaque_they_are() {
        let data: Vec<u8> = [0xFFFFu16, 0x7C00, 0x8000, 0x1234].iter().flat_map(|v| v.to_le_bytes()).collect();
        let points = |format: Format, key| format.texels(&data, &[0; 256], key);
        assert_eq!(points(Format::Argb1555, None)[..3], [0xFFFF_FFFF, 0x00FF_0000, 0xFF00_0000]);
        assert_eq!(points(Format::Argb4444, None), [0xFFFF_FFFF, 0x77CC_0000, 0x8800_0000, 0x1122_3344]);
        assert_eq!(points(Format::Rgb565, Some(0x8000))[..3], [0xFFFF_FFFF, 0xFF7B_8200, 0]);
    }

    #[test]
    fn copy_skips_the_key_and_stretches() {
        let mut row = [9; 6];
        Format::Indexed.copy(&mut row, &[1, 2, 3], Some(2));
        assert_eq!(row, [1, 1, 9, 9, 3, 3]);
        Format::Indexed.copy(&mut row[..3], &[1, 2, 3, 4, 5, 6], None);
        assert_eq!(row, [1, 3, 5, 9, 3, 3]);
        let mut row = [0; 4];
        Format::Rgb565.copy(&mut row, &[1, 2, 3, 4], Some(0x0201));
        assert_eq!(row, [0, 0, 3, 4]);
    }

    #[test]
    fn mirror_turns_the_pixels_and_not_their_bytes() {
        let mut row = [1, 2, 3, 4, 5, 6];
        Format::Rgb565.mirror(&mut row);
        assert_eq!(row, [5, 6, 3, 4, 1, 2]);
        Format::Rgb888.mirror(&mut row);
        assert_eq!(row, [4, 1, 2, 5, 6, 3]);
    }

    #[test]
    fn fill_uses_the_lowest_bytes_of_the_value() {
        let mut row = [0; 4];
        Format::Rgb565.fill(&mut row, 0xAABB_1234);
        assert_eq!(row, [0x34, 0x12, 0x34, 0x12]);
    }

    #[test]
    fn a_picture_is_stretched_and_cut() {
        let other = Picture { width: 2, height: 1, colors: vec![1, 2] };
        let stretched = |place| {
            let mut picture = Picture { width: 4, height: 2, colors: vec![0; 8] };
            picture.stretch(&other, place);
            picture.colors
        };
        assert_eq!(stretched([0, 0, 4, 1]), [1, 1, 2, 2, 0, 0, 0, 0]);
        assert_eq!(stretched([-1, 1, 2, 9]), [0, 0, 0, 0, 2, 0, 0, 0]);
        assert_eq!(stretched([3, 0, 2, 2]), [0, 0, 0, 1, 0, 0, 0, 1]);
        assert_eq!(stretched([0, 0, 0, 2]), [0; 8]);
    }
}
