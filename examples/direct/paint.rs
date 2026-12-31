//! Turns a [`Scene`] into pixels.
//!
//! Flakes are drawn every frame. Piles are drawn into pictures of their own when they change, and copied
//! from there, so how elaborate they look has no bearing on what a frame costs.

use crate::config::SnowConfig;
use crate::pile::{Look, PileArt};
use crate::raster::{Bands, Canvas, Placement, Rect, Sprite};
use crate::sim::{Kind, Pile, Scene};
use crate::sprites::{Picture, Sprites};
use std::f32::consts::TAU;
use std::time::{Duration, Instant};

/// How often to look for snow that has grown or melted.
const PILE_CHECK: Duration = Duration::from_millis(250);

/// Which part of a scene a surface shows. In front of the windows and behind them are two surfaces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Everything,
    /// Only the flakes behind the windows.
    Distant,
    /// Everything but those.
    Nearby,
}

/// Something that is drawn on its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item {
    /// Which sprite: the kind of flake, or `None` for a glint, and the size.
    kind: Option<Kind>,
    level: usize,
    at: Placement,
    alpha: f32,
    light: f32,
}

impl Item {
    pub fn bounds(&self) -> Rect {
        self.at.bounds()
    }

    pub fn place(&self) -> Placement {
        self.at
    }

    pub fn alpha(&self) -> f32 {
        self.alpha
    }

    /// What the red, green and blue of its picture are multiplied with.
    pub fn tint(&self) -> [f32; 3] {
        [self.light; 3]
    }

    /// How many pixels off this may be before it is worth drawing again. For the compositor every flake
    /// that is drawn costs a lot, and nobody can tell that something small and faint moves in steps.
    fn patience(&self) -> f32 {
        match self.kind {
            // Too blurred to have an edge that gives the steps away.
            Some(Kind::Bokeh) => 2.0,
            _ => (3.0 / (self.at.half * self.alpha)).clamp(0.75, 1.5),
        }
    }

    /// True when nobody would notice the difference.
    fn resembles(&self, other: &Self, still: f32) -> bool {
        let (dx, dy) = (self.at.x - other.at.x, self.at.y - other.at.y);
        let turned = self
            .at
            .matrix
            .iter()
            .zip(other.at.matrix)
            .map(|(a, b)| (a - b).abs());
        self.kind == other.kind
            && self.level == other.level
            && self.at.half == other.at.half
            && dx * dx + dy * dy < still * still
            && turned.fold(0.0, f32::max) * self.at.half < still
            && (self.alpha - other.alpha).abs() < 0.03
    }
}

/// Marks everything that looks different in one list than in the other.
pub fn mark_changes(area: &mut Bands, before: &[Item], after: &[Item]) {
    for i in 0..before.len().max(after.len()) {
        let (old, new) = (before.get(i), after.get(i));
        if old != new {
            old.into_iter()
                .chain(new)
                .for_each(|item| area.mark(item.bounds()));
        }
    }
}

/// A picture and its levels in the form the rasteriser wants.
struct Stock {
    picture: Picture,
    levels: Vec<Sprite>,
}

impl Stock {
    fn new(picture: Picture) -> Self {
        let levels = picture
            .levels
            .iter()
            .map(|level| Sprite::new(level.size, &level.pixels))
            .collect();
        Self { picture, levels }
    }
}

pub struct Painter {
    /// Device pixels per logical pixel.
    scale: f32,
    stock: Vec<(Option<Kind>, Stock)>,
    piles: Vec<PileArt>,
    look: Look,
    /// Bumped when the piles look different.
    version: u64,
    checked: Option<Instant>,
    visibility: f32,
    /// Where the piles changed, and with which version.
    stale: Vec<(u64, Rect)>,
}

