//! A small software rasteriser for sparse overlays: it only touches the pixels the snow touches.
//!
//! Pixels are premultiplied `0xAARRGGBB`, which is what `wl_shm` calls `Argb8888`.

use crate::lanes::{Corners, Lanes};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Rect {
    pub fn around(x: f32, y: f32, half: f32) -> Self {
        Self {
            x0: (x - half).floor() as i32,
            y0: (y - half).floor() as i32,
            x1: (x + half).ceil() as i32,
            y1: (y + half).ceil() as i32,
        }
    }

    pub fn clip(self, width: i32, height: i32) -> Self {
        Self {
            x0: self.x0.clamp(0, width),
            y0: self.y0.clamp(0, height),
            x1: self.x1.clamp(0, width),
            y1: self.y1.clamp(0, height),
        }
    }

    pub fn is_empty(self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    pub fn area(self) -> i64 {
        if self.is_empty() {
            return 0;
        }
        (self.x1 - self.x0) as i64 * (self.y1 - self.y0) as i64
    }

    pub fn intersect(self, other: Self) -> Self {
        Self {
            x0: self.x0.max(other.x0),
            y0: self.y0.max(other.y0),
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
        }
    }

    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }
}

/// A square picture. Everything that can be seen in it lies in a circle.
pub struct Sprite {
    size: i32,
    texels: Vec<u32>,
    stride: usize,
    /// Texels from the middle to where nothing is left to see.
    reach: f32,
}

impl Sprite {
    /// Empty texels all around, so that reads next to the picture need no special case.
    const FRAME: usize = 3;

    pub fn new(size: usize, pixels: &[u32]) -> Self {
        let stride = size + 2 * Self::FRAME;
        let mut texels = vec![0; stride * stride];
        for (y, row) in pixels.chunks(size).enumerate() {
            texels[(y + Self::FRAME) * stride + Self::FRAME..][..size].copy_from_slice(row);
        }
        let middle = (size as f32 - 1.0) * 0.5;
        let furthest = pixels
            .iter()
            .enumerate()
            .filter(|(_, pixel)| **pixel != 0)
            .map(|(i, _)| ((i % size) as f32 - middle).hypot((i / size) as f32 - middle))
            .fold(0.0, f32::max);
        // A read blends texels that are up to one away in each direction.
        let reach = (furthest + 1.42).min(size as f32 * 0.5 + 1.5);
        Self {
            size: size as i32,
            texels,
            stride,
            reach,
        }
    }

    /// The color at a point, given in 1/65536 texels from the corner of the frame. Nothing if it is
    /// empty there.
    #[inline(always)]
    fn read(&self, u: i32, v: i32) -> Option<Lanes> {
        let at = (v >> 16) as usize * self.stride + (u >> 16) as usize;
        let rows = self.texels.get(at..at + self.stride + 2)?;
        let pair = |left: u32, right: u32| left as u64 | (right as u64) << 32;
        let (top, bottom) = (
            pair(rows[0], rows[1]),
            pair(rows[self.stride], rows[self.stride + 1]),
        );
        let part = |at: i32| (at >> 8 & 0xff) as u16;
        (top | bottom != 0).then(|| {
            Lanes::blend(Corners {
                top,
                bottom,
                right: part(u),
                down: part(v),
            })
        })
    }

    /// Paints a row of pixels. The first shows the point `at`, each following one lies `step` further.
    #[inline(never)]
    fn paint_row(&self, line: &mut [u32], at: (i32, i32), step: (i32, i32), factors: Lanes) {
        let (mut u, mut v) = at;
        for pixel in line {
            if let Some(texel) = self.read(u, v) {
                *pixel = texel.scaled(factors).over(*pixel);
            }
            u += step.0;
            v += step.1;
        }
    }

