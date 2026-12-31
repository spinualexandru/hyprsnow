//! Turns a [`Scene`] into pixels.
//!
//! Flakes are drawn every frame. Piles are drawn into pictures of their own when they change, and
//! copied from there, so what they look like has no bearing on what a frame costs.

use crate::config::SnowConfig;
use crate::raster::{Bands, Canvas, Mips, Placement, Rect, over, pack};
use crate::sim::{Kind, Pile, PileKey, Scene, State, noise3};
use crate::sprites::Shape;
use std::time::{Duration, Instant};

const FEATHER: f32 = 1.6;
const SHADE_DEPTH: f32 = 14.0;
const PILE_REDRAW: Duration = Duration::from_millis(250);

/// Something that is drawn on its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item {
    pub shape: Shape,
    pub at: Placement,
    pub alpha: f32,
}

impl Item {
    /// True when nobody would notice the difference.
    fn resembles(&self, other: &Self, still: f32) -> bool {
        let (dx, dy) = (self.at.x - other.at.x, self.at.y - other.at.y);
        let turn = ((self.at.spin - other.at.spin).abs()
            + (self.at.axis - other.at.axis).abs()
            + (self.at.squash - other.at.squash).abs())
            * self.at.half;
        self.shape == other.shape
            && self.at.half == other.at.half
            && dx * dx + dy * dy < still * still
            && turn < still
            && (self.alpha - other.alpha).abs() < 0.02
    }
}

/// Marks everything that looks different in one list than in the other.
pub fn mark_changes(area: &mut Bands, before: &[Item], after: &[Item]) {
    for i in 0..before.len().max(after.len()) {
        let (old, new) = (before.get(i), after.get(i));
        if old != new {
            old.into_iter().chain(new).for_each(|item| area.mark(item.at.bounds()));
        }
    }
}

/// A drawn pile, in surface pixels.
struct Picture {
    key: PileKey,
    rect: Rect,
    pixels: Vec<u32>,
}

pub struct Painter {
    dot: Mips,
    soft: Mips,
    bokeh: Mips,
    crystals: [Mips; 3],
    glint: Mips,
    color: u32,
    pictures: Vec<Picture>,
    /// Bumped when the pictures change.
    version: u64,
    drawn_at: Option<Instant>,
    /// Pile areas that changed since a buffer last showed them.
    stale: Vec<(u64, Rect)>,
}

impl Painter {
    pub fn new(config: &SnowConfig) -> Self {
        Self {
            dot: Mips::of(Shape::Dot),
            soft: Mips::of(Shape::Soft),
            bokeh: Mips::of(Shape::Bokeh),
            crystals: [0, 1, 2].map(|i| Mips::of(Shape::Crystal(i))),
            glint: Mips::of(Shape::Glint),
            color: pack(config.color.map(|c| c as f32 / 255.0), 1.0),
            pictures: Vec::new(),
            version: 0,
            drawn_at: None,
            stale: Vec::new(),
        }
    }

