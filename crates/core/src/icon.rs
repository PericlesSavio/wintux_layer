//! The icon of a program, from its file: the first one, which is the one that Windows shows. Layouts from Microsoft's
//! "PE Format", from its documentation of `GRPICONDIR` and `BITMAPINFOHEADER` and, for programs of 16 bits, from "Executable-File
//! Header Format" of Windows 3.1.

use crate::bytes::{u16_at, u32_at};
use crate::resources;

/// An icon, from the top left corner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
    pub width: u32,
    pub height: u32,
    /// Each color as `0x00RRGGBB`, and how much it covers what is below, from 0 to 255.
    pub dots: Vec<(u32, u8)>,
}

impl Icon {
    /// Whether it would not be seen over a dark color.
    #[must_use]
    pub fn is_dark(&self) -> bool {
        const LIGHT: u32 = 0x40;
        const FEW: usize = 10;
        let seen = || self.dots.iter().filter(|dot| dot.1 > 127);
        let is_light = |color: u32| [16, 8, 0].into_iter().any(|shift| color >> shift & 0xFF >= LIGHT);
        seen().filter(|dot| is_light(dot.0)).count() * FEW < seen().count()
    }
}

/// Larger ones are damaged files.
const LARGEST_SECTION: u32 = 0x400_0000;
/// Icons are seen in this size: a larger one would lose dots.
const BEST_SIZE: u32 = 64;

/// Finds the icon of a program. `read` gives this many bytes of its file from a place, or fewer
/// at its end, so that a large file is not read
/// whole. `None` when it has no icon that can be read.
pub fn of_program(read: impl Fn(u64, usize) -> Option<Vec<u8>>) -> Option<Icon> {
    const HEADERS: usize = 0x1000;
    const SECTION: u32 = 40;
    const RESOURCES: u32 = 24 + 96 + 2 * 8;
    // Shorter files have no icon anyway.
    let start = read(0, 0x40)?;
    let headers = u32_at(&start, 0x3C).ok()?;
    let headers = read(headers.into(), HEADERS)?;
    if headers.starts_with(b"NE") {
        return of_win16(&read, u32_at(&start, 0x3C).ok()?, &headers);
    }
    let is_32_bits = u32_at(&headers, 0) == Ok(0x4550) && u16_at(&headers, 24) == Ok(0x10B);
    let root = u32_at(&headers, RESOURCES).ok().filter(|&root| is_32_bits && root != 0)?;
    let count = u32::from(u16_at(&headers, 6).ok()?);
    let first = 24 + u32::from(u16_at(&headers, 20).ok()?);
    let (address, data) = (0..count).find_map(|index| {
        let at = |field| u32_at(&headers, first + index * SECTION + field).ok();
        let (address, size, place) = (at(12)?, at(16)?, at(20)?);
        let is_it = (address..address.checked_add(size)?).contains(&root) && size <= LARGEST_SECTION;
        is_it.then(|| read(place.into(), size as usize)).flatten().map(|data| (address, data))
    })?;
    let four = |at: u32| u32_at(&data, at.checked_sub(address)?).ok();
    let part = |place: std::ops::Range<u32>| {
        data.get(place.start.checked_sub(address)? as usize..place.end.checked_sub(address)? as usize)
    };
    let group = part(resources::find_first(root, resources::ICONS, four)?)?;
    let icon = |number| part(resources::find(root, resources::ICON, number, four)?).and_then(from_bitmap);
    best_of(group, icon)
}