    /// The same with several reads for each pixel, `tap` apart.
    #[inline(never)]
    fn paint_row_smoothly(
        &self,
        line: &mut [u32],
        at: (i32, i32),
        step: (i32, i32),
        factors: Lanes,
        taps: i32,
        tap: (i32, i32),
    ) {
        let (mut u, mut v) = at;
        for pixel in line {
            let mut sum = Lanes::new([0; 4]);
            for i in 0..taps {
                if let Some(texel) = self.read(u + tap.0 * i, v + tap.1 * i) {
                    sum = sum.plus(texel);
                }
            }
            *pixel = sum.scaled(factors).over(*pixel);
            u += step.0;
            v += step.1;
        }
    }
}

pub struct Canvas<'a> {
    pub pixels: &'a mut [u32],
    pub width: i32,
    pub height: i32,
}

/// `c * a / 255`, for all four channels at once.
#[inline(always)]
pub fn scale_by(c: u32, a: u32) -> u32 {
    let rb = (c & 0x00ff_00ff) * a + 0x0080_0080;
    let ag = ((c >> 8) & 0x00ff_00ff) * a + 0x0080_0080;
    let rb = ((rb + ((rb >> 8) & 0x00ff_00ff)) >> 8) & 0x00ff_00ff;
    let ag = (ag + ((ag >> 8) & 0x00ff_00ff)) & 0xff00_ff00;
    rb | ag
}

#[inline(always)]
pub fn over(source: u32, below: u32) -> u32 {
    if below == 0 {
        return source;
    }
    source + scale_by(below, 255 - (source >> 24))
}

/// Where a sprite goes, and how it is turned towards the viewer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    /// Half the width of the sprite when it faces the viewer.
    pub half: f32,
    /// Maps the sprite's plane to the screen, row by row. Must not flatten it completely.
    pub matrix: [f32; 4],
}

impl Placement {
    pub fn upright(x: f32, y: f32, half: f32) -> Self {
        Self {
            x,
            y,
            half,
            matrix: [1.0, 0.0, 0.0, 1.0],
        }
    }

    /// Everything it can touch: the box around the ellipse that its circle turns into.
    pub fn bounds(&self) -> Rect {
        let [a, b, c, d] = self.matrix;
        let (across, down) = (self.half * a.hypot(b), self.half * c.hypot(d));
        Rect {
            x0: (self.x - across).floor() as i32,
            y0: (self.y - down).floor() as i32,
            x1: (self.x + across).ceil() as i32,
            y1: (self.y + down).ceil() as i32,
        }
    }
}

