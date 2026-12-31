//! The pictures flakes are drawn with, made once at startup.
//!
//! Each comes in a few sizes, so that it is never scaled down by more than about half, which keeps small
//! flakes from shimmering. White snow on a white window would be invisible, so everything carries a thin,
//! cool outline.

use crate::config::SnowConfig;
use crate::sim::{CLUSTER_SHAPES, Kind, Rng};
use std::f32::consts::{PI, TAU};

const SIZES: [usize; 7] = [8, 12, 16, 24, 32, 48, 96];
/// Texels around the content that are left for the outline.
const MARGIN: f32 = 2.5;
const CRYSTAL_SHAPES: usize = 3;
/// Sunlit snow is not quite white, and its outline is the color of its shadow.
pub const LIT: [f32; 3] = [247.0 / 255.0, 250.0 / 255.0, 254.0 / 255.0];
pub const OUTLINE: [f32; 3] = [96.0 / 255.0, 120.0 / 255.0, 158.0 / 255.0];
const OUTLINE_ALPHA: f32 = 0.5;
/// The side of a flake that faces away from the light.
const SHADED: [f32; 3] = [172.0 / 255.0, 194.0 / 255.0, 230.0 / 255.0];
/// Where the light comes from: the upper left, and a little from the front.
const LIGHT: [f32; 3] = [-0.52, -0.68, 0.52];
/// The longest side a user's image may have.
const IMAGE_LIMIT: u32 = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Dot,
    Soft,
    Bokeh,
    Cluster(usize),
    Crystal(usize),
    Glint,
}

