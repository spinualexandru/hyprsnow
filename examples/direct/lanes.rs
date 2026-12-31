//! The arithmetic of one pixel, on all four channels at once. Most of the time that a frame takes is
//! spent here.
//!
//! There are two versions with the same results: one for x86-64, where every processor has the
//! instructions for it, and a plain one for everything else.

/// The four texels around a point, and how far the point is from the first of them, in 1/256.
#[derive(Clone, Copy)]
pub struct Corners {
    /// Two neighbours each. The left one is in the lower half.
    pub top: u64,
    pub bottom: u64,
    pub right: u16,
    pub down: u16,
}

#[cfg(target_arch = "x86_64")]
pub use sse2::Lanes;

#[cfg(not(target_arch = "x86_64"))]
pub use plain::Lanes;

#[cfg(target_arch = "x86_64")]
mod sse2 {
    use super::Corners;
    use std::arch::x86_64::*;

    /// A 16-bit number for each channel: blue, green, red, alpha.
    #[derive(Clone, Copy)]
    pub struct Lanes(__m128i);

    // Safety: all of this is SSE2, which is part of x86-64, and none of it touches memory.
    impl Lanes {
        #[inline(always)]
        pub fn new(values: [u16; 4]) -> Self {
            let [b, g, r, a] = values.map(|value| value as i16);
            Self(unsafe { _mm_set_epi16(0, 0, 0, 0, a, r, g, b) })
        }

        #[inline(always)]
        pub fn plus(self, other: Self) -> Self {
            Self(unsafe { _mm_add_epi16(self.0, other.0) })
        }

        #[inline(always)]
        pub fn blend(corners: Corners) -> Self {
            unsafe {
                let row = |texels: u64| {
                    _mm_unpacklo_epi8(_mm_cvtsi64_si128(texels as i64), _mm_setzero_si128())
                };
                let mix = |a, b, share: u16| {
                    let share = _mm_set1_epi16(share as i16);
                    let rest = _mm_sub_epi16(_mm_set1_epi16(256), share);
                    let sum = _mm_add_epi16(_mm_mullo_epi16(a, rest), _mm_mullo_epi16(b, share));
                    _mm_srli_epi16(sum, 8)
                };
                let both = mix(row(corners.top), row(corners.bottom), corners.down);
                Self(mix(both, _mm_unpackhi_epi64(both, both), corners.right))
            }
        }

        /// `self * factors / 4096`, and no color brighter than alpha.
        #[inline(always)]
        pub fn scaled(self, factors: Self) -> Self {
            unsafe {
                let product = _mm_mulhi_epu16(_mm_slli_epi16(self.0, 4), factors.0);
                Self(_mm_min_epi16(product, _mm_shufflelo_epi16(product, 0xff)))
            }
        }

        /// Lays this over a pixel.
        #[inline(always)]
        pub fn over(self, pixel: u32) -> u32 {
            unsafe {
                let below = _mm_unpacklo_epi8(_mm_cvtsi32_si128(pixel as i32), _mm_setzero_si128());
                let rest = _mm_sub_epi16(_mm_set1_epi16(255), _mm_shufflelo_epi16(self.0, 0xff));
                let product = _mm_add_epi16(_mm_mullo_epi16(below, rest), _mm_set1_epi16(128));
                let through = _mm_srli_epi16(_mm_add_epi16(product, _mm_srli_epi16(product, 8)), 8);
                let mixed = _mm_add_epi16(self.0, through);
                _mm_cvtsi128_si32(_mm_packus_epi16(mixed, mixed)) as u32
            }
        }
    }
}

#[cfg(any(test, not(target_arch = "x86_64")))]
mod plain {
    use super::Corners;

    #[derive(Clone, Copy)]
    pub struct Lanes([u16; 4]);

    impl Lanes {
        pub fn new(values: [u16; 4]) -> Self {
            Self(values)
        }

        pub fn plus(self, other: Self) -> Self {
            Self([0, 1, 2, 3].map(|c| self.0[c] + other.0[c]))
        }

        pub fn blend(corners: Corners) -> Self {
            let mix = |a: u16, b: u16, share: u16| a * (256 - share) + b * share >> 8;
            let (top, bottom) = (corners.top.to_le_bytes(), corners.bottom.to_le_bytes());
            let column = |c: usize| mix(top[c] as u16, bottom[c] as u16, corners.down);
            Self([0, 1, 2, 3].map(|c| mix(column(c), column(c + 4), corners.right)))
        }

        pub fn scaled(self, factors: Self) -> Self {
            let product =
                [0, 1, 2, 3].map(|c| ((self.0[c] as u32) << 4) * factors.0[c] as u32 >> 16);
            Self(product.map(|value| value.min(product[3]) as u16))
        }

        pub fn over(self, pixel: u32) -> u32 {
            let below = pixel.to_le_bytes();
            u32::from_le_bytes([0, 1, 2, 3].map(|c| {
                let product = below[c] as u16 * (255 - self.0[3]) + 128;
                (self.0[c] + (product + (product >> 8) >> 8)) as u8
            }))
        }
    }
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;
    use crate::sim::Rng;

    #[test]
    fn both_versions_agree() {
        let mut rng = Rng::new(6);
        let mut below = 0xff20_40a0;
        let mut number = |limit: u32| (rng.unit() * limit as f32) as u32;
        for _ in 0..200_000 {
            let mut texel = || {
                let alpha = number(256);
                alpha << 24 | number(alpha + 1) << 16 | number(alpha + 1) << 8 | number(alpha + 1)
            };
            let mut pair = || texel() as u64 | (texel() as u64) << 32;
            let (top, bottom) = (pair(), pair());
            let (right, down) = (number(256) as u16, number(256) as u16);
            let corners = Corners {
                top,
                bottom,
                right,
                down,
            };
            let factors =
                [number(4600), number(4600), number(4600), number(4097)].map(|f| f as u16);

            let fast = sse2::Lanes::blend(corners)
                .scaled(sse2::Lanes::new(factors))
                .over(below);
            let plain = plain::Lanes::blend(corners)
                .scaled(plain::Lanes::new(factors))
                .over(below);
            assert_eq!(
                fast, plain,
                "{top:x} {bottom:x} {right} {down} {factors:?} over {below:x}"
            );
            let [b, g, r, a] = fast.to_le_bytes();
            assert!(
                b <= a && g <= a && r <= a,
                "{fast:x} is brighter than it is solid"
            );
            below = fast;
        }
    }
}