impl Canvas<'_> {
    pub fn clear(&mut self, rect: Rect) {
        let rect = rect.clip(self.width, self.height);
        if rect.is_empty() {
            return;
        }
        for y in rect.y0..rect.y1 {
            let row = (y * self.width) as usize;
            self.pixels[row + rect.x0 as usize..row + rect.x1 as usize].fill(0);
        }
    }

    /// Draws `sprite`, but only inside `clips`. `tint` multiplies its red, green and blue.
    pub fn sprite(
        &mut self,
        sprite: &Sprite,
        at: Placement,
        opacity: f32,
        tint: [f32; 3],
        clips: impl Iterator<Item = Rect>,
    ) {
        let [a, b, c, d] = at.matrix;
        let determinant = a * d - b * c;
        if opacity < 1.0 / 512.0 || determinant.abs() < 1e-3 {
            return;
        }

        // From pixels to texels.
        let bounds = at.bounds();
        let size = sprite.size as f32;
        let scale = size / (2.0 * at.half);
        let (ux, uy) = (d / determinant * scale, -b / determinant * scale);
        let (vx, vy) = (-c / determinant * scale, a / determinant * scale);

        // One read blends two texels each way. Tipped far over, a pixel covers more than that. Average a
        // few reads along the way they are squeezed, or the edges break up into steps.
        let (wide, tall) = (ux.hypot(vx), uy.hypot(vy));
        let taps = (wide.max(tall) * 0.5).ceil().clamp(1.0, 6.0) as i32;
        let squeezed = if wide > tall { (ux, vx) } else { (uy, vy) };

        // The part of a row that lies in the ellipse which the sprite's circle turns into. The rest is
        // empty. The reads of a pixel are spread over its width, so with several it reaches further.
        let slack = if taps > 1 { 0.5 } else { 0.0 };
        let slant = (ux * uy + vx * vy) / (wide * wide);
        let across = sprite.reach / wide;
        let down = sprite.reach / scale * c.hypot(d);
        let row = |y: i32| {
            let y = y as f32 + 0.5 - at.y;
            let share = y / (down + slack);
            let half = across * (1.0 - share * share).max(0.0).sqrt() + slack;
            let middle = at.x - slant * y - 0.5;
            // Rounds up. Quicker than `ceil`, which not every processor has an instruction for.
            let up = |x: f32| (x + 65536.0) as i32 - 65535;
            (up(middle - half - 0.01), up(middle + half + 0.01))
        };

        // Walk the sprite in 16.16 fixed point, from its own corner and not from that of the clip:
        // a pixel has to come out the same no matter which part of the screen is being repainted.
        let fixed = |value: f32| (value * 65536.0) as i32;
        let (dx, dy) = (bounds.x0 as f32 + 0.5 - at.x, bounds.y0 as f32 + 0.5 - at.y);
        let middle = size * 0.5 - 0.5 + Sprite::FRAME as f32;
        let tap = (fixed(squeezed.0) / taps, fixed(squeezed.1) / taps);
        let u0 = fixed(dx * ux + dy * uy + middle) - tap.0 * (taps - 1) / 2;
        let v0 = fixed(dx * vx + dy * vy + middle) - tap.1 * (taps - 1) / 2;
        let (ux, uy, vx, vy) = (fixed(ux), fixed(uy), fixed(vx), fixed(vy));

        // What a sum over all reads is multiplied with, in 1/4096. Blue comes first in memory.
        let share = opacity * 4096.0 / taps as f32;
        let factors =
            Lanes::new([tint[2], tint[1], tint[0], 1.0].map(|c| (c * share + 0.5) as u16));
        for clip in clips {
            let rect = bounds.intersect(clip).clip(self.width, self.height);
            for y in rect.y0..rect.y1 {
                let (left, right) = row(y);
                let (left, right) = (left.max(rect.x0), right.min(rect.x1));
                if left >= right {
                    continue;
                }
                let start = (y * self.width) as usize;
                let line = &mut self.pixels[start + left as usize..start + right as usize];
                let (skip_x, skip_y) = (left - bounds.x0, y - bounds.y0);
                let from = (
                    u0 + ux * skip_x + uy * skip_y,
                    v0 + vx * skip_x + vy * skip_y,
                );
                if taps == 1 {
                    sprite.paint_row(line, from, (ux, vx), factors);
                } else {
                    sprite.paint_row_smoothly(line, from, (ux, vx), factors, taps, tap);
                }
            }
        }
    }
}

/// An area of the screen, kept as a list of spans for each band of rows.
///
/// Compositors keep damage in regions that are cut into horizontal bands, at every height where any
/// rectangle starts or ends. Boxes at arbitrary heights shatter each other into several times as
/// many pieces, and each piece costs the compositor a draw call for everything beneath it. Boxes on
/// a common grid of rows do not, and can still be exact in width.
pub struct Bands {
    height: i32,
    /// Spans closer than this are joined, trading a few more pixels for one draw call less.
    gap: i32,
    size: (i32, i32),
    spans: Vec<Vec<(i32, i32)>>,
}

impl Bands {
    pub fn new(width: i32, height: i32, band: i32, gap: i32) -> Self {
        Self {
            height: band,
            gap,
            size: (width, height),
            spans: vec![Vec::new(); ((height + band - 1) / band) as usize],
        }
    }

    pub fn reset(&mut self) {
        self.spans.iter_mut().for_each(Vec::clear);
    }

    pub fn mark(&mut self, rect: Rect) {
        let rect = rect.clip(self.size.0, self.size.1);
        if rect.is_empty() {
            return;
        }
        for band in rect.y0 / self.height..=(rect.y1 - 1) / self.height {
            self.spans[band as usize].push((rect.x0, rect.x1));
        }
    }