impl Shape {
    /// How far the shape reaches from its middle, in flake radii. Soft edges go past the radius.
    fn reach(self) -> f32 {
        match self {
            Shape::Dot => 1.3,
            Shape::Soft => 1.8,
            Shape::Bokeh => 1.5,
            Shape::Cluster(_) => 1.6,
            Shape::Crystal(_) => 1.5,
            Shape::Glint => 1.0,
        }
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn segment_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (px, py) = (p.0 - a.0, p.1 - a.1);
    let (bx, by) = (b.0 - a.0, b.1 - a.1);
    let t = ((px * bx + py * by) / (bx * bx + by * by)).clamp(0.0, 1.0);
    ((px - bx * t).powi(2) + (py - by * t).powi(2)).sqrt()
}

/// Opacity of a six-armed crystal at `(x, y)`. It reaches from -1 to 1. `pixel` is the width of a texel.
fn crystal(shape: usize, x: f32, y: f32, pixel: f32) -> f32 {
    let radius = (x * x + y * y).sqrt();
    // Fold the plane into one half of one arm. The arm lies along +x.
    let sector = PI / 3.0;
    let angle = (y.atan2(x) + sector / 2.0).rem_euclid(sector) - sector / 2.0;
    let p = (radius * angle.cos(), radius * angle.sin().abs());

    // Branch position along the arm, branch length.
    let (arm, branches, plate): (f32, &[(f32, f32)], f32) = match shape {
        0 => (0.88, &[(0.45, 0.25), (0.7, 0.17)], 0.0),
        1 => (0.86, &[(0.55, 0.27)], 0.0),
        _ => (0.84, &[(0.62, 0.22)], 0.3),
    };

    let mut distance = segment_distance(p, (0.0, 0.0), (arm, 0.0));
    for (at, length) in branches {
        let start = (arm * at, 0.0);
        let end = (start.0 + length * 0.5, length * 0.866);
        distance = distance.min(segment_distance(p, start, end));
    }

    let half_width = 0.04_f32.max(pixel * 0.5);
    let mut alpha = 1.0 - smoothstep(half_width, half_width + pixel, distance);
    alpha = alpha.max(0.18 * (-(distance / 0.12).powi(2)).exp());

    if plate > 0.0 {
        // A hexagonal plate at the centre, corners on the arms.
        let edge = p.0 * 0.866 + p.1 * 0.5 - plate * 0.866;
        alpha = alpha.max(0.55 * (1.0 - smoothstep(-pixel, pixel, edge)));
    }

    alpha * (1.0 - smoothstep(0.9, 1.0, radius))
}

/// The blobs of a cluster: x, y and radius. All of them fit in a circle of radius 1.
type Lobes = Vec<[f32; 3]>;

/// Most snowflakes that reach the ground are many crystals that got caught on each other on the way.
fn grow_cluster(rng: &mut Rng, count: usize) -> Lobes {
    let mut lobes: Lobes = vec![[0.0, 0.0, rng.range(0.34, 0.42)]];
    while lobes.len() < count {
        let near = lobes[rng.index(lobes.len())];
        let radius = rng.range(0.12, 0.36);
        // Deep enough into each other to be one thing and not a molecule.
        let distance = rng.range(0.5, 0.8) * near[2].max(radius) + 0.25 * near[2].min(radius);
        let (sin, cos) = rng.range(0.0, TAU).sin_cos();
        lobes.push([near[0] + distance * cos, near[1] + distance * sin, radius]);
    }
    let weight: f32 = lobes.iter().map(|l| l[2] * l[2]).sum();
    let middle = [0, 1].map(|i| lobes.iter().map(|l| l[i] * l[2] * l[2]).sum::<f32>() / weight);
    let reach = lobes
        .iter()
        .map(|l| (l[0] - middle[0]).hypot(l[1] - middle[1]) + l[2])
        .fold(0.0, f32::max);
    lobes
        .iter()
        .map(|l| {
            [
                (l[0] - middle[0]) / reach,
                (l[1] - middle[1]) / reach,
                l[2] / reach,
            ]
        })
        .collect()
}

/// How solid a cluster is at a point, and how brightly it is lit there, both from 0 to 1.
fn cluster(lobes: &Lobes, x: f32, y: f32) -> (f32, f32) {
    let (mut gaps, mut light, mut weight) = (1.0, 0.0, 1e-6);
    for [cx, cy, radius] in lobes {
        let (dx, dy) = ((x - cx) / radius, (y - cy) / radius);
        let across = dx.hypot(dy);
        let solid = smoothstep(0.0, 1.0, (1.0 - across) / 0.5);
        gaps *= 1.0 - 0.92 * solid;
        // Each lobe is a ball. The one that bulges out furthest here decides what is seen.
        let bulge = (1.0 - across * across).max(0.0).sqrt();
        let share = solid * (bulge * radius * 8.0).exp();
        light += share * lit(dx, dy, bulge);
        weight += share;
    }
    (1.0 - gaps, light / weight)
}

/// How much light a ball gets where its surface faces this way.
fn lit(nx: f32, ny: f32, nz: f32) -> f32 {
    // Snow lets light through, so the dark side is not very dark and the edge between is soft.
    ((nx * LIGHT[0] + ny * LIGHT[1] + nz * LIGHT[2] + 0.55) / 1.2).clamp(0.0, 1.0)
}

/// How long the shape is compared to its width: the ratio of its two main axes, from 0 to 1.
fn roundness(coverage: impl Fn(f32, f32) -> f32) -> f32 {
    let (mut n, mut sx, mut sy, mut sxx, mut syy, mut sxy) = (0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0);
    for i in 0..40 * 40 {
        let (x, y) = (
            (i % 40) as f32 / 20.0 - 0.975,
            (i / 40) as f32 / 20.0 - 0.975,
        );
        if coverage(x, y) > 0.5 {
            n += 1.0;
            sx += x;
            sy += y;
            sxx += x * x;
            syy += y * y;
            sxy += x * y;
        }
    }
    let n = n.max(1.0);
    let (a, b, c) = (
        sxx / n - (sx / n).powi(2),
        syy / n - (sy / n).powi(2),
        sxy / n - sx * sy / n / n,
    );
    let spread = (((a - b) * 0.5).powi(2) + c * c).sqrt();
    (((a + b) * 0.5 - spread) / ((a + b) * 0.5 + spread))
        .max(0.0)
        .sqrt()
}

/// The cluster number `index`. Small ones get fewer lobes, because more would only blur together.
fn cluster_lobes(index: usize, small: bool) -> Lobes {
    for attempt in 0.. {
        let mut rng = Rng::new((index as u64) << 32 | (small as u64) << 16 | attempt);
        let count = if small {
            6 + rng.index(3)
        } else {
            9 + rng.index(5)
        };
        let lobes = grow_cluster(&mut rng, count);
        // Real ones are neither round nor sticks.
        if (0.62..0.9).contains(&roundness(|x, y| cluster(&lobes, x, y).0)) {
            return lobes;
        }
    }
    unreachable!()
}

/// How solid a shape is at a point, and how brightly it is lit there.
fn sample(shape: Shape, lobes: &Lobes, x: f32, y: f32, pixel: f32) -> (f32, f32) {
    let radius = (x * x + y * y).sqrt();
    let ball = |size: f32| {
        let (x, y) = (x / size, y / size);
        lit(x, y, (1.0 - x * x - y * y).max(0.0).sqrt())
    };
    match shape {
        Shape::Dot => (1.0 - smoothstep(0.5, 1.0, radius), ball(0.85)),
        Shape::Soft => {
            let solid =
                (-(radius / 0.5).powi(2) * 1.4).exp() * (1.0 - smoothstep(0.8, 1.0, radius));
            (solid, 0.9)
        }
        // Out of focus: a wide, even blur with no hard rim.
        Shape::Bokeh => (0.9 * (1.0 - smoothstep(0.3, 1.0, radius)), 1.0),
        Shape::Cluster(_) => cluster(lobes, x, y),
        Shape::Crystal(index) => (crystal(index, x, y, pixel), 1.0),
        Shape::Glint => {
            let ray = |along: f32, across: f32| {
                (1.0 - along.abs()).max(0.0).powi(3) * (-(across * 16.0).powi(2)).exp()
            };
            let core = (-(radius / 0.16).powi(2)).exp();
            ((core + ray(x, y) + ray(y, x)).min(1.0), 1.0)
        }
    }
}

/// One size of a picture. Square, premultiplied `0xAARRGGBB`.
pub struct Level {
    pub size: usize,
    pub pixels: Vec<u32>,
}

impl Level {
    /// Texels from the middle to where the content ends.
    fn content(size: usize) -> f32 {
        size as f32 * 0.5 - MARGIN
    }

