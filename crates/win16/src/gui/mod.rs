//! Windows, drawing, fonts and menus: the parts of USER and GDI that do not depend on 16-bit pointers.

pub mod cursor;
pub mod draw;
pub mod fnt;
pub mod gdi;
pub mod listbox;
pub mod menu;
pub mod palette;
pub mod text;
pub mod user;
pub mod wm;

/// The next free handle from `first` to 0xFFFC. 16-bit programs keep only 16 bits of a handle, so the numbers have to
/// be used again; going around them all first makes a program that uses a deleted handle less likely to hit another
/// object. 0 when they are all in use.
pub fn next_handle(next: &mut u32, first: u32, used: impl Fn(u32) -> bool) -> u32 {
    for _ in (first..=0xFFFC).step_by(4) {
        if *next < first || *next > 0xFFFC {
            *next = first;
        }
        let h = *next;
        *next += 4;
        if !used(h) {
            return h;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    #[test]
    fn handles_stay_in_16_bits_and_skip_the_ones_in_use() {
        let mut next = 0xFFF8;
        let used = |h| h == 0x1000;
        let got: Vec<u32> = (0..4).map(|_| super::next_handle(&mut next, 0x1000, used)).collect();
        assert_eq!(got, [0xFFF8, 0xFFFC, 0x1004, 0x1008]);
        assert_eq!(super::next_handle(&mut next, 0x1000, |_| true), 0);
    }
}
