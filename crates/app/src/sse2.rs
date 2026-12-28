//! The arithmetic of colors with the instructions of SSE2, which work with the four parts of a color at once.
//!
//! The program is made without them, because the stack that games give is not aligned as they need. Only threads that
//! are ours and only paint may use this.

use std::arch::x86::{
    __m128i, _mm_add_epi16, _mm_cvtsi32_si128, _mm_cvtsi128_si32, _mm_mullo_epi16, _mm_packus_epi16, _mm_set1_epi16,
    _mm_setzero_si128, _mm_srli_epi16, _mm_unpacklo_epi8,
};

use wintux_core::raster::Arithmetic;

/// Only for functions that are themselves made for SSE2, called after `is_available`.
#[derive(Default)]
pub struct Sse2;

pub fn is_available() -> bool {
    is_x86_feature_detected!("sse2")
}

/// A color as four numbers of 16 bits.
#[target_feature(enable = "sse2")]
fn wide(color: u32) -> __m128i {
    _mm_unpacklo_epi8(_mm_cvtsi32_si128(color.cast_signed()), _mm_setzero_si128())
}

#[target_feature(enable = "sse2")]
fn narrow(parts: __m128i) -> u32 {
    _mm_cvtsi128_si32(_mm_packus_epi16(parts, parts)).cast_unsigned()
}

#[target_feature(enable = "sse2")]
fn times(color: u32, share: u32) -> __m128i {
    // It is up to 256.
    _mm_mullo_epi16(wide(color), _mm_set1_epi16(i16::try_from(share).unwrap_or(256)))
}

#[target_feature(enable = "sse2")]
fn mixed([a, b, c, d]: [u32; 4], shares: [u32; 4]) -> u32 {
    let above = _mm_add_epi16(times(a, shares[0]), times(b, shares[1]));
    let below = _mm_add_epi16(times(c, shares[2]), times(d, shares[3]));
    narrow(_mm_srli_epi16::<8>(_mm_add_epi16(above, below)))
}

#[target_feature(enable = "sse2")]
fn product(first: u32, second: u32) -> u32 {
    let product = _mm_add_epi16(_mm_mullo_epi16(wide(first), wide(second)), _mm_set1_epi16(128));
    narrow(_mm_srli_epi16::<8>(_mm_add_epi16(product, _mm_srli_epi16::<8>(product))))
}

#[target_feature(enable = "sse2")]
fn between(first: u32, second: u32, place: u32) -> u32 {
    narrow(_mm_srli_epi16::<8>(_mm_add_epi16(times(first, 256 - place), times(second, place))))
}

impl Arithmetic for Sse2 {
    #[inline(always)]
    fn mixed(four: [u32; 4], shares: [u32; 4]) -> u32 {
        // SAFETY: as `Sse2` says, the processor has these instructions.
        unsafe { mixed(four, shares) }
    }

    #[inline(always)]
    fn product(first: u32, second: u32) -> u32 {
        // SAFETY: as above.
        unsafe { product(first, second) }
    }

    #[inline(always)]
    fn between(first: u32, second: u32, place: u32) -> u32 {
        // SAFETY: as above.
        unsafe { between(first, second, place) }
    }
}

#[cfg(test)]
mod tests {
    use wintux_core::raster::Plain;

    use super::*;

    #[test]
    fn it_gives_the_same_colors_as_the_plain_way() {
        assert!(is_available());
        let colors = (0..500_u32).map(|at| at.wrapping_mul(0x9E37_79B9)).chain([0, u32::MAX, 0xFF, 0x8000_0000]);
        let colors: Vec<u32> = colors.collect();
        for (at, &first) in colors.iter().enumerate() {
            for &second in &colors {
                assert_eq!(Sse2::product(first, second), Plain::product(first, second));
            }
            for place in 0..=256 {
                let second = colors[(at * 7 + 1) % colors.len()];
                assert_eq!(Sse2::between(first, second, place), Plain::between(first, second, place));
                let four = [first, second, !first, !second];
                let shares = [place / 3, place - place / 3, (256 - place) / 2, 256 - place - (256 - place) / 2];
                assert_eq!(Sse2::mixed(four, shares), Plain::mixed(four, shares));
            }
        }
    }
}
