//! The 256-color screen some programs need: logical palettes and the colors on the screen that they change.
//!
//! Pixels stay 0xAARRGGBB. On such a screen, the pixels that came from one of the entries 1 to 254 have its number in
//! the alpha byte (0 is a pixel never painted and 255 any other color), so that AnimatePalette can find them.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Entry of a logical palette: red, green, blue and flags.
pub type Entry = [u8; 4];
const PC_RESERVED: u8 = 1;

/// The first ten colors and the last ten, which belong to the system.
const FIXED: [u32; 20] = [
    0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xC0C0C0, 0xC0DCC0, 0xA6CAF0, 0xFFFBF0,
    0xA0A0A4, 0x808080, 0xFF0000, 0x00FF00, 0xFFFF00, 0x0000FF, 0xFF00FF, 0x00FFFF, 0xFFFFFF,
];

/// The colors between those of the system in the halftone palette of WinG: a cube of 6 x 6 x 6 and grays, in an order
/// that programs know by heart (Comet Busters! has a table from the colors to these numbers).
#[rustfmt::skip]
const HALFTONE: [u32; 236] = [
    0x040404, 0x080808, 0x0C0C0C, 0x111111, 0x161616, 0x1C1C1C, 0x222222, 0x292929, 0x555555, 0x4D4D4D, 0x424242,
    0x393939, 0x818181, 0x810000, 0x008100, 0x818100, 0x000081, 0x810081, 0x008181, 0x330000, 0x660000, 0x990000,
    0xCC0000, 0x003300, 0x333300, 0x663300, 0x993300, 0xCC3300, 0xFF3300, 0x006600, 0x336600, 0x666600, 0x996600,
    0xCC6600, 0xFF6600, 0x009900, 0x339900, 0x669900, 0x999900, 0xCC9900, 0xFF9900, 0x00CC00, 0x33CC00, 0x66CC00,
    0x99CC00, 0xCCCC00, 0xFFCC00, 0x66FF00, 0x99FF00, 0xCCFF00, 0x000033, 0x330033, 0x660033, 0x990033, 0xCC0033,
    0xFF0033, 0x003333, 0x333333, 0x663333, 0x993333, 0xCC3333, 0xFF3333, 0x006633, 0x336633, 0x666633, 0x996633,
    0xCC6633, 0xFF6633, 0x009933, 0x339933, 0x669933, 0x999933, 0xCC9933, 0xFF9933, 0x00CC33, 0x33CC33, 0x66CC33,
    0x99CC33, 0xCCCC33, 0xFFCC33, 0x33FF33, 0x66FF33, 0x99FF33, 0xCCFF33, 0xFFFF33, 0x000066, 0x330066, 0x660066,
    0x990066, 0xCC0066, 0xFF0066, 0x003366, 0x333366, 0x663366, 0x993366, 0xCC3366, 0xFF3366, 0x006666, 0x336666,
    0x666666, 0x996666, 0xCC6666, 0x009966, 0x339966, 0x669966, 0x999966, 0xCC9966, 0xFF9966, 0x00CC66, 0x33CC66,
    0x99CC66, 0xCCCC66, 0xFFCC66, 0x00FF66, 0x33FF66, 0x99FF66, 0xCCFF66, 0xFF00CC, 0xCC00FF, 0x009999, 0x993399,
    0x990099, 0xCC0099, 0x000099, 0x333399, 0x660099, 0xCC3399, 0xFF0099, 0x006699, 0x336699, 0x663399, 0x996699,
    0xCC6699, 0xFF3399, 0x339999, 0x669999, 0x999999, 0xCC9999, 0xFF9999, 0x00CC99, 0x33CC99, 0x66CC66, 0x99CC99,
    0xCCCC99, 0xFFCC99, 0x00FF99, 0x33FF99, 0x66CC99, 0x99FF99, 0xCCFF99, 0xFFFF99, 0x0000CC, 0x330099, 0x6600CC,
    0x9900CC, 0xCC00CC, 0x003399, 0x3333CC, 0x6633CC, 0x9933CC, 0xCC33CC, 0xFF33CC, 0x0066CC, 0x3366CC, 0x666699,
    0x9966CC, 0xCC66CC, 0xFF6699, 0x0099CC, 0x3399CC, 0x6699CC, 0x9999CC, 0xCC99CC, 0xFF99CC, 0x00CCCC, 0x33CCCC,
    0x66CCCC, 0x99CCCC, 0xCCCCCC, 0xFFCCCC, 0x00FFCC, 0x33FFCC, 0x66FF99, 0x99FFCC, 0xCCFFCC, 0xFFFFCC, 0x3300CC,
    0x6600FF, 0x9900FF, 0x0033CC, 0x3333FF, 0x6633FF, 0x9933FF, 0xCC33FF, 0xFF33FF, 0x0066FF, 0x3366FF, 0x6666CC,
    0x9966FF, 0xCC66FF, 0xFF66CC, 0x0099FF, 0x3399FF, 0x6699FF, 0x9999FF, 0xCC99FF, 0xFF99FF, 0x00CCFF, 0x33CCFF,
    0x66CCFF, 0x99CCFF, 0xCCCCFF, 0xFFCCFF, 0x33FFFF, 0x66FFCC, 0x99FFFF, 0xCCFFFF, 0xFF6666, 0x66FF66, 0xFFFF66,
    0x6666FF, 0xFF66FF, 0x66FFFF, 0xC1C1C1, 0x5F5F5F, 0x777777, 0x868686, 0x969696, 0xCBCBCB, 0xB2B2B2, 0xD7D7D7,
    0xDDDDDD, 0xE3E3E3, 0xEAEAEA, 0xF1F1F1, 0xF8F8F8,
];