    /// Puts `paint` (premultiplied) on top of an outline that follows its shape.
    fn outlined(size: usize, paint: &[[f32; 4]], outline: [f32; 3], strength: f32) -> Self {
        // A blurred copy of the shape, a little wider than the shape itself.
        let kernel: Vec<f32> = (-4..=4)
            .map(|i| (-(i as f32 / 1.6).powi(2) / 2.0).exp())
            .collect();
        let total: f32 = kernel.iter().sum();
        let blur = |from: &[f32], step: usize, along: &dyn Fn(usize) -> usize| -> Vec<f32> {
            (0..size * size)
                .map(|i| {
                    let at = along(i) as isize;
                    let sum: f32 = kernel
                        .iter()
                        .enumerate()
                        .map(|(k, weight)| {
                            let offset = k as isize - 4;
                            if (0..size as isize).contains(&(at + offset)) {
                                from[(i as isize + offset * step as isize) as usize] * weight
                            } else {
                                0.0
                            }
                        })
                        .sum();
                    sum / total
                })
                .collect()
        };
        let alpha: Vec<f32> = paint.iter().map(|p| p[3]).collect();
        let blurred = blur(&blur(&alpha, 1, &|i| i % size), size, &|i| i / size);
        let pixels = paint
            .iter()
            .zip(blurred)
            .enumerate()
            .map(|(i, (p, blurred))| {
                let border =
                    i % size == 0 || i % size == size - 1 || i / size == 0 || i / size == size - 1;
                // Darkest right at the edge and fading out from there. A line of even strength would turn
                // small flakes into rings.
                let shade = if border {
                    0.0
                } else {
                    strength * (blurred * 1.6).min(1.0)
                };
                let below = shade * (1.0 - p[3]);
                let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
                byte(p[3] + below) << 24
                    | byte(p[0] + outline[0] * below) << 16
                    | byte(p[1] + outline[1] * below) << 8
                    | byte(p[2] + outline[2] * below)
            })
            .collect();
        Self { size, pixels }
    }
}

/// A picture in all sizes.
pub struct Picture {
    pub levels: Vec<Level>,
    /// How far the content reaches from its middle, in flake radii.
    reach: f32,
    /// Average color of the solid parts.
    #[allow(dead_code)]
    pub tone: [f32; 3],
}

impl Picture {
    fn of(shape: Shape, color: [u8; 3]) -> Self {
        const SAMPLES: usize = 3;
        let color = color.map(|channel| channel as f32 / 255.0);
        let lit = [0, 1, 2].map(|i| color[i] * LIT[i]);
        let shaded = [0, 1, 2].map(|i| color[i] * SHADED[i]);
        let outline = [0, 1, 2].map(|i| color[i] * OUTLINE[i]);
        let levels = SIZES.map(|size| {
            let lobes = match shape {
                Shape::Cluster(index) => cluster_lobes(index, size <= 24),
                _ => Vec::new(),
            };
            let content = Level::content(size);
            // Small flakes are too small to have a bright and a dark side. In between, they still show
            // on a white window.
            let brightest = (size as f32 / 32.0 + 0.2).clamp(0.5, 1.0);
            let paint: Vec<[f32; 4]> = (0..size * size)
                .map(|i| {
                    let (mut alpha, mut light) = (0.0, 0.0);
                    for s in 0..SAMPLES * SAMPLES {
                        let at = |texel: usize, s: usize| {
                            let middle = texel as f32 + (s as f32 + 0.5) / SAMPLES as f32;
                            (middle - size as f32 * 0.5) / content
                        };
                        let (x, y) = (at(i % size, s % SAMPLES), at(i / size, s / SAMPLES));
                        let (solid, brightness) = sample(shape, &lobes, x, y, 1.0 / content);
                        alpha += solid;
                        light += solid * brightness;
                    }
                    let light = light / alpha.max(1e-6) * brightest;
                    let alpha = (alpha / (SAMPLES * SAMPLES) as f32).clamp(0.0, 1.0);
                    let color = |c: usize| (shaded[c] + (lit[c] - shaded[c]) * light) * alpha;
                    [color(0), color(1), color(2), alpha]
                })
                .collect();
            // A glint is light, and light casts no shadow.
            let strength = if shape == Shape::Glint {
                0.0
            } else {
                OUTLINE_ALPHA
            };
            Level::outlined(size, &paint, outline, strength)
        });
        Self {
            levels: levels.into(),
            reach: shape.reach(),
            tone: lit,
        }
    }