    /// Redraws the piles when they are due. Returns the area that looks different now.
    pub fn update_piles(&mut self, scene: &Scene, config: &SnowConfig, now: Instant) -> Vec<Rect> {
        let due = self.drawn_at.is_none_or(|at| now.duration_since(at) >= PILE_REDRAW);
        if !due && !scene.piles_changed {
            return Vec::new();
        }
        self.drawn_at = Some(now);
        self.version += 1;
        let mut touched = Vec::new();
        let mut pictures = Vec::new();
        for pile in scene.piles.iter().filter(|pile| pile.present) {
            let picture = draw_pile(pile, scene, config);
            match self.pictures.iter().position(|old| old.key == picture.key) {
                Some(at) => {
                    let old = self.pictures.swap_remove(at);
                    if old.rect != picture.rect {
                        touched.push(old.rect.union(picture.rect));
                    } else if let Some(rect) = difference(&old, &picture) {
                        touched.push(rect);
                    }
                }
                None => touched.push(picture.rect),
            }
            pictures.push(picture);
        }
        touched.extend(self.pictures.drain(..).map(|gone| gone.rect));
        self.pictures = pictures;
        self.stale.extend(touched.iter().map(|rect| (self.version, *rect)));
        if self.stale.len() > 4096 {
            self.stale.drain(..2048);
        }
        touched
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn pictures(&self) -> impl Iterator<Item = (Rect, &[u32])> {
        self.pictures.iter().map(|picture| (picture.rect, picture.pixels.as_slice()))
    }

    /// Lists what this frame shows. `before` is the list of the last frame: a flake that has moved
    /// less than `still` pixels since it was last drawn stays exactly as it was, so that it costs
    /// nothing at all.
    pub fn arrange(
        &self,
        scene: &Scene,
        config: &SnowConfig,
        time: f64,
        still: f32,
        before: &[Item],
    ) -> Vec<Item> {
        let strength = scene.visibility * config.max_opacity;
        let mut items = Vec::with_capacity(before.len() + 16);
        for (i, flake) in scene.flakes.iter().chain(&scene.debris).enumerate() {
            let shape = match flake.kind {
                Kind::Dot | Kind::Image(_) => Shape::Dot,
                Kind::Soft => Shape::Soft,
                Kind::Bokeh => Shape::Bokeh,
                Kind::Crystal(i) => Shape::Crystal(i as usize % 3),
            };
            let landed = matches!(flake.state, State::Landed { .. });
            let half = flake.radius * if landed { 0.85 } else { 1.0 } * shape.extent();
            let item = Item {
                shape,
                at: Placement { spin: flake.rotation, ..Placement::upright(flake.x, flake.y, half) },
                alpha: flake.opacity(time) * strength,
            };
            // Debris comes and goes, so only the flakes keep their places in the list.
            let old = before.get(i).filter(|_| i < scene.flakes.len());
            items.push(*old.filter(|old| old.resembles(&item, still)).unwrap_or(&item));
        }
        for pile in scene.piles.iter().filter(|pile| pile.present) {
            sparkles(pile, time, |at, glow| {
                items.push(Item { shape: Shape::Glint, at, alpha: glow * strength * pile.reveal })
            });
        }
        items
    }

    /// Paints `items` and the piles, but only in `area`.
    pub fn paint(&self, canvas: &mut Canvas, items: &[Item], area: &Bands) {
        for rect in area.rects() {
            canvas.clear(rect);
            self.copy_piles(canvas, rect);
        }
        for item in items {
            let mips = match item.shape {
                Shape::Dot => &self.dot,
                Shape::Soft => &self.soft,
                Shape::Bokeh => &self.bokeh,
                Shape::Crystal(i) => &self.crystals[i],
                Shape::Glint => &self.glint,
            };
            let sprite = mips.pick(item.at.half * 2.0);
            let parts = area.parts(item.at.bounds());
            canvas.sprite(sprite, item.at, self.color, item.alpha, parts);
        }
    }

    /// Everywhere the piles changed after `version`.
    pub fn stale(&self, version: u64) -> impl Iterator<Item = Rect> {
        self.stale.iter().filter(move |(changed, _)| *changed > version).map(|(_, rect)| *rect)
    }

    fn copy_piles(&self, canvas: &mut Canvas, area: Rect) {
        for picture in &self.pictures {
            let rect = Rect {
                x0: area.x0.max(picture.rect.x0),
                y0: area.y0.max(picture.rect.y0),
                x1: area.x1.min(picture.rect.x1),
                y1: area.y1.min(picture.rect.y1),
            }
            .clip(canvas.width, canvas.height);
            if rect.is_empty() {
                continue;
            }
            let stride = (picture.rect.x1 - picture.rect.x0) as usize;
            let width = (rect.x1 - rect.x0) as usize;
            for y in rect.y0..rect.y1 {
                let from = (y - picture.rect.y0) as usize * stride + (rect.x0 - picture.rect.x0) as usize;
                let to = (y * canvas.width + rect.x0) as usize;
                for (pixel, source) in canvas.pixels[to..to + width]
                    .iter_mut()
                    .zip(&picture.pixels[from..from + width])
                {
                    if *source != 0 {
                        *pixel = over(*source, *pixel);
                    }
                }
            }
        }
    }
}

fn sparkles(pile: &Pile, time: f64, mut emit: impl FnMut(Placement, f32)) {
    const SPACING: f32 = 56.0;
    for cell in 0..(pile.width / SPACING).ceil() as usize {
        let seed = (cell as f32 * 7.31 + pile.x * 0.013 + pile.y * 0.71) as f64;
        let clock = time * 0.35 + (noise3(seed, 1.5, 0.5) as f64 + 1.0) * 4.0;
        let cycle = clock.floor();
        let glow = (1.0 - ((clock - cycle) as f32 * 6.0 - 1.0).abs()).max(0.0);
        if glow <= 0.0 {
            continue;
        }
        let x = pile.x + (cell as f32 + (noise3(seed, cycle * 0.37, 9.5) + 1.0) * 0.5) * SPACING;
        let height = pile.height_at(x);
        if height < 2.5 || !pile.is_open_at(x) {
            continue;
        }
        let half = 2.5 + 2.0 * glow;
        emit(Placement::upright(x, pile.y - height + 1.5, half), glow);
    }
}

/// The part of two pictures of the same size that differs.
fn difference(a: &Picture, b: &Picture) -> Option<Rect> {
    let width = (a.rect.x1 - a.rect.x0) as usize;
    let mut found: Option<Rect> = None;
    for (y, (old, new)) in a.pixels.chunks(width).zip(b.pixels.chunks(width)).enumerate() {
        let Some(first) = old.iter().zip(new).position(|(a, b)| a != b) else {
            continue;
        };
        let last = old.iter().zip(new).rposition(|(a, b)| a != b).unwrap();
        let row = Rect {
            x0: a.rect.x0 + first as i32,
            y0: a.rect.y0 + y as i32,
            x1: a.rect.x0 + last as i32 + 1,
            y1: a.rect.y0 + y as i32 + 1,
        };
        found = Some(found.map_or(row, |rect| rect.union(row)));
    }
    found
}

/// Draws one pile, pixel column by pixel column.
fn draw_pile(pile: &Pile, scene: &Scene, config: &SnowConfig) -> Picture {
    let tallest = pile.bins.iter().cloned().fold(0.0, f32::max);
    let rect = Rect {
        x0: pile.x.floor() as i32,
        y0: (pile.y - tallest - FEATHER * 4.0).floor() as i32,
        x1: (pile.x + pile.width).ceil() as i32,
        y1: (pile.y + 0.5).round() as i32,
    }
    .clip(scene.width as i32, scene.height as i32);
    let (width, height) = ((rect.x1 - rect.x0).max(0) as usize, (rect.y1 - rect.y0).max(0) as usize);
    let mut pixels = vec![0u32; width * height];
    let strength = scene.visibility * config.max_opacity * pile.reveal * 0.96;
    let lit = config.color.map(|c| c as f32 / 255.0);
    let shaded = [lit[0] * 0.78, lit[1] * 0.86, lit[2] * 0.97];

    for column in 0..width {
        let x = rect.x0 as f32 + column as f32 + 0.5;
        if !pile.is_open_at(x) {
            continue;
        }
        let surface = pile.height_at(x);
        if surface < 0.05 {
            continue;
        }
        let slope = (pile.height_at(x + 1.0) - pile.height_at(x - 1.0)) * 0.5;
        // Distance to the surface along its normal, from the distance straight up.
        let lean = 1.0 / (1.0 + slope * slope).sqrt();
        let top = pile.y - surface;
        for row in 0..height {
            let depth = (rect.y0 as f32 + row as f32 + 0.5 - top) * lean + FEATHER * 0.5;
            if depth <= 0.0 {
                continue;
            }
            let shade = ((depth - FEATHER) / SHADE_DEPTH).clamp(0.0, 1.0);
            let color = [0, 1, 2].map(|i| lit[i] + (shaded[i] - lit[i]) * shade);
            pixels[row * width + column] = pack(color, (depth / FEATHER).min(1.0) * strength);
        }
    }
    Picture { key: pile.key, rect, pixels }
}