    /// Sorts and joins the spans. Needed after marking and before anything below.
    pub fn settle(&mut self) {
        for spans in &mut self.spans {
            spans.sort_unstable();
            let mut kept = 0;
            for i in 1..spans.len() {
                if spans[i].0 <= spans[kept].1 + self.gap {
                    spans[kept].1 = spans[kept].1.max(spans[i].1);
                } else {
                    kept += 1;
                    spans[kept] = spans[i];
                }
            }
            spans.truncate(kept + 1);
        }
    }

    fn row(&self, band: usize) -> (i32, i32) {
        let top = band as i32 * self.height;
        (top, (top + self.height).min(self.size.1))
    }

    pub fn rects(&self) -> impl Iterator<Item = Rect> {
        self.spans.iter().enumerate().flat_map(|(band, spans)| {
            let (y0, y1) = self.row(band);
            spans.iter().map(move |&(x0, x1)| Rect { x0, y0, x1, y1 })
        })
    }

    /// The parts of `rect` that lie in this area.
    pub fn parts(&self, rect: Rect) -> impl Iterator<Item = Rect> {
        let rect = rect.clip(self.size.0, self.size.1);
        let bands = if rect.is_empty() {
            0..0
        } else {
            (rect.y0 / self.height) as usize..((rect.y1 - 1) / self.height) as usize + 1
        };
        bands.flat_map(move |band| {
            let (y0, y1) = self.row(band);
            self.spans[band]
                .iter()
                .map(move |&(x0, x1)| Rect { x0, y0, x1, y1 }.intersect(rect))
                .filter(|part| !part.is_empty())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::Rng;

    /// The rasteriser skips what it believes to be empty. Compare with looking at every pixel.
    #[test]
    fn nothing_is_cut_off() {
        let mut rng = Rng::new(8);
        // A disc that fills its sprite right up to the edge.
        let size = 24;
        let disc: Vec<u32> = (0..size * size)
            .map(|i| {
                let (x, y) = ((i % size) as f32 - 11.5, (i / size) as f32 - 11.5);
                if x.hypot(y) <= 12.0 { 0xffff_ffff } else { 0 }
            })
            .collect();
        let sprite = Sprite::new(size, &disc);
        let everything = Rect {
            x0: 0,
            y0: 0,
            x1: 64,
            y1: 64,
        };
        for _ in 0..2000 {
            let (turn, spin) = (rng.range(0.0, 6.3), rng.range(0.0, 6.3));
            let (squeeze, half) = (rng.range(0.2, 1.0), rng.range(3.0, 24.0));
            let ((s, c), (t, d)) = (turn.sin_cos(), spin.sin_cos());
            let matrix = [
                c * d - s * squeeze * t,
                -c * t - s * squeeze * d,
                s * d + c * squeeze * t,
                -s * t + c * squeeze * d,
            ];
            let at = Placement {
                x: rng.range(28.0, 36.0),
                y: rng.range(28.0, 36.0),
                half,
                matrix,
            };
            let mut pixels = vec![0u32; 64 * 64];
            let mut canvas = Canvas {
                pixels: &mut pixels,
                width: 64,
                height: 64,
            };
            canvas.sprite(&sprite, at, 1.0, [1.0; 3], std::iter::once(everything));
            // Points well inside the disc must be painted, points well outside must not.
            for (i, pixel) in pixels.iter().enumerate() {
                let (x, y) = ((i % 64) as f32 + 0.5 - at.x, (i / 64) as f32 + 0.5 - at.y);
                let (along, across) = (x * c + y * s, (y * c - x * s) / squeeze);
                let distance = along.hypot(across) / half;
                // The edge is a pixel or a texel wide, whichever is larger.
                let edge = 1.5 / half / squeeze + 1.5 / 12.0;
                if distance < 1.0 - edge {
                    assert!(pixel >> 24 > 200, "a hole at {x}, {y} of {at:?}");
                }
                if distance > 1.0 + edge {
                    assert!(*pixel == 0, "a stray pixel at {x}, {y} of {at:?}");
                }
            }
        }
    }
}