    /// Prepares a user's image: cuts it down to a circle around its content, so that it can turn freely,
    /// and scales it by averaging, which keeps thin parts from breaking up.
    fn load(path: &str) -> Result<Self, String> {
        let image = image::open(path).map_err(|error| format!("{path}: {error}"))?;
        if image.width().max(image.height()) > IMAGE_LIMIT {
            return Err(format!("{path}: larger than {IMAGE_LIMIT} pixels"));
        }
        let image = image.into_rgba8();
        let (width, height) = (image.width() as usize, image.height() as usize);
        let solid = |x: usize, y: usize| image.get_pixel(x as u32, y as u32)[3] > 8;
        let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
        for y in 0..height {
            for x in (0..width).filter(|x| solid(*x, y)) {
                (left, right) = (left.min(x), right.max(x + 1));
                (top, bottom) = (top.min(y), bottom.max(y + 1));
            }
        }
        if left >= right {
            return Err(format!("{path}: nothing to see in this image"));
        }
        let middle = ((left + right) as f32 * 0.5, (top + bottom) as f32 * 0.5);
        let mut radius = 0.0f32;
        for y in top..bottom {
            for x in (left..right).filter(|x| solid(*x, y)) {
                let (dx, dy) = (
                    (x as f32 + 0.5 - middle.0).abs() + 0.5,
                    (y as f32 + 0.5 - middle.1).abs() + 0.5,
                );
                radius = radius.max(dx.hypot(dy));
            }
        }

        // Sums over rectangles from the corner make every average a matter of four lookups.
        let stride = width + 1;
        let mut sums = vec![[0.0f64; 4]; stride * (height + 1)];
        for y in 0..height {
            let mut row = [0.0f64; 4];
            for x in 0..width {
                let pixel = image.get_pixel(x as u32, y as u32);
                let alpha = pixel[3] as f64 / 255.0;
                for (c, sum) in row.iter_mut().enumerate() {
                    *sum += if c == 3 {
                        alpha
                    } else {
                        pixel[c] as f64 / 255.0 * alpha
                    };
                    sums[(y + 1) * stride + x + 1][c] = sums[y * stride + x + 1][c] + *sum;
                }
            }
        }
        let average = |x0: f32, y0: f32, x1: f32, y1: f32| -> [f32; 4] {
            // Whole pixels, and always at least one. Those outside the image count as see-through.
            let (left, top) = (x0.round() as isize, y0.round() as isize);
            let (right, bottom) = (
                (x1.round() as isize).max(left + 1),
                (y1.round() as isize).max(top + 1),
            );
            let area = ((right - left) * (bottom - top)) as f64;
            let column = |x: isize| x.clamp(0, width as isize) as usize;
            let row = |y: isize| y.clamp(0, height as isize) as usize * stride;
            let at = |x: isize, y: isize| sums[row(y) + column(x)];
            let (a, b, c, d) = (
                at(left, top),
                at(right, top),
                at(left, bottom),
                at(right, bottom),
            );
            [0, 1, 2, 3].map(|i| ((d[i] - b[i] - c[i] + a[i]) / area).clamp(0.0, 1.0) as f32)
        };
        let all = average(0.0, 0.0, width as f32, height as f32);
        let tone = [0, 1, 2].map(|c| all[c] / all[3].max(1e-6));
        let outline = tone.map(|c| c * 0.55);
        let levels = SIZES.map(|size| {
            let texel = radius / Level::content(size);
            let paint: Vec<[f32; 4]> = (0..size * size)
                .map(|i| {
                    let x = middle.0 + ((i % size) as f32 - size as f32 * 0.5) * texel;
                    let y = middle.1 + ((i / size) as f32 - size as f32 * 0.5) * texel;
                    average(x, y, x + texel, y + texel)
                })
                .collect();
            Level::outlined(size, &paint, outline, 0.22)
        });
        // The whole image, see-through parts included, spans two flake radii.
        let reach = radius / (width.max(height) as f32 * 0.5);
        Ok(Self {
            levels: levels.into(),
            reach,
            tone,
        })
    }