/// The same for a program of 16 bits, whose table of resources has the place of each one in the file.
fn of_win16(read: impl Fn(u64, usize) -> Option<Vec<u8>>, start: u32, headers: &[u8]) -> Option<Icon> {
    const LARGEST_TABLE: usize = 0x1_0000;
    /// Before the names of its own, the kinds have this bit in their numbers.
    const IS_NUMBER: u16 = 0x8000;
    let table = read(u64::from(start) + u64::from(u16_at(headers, 0x24).ok()?), LARGEST_TABLE)?;
    let shift = u32::from(u16_at(&table, 0).ok()?);
    // The kind, the number, the place and the size of each one.
    let mut all = Vec::new();
    let mut at = 2;
    while let Ok(kind) = u16_at(&table, at)
        && kind != 0
    {
        let count = u32::from(u16_at(&table, at + 2).ok()?);
        at += 8;
        for entry in (0..count).map(|index| at + index * 12) {
            let field = |field| u16_at(&table, entry + field).ok();
            let (Some(place), Some(size), Some(number)) = (field(0), field(2), field(6)) else { break };
            all.push((kind, number, u64::from(place).checked_shl(shift)?, usize::from(size).checked_shl(shift)?));
        }
        at += count * 12;
    }
    let part = |kind: u32, number: Option<u32>| {
        let is_it = |one: &&(u16, u16, _, _)| {
            u32::from(one.0 ^ IS_NUMBER) == kind && number.is_none_or(|number| u32::from(one.1 ^ IS_NUMBER) == number)
        };
        let &(_, _, place, size) = all.iter().find(is_it)?;
        read(place, size.min(LARGEST_SECTION as usize))
    };
    best_of(&part(resources::ICONS, None)?, |number| from_bitmap(&part(resources::ICON, Some(number))?))
}

/// The first one of a list that can be read and has something to see.
fn best_of(group: &[u8], icon: impl Fn(u32) -> Option<Icon>) -> Option<Icon> {
    best_first(group).into_iter().filter_map(icon).find(|icon| icon.dots.iter().any(|dot| dot.1 != 0))
}

/// The numbers of the icons of a list, from the one that looks best.
fn best_first(group: &[u8]) -> Vec<u32> {
    let mut icons: Vec<_> = group
        .get(6..)
        .unwrap_or_default()
        .as_chunks::<14>()
        .0
        .iter()
        .map(|entry| {
            let size = if entry[0] == 0 { 256 } else { u32::from(entry[0]) };
            let bits = match (u16::from_le_bytes([entry[6], entry[7]]), entry[2]) {
                (0, 0) => 8,
                (0, colors) => u16::from(colors > 2) * 3 + 1,
                (bits, _) => bits,
            };
            let number = u32::from(u16::from_le_bytes([entry[12], entry[13]]));
            let fits = size <= BEST_SIZE;
            (fits, bits, if fits { size } else { u32::MAX - size }, number)
        })
        .collect();
    icons.sort_by(|a, b| b.cmp(a));
    icons.into_iter().map(|icon| icon.3).collect()
}