impl Painter {
    pub fn new(config: &SnowConfig, scale: f32) -> Self {
        let sprites = Sprites::new(config);
        let look = Look::new(config, sprites.images(), scale);
        let stock = sprites
            .into_pictures()
            .map(|(kind, picture)| (kind, Stock::new(picture)))
            .collect();
        Self {
            scale,
            stock,
            piles: Vec::new(),
            look,
            version: 0,
            checked: None,
            visibility: -1.0,
            stale: Vec::new(),
        }
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    fn stock(&self, kind: Option<Kind>) -> &Stock {
        &self.stock[self.index(kind)].1
    }

    fn index(&self, kind: Option<Kind>) -> usize {
        let found = self.stock.iter().position(|(known, _)| *known == kind);
        found.unwrap_or(0)
    }

    /// Every picture that an item can show.
    pub fn pictures(&self) -> impl Iterator<Item = &Picture> {
        self.stock.iter().map(|(_, stock)| &stock.picture)
    }

    /// Which of them, and which of its levels.
    pub fn picture_of(&self, item: &Item) -> (usize, usize) {
        (self.index(item.kind), item.level)
    }

    pub fn piles(&self) -> &[PileArt] {
        &self.piles
    }

    /// Brings the pictures of the piles up to date, where they are due.
    pub fn update_piles(&mut self, scene: &Scene, config: &SnowConfig, now: Instant) {
        let visibility = scene.visibility * config.max_opacity;
        let fading = visibility != self.visibility
            || scene
                .piles
                .iter()
                .any(|pile| pile.present && pile.reveal < 1.0);
        let due = self
            .checked
            .is_none_or(|at| now.duration_since(at) >= PILE_CHECK);
        if !due && !fading && !scene.piles_changed {
            return;
        }
        self.checked = Some(now);
        self.visibility = visibility;

        let mut touched = Vec::new();
        let mut old = std::mem::take(&mut self.piles);
        for pile in scene.piles.iter().filter(|pile| pile.present) {
            let mut art = match old.iter().position(|art| art.key == pile.key) {
                Some(at) => old.swap_remove(at),
                None => PileArt::new(pile.key),
            };
            art.update(
                pile,
                scene,
                &self.look,
                visibility,
                self.scale,
                &mut touched,
            );
            self.piles.push(art);
        }
        touched.extend(old.iter().map(|gone| gone.rect()));
        touched.retain(|rect| !rect.is_empty());
        if touched.is_empty() {
            return;
        }
        self.version += 1;
        self.stale
            .extend(touched.into_iter().map(|rect| (self.version, rect)));
        if self.stale.len() > 4096 {
            self.stale.drain(..2048);
        }
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    /// Everywhere the piles changed after `version`.
    pub fn stale(&self, version: u64) -> impl Iterator<Item = Rect> {
        self.stale
            .iter()
            .filter(move |(changed, _)| *changed > version)
            .map(|(_, rect)| *rect)
    }

    /// Lists what this frame shows. `before` is the list of the last frame: a flake that has hardly
    /// moved since it was last drawn stays exactly as it was, so that it costs nothing at all. `still`
    /// sets how many pixels that is, instead of leaving it to the flake.
    pub fn arrange(
        &self,
        scene: &Scene,
        config: &SnowConfig,
        time: f64,
        still: Option<f32>,
        before: &[Item],
        part: Part,
    ) -> Vec<Item> {
        let strength = scene.visibility * config.max_opacity;
        let mut items = Vec::with_capacity(before.len() + 16);
        let (distant, nearby) = scene.flakes.split_at(scene.distant_count);
        let (flakes, debris) = match part {
            Part::Everything => (&scene.flakes[..], &scene.debris[..]),
            Part::Distant => (distant, &[][..]),
            Part::Nearby => (nearby, &scene.debris[..]),
        };
        for (i, flake) in flakes.iter().chain(debris).enumerate() {
            // Smaller than a pixel, a flake would flicker as it moves. Make it fainter instead.
            let smallest = 0.8 / self.scale;
            let radius = flake.radius.max(smallest);
            let faint = (flake.radius / smallest).min(1.0).powi(2);
            let (level, half) = self.stock(Some(flake.kind)).picture.fit(radius, self.scale);
            let pose = flake.pose();
            let light = match flake.kind {
                // Light shines through a petal that is seen from the side, and its back is duller.
                Kind::Image(_) => {
                    (1.0 + 0.12 * (1.0 - pose.width)) * if pose.back { 0.92 } else { 1.0 }
                }
                _ => 1.0,
            };
            let item = Item {
                kind: Some(flake.kind),
                level,
                at: Placement {
                    x: flake.x * self.scale,
                    y: flake.y * self.scale,
                    half: half * self.scale,
                    matrix: pose.matrix,
                },
                alpha: flake.opacity(time) * strength * faint,
                light,
            };
            // Debris comes and goes, so only the flakes keep their places in the list.
            let still = still.unwrap_or_else(|| item.patience());
            let old = before.get(i).filter(|_| i < flakes.len());
            items.push(
                *old.filter(|old| old.resembles(&item, still))
                    .unwrap_or(&item),
            );
        }
        if config.image_paths.is_none() && part != Part::Distant {
            self.glints(scene, time, strength, &mut items);
        }
        items
    }

    /// Crystals that catch the light for a moment. Each has a fixed place on its pile.
    fn glints(&self, scene: &Scene, time: f64, strength: f32, items: &mut Vec<Item>) {
        const SPACING: f32 = 75.0;
        const AT_ONCE: usize = 3;
        // A slower clock, so that a glint does not have to be drawn in every frame.
        let time = (time * 20.0).floor() / 20.0;
        let mut lit = 0;
        for pile in scene.piles.iter().filter(|pile| pile.present) {
            for cell in 0..(pile.width / SPACING) as u32 {
                let [place, period, phase, size] = scatter(cell, pile.key_seed(), 5);
                let turn = (time / lerp(4.0, 9.0, period) as f64 + phase as f64).fract() as f32;
                let glow = (turn * TAU).sin().max(0.0).powi(8);
                let x = pile.x + (cell as f32 + place) * SPACING;
                let height = pile.height_at(x);
                if glow < 0.05 || height < 3.0 || !pile.is_open_at(x) || lit == AT_ONCE {
                    continue;
                }
                lit += 1;
                let (level, half) = self
                    .stock(None)
                    .picture
                    .fit(lerp(3.0, 4.2, size), self.scale);
                items.push(Item {
                    kind: None,
                    level,
                    at: Placement::upright(
                        (x * self.scale).round() + 0.5,
                        ((pile.y - height + 1.0 + size) * self.scale).round() + 0.5,
                        half * self.scale,
                    ),
                    alpha: glow * strength * pile.reveal,
                    light: 1.0,
                });
            }
        }
    }

    /// Paints `items`, on top of the piles if there should be any, but only in `area`.
    pub fn paint(&self, canvas: &mut Canvas, items: &[Item], area: &Bands, piles: bool) {
        for rect in area.rects() {
            canvas.clear(rect);
            for pile in self.piles.iter().filter(|_| piles) {
                pile.copy(canvas, rect);
            }
        }
        for item in items {
            let sprite = &self.stock(item.kind).levels[item.level];
            canvas.sprite(
                sprite,
                item.at,
                item.alpha,
                item.tint(),
                area.parts(item.bounds()),
            );
        }
    }
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Four numbers in `[0, 1)` that depend only on the arguments.
pub fn scatter(x: u32, y: u32, z: u32) -> [f32; 4] {
    let mut h =
        x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841) ^ z.wrapping_mul(0xcb1a_b31f);
    std::array::from_fn(|_| {
        h ^= h >> 15;
        h = h.wrapping_mul(0x2c1b_3c6d);
        h ^= h >> 12;
        h = h.wrapping_mul(0x297a_2d39);
        h ^= h >> 15;
        (h >> 8) as f32 / (1u32 << 24) as f32
    })
}

/// A number that tells piles apart.
pub trait KeySeed {
    fn key_seed(&self) -> u32;
}

impl KeySeed for Pile {
    fn key_seed(&self) -> u32 {
        match self.key {
            crate::sim::PileKey::Ground => 0,
            crate::sim::PileKey::Window(id) => (id ^ id >> 32) as u32 | 1,
        }
    }
}