    /// Which level to draw a flake of `radius` with, and how far that level's edge is from its middle
    /// then.
    pub fn fit(&self, radius: f32, scale: f32) -> (usize, f32) {
        let content = radius * self.reach;
        let level = self
            .levels
            .iter()
            .position(|level| Level::content(level.size) >= content * scale)
            .unwrap_or(self.levels.len() - 1);
        let size = self.levels[level].size;
        (level, content * size as f32 * 0.5 / Level::content(size))
    }
}

pub struct Sprites {
    dot: Picture,
    soft: Picture,
    bokeh: Picture,
    clusters: Vec<Picture>,
    crystals: Vec<Picture>,
    pub glint: Picture,
    images: Vec<Picture>,
}

impl Sprites {
    pub fn new(cfg: &SnowConfig) -> Self {
        let picture = |shape| Picture::of(shape, cfg.color);
        let load = |path: &String| {
            Picture::load(path).unwrap_or_else(|error| {
                eprintln!("hyprsnow: {error}");
                picture(Shape::Dot)
            })
        };
        Self {
            dot: picture(Shape::Dot),
            soft: picture(Shape::Soft),
            bokeh: picture(Shape::Bokeh),
            clusters: (0..CLUSTER_SHAPES)
                .map(|i| picture(Shape::Cluster(i)))
                .collect(),
            crystals: (0..CRYSTAL_SHAPES)
                .map(|i| picture(Shape::Crystal(i)))
                .collect(),
            glint: picture(Shape::Glint),
            images: cfg.image_paths.iter().flatten().map(load).collect(),
        }
    }

    #[allow(dead_code)]
    pub fn images(&self) -> &[Picture] {
        &self.images
    }