/// Reads the picture of an icon: its colors, and then one bit for each dot, set where what is below is seen.
fn from_bitmap(data: &[u8]) -> Option<Icon> {
    /// The size of the description, which it starts with.
    const HEADER: usize = 40;
    const LARGEST: u32 = 256;
    if u32_at(data, 0) != Ok(40) || u32_at(data, 16) != Ok(0) {
        return None;
    }
    let (width, height) = (u32_at(data, 4).ok()?, u32_at(data, 8).ok()? / 2);
    if !(1..=LARGEST).contains(&width) || !(1..=LARGEST).contains(&height) {
        return None;
    }
    let bits = u32::from(u16_at(data, 14).ok()?);
    let palette_size = match (bits, u32_at(data, 32).ok()?) {
        (1 | 4 | 8, 0) => 1 << bits,
        (1 | 4 | 8, count) => count.min(256),
        (24 | 32, _) => 0,
        _ => return None,
    };
    let four = |at: usize| Some(u32::from_le_bytes(*data.get(at..)?.first_chunk()?));
    let row = |bits: u32| (width * bits).div_ceil(32) as usize * 4;
    let colors = HEADER + palette_size as usize * 4;
    let mask = colors + row(bits) * height as usize;
    let mut dots = Vec::with_capacity((width * height) as usize);
    // From the bottom to the top.
    for line in (0..height as usize).rev() {
        for x in 0..width as usize {
            let at = colors + line * row(bits);
            // The first dot is in the highest bits.
            let index = |bits: usize| {
                let byte = data.get(at + x * bits / 8)?;
                Some(usize::from(byte >> (8 - bits - x * bits % 8)) & ((1 << bits) - 1))
            };
            let value = match bits {
                24 => {
                    let &[blue, green, red] = data.get(at + x * 3..)?.first_chunk()?;
                    u32::from_le_bytes([blue, green, red, 0])
                }
                32 => four(at + x * 4)?,
                _ => {
                    let index = index(bits as usize)?;
                    if index < palette_size as usize { four(HEADER + index * 4)? } else { 0 }
                }
            };
            // Some old files end before the mask: then all of it is seen.
            let is_clear = data.get(mask + line * row(1) + x / 8).is_some_and(|byte| byte << (x % 8) & 0x80 != 0);
            dots.push((value, if is_clear { 0 } else { u8::MAX }));
        }
    }
    // With 32 bits, the highest ones say how much is seen, except in the files where they are all zero.
    let has_alpha = bits == 32 && dots.iter().any(|dot| dot.0 >> 24 != 0);
    for (color, cover) in &mut dots {
        if has_alpha {
            *cover = (*color >> 24) as u8;
        }
        *color &= 0xFF_FFFF;
    }
    Some(Icon { width, height, dots })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    /// Two dots by two: red and clear above, blue and green below.
    fn bitmap(bits: u16, palette: &[u32], rows: [[u8; 8]; 2]) -> Vec<u8> {
        let row = usize::from(2 * bits).div_ceil(32) * 4;
        let mut data = Vec::new();
        for word in [40, 2, 4, 1 | u32::from(bits) << 16, 0, 0, 0, 0, u32::try_from(palette.len()).unwrap(), 0] {
            data.extend(word.to_le_bytes());
        }
        palette.iter().for_each(|color| data.extend(color.to_le_bytes()));
        rows.iter().rev().for_each(|colors| data.extend(&colors[..row]));
        data.extend([0, 0, 0, 0, 0x40, 0, 0, 0]);
        data
    }

    const PALETTE: [u32; 4] = [0, 0xFF_0000, 0xFF, 0xFF00];
    const EXPECTED: [(u32, u8); 4] = [(0xFF_0000, 255), (0, 0), (0xFF, 255), (0xFF00, 255)];

    fn four_bits() -> Vec<u8> {
        bitmap(4, &PALETTE, [[0x10, 0, 0, 0, 0, 0, 0, 0], [0x23, 0, 0, 0, 0, 0, 0, 0]])
    }

    #[test]
    fn icons_are_read_with_each_number_of_colors() {
        let eight = bitmap(8, &PALETTE, [[1, 0, 0, 0, 0, 0, 0, 0], [2, 3, 0, 0, 0, 0, 0, 0]]);
        let true_color = bitmap(24, &[], [[0, 0, 255, 0, 0, 0, 0, 0], [255, 0, 0, 0, 255, 0, 0, 0]]);
        let without_alpha = bitmap(32, &[], [[0, 0, 255, 0, 0, 0, 0, 0], [255, 0, 0, 0, 0, 255, 0, 0]]);
        for data in [four_bits(), eight, true_color, without_alpha] {
            assert_eq!(from_bitmap(&data).unwrap().dots, EXPECTED);
        }
        let with_alpha = bitmap(32, &[], [[0, 0, 255, 128, 0, 0, 0, 0], [255, 0, 0, 255, 0, 255, 0, 1]]);
        let covers: Vec<u8> = from_bitmap(&with_alpha).unwrap().dots.iter().map(|dot| dot.1).collect();
        assert_eq!(covers, [128, 0, 255, 1]);
    }

    #[test]
    fn best_icon_has_more_colors_and_then_more_dots() {
        let entry =
            |size: u8, colors: u8, bits: u8, number: u8| [size, size, colors, 0, 1, 0, bits, 0, 0, 0, 0, 0, number, 0];
        let mut group = vec![0, 0, 1, 0, 5, 0];
        for entry in
            [entry(32, 16, 4, 1), entry(32, 0, 8, 2), entry(48, 0, 8, 3), entry(0, 0, 32, 4), entry(16, 16, 0, 5)]
        {
            group.extend(entry);
        }
        assert_eq!(best_first(&group), [3, 2, 1, 5, 4]);
        assert!(best_first(&[]).is_empty());
    }

    /// A program with only a section of resources: a list with one icon.
    fn program() -> Vec<u8> {
        let mut data = vec![0; 0x400];
        let mut put = |at: usize, value: u32| data[at..at + 4].copy_from_slice(&value.to_le_bytes());
        put(0x3C, 0x40);
        put(0x40, 0x4550);
        put(0x44, 0x1_014C);
        put(0x54, 0xE0);
        put(0x58, 0x10B);
        put(0x40 + 136, 0x1000);
        for (field, value) in [(12, 0x1000), (16, 0x200), (20, 0x200)] {
            put(0x40 + 24 + 0xE0 + field, value);
        }
        // The kinds, and then for each one its name, its language and where its data is.
        put(0x20C, 2 << 16);
        for (index, (kind, name, place, size)) in
            [(resources::ICON, 7, 0x120_u32, 96_u32), (resources::ICONS, 1, 0x100, 20)].into_iter().enumerate()
        {
            let table = u32::try_from(index).unwrap() * 0x40 + 0x20;
            let at = |offset: u32| (0x200 + table + offset) as usize;
            put(0x210 + index * 8, kind);
            put(0x214 + index * 8, 1 << 31 | table);
            put(at(12), 1 << 16);
            put(at(16), name);
            put(at(20), 1 << 31 | (table + 0x18));
            put(at(0x18 + 12), 1 << 16);
            put(at(0x18 + 20), table + 0x30);
            put(at(0x30), 0x1000 + place);
            put(at(0x34), size);
        }
        data[0x300..0x314].copy_from_slice(&[0, 0, 1, 0, 1, 0, 2, 2, 4, 0, 1, 0, 4, 0, 72, 0, 0, 0, 7, 0]);
        let icon = four_bits();
        data[0x320..0x320 + icon.len()].copy_from_slice(&icon);
        data
    }

    /// The same of 16 bits.
    fn win16_program() -> Vec<u8> {
        let mut data = vec![0; 0x200];
        let mut put = |at: usize, words: &[u16]| {
            let bytes = words.iter().flat_map(|word| word.to_le_bytes());
            data.iter_mut().skip(at).zip(bytes).for_each(|(to, byte)| *to = byte);
        };
        put(0x3C, &[0x40]);
        put(0x40, &[u16::from_le_bytes(*b"NE")]);
        put(0x40 + 0x24, &[0x40]);
        // Places and sizes in pieces of 16 bytes.
        put(0x80, &[4, 0x8003, 1, 0, 0, 0x12, 6, 0, 0x8007, 0, 0, 0x800E, 1, 0, 0, 0x10, 2, 0, 0x8100, 0, 0, 0]);
        data[0x100..0x114].copy_from_slice(&[0, 0, 1, 0, 1, 0, 2, 2, 4, 0, 1, 0, 4, 0, 72, 0, 0, 0, 7, 0]);
        let icon = four_bits();
        data[0x120..0x120 + icon.len()].copy_from_slice(&icon);
        data
    }

    fn read_from(data: &[u8]) -> Option<Icon> {
        of_program(|start, size| {
            let start = usize::try_from(start).ok()?;
            // As the end of a file, which gives less than what was asked.
            Some(data.get(start..(start + size).min(data.len()))?.to_vec())
        })
    }

    #[test]
    fn icon_is_found_in_a_program() {
        assert_eq!(read_from(&program()).unwrap().dots, EXPECTED);
        assert_eq!(read_from(&win16_program()).unwrap().dots, EXPECTED);
        assert_eq!(read_from(b"MZ"), None);
        assert_eq!(read_from(&[]), None);
    }

    #[test]
    fn damaged_programs_are_only_refused() {
        for program in [program(), win16_program()] {
            for_each_seed(3000, |random| {
                let mut data = program.clone();
                for _ in 0..4 {
                    let at = random.below(u32::try_from(data.len()).unwrap()) as usize;
                    data[at] = random.byte();
                }
                let _ = read_from(&data);
            });
        }
    }
}
