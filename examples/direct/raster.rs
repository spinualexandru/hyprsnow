//! A small software rasteriser for sparse overlays: it only touches the pixels the snow touches.
//!
//! Pixels are premultiplied `0xAARRGGBB`, which is what `wl_shm` calls `Argb8888`.

use crate::sprites::{self, Shape};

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

/// Coverage for the built-in shapes, which take their color when they are drawn, or premultiplied
/// color for pictures.
pub enum Texels {
    Alpha(Vec<u8>),
    Color(Vec<u32>),
}

/// A square image with a see-through frame one texel wide. Its content fits in a circle.
pub struct Sprite {
    pub size: i32,
    pub texels: Texels,
}

/// Adds the frame. One extra row and column on the far sides keep bilinear reads in bounds.
fn framed<T: Copy + Default>(texels: &[T], size: usize) -> Vec<T> {
    let stride = size + 3;
    let mut out = vec![T::default(); stride * stride];
    for (y, row) in texels.chunks(size).enumerate() {
        out[(y + 1) * stride + 1..][..size].copy_from_slice(row);
    }
    out
}

impl Sprite {
    pub fn alpha(size: usize, coverage: &[u8]) -> Self {
        Self { size: size as i32, texels: Texels::Alpha(framed(coverage, size)) }
    }

    pub fn color(size: usize, premultiplied: &[u32]) -> Self {
        Self { size: size as i32, texels: Texels::Color(framed(premultiplied, size)) }
    }
}

/// One shape at several resolutions, so that it is never shrunk by more than about half.
pub struct Mips(pub Vec<Sprite>);

impl Mips {
    pub fn of(shape: Shape) -> Self {
        Self(
            [6u32, 12, 24, 48, 96]
                .iter()
                .map(|&size| {
                    let pixels = sprites::rasterize(shape, size, [255; 3]);
                    let coverage: Vec<u8> = pixels.chunks(4).map(|pixel| pixel[3]).collect();
                    Sprite::alpha(size as usize, &coverage)
                })
                .collect(),
        )
    }

    pub fn pick(&self, pixels: f32) -> &Sprite {
        self.0
            .iter()
            .find(|sprite| sprite.size as f32 >= pixels)
            .unwrap_or_else(|| self.0.last().unwrap())
    }
}

pub struct Canvas<'a> {
    pub pixels: &'a mut [u32],
    pub width: i32,
    pub height: i32,
}

/// `c * a / 255`, for all four channels at once.
#[inline(always)]
fn scale_by(c: u32, a: u32) -> u32 {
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

pub fn pack(color: [f32; 3], alpha: f32) -> u32 {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * alpha.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    channel(1.0) << 24 | channel(color[0]) << 16 | channel(color[1]) << 8 | channel(color[2])
}

/// Where a sprite goes and how it is turned. Think of a flat disc in space: `spin` turns it in its own
/// plane, then it is tipped away from the viewer about a line at the angle `axis`, which narrows it
/// to `squash` of its width across that line.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub half: f32,
    pub spin: f32,
    pub axis: f32,
    pub squash: f32,
}

impl Placement {
    pub fn upright(x: f32, y: f32, half: f32) -> Self {
        Self { x, y, half, spin: 0.0, axis: 0.0, squash: 1.0 }
    }