    /// Every picture, with the kind of flake it is for. The glint is for none.
    pub fn into_pictures(self) -> impl Iterator<Item = (Option<Kind>, Picture)> {
        let number = |set: Vec<Picture>, kind: fn(usize) -> Kind| {
            set.into_iter()
                .enumerate()
                .map(move |(i, picture)| (Some(kind(i)), picture))
        };
        [
            (Some(Kind::Dot), self.dot),
            (Some(Kind::Soft), self.soft),
            (Some(Kind::Bokeh), self.bokeh),
        ]
        .into_iter()
        .chain([(None, self.glint)])
        .chain(number(self.clusters, |i| Kind::Cluster(i as u8)))
        .chain(number(self.crystals, |i| Kind::Crystal(i as u8)))
        .chain(number(self.images, |i| Kind::Image(i as u16)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channels(pixel: u32) -> [f32; 4] {
        [
            pixel >> 16 & 255,
            pixel >> 8 & 255,
            pixel & 255,
            pixel >> 24,
        ]
        .map(|c| c as f32)
    }

    fn every_shape() -> Vec<Shape> {
        let mut shapes = vec![Shape::Dot, Shape::Soft, Shape::Bokeh, Shape::Glint];
        shapes.extend((0..CLUSTER_SHAPES).map(Shape::Cluster));
        shapes.extend((0..CRYSTAL_SHAPES).map(Shape::Crystal));
        shapes
    }

    #[test]
    fn sprites_are_tinted_and_fade_to_the_edge() {
        for shape in every_shape() {
            for level in &Picture::of(shape, [255, 40, 40]).levels {
                let at = |x: usize, y: usize| channels(level.pixels[y * level.size + x]);
                for i in 0..level.size {
                    for [_, _, _, alpha] in [
                        at(i, 0),
                        at(0, i),
                        at(i, level.size - 1),
                        at(level.size - 1, i),
                    ] {
                        assert!(
                            alpha < 8.0,
                            "{shape:?} at {} touches its border",
                            level.size
                        );
                    }
                }
                let [r, g, b, alpha] = at(level.size / 2, level.size / 2);
                // The smallest ones are less than two texels wide.
                let least =
                    [90.0, 50.0, 0.0][(level.size < 16) as usize + (level.size < 12) as usize];
                assert!(
                    alpha > least,
                    "{shape:?} at {} has a hole in the middle",
                    level.size
                );
                assert!(
                    r <= alpha && g < r * 0.5 && b < r * 0.5,
                    "{shape:?} is not red"
                );
            }
        }
    }

    #[test]
    fn flakes_show_on_black_and_on_white() {
        for index in 0..CLUSTER_SHAPES {
            for level in &Picture::of(Shape::Cluster(index), [255; 3]).levels[1..] {
                let strongest = |background: f32| {
                    level
                        .pixels
                        .iter()
                        .map(|pixel| {
                            let [r, g, b, alpha] = channels(*pixel);
                            let over = |c: f32| c + background * (1.0 - alpha / 255.0) - background;
                            over(r).abs().max(over(g).abs()).max(over(b).abs())
                        })
                        .fold(0.0, f32::max)
                };
                assert!(
                    strongest(0.0) > 150.0 && strongest(255.0) > 35.0,
                    "cluster {index}"
                );
            }
        }
    }

    #[test]
    fn clusters_are_neither_round_nor_sticks() {
        for index in 0..CLUSTER_SHAPES {
            for small in [true, false] {
                let lobes = cluster_lobes(index, small);
                let shape = roundness(|x, y| cluster(&lobes, x, y).0);
                assert!((0.62..0.9).contains(&shape), "cluster {index}: {shape}");
            }
        }
    }

    #[test]
    fn images_keep_their_color_and_size() {
        let path = std::env::temp_dir().join(format!("hyprsnow-sprite-{}.png", std::process::id()));
        // A pink bar in the middle of a larger, see-through image.
        image::RgbaImage::from_fn(100, 100, |x, y| {
            image::Rgba(if (20..80).contains(&x) && (40..60).contains(&y) {
                [240, 160, 180, 255]
            } else {
                [0; 4]
            })
        })
        .save(&path)
        .unwrap();
        let picture = Picture::load(path.to_str().unwrap()).unwrap();
        std::fs::remove_file(&path).unwrap();

        for (tone, expected) in picture.tone.iter().zip([240.0, 160.0, 180.0]) {
            assert!((tone * 255.0 - expected).abs() < 2.0);
        }
        // The bar reaches 31.6 pixels from the middle of an image whose half width is 50.
        assert!(
            (picture.reach - 0.63).abs() < 0.03,
            "reach {}",
            picture.reach
        );
        let level = &picture.levels[5];
        let solid: Vec<u32> = level
            .pixels
            .iter()
            .copied()
            .filter(|pixel| pixel >> 24 == 255)
            .collect();
        assert!(solid.len() > 200, "only {} solid pixels", solid.len());
        for pixel in solid {
            let [r, g, b, _] = channels(pixel);
            assert!((r - 240.0).abs() < 2.0 && (g - 160.0).abs() < 2.0 && (b - 180.0).abs() < 2.0);
        }
    }
}