struct State {
    logical: BTreeMap<u32, Vec<Entry>>,
    next: u32,
    /// Palette realized last.
    realized: u32,
    /// Colors on the screen, 0xRRGGBB.
    screen: [u32; 256],
}

const fn initial() -> [u32; 256] {
    let mut c = [0; 256];
    let mut i = 0;
    while i < 10 {
        c[i] = FIXED[i];
        c[246 + i] = FIXED[10 + i];
        i += 1;
    }
    c
}

static STATE: Mutex<State> = Mutex::new(State { logical: BTreeMap::new(), next: 0, realized: 0, screen: initial() });
static ENABLED: AtomicBool = AtomicBool::new(false);

/// The program is to see a screen of 256 colors.
pub fn enable() {
    ENABLED.store(true, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

fn rgb([r, g, b, _]: Entry) -> u32 {
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}

pub fn create(entries: Vec<Entry>) -> u32 {
    let s = &mut *STATE.lock().unwrap();
    let h = super::next_handle(&mut s.next, 0x8002, |h| s.logical.contains_key(&h));
    if h != 0 {
        s.logical.insert(h, entries);
    }
    h
}

pub fn delete(h: u32) -> bool {
    STATE.lock().unwrap().logical.remove(&h).is_some()
}

/// Number of entries, if `h` is a palette.
pub fn len(h: u32) -> Option<usize> {
    STATE.lock().unwrap().logical.get(&h).map(Vec::len)
}

pub fn entries(h: u32, start: usize, n: usize) -> Vec<Entry> {
    STATE.lock().unwrap().logical.get(&h).map_or(Vec::new(), |p| p.iter().skip(start).take(n).copied().collect())
}

/// ResizePalette: new entries are black.
pub fn resize(h: u32, n: usize) -> bool {
    STATE.lock().unwrap().logical.get_mut(&h).is_some_and(|p| {
        p.resize(n, [0; 4]);
        true
    })
}

/// The palette of WinGCreateHalftonePalette: the colors of the system and, in the middle, `HALFTONE`.
pub fn halftone() -> Vec<Entry> {
    let mut colors = initial();
    colors[10..246].copy_from_slice(&HALFTONE);
    colors.map(|c| [(c >> 16) as u8, (c >> 8) as u8, c as u8, 0]).to_vec()
}

/// The colors on the screen.
pub fn screen_entries(start: usize, n: usize) -> Vec<Entry> {
    let s = STATE.lock().unwrap();
    s.screen.iter().skip(start).take(n).map(|c| [(c >> 16) as u8, (c >> 8) as u8, *c as u8, 0]).collect()
}

/// Shows the colors of a palette, each one in the position it has there. Returns how many changed.
pub fn realize(h: u32) -> u32 {
    let s = &mut *STATE.lock().unwrap();
    let Some(p) = s.logical.get(&h) else { return 0 };
    s.realized = h;
    let mut changed = 0;
    for (i, e) in p.iter().enumerate().take(246).skip(10) {
        changed += (s.screen[i] != rgb(*e)) as u32;
        s.screen[i] = rgb(*e);
    }
    changed
}

/// Changes entries of a palette. `animate`: only the reserved ones, and also on the screen, when it is the palette
/// realized; returns the entries of the screen that changed, with their new pixels.
pub fn set_entries(h: u32, start: usize, new: &[Entry], animate: bool) -> (u32, Vec<(u32, u32)>) {
    let s = &mut *STATE.lock().unwrap();
    let (mut count, mut changed) = (0, Vec::new());
    let Some(p) = s.logical.get_mut(&h) else { return (0, changed) };
    for ((i, old), e) in p.iter_mut().enumerate().skip(start).zip(new) {
        if animate && old[3] & PC_RESERVED == 0 {
            continue;
        }
        *old = *e;
        count += 1;
        if animate && s.realized == h && (10..246).contains(&i) && s.screen[i] != rgb(*e) {
            s.screen[i] = rgb(*e);
            changed.push((i as u32, (i as u32) << 24 | rgb(*e)));
        }
    }
    (count, changed)
}

/// Pixel of entry `i` of the palette realized. Its first ten colors and its last ten are not at the same position on
/// the screen, where those belong to the system.
pub fn pixel(i: u32) -> u32 {
    let s = STATE.lock().unwrap();
    match s.logical.get(&s.realized).and_then(|p| p.get(i as usize)) {
        Some(e) if !(10..246).contains(&i) => 0xFF00_0000 | rgb(*e),
        _ => pixel_of(&s.screen, i),
    }
}

/// Color of entry `i` of the palette selected in a DC. Without a screen of 256 colors nothing is realized, but the
/// colors of the palette are still the ones a picture means.
pub fn pixel_in(h: u32, i: u32) -> u32 {
    if !enabled()
        && let Some(e) = STATE.lock().unwrap().logical.get(&h).and_then(|p| p.get(i as usize))
    {
        return 0xFF00_0000 | rgb(*e);
    }
    pixel(i & 0xFF)
}

/// Color of entry `i` when the screen has no palette. Tetris of the Entertainment Pack makes one and its brushes with the
/// numbers of its entries, but never selects it, as it sees that the screen has none: the newest palette is what it means.
pub fn pixel_without_screen(i: u32) -> u32 {
    let s = STATE.lock().unwrap();
    let palette = s.logical.get(&s.realized).or_else(|| s.logical.values().next_back());
    let entry = palette.and_then(|p| p.get(i as usize)).map(|e| rgb(*e));
    0xFF00_0000 | entry.unwrap_or(FIXED[i as usize % FIXED.len()])
}

fn pixel_of(screen: &[u32; 256], i: u32) -> u32 {
    let tag = if (1..=254).contains(&i) { i } else { 0xFF };
    tag << 24 | screen[(i & 0xFF) as usize]
}

/// Marks the pixels of a DIB's color table that are, at the same position, the colors on the screen.
pub fn mark(table: &mut [u32]) {
    if !enabled() {
        return;
    }
    let s = STATE.lock().unwrap();
    for (i, c) in table.iter_mut().enumerate().take(256) {
        if *c & 0xFF_FFFF == s.screen[i] {
            *c = pixel_of(&s.screen, i as u32);
        }
    }
}

fn distance(a: u32, b: u32) -> u32 {
    (0..3).map(|k| ((a >> (k * 8) & 0xFF) as i32 - (b >> (k * 8) & 0xFF) as i32).pow(2) as u32).sum()
}

/// Entry of a palette (of the screen, if `h` is none) closest to 0xRRGGBB.
pub fn nearest(h: u32, color: u32) -> u32 {
    let s = STATE.lock().unwrap();
    let best = |colors: &mut dyn Iterator<Item = u32>| {
        colors.enumerate().min_by_key(|(_, c)| distance(*c, color)).map_or(0, |(i, _)| i as u32)
    };
    match s.logical.get(&h) {
        Some(p) => best(&mut p.iter().map(|e| rgb(*e))),
        None => best(&mut s.screen.iter().copied()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_halftone_palette_is_in_the_order_of_wing() {
        let p = halftone();
        assert_eq!(p.len(), 256);
        for (i, color) in [(29, [51, 0, 0, 0]), (133, [0, 0, 153, 0]), (225, [153, 255, 255, 0]), (249, [255, 0, 0, 0])]
        {
            assert_eq!(p[i], color, "entry {i}");
        }
    }

    #[test]
    fn animation_changes_only_reserved_entries_and_reports_the_screen() {
        let mut colors = vec![[1, 2, 3, 0]; 256];
        colors[20] = [9, 9, 9, PC_RESERVED];
        let h = create(colors);
        assert_eq!(len(h), Some(256));
        realize(h);
        assert_eq!(pixel(20), 20 << 24 | 0x09_0909);
        assert_eq!(pixel(2), 0xFF01_0203); // the program's color, not the system's green
        let (n, changed) = set_entries(h, 19, &[[7, 7, 7, 1], [0x10, 0x20, 0x30, 1]], true);
        assert_eq!((n, changed), (1, vec![(20, 20 << 24 | 0x10_2030)]));
        assert_eq!(entries(h, 19, 2), [[1, 2, 3, 0], [0x10, 0x20, 0x30, 1]]);
        assert_eq!(nearest(h, 0x11_2030), 20);
        assert_eq!(pixel_without_screen(1), 0xFF01_0203);
        assert!(delete(h));
        // without being realized, as on a screen of true color, only the palette changes
        let h = create(vec![[0, 0, 0, PC_RESERVED]; 256]);
        assert_eq!(set_entries(h, 20, &[[4, 5, 6, 1]], true), (1, vec![]));
        assert_eq!(entries(h, 20, 1), [[4, 5, 6, 1]]);
        assert!(delete(h));
    }
}