    /// Everything it can touch: the box around the ellipse that its circle turns into.
    pub fn bounds(&self) -> Rect {
        let (sin, cos) = self.axis.sin_cos();
        let (long, short) = (self.half, self.half * self.squash);
        let across = ((long * cos).powi(2) + (short * sin).powi(2)).sqrt();
        let down = ((long * sin).powi(2) + (short * cos).powi(2)).sqrt();
        // Half a pixel more for the soft edge that a very thin ellipse gets.
        Rect {
            x0: (self.x - across - 0.5).floor() as i32,
            y0: (self.y - down - 0.5).floor() as i32,
            x1: (self.x + across + 0.5).ceil() as i32,
            y1: (self.y + down + 0.5).ceil() as i32,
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

    /// Draws `sprite`, but only inside `clips`. `color` tints the built-in shapes.
    pub fn sprite(
        &mut self,
        sprite: &Sprite,
        at: Placement,
        color: u32,
        opacity: f32,
        clips: impl Iterator<Item = Rect>,
    ) {
        let opacity = (opacity * 256.0) as u32;
        if opacity == 0 {
            return;
        }

        // From pixels to texels: undo the tilt, then the spin.
        let bounds = at.bounds();
        let size = sprite.size as f32;
        let scale = size / (2.0 * at.half);
        let stretch = scale / at.squash.max(0.05);
        let ((axis_sin, axis_cos), (spin_sin, spin_cos)) = (at.axis.sin_cos(), at.spin.sin_cos());
        let along = (axis_cos * scale, axis_sin * scale);
        let across = (-axis_sin * stretch, axis_cos * stretch);
        let (ux, uy) = (spin_cos * along.0 + spin_sin * across.0, spin_cos * along.1 + spin_sin * across.1);
        let (vx, vy) = (spin_cos * across.0 - spin_sin * along.0, spin_cos * across.1 - spin_sin * along.1);

        // Walk the sprite in 16.16 fixed point, from its own corner and not from that of the clip:
        // a pixel has to come out the same no matter which part of the screen is being repainted.
        let (dx, dy) = (bounds.x0 as f32 + 0.5 - at.x, bounds.y0 as f32 + 0.5 - at.y);
        let fixed = |value: f32| (value * 65536.0) as i32;
        let center = size * 0.5 + 0.5;
        let (u0, v0) = (fixed(dx * ux + dy * uy + center), fixed(dx * vx + dy * vy + center));
        let (ux, uy, vx, vy) = (fixed(ux), fixed(uy), fixed(vx), fixed(vy));

        // Tipped far over, a pixel covers many texels across the axis. Average a few of them, or the
        // edges break up into steps.
        let taps = (stretch / scale.max(1.6)).ceil().clamp(1.0, 8.0) as i32;
        let tap = (fixed(spin_sin * stretch) / taps, fixed(spin_cos * stretch) / taps);
        let (u0, v0) = (u0 - tap.0 * (taps - 1) / 2, v0 - tap.1 * (taps - 1) / 2);

        let limit = ((sprite.size + 1) as u32) << 16;
        let stride = sprite.size as usize + 3;
        let on_sprite = |u: i32, v: i32| (u as u32) < limit && (v as u32) < limit;
        for clip in clips {
            let rect = bounds.intersect(clip).clip(self.width, self.height);
            if rect.is_empty() {
                continue;
            }
            let (skip_x, skip_y) = (rect.x0 - bounds.x0, rect.y0 - bounds.y0);
            let mut row_u = u0 + ux * skip_x + uy * skip_y;
            let mut row_v = v0 + vx * skip_x + vy * skip_y;
            for y in rect.y0..rect.y1 {
                let start = (y * self.width) as usize;
                let line = &mut self.pixels[start + rect.x0 as usize..start + rect.x1 as usize];
                let (mut u, mut v) = (row_u, row_v);
                match (&sprite.texels, taps) {
                    (Texels::Alpha(texels), 1) => {
                        for pixel in line {
                            if on_sprite(u, v) {
                                let coverage = sample_alpha(texels, stride, u, v);
                                if coverage > 0 {
                                    let alpha = (coverage * opacity + 128) >> 8;
                                    *pixel = over(scale_by(color, alpha), *pixel);
                                }
                            }
                            u += ux;
                            v += vx;
                        }
                    }
                    (Texels::Alpha(texels), _) => {
                        for pixel in line {
                            let mut coverage = 0;
                            for i in 0..taps {
                                let (u, v) = (u + tap.0 * i, v + tap.1 * i);
                                if on_sprite(u, v) {
                                    coverage += sample_alpha(texels, stride, u, v);
                                }
                            }
                            let alpha = (coverage * opacity / taps as u32 + 128) >> 8;
                            if alpha > 0 {
                                *pixel = over(scale_by(color, alpha), *pixel);
                            }
                            u += ux;
                            v += vx;
                        }
                    }
                    (Texels::Color(texels), _) => {
                        for pixel in line {
                            let mut sum = [0u32; 4];
                            for i in 0..taps {
                                let (u, v) = (u + tap.0 * i, v + tap.1 * i);
                                if on_sprite(u, v) {
                                    let texel = sample_color(texels, stride, u, v).to_le_bytes();
                                    (0..4).for_each(|c| sum[c] += texel[c] as u32);
                                }
                            }
                            if sum[3] > 0 {
                                let texel = sum.map(|c| (c * opacity / taps as u32 >> 8) as u8);
                                *pixel = over(u32::from_le_bytes(texel), *pixel);
                            }
                            u += ux;
                            v += vx;
                        }
                    }
                }
                row_u += uy;
                row_v += vy;
            }
        }
    }
}

/// The four texels around a point, and how far it is on the way between them.
#[inline(always)]
fn around<T: Copy>(texels: &[T], stride: usize, u: i32, v: i32) -> ([T; 4], u32, u32) {
    let at = (v >> 16) as usize * stride + (u >> 16) as usize;
    let (top, bottom) = (&texels[at..at + 2], &texels[at + stride..at + stride + 2]);
    ([top[0], top[1], bottom[0], bottom[1]], (u as u32 >> 8) & 0xff, (v as u32 >> 8) & 0xff)
}

#[inline(always)]
fn sample_alpha(texels: &[u8], stride: usize, u: i32, v: i32) -> u32 {
    let (t, fu, fv) = around(texels, stride, u, v);
    let [a, b, c, d] = t.map(u32::from);
    let top = a * (256 - fu) + b * fu;
    let bottom = c * (256 - fu) + d * fu;
    (top * (256 - fv) + bottom * fv) >> 16
}

#[inline(always)]
fn sample_color(texels: &[u32], stride: usize, u: i32, v: i32) -> u32 {
    let (t, fu, fv) = around(texels, stride, u, v);
    if t == [0; 4] {
        return 0;
    }
    let mix = |a: u32, b: u32, f: u32| {
        let rb = ((a & 0x00ff_00ff) * (256 - f) + (b & 0x00ff_00ff) * f) >> 8 & 0x00ff_00ff;
        let ag = ((a >> 8 & 0x00ff_00ff) * (256 - f) + (b >> 8 & 0x00ff_00ff) * f) & 0xff00_ff00;
        rb | ag
    };
    mix(mix(t[0], t[1], fu), mix(t[2], t[3], fu), fv)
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
