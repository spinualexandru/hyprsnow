//! Snowflake sprites, drawn procedurally at startup.
//!
//! Each shape is rendered at a few resolutions so a sprite is never scaled down by more than
//! about half, which keeps small flakes from shimmering.

use crate::config::SnowConfig;
use crate::sim::Kind;
use iced::widget::image::Handle;
use std::f32::consts::PI;

const LEVELS: [u32; 4] = [12, 24, 48, 96];
const CRYSTAL_SHAPES: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Dot,
    Soft,
    Bokeh,
    Crystal(usize),
    Glint,
}

impl Shape {
    /// The sprite is drawn this many flake radii wide, to leave room for its soft edge.
    pub fn extent(self) -> f32 {
        match self {
            Shape::Dot => 1.0 / 0.7,
            Shape::Soft => 2.0,
            Shape::Bokeh => 1.0 / 0.65,
            Shape::Crystal(_) => 1.55,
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

/// Opacity of a six-armed crystal at `(x, y)`, with the sprite spanning -1 to 1.
fn crystal(shape: usize, x: f32, y: f32, size: u32) -> f32 {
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

    let pixel = 2.0 / size as f32;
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

fn sample(shape: Shape, x: f32, y: f32, size: u32) -> f32 {
    let radius = (x * x + y * y).sqrt();
    match shape {
        Shape::Dot => 1.0 - smoothstep(0.45, 0.98, radius),
        Shape::Soft => {
            (-(radius / 0.45).powi(2) * 1.4).exp() * (1.0 - smoothstep(0.85, 1.0, radius))
        }
        // Out of focus: a wide, even blur with no hard rim.
        Shape::Bokeh => 0.9 * (1.0 - smoothstep(0.3, 1.0, radius)),
        Shape::Crystal(index) => crystal(index, x, y, size),
        Shape::Glint => {
            let ray = |along: f32, across: f32| {
                (1.0 - along.abs()).max(0.0).powi(3) * (-(across * 16.0).powi(2)).exp()
            };
            let core = (-(radius / 0.16).powi(2)).exp();
            (core + ray(x, y) + ray(y, x)).min(1.0)
        }
    }
}

/// Renders a sprite as straight-alpha RGBA.
pub fn rasterize(shape: Shape, size: u32, color: [u8; 3]) -> Vec<u8> {
    const SAMPLES: u32 = 3;
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let mut alpha = 0.0;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let u = (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    let v = (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    alpha += sample(shape, u * 2.0 - 1.0, v * 2.0 - 1.0, size);
                }
            }
            alpha /= (SAMPLES * SAMPLES) as f32;
            pixels.extend_from_slice(&color);
            pixels.push((alpha.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    pixels
}

fn levels(shape: Shape, color: [u8; 3]) -> Vec<Handle> {
    LEVELS
        .iter()
        .map(|size| Handle::from_rgba(*size, *size, rasterize(shape, *size, color)))
        .collect()
}

pub struct Sprites {
    dot: Vec<Handle>,
    soft: Vec<Handle>,
    bokeh: Vec<Handle>,
    crystals: Vec<Vec<Handle>>,
    glint: Handle,
    images: Vec<Handle>,
}

impl Sprites {
    pub fn new(cfg: &SnowConfig) -> Self {
        let color = cfg.color;
        Self {
            dot: levels(Shape::Dot, color),
            soft: levels(Shape::Soft, color),
            bokeh: levels(Shape::Bokeh, color),
            crystals: (0..CRYSTAL_SHAPES)
                .map(|i| levels(Shape::Crystal(i), color))
                .collect(),
            glint: Handle::from_rgba(24, 24, rasterize(Shape::Glint, 24, color)),
            images: cfg
                .image_paths
                .iter()
                .flatten()
                .map(Handle::from_path)
                .collect(),
        }
    }

    pub fn glint(&self) -> &Handle {
        &self.glint
    }

    /// The sprite for a flake of `radius` logical pixels, and the half-size to draw it at.
    pub fn flake(&self, kind: Kind, radius: f32, scale: f32) -> Option<(&Handle, f32)> {
        let (shape, set) = match kind {
            Kind::Image(index) => return self.images.get(index as usize).map(|h| (h, radius)),
            Kind::Dot => (Shape::Dot, &self.dot),
            Kind::Soft => (Shape::Soft, &self.soft),
            Kind::Bokeh => (Shape::Bokeh, &self.bokeh),
            Kind::Crystal(index) => {
                let index = index as usize % CRYSTAL_SHAPES;
                (Shape::Crystal(index), &self.crystals[index])
            }
        };
        let half = radius * shape.extent();
        let pixels = half * 2.0 * scale;
        let level = LEVELS
            .iter()
            .position(|size| *size as f32 >= pixels)
            .unwrap_or(LEVELS.len() - 1);
        Some((&set[level], half))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha_at(pixels: &[u8], size: u32, x: u32, y: u32) -> u8 {
        pixels[((y * size + x) * 4 + 3) as usize]
    }

    #[test]
    fn sprites_are_tinted_and_fade_to_the_edge() {
        for shape in [
            Shape::Dot,
            Shape::Soft,
            Shape::Bokeh,
            Shape::Crystal(0),
            Shape::Glint,
        ] {
            let size = 48;
            let pixels = rasterize(shape, size, [10, 20, 30]);
            assert_eq!(pixels.len(), (size * size * 4) as usize);
            assert_eq!(&pixels[0..3], &[10, 20, 30]);
            // Transparent in the corners and along the border, solid in the middle.
            assert_eq!(alpha_at(&pixels, size, 0, 0), 0);
            assert!(alpha_at(&pixels, size, 0, size / 2) < 8);
            assert!(alpha_at(&pixels, size, size / 2, size / 2) > 150);
        }
    }

    #[test]
    fn crystals_have_six_arms() {
        let size = 96;
        let pixels = rasterize(Shape::Crystal(0), size, [255; 3]);
        let center = size as f32 / 2.0;
        let at = |degrees: f32, radius: f32| {
            let angle = degrees.to_radians();
            let x = center + angle.cos() * center * radius;
            let y = center + angle.sin() * center * radius;
            alpha_at(&pixels, size, x as u32, y as u32)
        };
        for arm in 0..6 {
            assert!(at(arm as f32 * 60.0, 0.6) > 180, "arm {arm} is missing");
            assert!(
                at(arm as f32 * 60.0 + 30.0, 0.75) < 40,
                "gap after arm {arm} is filled"
            );
        }
    }

    /// Writes every sprite to `$HYPRSNOW_SPRITE_SHEET` as a PGM image, for a look by eye.
    #[test]
    #[ignore]
    fn dump_sprite_sheet() {
        let Ok(path) = std::env::var("HYPRSNOW_SPRITE_SHEET") else {
            return;
        };
        let shapes = [
            Shape::Dot,
            Shape::Soft,
            Shape::Bokeh,
            Shape::Crystal(0),
            Shape::Crystal(1),
            Shape::Crystal(2),
            Shape::Glint,
        ];
        let cell = *LEVELS.last().unwrap();
        let (width, height) = (cell * shapes.len() as u32, cell * LEVELS.len() as u32);
        let mut sheet = vec![0u8; (width * height) as usize];
        for (column, shape) in shapes.iter().enumerate() {
            for (row, size) in LEVELS.iter().enumerate() {
                let pixels = rasterize(*shape, *size, [255; 3]);
                for y in 0..*size {
                    for x in 0..*size {
                        let target = (row as u32 * cell + y) * width + column as u32 * cell + x;
                        sheet[target as usize] = alpha_at(&pixels, *size, x, y);
                    }
                }
            }
        }
        let mut file = format!("P5\n{width} {height}\n255\n").into_bytes();
        file.extend(sheet);
        std::fs::write(path, file).unwrap();
    }

    #[test]
    fn bigger_flakes_get_bigger_sprites() {
        let sprites = Sprites::new(&SnowConfig::default());
        let (small, _) = sprites.flake(Kind::Dot, 2.0, 1.0).unwrap();
        let (large, half) = sprites.flake(Kind::Dot, 20.0, 2.0).unwrap();
        assert_ne!(small, large);
        assert!(half > 20.0);
    }
}
