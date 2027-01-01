//! What a pile looks like. Snow is lit by a low sun and an open sky, and whatever a crest hides from them
//! lies in its shadow. A pile of the user's images is made of those images.
//!
//! All of this is drawn into a picture that is kept, and only the columns that changed are drawn again.

use crate::config::SnowConfig;
use crate::paint::{KeySeed, lerp, scatter};
use crate::raster::{Canvas, Placement, Rect, Sprite, over, scale_by};
use crate::sim::{BIN, Pile, PileKey, Scene};
use crate::sprites::{LIT, OUTLINE, Picture};
use std::f32::consts::TAU;

/// Direction of the sun: from the upper left, 40 degrees above the horizon.
const SUN: (f32, f32) = (-0.77, 0.64);
const SUN_HEIGHT: f32 = 0.70;
const SHADE: [f32; 3] = [
    0x7b as f32 / 255.0,
    0xa1 as f32 / 255.0,
    0xda as f32 / 255.0,
];
const DEEP: [f32; 3] = [
    0x5c as f32 / 255.0,
    0x88 as f32 / 255.0,
    0xcc as f32 / 255.0,
];
/// How far light spreads sideways inside the snow, in logical pixels.
const SPREAD: f32 = 36.0;
/// Height changes smaller than this are not worth drawing again.
const NOTICEABLE: f32 = 0.12;
const OUTLINE_ALPHA: f32 = 0.4;

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn decode(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn encode(value: f32) -> f32 {
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

/// What the piles are made of.
pub struct Look {
    /// Colors in linear light.
    lit: [f32; 3],
    shade: [f32; 3],
    deep: [f32; 3],
    outline: [f32; 3],
    /// Linear light to what the screen wants, 0 to 255.
    encoded: Vec<f32>,
    litter: Option<Litter>,
}

/// The user's images, ready to be heaped up.
struct Litter {
    images: Vec<(Picture2, Vec<Sprite>)>,
    /// Average length of a flake, in logical pixels.
    length: f32,
    /// What shows through the gaps.
    backing: [f32; 3],
}

/// What is needed of a [`Picture`] after its pixels are gone.
struct Picture2 {
    /// For the one size that all stamps have: the level, and half its width in logical pixels.
    level: usize,
    half: f32,
    tone: [f32; 3],
}

impl Look {
    pub fn new(config: &SnowConfig, images: &[Picture], scale: f32) -> Self {
        let color = config.color.map(|channel| channel as f32 / 255.0);
        let tinted = |base: [f32; 3]| [0, 1, 2].map(|i| decode(base[i] * color[i]));
        let radius = (config.size_min + config.size_max) * 0.5;
        let litter = (!images.is_empty()).then(|| {
            let images: Vec<_> = images
                .iter()
                .map(|picture| {
                    let (level, half) = picture.fit(radius, scale);
                    let levels = picture
                        .levels
                        .iter()
                        .map(|l| Sprite::new(l.size, &l.pixels))
                        .collect();
                    (
                        Picture2 {
                            level,
                            half,
                            tone: picture.tone,
                        },
                        levels,
                    )
                })
                .collect();
            let mean = [0, 1, 2]
                .map(|c| images.iter().map(|(p, _)| p.tone[c]).sum::<f32>() / images.len() as f32);
            Litter {
                images,
                length: radius * 2.0,
                backing: mean.map(|c| c.powf(2.2) * 0.95),
            }
        });
        Self {
            lit: tinted(LIT),
            shade: tinted(SHADE),
            deep: tinted(DEEP),
            outline: [0, 1, 2].map(|i| OUTLINE[i] * color[i]),
            encoded: (0..4096)
                .map(|i| encode(i as f32 / 4095.0) * 255.0)
                .collect(),
            litter,
        }
    }

    /// How far the picture reaches past the ends of the ledge, in logical pixels.
    fn overhang(&self) -> f32 {
        self.litter
            .as_ref()
            .map_or(3.0, |litter| litter.length * 0.6)
    }

    /// And above the surface.
    fn headroom(&self) -> f32 {
        self.litter.as_ref().map_or(4.0, |litter| litter.length)
    }
}

/// The surface of a pile and the light that falls on it, for every column of device pixels.
struct Surface {
    /// Height above the ledge, in device pixels.
    height: Vec<f32>,
    slope: Vec<f32>,
    /// Direct sun and light from the sky.
    light: Vec<[f32; 2]>,
    /// The same, blurred sideways: what is left of it deeper down.
    diffuse: Vec<[f32; 2]>,
}

/// Sun and sky as they are deep down, wherever they came in. A constant, so that columns which are drawn at
/// different times still match.
const DEEP_LIGHT: [f32; 2] = [0.9, 0.95];

/// A pile as it was last drawn.
pub struct PileArt {
    pub key: PileKey,
    rect: Rect,
    pixels: Vec<u32>,
    /// Left end, ledge and width of the pile when it was drawn, and its columns.
    place: (f32, f32, f32),
    heights: Vec<f32>,
    /// Small bumps that never change. They only shape the edge: in the light they would show as streaks.
    relief: Vec<f32>,
    strength: f32,
}

impl PileArt {
    pub fn new(key: PileKey) -> Self {
        Self {
            key,
            rect: Rect::default(),
            pixels: Vec::new(),
            place: (f32::NAN, 0.0, 0.0),
            heights: Vec::new(),
            relief: Vec::new(),
            strength: 0.0,
        }
    }

    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// Row by row, from the top left corner of [`Self::rect`].
    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    /// How opaque it is, from 0 to 1.
    pub fn strength(&self) -> f32 {
        self.strength
    }

    /// Draws whatever changed since the last time, and adds it to `touched`.
    pub fn update(
        &mut self,
        pile: &Pile,
        scene: &Scene,
        look: &Look,
        visibility: f32,
        scale: f32,
        touched: &mut Vec<Rect>,
    ) {
        let heights: Vec<f32> = pile
            .bins
            .iter()
            .zip(&pile.open)
            .map(|(h, open)| if *open { *h } else { 0.0 })
            .collect();
        let tallest = heights.iter().cloned().fold(0.0, f32::max);
        let strength = visibility * pile.reveal;
        let place = (pile.x, pile.y, pile.width);
        let room = ((tallest + look.headroom()) * scale).ceil() as i32;

        let moved = place != self.place || heights.len() != self.heights.len();
        if moved || room > self.rect.y1 - self.rect.y0 {
            // Start over, with some room to grow.
            touched.push(self.rect);
            let bottom = (pile.y * scale).round() as i32;
            self.rect = Rect {
                x0: ((pile.x - look.overhang()) * scale).floor() as i32,
                y0: bottom - room - (12.0 * scale) as i32,
                x1: ((pile.x + pile.width + look.overhang()) * scale).ceil() as i32,
                y1: bottom,
            }
            .clip(
                (scene.width * scale).round() as i32,
                (scene.height * scale).round() as i32,
            );
            let (width, height) = self.size();
            self.pixels.clear();
            self.pixels.resize(width * height, 0);
            self.heights = vec![f32::NAN; heights.len()];
            if moved || self.relief.len() != width {
                self.relief = (0..width)
                    .map(|x| relief(x as f32 / scale, pile.key_seed()))
                    .collect();
            }
            self.place = place;
        }
        if strength != self.strength {
            self.strength = strength;
            touched.push(self.rect);
        }

        // Columns that changed, in stretches.
        let mut stretches: Vec<(usize, usize)> = Vec::new();
        for (i, (new, old)) in heights.iter().zip(&self.heights).enumerate() {
            let gone = *new == 0.0 && *old > 0.0;
            if (new - old).abs() <= NOTICEABLE && !gone {
                continue;
            }
            match stretches.last_mut() {
                Some((_, end)) if i < *end + 24 => *end = i + 1,
                _ => stretches.push((i, i + 1)),
            }
        }
        if stretches.is_empty() {
            return;
        }
        let surface = self.surface(pile, scale);
        let (width, _) = self.size();
        for (start, end) in stretches {
            let column = |bin: f32| ((pile.x + bin * BIN) * scale) as i32 - self.rect.x0;
            // The light around it changes too.
            let reach = if look.litter.is_some() {
                look.overhang()
            } else {
                SPREAD
            } * scale;
            let from = (column(start as f32) - reach as i32).clamp(0, width as i32) as usize;
            let to = (column(end as f32) + reach as i32 + 1).clamp(0, width as i32) as usize;
            let before = self.top(from, to);
            for y in 0..self.size().1 {
                self.pixels[y * width + from..y * width + to].fill(0);
            }
            match &look.litter {
                None => self.draw_snow(&surface, look, scale, pile, from, to),
                Some(litter) => self.draw_litter(&surface, litter, scale, pile, from, to),
            }
            self.heights[start..end].copy_from_slice(&heights[start..end]);
            touched.push(Rect {
                x0: self.rect.x0 + from as i32,
                y0: self.rect.y0 + before.min(self.top(from, to)) as i32,
                x1: self.rect.x0 + to as i32,
                y1: self.rect.y1,
            });
        }
    }

    fn size(&self) -> (usize, usize) {
        (
            (self.rect.x1 - self.rect.x0).max(0) as usize,
            (self.rect.y1 - self.rect.y0).max(0) as usize,
        )
    }

    /// The first row with anything in it between two columns.
    fn top(&self, from: usize, to: usize) -> usize {
        let (width, height) = self.size();
        (0..height)
            .find(|y| {
                self.pixels[y * width + from..y * width + to]
                    .iter()
                    .any(|pixel| *pixel != 0)
            })
            .unwrap_or(height)
    }

    fn surface(&self, pile: &Pile, scale: f32) -> Surface {
        let (width, _) = self.size();
        let raw: Vec<f32> = (0..width)
            .map(|x| {
                let x = (self.rect.x0 as f32 + x as f32 + 0.5) / scale;
                let outside = !pile.walled() && (x < pile.x || x > pile.x + pile.width);
                if outside || !(pile.walled() || pile.is_open_at(x)) {
                    0.0
                } else {
                    pile.height_at(x)
                }
            })
            .collect();
        // Round off the corners between the columns.
        let smooth = |values: &[f32], reach: isize| -> Vec<f32> {
            let last = values.len() as isize - 1;
            let total = ((reach + 1) * (reach + 1)) as f32;
            (0..=last)
                .map(|x| {
                    let weighted = |k: isize| {
                        values[(x + k).clamp(0, last) as usize] * (reach + 1 - k.abs()) as f32
                    };
                    (-reach..=reach).map(weighted).sum::<f32>() / total
                })
                .collect()
        };
        let body = smooth(&raw, (5.0 * scale).round() as isize);
        let height: Vec<f32> = body
            .iter()
            .zip(&self.relief)
            .map(|(h, bump)| (h + bump * (h / 6.0).min(1.0)).max(0.0) * scale)
            .collect();
        let gradient = |values: &[f32]| -> Vec<f32> {
            (0..width)
                .map(|x| {
                    let (a, b) = (x.saturating_sub(1), (x + 1).min(width - 1));
                    (values[b] - values[a]) / (b - a).max(1) as f32
                })
                .collect()
        };
        let slope = gradient(&height);
        // The light sees a smoother surface than the eye.
        let body = smooth(&body, (4.0 * scale).round() as isize);
        let body: Vec<f32> = body.iter().map(|h| h * scale).collect();
        let lean = gradient(&body);

        let left = horizons(body.iter().copied());
        let mut right = horizons(body.iter().rev().copied());
        right.reverse();
        let light: Vec<[f32; 2]> = (0..width)
            .map(|x| {
                let rise = |slope: f32| slope.max(0.0) / (1.0 + slope * slope).sqrt();
                let sky = (1.0 - 0.5 * (rise(left[x]) + rise(right[x]))).clamp(0.0, 1.0);
                let sun = 1.0 - smoothstep(SUN_HEIGHT - 0.06, SUN_HEIGHT + 0.06, left[x].atan());
                let length = (1.0 + lean[x] * lean[x]).sqrt();
                let facing = (-SUN.0 * lean[x] + SUN.1) / length;
                // Snow scatters light, so a slope gets some even when it faces away. Flat ground gets 1.
                let wrapped = ((facing + 0.35) / 1.35).clamp(0.0, 1.0) / 0.735;
                let ambient = (sky * (0.55 + 0.45 / length)).max(0.18 + 0.25 * (1.0 - sky));
                [(sun * wrapped).min(1.0), ambient]
            })
            .collect();
        let radius = (SPREAD * scale * 0.5) as usize;
        let diffuse = spread(&spread(&light, radius), radius);
        Surface {
            height,
            slope,
            light,
            diffuse,
        }
    }

    fn draw_snow(
        &mut self,
        s: &Surface,
        look: &Look,
        scale: f32,
        pile: &Pile,
        from: usize,
        to: usize,
    ) {
        let (seed, limit) = (pile.key_seed(), pile.max_height);
        const BAYER: [[f32; 4]; 4] = [
            [0.0, 8.0, 2.0, 10.0],
            [12.0, 4.0, 14.0, 6.0],
            [3.0, 11.0, 1.0, 9.0],
            [15.0, 7.0, 13.0, 5.0],
        ];
        let (width, height) = self.size();
        let depth_scale = (0.35 * limit).clamp(12.0, 40.0) * scale;
        let mut texture = vec![0.0f32; height];
        for x in from..to {
            let surface = s.height[x];
            if surface < 0.05 {
                continue;
            }
            // The outline is under the snow, so it only shows past the edge.
            let around = surface
                .max(s.height[x.saturating_sub(1)])
                .max(s.height[(x + 1).min(width - 1)]);
            let first = (height as f32 - around - 3.0 * scale).floor().max(0.0) as usize;
            let steep = 1.0 / (1.0 + s.slope[x] * s.slope[x]).sqrt();
            // A dusting is see-through.
            let cover = (surface / scale / 1.5).min(1.0);
            // And has no edge yet, or there would be a line where nothing lies.
            let edge = smoothstep(1.0, 4.0, surface / scale);
            for (y, grain) in texture.iter_mut().enumerate().skip(first) {
                *grain = scatter(x as u32, (height - y) as u32, seed)[0] - 0.5;
            }
            for y in first..height {
                let down = surface - (height as f32 - y as f32 - 0.5);
                let gap = down * steep;
                let snow = smoothstep(-0.8, 0.8, gap) * cover;
                let rim = OUTLINE_ALPHA
                    * (1.0 + gap / (2.5 * scale)).clamp(0.0, 1.0)
                    * edge
                    * (1.0 - snow);
                let alpha = snow + rim;
                if alpha < 1.0 / 512.0 {
                    continue;
                }
                let depth = down.max(0.0);
                // Light wanders sideways in snow, so the deeper, the less it knows about the surface.
                let near = (depth / (9.0 * scale)).min(1.0);
                let far = smoothstep(6.0, 48.0, depth / scale);
                let light = |c: usize| {
                    lerp(
                        lerp(s.light[x][c], s.diffuse[x][c], near),
                        DEEP_LIGHT[c],
                        far,
                    )
                };
                let t = (depth / depth_scale).min(1.0);
                let direct = (0.12 + 0.88 * light(0)) * (1.0 - 0.36 * t);
                let ambient = light(1);
                let tint = 0.7 * t;
                let speckle = 1.0 + 0.05 * texture[y];
                let dither = (BAYER[(self.rect.y0 as usize + y) % 4][x % 4] + 0.5) / 16.0;
                let whole = (alpha * 255.0 + 0.5) as u32;
                let channel = |c: usize| {
                    let shade = lerp(look.shade[c], look.deep[c], tint) * ambient;
                    let light = lerp(shade, look.lit[c], direct);
                    let shown = look.encoded[((light * speckle).clamp(0.0, 1.0) * 4095.0) as usize];
                    ((shown * snow + look.outline[c] * 255.0 * rim + dither) as u32).min(whole)
                };
                self.pixels[y * width + x] =
                    whole << 24 | channel(0) << 16 | channel(1) << 8 | channel(2);
            }
        }
    }

    /// Heaps up the images. Each has a fixed place, at a fixed height, and shows once the pile has grown
    /// that high. Nothing about it needs to be remembered.
    fn draw_litter(
        &mut self,
        s: &Surface,
        litter: &Litter,
        scale: f32,
        pile: &Pile,
        from: usize,
        to: usize,
    ) {
        let (width, height) = self.size();
        for x in from..to {
            // Without something behind them, the desktop would show through the gaps.
            for y in 0..height {
                let depth = s.height[x] - (height as f32 - y as f32 - 0.5) - 2.0 * scale;
                let alpha = (depth / (3.0 * scale)).clamp(0.0, 1.0);
                if alpha > 0.0 {
                    let byte = |value: f32| (value * alpha * 255.0 + 0.5) as u32;
                    let [r, g, b] = litter.backing;
                    self.pixels[y * width + x] =
                        byte(1.0) << 24 | byte(r) << 16 | byte(g) << 8 | byte(b);
                }
            }
        }

        let length = litter.length;
        let (dx, dy) = (0.42 * length, 0.32 * length);
        let clip = Rect {
            x0: from as i32,
            y0: 0,
            x1: to as i32,
            y1: height as i32,
        };
        let left = self.rect.x0 as f32 / scale;
        let logical = |column: usize| left + column as f32 / scale - pile.x;
        let first = ((logical(from) - length) / dx).floor() as i32;
        let last = ((logical(to) + length) / dx).ceil() as i32;
        let tallest = s.height[from..to].iter().cloned().fold(0.0, f32::max) / scale;
        let mut canvas = Canvas {
            pixels: &mut self.pixels,
            width: width as i32,
            height: height as i32,
        };
        for row in 0..=(tallest / dy) as i32 + 1 {
            for i in first..=last {
                let [jx, jy, spread, turn] = scatter(i as u32, row as u32, pile.key_seed());
                let [size, which, lean, narrow] =
                    scatter(i as u32, row as u32, pile.key_seed() ^ 0x5bd1);
                let x = (i as f32 + (jx - 0.5) * 0.8 + (row % 2) as f32 * 0.5) * dx;
                let y = (row as f32 + (jy - 0.5) * 0.7) * dy;
                if x < 0.0 || x > pile.width || !pile.is_open_at(pile.x + x) {
                    continue;
                }
                let column = (((pile.x + x - left) * scale) as usize).min(width - 1);
                let above = s.height[column] / scale - y;
                // Quick, or many of them would be half there at any time and look like ghosts.
                let shown = (above / 0.6).clamp(0.0, 1.0);
                if shown <= 0.0 {
                    continue;
                }
                let (image, levels) = &litter.images[(which * litter.images.len() as f32) as usize];
                // It lies along the slope, more or less, and faces somewhere up.
                let normal = ((spread + lean) - 1.0) * 1.2;
                let (sin, cos) = (-s.slope[column].atan() + normal * 0.35).sin_cos();
                let (own_sin, own_cos) = (turn * TAU).sin_cos();
                let flat = lerp(0.35, 0.75, narrow);
                let matrix = [
                    cos * own_cos - sin * flat * own_sin,
                    -cos * own_sin - sin * flat * own_cos,
                    sin * own_cos + cos * flat * own_sin,
                    -sin * own_sin + cos * flat * own_cos,
                ];
                // Light that went through several petals is richer, not greyer.
                let deep = (above / 16.0).clamp(0.0, 1.0) * 0.75;
                let tint = image.tone.map(|c| 1.0 - deep + deep * c);
                let at = Placement {
                    x: (pile.x + x - left) * scale,
                    y: height as f32 - (y + 0.12 * length) * scale,
                    half: image.half * lerp(0.8, 1.1, size) * scale,
                    matrix,
                };
                canvas.sprite(&levels[image.level], at, shown, tint, std::iter::once(clip));
            }
        }
    }

    /// Lays the part of the pile that is in `area` over what is there.
    pub fn copy(&self, canvas: &mut Canvas, area: Rect) {
        let rect = area.intersect(self.rect).clip(canvas.width, canvas.height);
        let strength = (self.strength * 255.0 + 0.5) as u32;
        if rect.is_empty() || strength == 0 {
            return;
        }
        let stride = (self.rect.x1 - self.rect.x0) as usize;
        let width = (rect.x1 - rect.x0) as usize;
        for y in rect.y0..rect.y1 {
            let from = (y - self.rect.y0) as usize * stride + (rect.x0 - self.rect.x0) as usize;
            let to = (y * canvas.width + rect.x0) as usize;
            let line = &mut canvas.pixels[to..to + width];
            for (pixel, source) in line.iter_mut().zip(&self.pixels[from..from + width]) {
                if strength == 255 && *source >> 24 == 255 {
                    *pixel = *source;
                } else if *source != 0 {
                    *pixel = over(scale_by(*source, strength), *pixel);
                }
            }
        }
    }
}

/// Bumps of a fraction of a pixel, so that the surface does not look ruled.
fn relief(x: f32, seed: u32) -> f32 {
    let wave = |length: f32, salt: u32| {
        let at = x / length;
        let t = at.fract();
        let value = |i: u32| scatter(i, seed, salt)[0] * 2.0 - 1.0;
        lerp(
            value(at as u32),
            value(at as u32 + 1),
            t * t * (3.0 - 2.0 * t),
        )
    };
    0.4 * wave(17.0, 1) + 0.12 * wave(5.0, 2)
}

/// For every column, the slope of the line to the highest thing on its left. Takes linear time, because
/// only corners of the hull around what came before can be the highest thing.
fn horizons(heights: impl Iterator<Item = f32>) -> Vec<f32> {
    let mut hull: Vec<(f32, f32)> = Vec::new();
    heights
        .enumerate()
        .map(|(x, height)| {
            let x = x as f32;
            while let [.., a, b] = hull[..] {
                if (b.0 - a.0) * (height - b.1) - (b.1 - a.1) * (x - b.0) < 0.0 {
                    break;
                }
                hull.pop();
            }
            let slope = hull
                .last()
                .map_or(0.0, |top| (top.1 - height) / (x - top.0));
            hull.push((x, height));
            slope
        })
        .collect()
}

/// Averages over `radius` columns on both sides.
fn spread(values: &[[f32; 2]], radius: usize) -> Vec<[f32; 2]> {
    let mut sums = vec![[0.0f64; 2]; values.len() + 1];
    for (i, value) in values.iter().enumerate() {
        sums[i + 1] = [0, 1].map(|c| sums[i][c] + value[c] as f64);
    }
    (0..values.len())
        .map(|i| {
            let (from, to) = (i.saturating_sub(radius), (i + radius + 1).min(values.len()));
            [0, 1].map(|c| ((sums[to][c] - sums[from][c]) / (to - from) as f64) as f32)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::Rng;

    #[test]
    fn horizons_match_looking_at_every_column() {
        let mut rng = Rng::new(5);
        for _ in 0..200 {
            let heights: Vec<f32> = (0..120).map(|_| rng.range(0.0, 60.0)).collect();
            let fast = horizons(heights.iter().copied());
            for i in 1..heights.len() {
                let slow = (0..i)
                    .map(|j| (heights[j] - heights[i]) / (i - j) as f32)
                    .fold(f32::NEG_INFINITY, f32::max);
                assert!(
                    (slow - fast[i]).abs() < 1e-3,
                    "column {i}: {slow} is not {}",
                    fast[i]
                );
            }
        }
    }
}
