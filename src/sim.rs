//! The snow simulation: flakes, wind and the snow that piles up on ledges.
//!
//! Everything here is plain state and math in monitor-local logical pixels. It knows nothing
//! about rendering or Hyprland, which keeps it unit-testable.

use crate::config::{SnowConfig, SnowLayer};
use std::f32::consts::{PI, TAU};

/// Width of one column of a snow pile, in pixels.
pub const BIN: f32 = 4.0;
/// Flakes live in a band this much wider than the screen so they can drift in and out.
const MARGIN: f32 = 80.0;
/// Steepest slope snow can hold before it slides.
const REPOSE: f32 = 0.7;
/// How fast piles grow at intensity 3, in pixels per second.
const GROWTH: f32 = 0.1;
/// Chance that a flake crossing a window ledge is at the right depth to land on it.
const LEDGE_CHANCE: f32 = 0.12;
const GROUND_CHANCE: f32 = 0.6;
const DEBRIS_MAX: usize = 700;
/// Square pixels of pile that turn into one falling clump.
const CLUMP_AREA: f32 = 16.0;
/// Seconds a landed flake stays visible while it sinks into the pile.
const SETTLE_TIME: f32 = 1.8;
/// Seconds a landed flake takes to melt when piles are disabled.
const BARE_MELT_TIME: f32 = 4.0;

/// Small xorshift generator. The simulation only needs speed and a seed.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        // splitmix64 scramble so nearby seeds give unrelated streams
        let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        Self((z ^ (z >> 31)) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// Uniform in `[0, 1)`.
    pub fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }

    pub fn chance(&mut self, p: f32) -> bool {
        self.unit() < p
    }

    pub fn index(&mut self, len: usize) -> usize {
        ((self.unit() * len as f32) as usize).min(len.saturating_sub(1))
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lattice(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 8_388_607.5 - 1.0
}

/// Smooth value noise in `[-1, 1]`.
///
/// The coordinates are `f64` because one of them is usually the clock, and an `f32` clock
/// gets too coarse to animate with after a few days of uptime.
pub fn noise3(x: f64, y: f64, z: f64) -> f32 {
    let (xf, yf, zf) = (x.floor(), y.floor(), z.floor());
    // Going through i64 makes far-out coordinates wrap around instead of sticking at the end.
    let (xi, yi, zi) = (xf as i64 as i32, yf as i64 as i32, zf as i64 as i32);
    let (xj, yj) = (xi.wrapping_add(1), yi.wrapping_add(1));
    let fade = |t: f64| {
        let t = t as f32;
        t * t * (3.0 - 2.0 * t)
    };
    let (u, v, w) = (fade(x - xf), fade(y - yf), fade(z - zf));

    let plane = |z: i32| {
        let a = lerp(lattice(xi, yi, z), lattice(xj, yi, z), u);
        let b = lerp(lattice(xi, yj, z), lattice(xj, yj, z), u);
        lerp(a, b, v)
    };
    lerp(plane(zi), plane(zi.wrapping_add(1)), w)
}

/// The air the flakes fall through: a steady breeze, slow gusts that sweep across the screen,
/// and small eddies. Sampled in global coordinates so gusts line up across monitors.
struct Wind {
    base: f32,
    gusts: f32,
    turbulence: f32,
}

impl Wind {
    fn new(cfg: &SnowConfig) -> Self {
        Self {
            base: cfg.wind,
            gusts: cfg.gusts,
            turbulence: cfg.turbulence,
        }
    }

    fn at(&self, x: f32, y: f32, t: f64) -> (f32, f32) {
        let (x, y) = (x as f64, y as f64);
        let mut wx = self.base;
        let mut wy = 0.0;

        if self.gusts > 0.0 {
            let gust = noise3(t * 0.11, x * 0.0005 - t * 0.07, 3.7);
            let gust = gust * gust.abs();
            let swell = noise3(t * 0.031, 9.1, 4.3);
            wx += (gust * 90.0 + swell * 18.0) * self.gusts;
            wy -= gust.abs() * 12.0 * self.gusts;
        }

        if self.turbulence > 0.0 {
            let (sx, sy, st) = (x / 260.0, y / 260.0, t * 0.22);
            wx += noise3(sx, sy, st) * 26.0 * self.turbulence;
            wy += noise3(sx + 31.7, sy + 11.3, st + 5.0) * 16.0 * self.turbulence;
        }

        (wx, wy)
    }
}

/// A window as the simulation sees it, in global logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowRect {
    pub id: u64,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Stacking class. A window with a higher rank is drawn above one with a lower rank.
    pub rank: i32,
    pub floating: bool,
    /// Focus history position, 0 is the focused window. Breaks ties between floating windows.
    pub focus: i32,
}

/// Window decoration sizes that shift where the visible top edge is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Decor {
    pub border: f32,
    pub rounding: f32,
    /// Only set for a sharp shadow. A soft one fades out and does not read as an edge.
    pub shadow: Option<Shadow>,
}

/// A sharp shadow, which Hyprland draws as a solid box behind the window and its border.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub range: f32,
    pub offset: (f32, f32),
    /// Shrinks the box around its center, from 0 to 1.
    pub scale: f32,
}

/// How far something reaches past each side of a window. Negative when it stops short of it.
#[derive(Clone, Copy)]
struct Reach {
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

impl Decor {
    fn border_reach(&self) -> Reach {
        Reach {
            left: self.border,
            right: self.border,
            top: self.border,
            bottom: self.border,
        }
    }

    fn shadow_reach(&self, window: &WindowRect) -> Option<Reach> {
        let shadow = self.shadow?;
        let spread = self.border + shadow.range;
        let side = |size: f32| spread - (1.0 - shadow.scale) * (size + spread * 2.0) / 2.0;
        let (across, down) = (side(window.w), side(window.h));
        let (dx, dy) = shadow.offset;
        Some(Reach {
            left: across - dx,
            right: across + dx,
            top: down - dy,
            bottom: down + dy,
        })
    }

    /// The box whose top edge the snow sits on: the shadow where it shows above the border,
    /// otherwise the border.
    fn ledge_reach(&self, window: &WindowRect) -> Reach {
        self.shadow_reach(window)
            .filter(|shadow| shadow.top > self.border)
            .unwrap_or_else(|| self.border_reach())
    }

    /// Everything the window covers, border and shadow together.
    fn cover_reach(&self, window: &WindowRect) -> Reach {
        let border = self.border_reach();
        self.shadow_reach(window).map_or(border, |shadow| Reach {
            left: shadow.left.max(border.left),
            right: shadow.right.max(border.right),
            top: shadow.top.max(border.top),
            bottom: shadow.bottom.max(border.bottom),
        })
    }

    /// The line snow settles on, as its global start x, end x and y.
    fn ledge(&self, window: &WindowRect) -> (f32, f32, f32) {
        let reach = self.ledge_reach(window);
        // Rounded corners curve away from the edge line, so snow only sits on the flat part.
        let inset = self.rounding * 0.6;
        (
            window.x - reach.left + inset,
            window.x + window.w + reach.right - inset,
            window.y - reach.top,
        )
    }
}

fn occludes(above: &WindowRect, below: &WindowRect) -> bool {
    above.rank > below.rank
        || (above.rank == below.rank
            && above.floating
            && below.floating
            && above.focus < below.focus)
}

/// The parts of a window's top edge that no other window covers, as global x ranges.
pub fn exposed_top(window: &WindowRect, all: &[WindowRect], decor: Decor) -> Vec<(f32, f32)> {
    let (start, end, edge_y) = decor.ledge(window);
    let mut segments = vec![(start, end)];

    for other in all {
        if other.id == window.id || !occludes(other, window) {
            continue;
        }
        let reach = decor.cover_reach(other);
        let top = other.y - reach.top;
        let bottom = other.y + other.h + reach.bottom;
        if top >= edge_y - 1.0 || bottom <= edge_y - 1.0 {
            continue;
        }
        let (cut_start, cut_end) = (other.x - reach.left, other.x + other.w + reach.right);
        segments = segments
            .into_iter()
            .flat_map(|(start, end)| {
                if cut_end <= start || cut_start >= end {
                    vec![(start, end)]
                } else {
                    vec![(start, cut_start), (cut_end, end)]
                }
            })
            .collect();
    }

    segments.retain(|(start, end)| end - start >= BIN * 3.0);
    segments
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PileKey {
    Ground,
    Window(u64),
}

/// Snow resting on a ledge, stored as a row of column heights.
pub struct Pile {
    pub key: PileKey,
    /// Left end of the ledge.
    pub x: f32,
    /// The ledge line. Snow grows upwards from here.
    pub y: f32,
    pub width: f32,
    pub bins: Vec<f32>,
    /// Columns that are visible and can hold snow.
    pub open: Vec<bool>,
    pub max_height: f32,
    /// False while the window is on a hidden workspace or fully covered.
    pub present: bool,
    /// Fades the pile in when its window comes back into view.
    pub reveal: f32,
    /// Average height change since the pile was last drawn.
    drift: f32,
    shed: f32,
}

impl Pile {
    fn new(key: PileKey, x: f32, y: f32, width: f32, max_height: f32) -> Self {
        let count = (width / BIN).ceil().max(1.0) as usize;
        Self {
            key,
            x,
            y,
            width,
            bins: vec![0.0; count],
            open: vec![true; count],
            max_height,
            present: true,
            reveal: 1.0,
            drift: 0.0,
            shed: 0.0,
        }
    }

    fn set_exposed(&mut self, segments: &[(f32, f32)]) {
        for (i, open) in self.open.iter_mut().enumerate() {
            let center = self.x + (i as f32 + 0.5) * BIN;
            *open = segments
                .iter()
                .any(|(start, end)| center >= *start && center < *end);
        }
    }

    fn resize(&mut self, width: f32) {
        let count = (width / BIN).ceil().max(1.0) as usize;
        self.bins.resize(count, 0.0);
        self.open.resize(count, true);
        self.width = width;
    }

    fn bin_at(&self, x: f32) -> Option<usize> {
        let i = ((x - self.x) / BIN).floor();
        (i >= 0.0 && (i as usize) < self.bins.len()).then_some(i as usize)
    }

    pub fn is_open_at(&self, x: f32) -> bool {
        self.bin_at(x).is_some_and(|i| self.open[i])
    }

    /// The ground ends at the screen edges, which hold the snow in like walls. A window ledge
    /// ends in a drop.
    pub fn walled(&self) -> bool {
        self.key == PileKey::Ground
    }

    /// Height of the snow surface above the ledge at `x`.
    pub fn height_at(&self, x: f32) -> f32 {
        let pos = (x - self.x) / BIN - 0.5;
        let i = pos.floor();
        let t = pos - i;
        let last = self.bins.len() - 1;
        let sample = |i: f32| {
            if self.walled() {
                self.bins[(i.max(0.0) as usize).min(last)]
            } else if i < 0.0 {
                0.0
            } else {
                self.bins.get(i as usize).copied().unwrap_or(0.0)
            }
        };
        lerp(sample(i), sample(i + 1.0), t)
    }

    pub fn is_empty(&self) -> bool {
        self.bins.iter().all(|h| *h < 0.05)
    }

    /// Adds `area` square pixels of snow around `x`.
    fn deposit(&mut self, x: f32, area: f32) {
        if self.max_height <= 0.0 {
            return;
        }
        let Some(center) = self.bin_at(x) else { return };
        const KERNEL: [f32; 7] = [0.06, 0.12, 0.2, 0.24, 0.2, 0.12, 0.06];
        for (k, weight) in KERNEL.iter().enumerate() {
            let Some(i) = (center + k).checked_sub(KERNEL.len() / 2) else {
                continue;
            };
            if i >= self.bins.len() || !self.open[i] {
                continue;
            }
            let room = (1.0 - self.bins[i] / self.max_height).max(0.0);
            self.bins[i] = (self.bins[i] + area * weight / BIN * room).min(self.max_height);
        }
        // A fresh bump is local, so it counts for more than its share of the average.
        self.drift += 0.05;
    }

    /// Grows, melts and settles the pile. Returns the x positions where a clump slid off an end.
    fn update(&mut self, dt: f32, time: f64, growth: f32, melt_time: f32) -> Vec<f32> {
        let count = self.bins.len();
        let before: f32 = self.bins.iter().sum();
        for i in 0..count {
            if !self.open[i] {
                self.bins[i] *= (1.0 - dt * 6.0).max(0.0);
                continue;
            }
            let h = self.bins[i];
            let grow = if self.max_height > 0.0 && growth > 0.0 {
                // Uneven growth keeps the surface from looking ruled.
                let lump = noise3(
                    (self.x + i as f32 * BIN) as f64 / 70.0,
                    time * 0.02,
                    self.y as f64 * 0.1,
                );
                growth * (1.0 + 0.4 * lump) * (1.0 - h / self.max_height).max(0.0)
            } else {
                0.0
            };
            self.bins[i] = (h + (grow - h / melt_time - 0.004) * dt).max(0.0);
        }

        let mut slid = Vec::new();
        let max_step = REPOSE * BIN;
        let slide = (dt * 10.0).min(0.5);
        let smooth = (dt * 0.12).min(0.2);
        let walled = self.walled();

        // An edge sits between column `edge - 1` and column `edge`. Columns that are closed or
        // outside the pile are a drop: snow pushed there falls off, unless a wall holds it.
        let mut settle = |bins: &mut [f32], open: &[bool], shed: &mut f32, edge: usize| {
            let left = edge.checked_sub(1).filter(|i| open[*i]);
            let right = (edge < count && open[edge]).then_some(edge);
            match (left, right) {
                (Some(a), Some(b)) => {
                    let diff = bins[a] - bins[b];
                    let mut flow = diff * smooth;
                    if diff.abs() > max_step {
                        flow += (diff.abs() - max_step) * 0.5 * slide * diff.signum();
                    }
                    bins[a] -= flow;
                    bins[b] += flow;
                }
                (Some(i), None) | (None, Some(i)) if !walled && bins[i] > max_step => {
                    let flow = (bins[i] - max_step) * 0.5 * slide;
                    bins[i] -= flow;
                    *shed += flow * BIN;
                    if *shed >= CLUMP_AREA {
                        *shed -= CLUMP_AREA;
                        slid.push(edge as f32 * BIN);
                    }
                }
                _ => {}
            }
        };

        for edge in 0..=count {
            settle(&mut self.bins, &self.open, &mut self.shed, edge);
        }
        for edge in (0..=count).rev() {
            settle(&mut self.bins, &self.open, &mut self.shed, edge);
        }

        let after: f32 = self.bins.iter().sum();
        self.drift += (after - before).abs() / count as f32;

        slid.into_iter().map(|offset| self.x + offset).collect()
    }
}

/// What a flake looks like. The renderer maps each kind to a sprite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// A small far-away flake, slightly out of focus.
    Soft,
    /// A crisp round flake.
    Dot,
    /// A six-armed crystal, one of a few shapes.
    Crystal(u8),
    /// A big, faint, blurred flake close to the viewer.
    Bokeh,
    /// A user supplied image.
    Image(u16),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Falling,
    /// Resting on a pile, `offset` pixels from its left end.
    Landed {
        key: PileKey,
        offset: f32,
        age: f32,
    },
}

pub struct Flake {
    pub x: f32,
    pub y: f32,
    vx: f32,
    vy: f32,
    pub radius: f32,
    /// 0 is far away, 1 is close. Flakes are kept sorted by this so near ones draw on top.
    pub depth: f32,
    pub kind: Kind,
    pub rotation: f32,
    pub state: State,
    alpha: f32,
    fade: f32,
    fall: f32,
    sway: f32,
    sway_rate: f32,
    phase: f32,
    inertia: f32,
    parallax: f32,
    spin: f32,
    twinkle: f32,
    /// Seconds left for a clump knocked off a pile. Regular flakes never expire.
    life: f32,
}

impl Flake {
    fn new(rng: &mut Rng, cfg: &SnowConfig) -> Self {
        let depth_effect = cfg.depth;
        let depth = rng.unit().powf(1.0 + 0.7 * depth_effect);
        let images = cfg.image_paths.as_ref().map_or(0, Vec::len);
        let bokeh = images == 0 && rng.chance(0.025 * depth_effect);

        let mut radius = lerp(cfg.size_min, cfg.size_max, depth);
        let mut alpha = lerp(lerp(1.0, 0.45, depth_effect), 1.0, depth) * rng.range(0.8, 1.0);
        let mut fall = lerp(
            cfg.speed_min,
            cfg.speed_max,
            (depth * 0.75 + rng.range(0.0, 0.25)).min(1.0),
        );

        let kind = if images > 0 {
            Kind::Image(rng.index(images) as u16)
        } else if bokeh {
            radius = cfg.size_max * rng.range(1.8, 3.2);
            alpha = rng.range(0.14, 0.26);
            fall = cfg.speed_max * rng.range(1.15, 1.5);
            Kind::Bokeh
        } else if cfg.crystals && radius >= 3.0 && rng.chance(0.65) {
            Kind::Crystal(rng.index(3) as u8)
        } else if depth < 0.35 * depth_effect {
            Kind::Soft
        } else {
            Kind::Dot
        };

        let spin = match kind {
            Kind::Crystal(_) => rng.range(0.25, 1.1) * if rng.chance(0.5) { 1.0 } else { -1.0 },
            _ => 0.0,
        };

        Self {
            x: 0.0,
            y: 0.0,
            vx: 0.0,
            vy: fall,
            radius,
            depth: if bokeh { 2.0 } else { depth },
            kind,
            rotation: rng.range(0.0, TAU),
            state: State::Falling,
            alpha,
            fade: 1.0,
            fall,
            sway: cfg.drift * rng.range(0.3, 1.0),
            sway_rate: rng.range(0.7, 1.9) * lerp(1.3, 0.8, depth),
            phase: rng.range(0.0, TAU),
            inertia: lerp(0.25, 0.7, depth),
            parallax: lerp(1.0 - 0.4 * depth_effect, 1.0 + 0.3 * depth_effect, depth),
            spin,
            twinkle: rng.range(1.2, 3.5),
            life: f32::INFINITY,
        }
    }

    /// True when [`Flake::new`] would make different flakes from the two configs.
    fn shaped_differently(a: &SnowConfig, b: &SnowConfig) -> bool {
        let images = |cfg: &SnowConfig| cfg.image_paths.as_ref().map_or(0, Vec::len);
        a.size_min != b.size_min
            || a.size_max != b.size_max
            || a.speed_min != b.speed_min
            || a.speed_max != b.speed_max
            || a.drift != b.drift
            || a.depth != b.depth
            || a.crystals != b.crystals
            || images(a) != images(b)
    }

    /// A lump of snow knocked loose from a pile.
    fn clump(rng: &mut Rng, x: f32, y: f32, vx: f32, vy: f32) -> Self {
        let fall = rng.range(170.0, 260.0);
        Self {
            x,
            y,
            vx,
            vy,
            radius: rng.range(1.2, 2.6),
            depth: 1.0,
            kind: Kind::Dot,
            rotation: 0.0,
            state: State::Falling,
            alpha: rng.range(0.7, 0.95),
            fade: 1.0,
            fall,
            sway: 0.0,
            sway_rate: 1.0,
            phase: 0.0,
            inertia: 0.45,
            parallax: 1.0,
            spin: 0.0,
            twinkle: 0.0,
            life: rng.range(2.0, 3.2),
        }
    }

    /// Lets go of whatever the flake was resting on.
    fn release(&mut self) {
        self.state = State::Falling;
        self.vx = 0.0;
        self.vy = 0.0;
    }

    /// How far the flake leans into its sideways motion, in radians.
    pub fn lean(&self) -> f32 {
        (self.vx * 0.004).clamp(-0.5, 0.5)
    }

    /// Opacity before the user's `max_opacity` is applied.
    pub fn opacity(&self, time: f64) -> f32 {
        let mut opacity = self.alpha * self.fade.clamp(0.0, 1.0);
        if let State::Landed { age, .. } = self.state {
            opacity *= 1.0 - age.clamp(0.0, 1.0);
        }
        if self.life.is_finite() {
            opacity *= (self.life / 0.6).clamp(0.0, 1.0);
        } else {
            let twinkle = (time * self.twinkle as f64 + self.phase as f64).sin();
            opacity *= 0.88 + 0.12 * twinkle as f32;
        }
        opacity
    }

    fn enter_from_top(&mut self, rng: &mut Rng, width: f32) {
        self.x = rng.range(-MARGIN, width + MARGIN);
        self.y = -self.radius * 2.0 - rng.range(0.0, 40.0);
        self.vx = 0.0;
        self.vy = self.fall;
        self.phase = rng.range(0.0, TAU);
        self.state = State::Falling;
        self.fade = 1.0;
    }

    fn advance(
        &mut self,
        dt: f32,
        time: f64,
        origin: (f32, f32),
        wind: &Wind,
        cursor: Option<Cursor>,
    ) {
        let (wx, wy) = wind.at(origin.0 + self.x, origin.1 + self.y, time);
        let swing = self.phase as f64 + time * self.sway_rate as f64;
        let flutter = self.sway * (swing.sin() + 0.4 * (2.3 * swing + 1.3).sin()) as f32;

        // A flake swings like a falling leaf: it slows at the ends of each swing.
        let target_vx = wx * self.parallax + flutter;
        let target_vy = self.fall * (1.0 - 0.15 * (2.0 * swing).cos() as f32) + wy * self.parallax;
        let follow = 1.0 - (-dt / self.inertia).exp();
        self.vx += (target_vx - self.vx) * follow;
        self.vy += (target_vy - self.vy) * follow;

        if let Some(cursor) = cursor {
            let (dx, dy) = (self.x - cursor.x, self.y - cursor.y);
            let distance_sq = dx * dx + dy * dy;
            if distance_sq < cursor.radius * cursor.radius {
                let distance = distance_sq.sqrt().max(1.0);
                let near = (1.0 - distance / cursor.radius).powi(2);
                self.vx += dx / distance * 700.0 * near * dt;
                self.vy += dy / distance * 700.0 * near * dt;
                // A moving cursor drags the air along with it.
                let speed = (cursor.vx * cursor.vx + cursor.vy * cursor.vy).sqrt();
                let drag = (near * 10.0 * dt).min(1.0) * (speed / 200.0).min(1.0);
                self.vx += (cursor.vx * 0.6 - self.vx) * drag;
                self.vy += (cursor.vy * 0.6 - self.vy) * drag;
            }
        }

        self.x += self.vx * dt;
        self.y += self.vy * dt;
        self.rotation += (self.spin + self.vx * 0.008) * dt;
        self.fade = (self.fade + dt / 1.2).min(1.0);
    }
}

/// The pointer, in the same coordinates as the scene it is passed to.
#[derive(Clone, Copy, Debug)]
pub struct Cursor {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub radius: f32,
}

/// Where a falling flake came to rest, if it did.
fn try_land(
    piles: &mut [Pile],
    rng: &mut Rng,
    flake: &Flake,
    foot_before: f32,
    foot: f32,
    stickiness: f32,
) -> Option<(PileKey, f32)> {
    for pile in piles.iter_mut().filter(|pile| pile.present) {
        if flake.x < pile.x || flake.x >= pile.x + pile.width {
            continue;
        }
        let surface = pile.y - pile.height_at(flake.x);
        if foot_before >= surface || foot < surface || !pile.is_open_at(flake.x) {
            continue;
        }
        let chance = match pile.key {
            PileKey::Ground => GROUND_CHANCE,
            PileKey::Window(_) => LEDGE_CHANCE,
        };
        if rng.chance(chance * stickiness) {
            pile.deposit(flake.x, PI * flake.radius * flake.radius * 0.6);
            return Some((pile.key, flake.x - pile.x));
        }
    }
    None
}

/// Everything that happens on one monitor.
pub struct Scene {
    /// Top-left corner of the monitor in global coordinates.
    pub origin: (f32, f32),
    pub width: f32,
    pub height: f32,
    pub flakes: Vec<Flake>,
    /// Number of leading (most distant) flakes drawn behind windows.
    pub distant_count: usize,
    /// Clumps knocked off piles. They fall, then disappear.
    pub debris: Vec<Flake>,
    pub piles: Vec<Pile>,
    /// 0 to 1, fades the whole scene out while a fullscreen window covers the monitor.
    pub visibility: f32,
    pub shown: bool,
    /// Set when piles changed shape abruptly and should be redrawn right away.
    pub piles_changed: bool,
    ground_lift: f32,
    rng: Rng,
}

impl Scene {
    pub fn new(origin: (f32, f32), width: f32, height: f32, cfg: &SnowConfig, seed: u64) -> Self {
        let mut scene = Self {
            origin,
            width,
            height,
            flakes: Vec::new(),
            distant_count: 0,
            debris: Vec::new(),
            piles: Vec::new(),
            visibility: 0.0,
            shown: true,
            piles_changed: true,
            ground_lift: 0.0,
            rng: Rng::new(seed),
        };
        scene.populate(cfg);
        scene.set_windows(&[], &[], Decor::default(), 0.0, cfg);
        scene
    }

    /// True when the lying snow has grown or melted enough to be worth redrawing. Asking
    /// resets the count.
    pub fn piles_drifted(&mut self) -> bool {
        let drifted = self
            .piles
            .iter()
            .any(|pile| pile.present && pile.drift > 0.2);
        if drifted {
            for pile in &mut self.piles {
                pile.drift = 0.0;
            }
        }
        drifted
    }

    /// True while there is anything to animate or draw.
    pub fn active(&self) -> bool {
        self.shown || self.visibility > 0.0
    }

    pub fn set_shown(&mut self, shown: bool) {
        self.shown = shown;
    }

    pub fn resize(&mut self, width: f32, height: f32, cfg: &SnowConfig) {
        if (self.width - width).abs() < 0.5 && (self.height - height).abs() < 0.5 {
            return;
        }
        self.width = width;
        self.height = height;
        self.flakes.clear();
        self.debris.clear();
        self.populate(cfg);
        self.place_pile(
            PileKey::Ground,
            0.0,
            height - self.ground_lift,
            width,
            &[(0.0, width)],
            cfg.pile_height * 1.5,
        );
    }

    /// Adapts the scene to a changed config. Flakes are only re-rolled when a setting that
    /// shapes them changed, and then they stay where they are.
    pub fn apply_config(&mut self, old: &SnowConfig, cfg: &SnowConfig) {
        if Flake::shaped_differently(old, cfg) {
            for flake in &mut self.flakes {
                let (x, y, state) = (flake.x, flake.y, flake.state);
                *flake = Flake::new(&mut self.rng, cfg);
                flake.x = x;
                flake.y = y;
                flake.state = state;
            }
        }
        self.populate(cfg);
        for pile in &mut self.piles {
            pile.max_height = match pile.key {
                PileKey::Ground => cfg.pile_height * 1.5,
                PileKey::Window(_) => cfg.pile_height,
            };
            for height in &mut pile.bins {
                *height = height.min(pile.max_height);
            }
        }
        self.piles_changed = true;
    }

    fn target_count(&self, cfg: &SnowConfig) -> usize {
        let area = self.width * self.height / (1920.0 * 1080.0);
        ((cfg.intensity as f32 * 50.0 * area).round() as usize).clamp(8, 6000)
    }

    fn populate(&mut self, cfg: &SnowConfig) {
        let target = self.target_count(cfg);
        if self.flakes.len() > target {
            // Flakes are sorted by depth, so drop evenly instead of truncating.
            let keep_every = self.flakes.len() as f32 / target as f32;
            let mut next = 0.0;
            let mut index = 0.0;
            self.flakes.retain(|_| {
                let keep = index >= next;
                if keep {
                    next += keep_every;
                }
                index += 1.0;
                keep
            });
        }
        while self.flakes.len() < target {
            let mut flake = Flake::new(&mut self.rng, cfg);
            flake.x = self.rng.range(-MARGIN, self.width + MARGIN);
            flake.y = self.rng.range(-20.0, self.height);
            flake.fade = -self.rng.range(0.0, 0.8);
            self.flakes.push(flake);
        }
        self.flakes.sort_by(|a, b| a.depth.total_cmp(&b.depth));
        self.distant_count = if cfg.layer == SnowLayer::Both {
            self.flakes.len() / 2
        } else {
            0
        };
        // A reload can move a resting flake into the distance, past its old ledge.
        for flake in &mut self.flakes[..self.distant_count] {
            if matches!(flake.state, State::Landed { .. }) {
                flake.release();
            }
        }
    }

    /// Rebuilds the ledges from the windows currently on screen.
    ///
    /// `windows` are the visible windows in global coordinates, `alive` the ids of every window
    /// that still exists, including the ones on hidden workspaces.
    ///
    /// With `window_collision` off there are no window ledges, and the snow already lying on
    /// windows falls off as if they had closed.
    pub fn set_windows(
        &mut self,
        windows: &[WindowRect],
        alive: &[u64],
        decor: Decor,
        ground_lift: f32,
        cfg: &SnowConfig,
    ) {
        let (windows, alive) = if cfg.window_collision {
            (windows, alive)
        } else {
            (&[][..], &[][..])
        };
        self.ground_lift = ground_lift;
        let mut seen = vec![PileKey::Ground];
        self.place_pile(
            PileKey::Ground,
            0.0,
            self.height - ground_lift,
            self.width,
            &[(0.0, self.width)],
            cfg.pile_height * 1.5,
        );

        for window in windows {
            let (start, end, edge_y) = decor.ledge(window);
            let y = edge_y - self.origin.1;
            // Too close to the top edge and there is no room for snow to be seen.
            if y < 6.0 || y > self.height - ground_lift - 2.0 {
                continue;
            }
            let segments: Vec<(f32, f32)> = exposed_top(window, windows, decor)
                .into_iter()
                .map(|(start, end)| {
                    (
                        (start - self.origin.0).max(0.0),
                        (end - self.origin.0).min(self.width),
                    )
                })
                .filter(|(start, end)| end - start >= BIN * 3.0)
                .collect();
            if segments.is_empty() {
                continue;
            }
            let x = start - self.origin.0;
            let width = end - start;
            let key = PileKey::Window(window.id);
            self.place_pile(key, x, y, width, &segments, cfg.pile_height);
            seen.push(key);
        }

        let mut index = 0;
        while index < self.piles.len() {
            let key = self.piles[index].key;
            if seen.contains(&key) {
                index += 1;
                continue;
            }
            let gone = match key {
                PileKey::Window(id) => !alive.contains(&id),
                PileKey::Ground => false,
            };
            if gone {
                // The window closed while we could see it, so its snow has nothing to sit on.
                if self.piles[index].present {
                    self.avalanche(index, 0.0, 0.0);
                }
                self.piles.swap_remove(index);
            } else {
                // Hidden workspace or fully covered. The snow is still there when it comes back.
                self.piles[index].present = false;
                index += 1;
            }
        }
        self.piles_changed = true;
    }

    fn place_pile(
        &mut self,
        key: PileKey,
        x: f32,
        y: f32,
        width: f32,
        segments: &[(f32, f32)],
        max_height: f32,
    ) {
        let Some(index) = self.piles.iter().position(|pile| pile.key == key) else {
            let mut pile = Pile::new(key, x, y, width, max_height);
            pile.set_exposed(segments);
            self.piles.push(pile);
            return;
        };

        let (dx, dy) = (x - self.piles[index].x, y - self.piles[index].y);
        if dx.abs() > 1.5 || dy.abs() > 1.5 {
            // The ledge moved out from under the snow.
            if self.piles[index].present {
                self.avalanche(index, dx, dy);
            }
            self.piles[index].bins.fill(0.0);
            // Flakes that had just settled on it fall too, instead of riding along.
            for flake in &mut self.flakes {
                if matches!(flake.state, State::Landed { key: on, .. } if on == key) {
                    flake.release();
                }
            }
        }

        let pile = &mut self.piles[index];
        pile.x = x;
        pile.y = y;
        if (pile.width - width).abs() > 0.5 {
            pile.resize(width);
        }
        pile.max_height = max_height;
        pile.set_exposed(segments);
        if !pile.present {
            pile.present = true;
            pile.reveal = 0.0;
        }
    }

    /// Turns a pile into falling clumps, thrown in the direction the ledge moved.
    fn avalanche(&mut self, index: usize, dx: f32, dy: f32) {
        let pile = &mut self.piles[index];
        let throw_x = (dx * 3.0).clamp(-160.0, 160.0);
        let throw_y = (dy * 2.0).clamp(-120.0, 60.0);
        let mut carried = 0.0;
        for (i, height) in pile.bins.iter_mut().enumerate() {
            carried += *height * BIN;
            let top = pile.y - *height;
            *height = 0.0;
            while carried >= CLUMP_AREA && self.debris.len() < DEBRIS_MAX {
                carried -= CLUMP_AREA;
                let x = pile.x + (i as f32 + self.rng.unit()) * BIN;
                let y = self.rng.range(top, pile.y);
                let vx = throw_x + self.rng.range(-35.0, 35.0);
                let vy = throw_y + self.rng.range(-40.0, 30.0);
                self.debris.push(Flake::clump(&mut self.rng, x, y, vx, vy));
            }
        }
        self.piles_changed = true;
    }

    /// Advances the scene by `dt` seconds. `cursor` is in global coordinates.
    pub fn step(&mut self, dt: f32, time: f64, cfg: &SnowConfig, cursor: Option<Cursor>) {
        let target = if self.shown { 1.0 } else { 0.0 };
        let fade = dt / 0.6;
        self.visibility += (target - self.visibility).clamp(-fade, fade);
        if !self.active() {
            return;
        }

        let wind = Wind::new(cfg);
        let cursor = cursor
            .map(|cursor| Cursor {
                x: cursor.x - self.origin.0,
                y: cursor.y - self.origin.1,
                ..cursor
            })
            .filter(|cursor| {
                cursor.x > -cursor.radius
                    && cursor.x < self.width + cursor.radius
                    && cursor.y > -cursor.radius
                    && cursor.y < self.height + cursor.radius
            });

        let span = self.width + MARGIN * 2.0;
        let settle_time = if cfg.pile_height > 0.0 {
            SETTLE_TIME
        } else {
            BARE_MELT_TIME
        };
        let Self {
            flakes,
            debris,
            piles,
            rng,
            origin,
            width,
            height,
            piles_changed,
            ..
        } = self;

        for (index, flake) in flakes.iter_mut().enumerate() {
            match flake.state {
                State::Falling => {
                    let foot_before = flake.y + flake.radius * 0.5;
                    flake.advance(dt, time, *origin, &wind, cursor);

                    if flake.x < -MARGIN {
                        flake.x += span;
                    } else if flake.x > *width + MARGIN {
                        flake.x -= span;
                    }

                    let foot = flake.y + flake.radius * 0.5;
                    if index >= self.distant_count
                        && flake.vy > 0.0
                        && flake.kind != Kind::Bokeh
                        && let Some((key, offset)) =
                            try_land(piles, rng, flake, foot_before, foot, 1.0)
                    {
                        flake.state = State::Landed {
                            key,
                            offset,
                            age: 0.0,
                        };
                        continue;
                    }

                    if flake.y - flake.radius * 3.0 > *height || flake.y < -300.0 {
                        flake.enter_from_top(rng, *width);
                    }
                }
                State::Landed { key, offset, age } => {
                    let pile = piles
                        .iter()
                        .find(|pile| pile.key == key && pile.present)
                        .filter(|pile| pile.is_open_at(pile.x + offset));
                    let Some(pile) = pile else {
                        // The ledge left. Start falling again from here.
                        flake.release();
                        continue;
                    };
                    flake.x = pile.x + offset;
                    flake.y = pile.y - pile.height_at(flake.x) - flake.radius * 0.35;
                    let age = age + dt / settle_time;
                    if age >= 1.0 {
                        flake.enter_from_top(rng, *width);
                    } else {
                        flake.state = State::Landed { key, offset, age };
                    }
                }
            }
        }

        debris.retain_mut(|clump| {
            let foot_before = clump.y + clump.radius * 0.5;
            clump.advance(dt, time, *origin, &wind, cursor);
            clump.life -= dt;
            let foot = clump.y + clump.radius * 0.5;
            let landed =
                clump.vy > 0.0 && try_land(piles, rng, clump, foot_before, foot, 4.0).is_some();
            !landed && clump.life > 0.0 && clump.y < *height + 10.0
        });

        let growth = GROWTH * cfg.intensity as f32 / 3.0;
        let mut loose: Vec<(f32, f32, f32, f32)> = Vec::new();
        for pile in piles.iter_mut() {
            pile.reveal = (pile.reveal + dt / 0.5).min(1.0);
            let growth = if pile.present && pile.max_height > 0.0 {
                growth
            } else {
                0.0
            };
            for x in pile.update(dt, time, growth, cfg.melt_time) {
                if pile.present {
                    loose.push((
                        x,
                        pile.y - rng.range(0.0, REPOSE * BIN),
                        rng.range(-12.0, 12.0),
                        10.0,
                    ));
                }
            }

            // Sweeping the pointer through a pile knocks the snow off.
            let Some(cursor) = cursor.filter(|_| pile.present) else {
                continue;
            };
            let speed = (cursor.vx * cursor.vx + cursor.vy * cursor.vy).sqrt();
            let reach = 14.0;
            let surface = pile.y - pile.height_at(cursor.x);
            if speed < 80.0
                || cursor.x < pile.x - reach
                || cursor.x > pile.x + pile.width + reach
                || cursor.y < surface - 10.0
                || cursor.y > pile.y + 8.0
            {
                continue;
            }
            let mut knocked = 0.0;
            for (i, height) in pile.bins.iter_mut().enumerate() {
                let center = pile.x + (i as f32 + 0.5) * BIN;
                let near = 1.0 - (center - cursor.x).abs() / reach;
                if near <= 0.0 || *height <= 0.0 {
                    continue;
                }
                let taken = *height * (dt * 40.0 * near).min(1.0);
                *height -= taken;
                knocked += taken * BIN;
            }
            pile.shed += knocked;
            while pile.shed >= CLUMP_AREA {
                pile.shed -= CLUMP_AREA;
                loose.push((
                    cursor.x + rng.range(-reach, reach),
                    surface - rng.range(0.0, 4.0),
                    cursor.vx * 0.3 + rng.range(-50.0, 50.0),
                    cursor.vy * 0.15 - rng.range(30.0, 110.0),
                ));
            }
            if knocked > 0.5 {
                *piles_changed = true;
            }
        }

        for (x, y, vx, vy) in loose {
            if debris.len() < DEBRIS_MAX {
                debris.push(Flake::clump(rng, x, y, vx, vy));
            }
        }

        piles.retain(|pile| pile.present || pile.key == PileKey::Ground || !pile.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64, x: f32, y: f32, w: f32, h: f32) -> WindowRect {
        WindowRect {
            id,
            x,
            y,
            w,
            h,
            rank: 0,
            floating: false,
            focus: id as i32,
        }
    }

    fn scene(cfg: &SnowConfig) -> Scene {
        Scene::new((0.0, 0.0), 1920.0, 1080.0, cfg, 7)
    }

    #[test]
    fn flake_count_follows_intensity_and_area() {
        let mut cfg = SnowConfig {
            intensity: 4,
            ..SnowConfig::default()
        };
        assert_eq!(scene(&cfg).flakes.len(), 200);

        let big = Scene::new((0.0, 0.0), 3840.0, 2160.0, &cfg, 7);
        assert_eq!(big.flakes.len(), 800);

        let mut shrinking = scene(&cfg);
        let old = cfg.clone();
        cfg.intensity = 1;
        shrinking.apply_config(&old, &cfg);
        assert_eq!(shrinking.flakes.len(), 50);
    }

    #[test]
    fn both_layers_share_one_population_and_only_nearby_flakes_land() {
        let single = SnowConfig::default();
        let both = SnowConfig {
            layer: SnowLayer::Both,
            ..single.clone()
        };
        let mut scene = scene(&single);
        let count = scene.flakes.len();
        scene.flakes[0].state = State::Landed {
            key: PileKey::Ground,
            offset: 1.0,
            age: 0.0,
        };
        scene.apply_config(&single, &both);
        assert_eq!(scene.flakes.len(), count);
        assert_eq!(scene.distant_count, count / 2);
        assert_eq!(scene.flakes[0].state, State::Falling);

        let mut something_landed = false;
        for frame in 0..600 {
            scene.step(1.0 / 60.0, frame as f64 / 60.0, &both, None);
            let (distant, nearby) = scene.flakes.split_at(scene.distant_count);
            assert!(distant.iter().all(|f| f.state == State::Falling));
            something_landed |= nearby
                .iter()
                .any(|f| matches!(f.state, State::Landed { .. }));
        }
        assert!(something_landed);
        scene.resize(1280.0, 720.0, &both);
        assert_eq!(scene.distant_count, scene.flakes.len() / 2);
        scene.apply_config(&both, &single);
        assert_eq!(scene.distant_count, 0);
    }

    #[test]
    fn only_flake_settings_reroll_the_flakes() {
        let old = SnowConfig::default();
        let mut scene = scene(&old);
        let radii = |scene: &Scene| scene.flakes.iter().map(|f| f.radius).collect::<Vec<_>>();
        let before = radii(&scene);

        let unrelated = SnowConfig {
            fps: 30,
            wind: 40.0,
            ..old.clone()
        };
        scene.apply_config(&old, &unrelated);
        assert_eq!(radii(&scene), before);

        let bigger = SnowConfig {
            size_max: 9.0,
            ..unrelated.clone()
        };
        scene.apply_config(&unrelated, &bigger);
        assert_ne!(radii(&scene), before);
    }

    #[test]
    fn flakes_stay_sorted_by_depth() {
        let scene = scene(&SnowConfig::default());
        assert!(
            scene
                .flakes
                .windows(2)
                .all(|pair| pair[0].depth <= pair[1].depth)
        );
    }

    #[test]
    fn flakes_stay_in_bounds_and_finite() {
        let cfg = SnowConfig {
            wind: 150.0,
            gusts: 2.0,
            ..SnowConfig::default()
        };
        let mut scene = scene(&cfg);
        let cursor = Cursor {
            x: 900.0,
            y: 500.0,
            vx: 800.0,
            vy: -300.0,
            radius: 90.0,
        };
        for frame in 0..3000 {
            scene.step(1.0 / 60.0, frame as f64 / 60.0, &cfg, Some(cursor));
        }
        for flake in &scene.flakes {
            assert!(flake.x.is_finite() && flake.y.is_finite());
            assert!(flake.x >= -MARGIN - 1.0 && flake.x <= scene.width + MARGIN + 1.0);
            assert!(flake.y <= scene.height + flake.radius * 3.0 + 10.0);
        }
    }

    #[test]
    fn snow_builds_up_on_ledges_and_respects_the_limit() {
        let cfg = SnowConfig::default();
        let mut scene = scene(&cfg);
        let windows = [window(1, 200.0, 400.0, 800.0, 300.0)];
        scene.set_windows(&windows, &[1], Decor::default(), 0.0, &cfg);
        for frame in 0..(60 * 240) {
            scene.step(1.0 / 60.0, frame as f64 / 60.0, &cfg, None);
        }
        let pile = scene
            .piles
            .iter()
            .find(|pile| pile.key == PileKey::Window(1))
            .unwrap();
        let tallest = pile.bins.iter().cloned().fold(0.0, f32::max);
        assert!(tallest > 3.0, "pile only reached {tallest}");
        assert!(tallest <= cfg.pile_height + 0.01);
        // The ends slope down instead of ending in a cliff.
        assert!(pile.bins[0] <= REPOSE * BIN + 0.5);
        for pair in pile.bins.windows(2) {
            assert!((pair[0] - pair[1]).abs() <= REPOSE * BIN + 1.0);
        }
    }

    #[test]
    fn no_piles_when_disabled() {
        let cfg = SnowConfig {
            pile_height: 0.0,
            ..SnowConfig::default()
        };
        let mut scene = scene(&cfg);
        for frame in 0..(60 * 30) {
            scene.step(1.0 / 60.0, frame as f64 / 60.0, &cfg, None);
        }
        assert!(scene.piles.iter().all(Pile::is_empty));
    }

    #[test]
    fn snow_falls_past_windows_without_collision() {
        let cfg = SnowConfig {
            window_collision: false,
            ..SnowConfig::default()
        };
        let mut scene = scene(&cfg);
        let windows = [window(1, 200.0, 400.0, 800.0, 300.0)];
        scene.set_windows(&windows, &[1], Decor::default(), 0.0, &cfg);
        assert!(scene.piles.iter().all(|pile| pile.key == PileKey::Ground));
        for frame in 0..(60 * 60) {
            scene.step(1.0 / 60.0, frame as f64 / 60.0, &cfg, None);
        }
        assert!(scene.piles.iter().all(|pile| pile.key == PileKey::Ground));
        assert!(!scene.piles[0].is_empty(), "the ground still collects snow");
    }

    #[test]
    fn turning_collision_off_drops_the_snow_on_windows() {
        let on = SnowConfig::default();
        let mut scene = scene(&on);
        let windows = [window(1, 200.0, 400.0, 800.0, 300.0)];
        scene.set_windows(&windows, &[1], Decor::default(), 0.0, &on);
        scene
            .piles
            .iter_mut()
            .find(|pile| pile.key == PileKey::Window(1))
            .unwrap()
            .bins
            .fill(8.0);

        let off = SnowConfig {
            window_collision: false,
            ..on.clone()
        };
        scene.apply_config(&on, &off);
        scene.set_windows(&windows, &[1], Decor::default(), 0.0, &off);
        assert!(scene.piles.iter().all(|pile| pile.key == PileKey::Ground));
        assert!(!scene.debris.is_empty());

        scene.apply_config(&off, &on);
        scene.set_windows(&windows, &[1], Decor::default(), 0.0, &on);
        assert!(
            scene
                .piles
                .iter()
                .any(|pile| pile.key == PileKey::Window(1) && pile.present)
        );
    }

    #[test]
    fn moving_a_window_shakes_the_snow_off() {
        let cfg = SnowConfig::default();
        let mut scene = scene(&cfg);
        scene.set_windows(
            &[window(1, 200.0, 400.0, 800.0, 300.0)],
            &[1],
            Decor::default(),
            0.0,
            &cfg,
        );
        scene
            .piles
            .iter_mut()
            .find(|pile| pile.key == PileKey::Window(1))
            .unwrap()
            .bins
            .fill(8.0);

        scene.set_windows(
            &[window(1, 260.0, 400.0, 800.0, 300.0)],
            &[1],
            Decor::default(),
            0.0,
            &cfg,
        );
        let pile = scene
            .piles
            .iter()
            .find(|pile| pile.key == PileKey::Window(1))
            .unwrap();
        assert!(pile.is_empty());
        assert!(scene.debris.len() > 50);
    }

    #[test]
    fn settled_flakes_do_not_ride_a_moving_window() {
        let cfg = SnowConfig::default();
        let mut scene = scene(&cfg);
        scene.set_windows(
            &[window(1, 200.0, 400.0, 800.0, 300.0)],
            &[1],
            Decor::default(),
            0.0,
            &cfg,
        );
        scene.flakes[0].x = 500.0;
        scene.flakes[0].y = 399.0;
        scene.flakes[0].state = State::Landed {
            key: PileKey::Window(1),
            offset: 300.0,
            age: 0.0,
        };

        scene.set_windows(
            &[window(1, 1000.0, 400.0, 800.0, 300.0)],
            &[1],
            Decor::default(),
            0.0,
            &cfg,
        );
        scene.step(1.0 / 60.0, 0.0, &cfg, None);
        assert_eq!(scene.flakes[0].state, State::Falling);
        assert!((scene.flakes[0].x - 500.0).abs() < 5.0);
    }

    #[test]
    fn ground_snow_reaches_the_screen_edges() {
        let cfg = SnowConfig::default();
        let mut scene = scene(&cfg);
        scene.piles[0].bins.fill(10.0);
        for frame in 0..600 {
            scene.step(1.0 / 60.0, frame as f64 / 60.0, &cfg, None);
        }
        let ground = &scene.piles[0];
        assert_eq!(ground.key, PileKey::Ground);
        let last = ground.bins.len() - 1;
        assert!(ground.bins[0] > 8.0 && ground.bins[last] > 8.0);
        assert!(ground.height_at(0.0) > 8.0 && ground.height_at(scene.width - 0.1) > 8.0);
        // Nothing slid off the ends.
        assert!(scene.debris.is_empty());
    }

    #[test]
    fn snow_survives_a_workspace_switch_but_not_a_close() {
        let cfg = SnowConfig::default();
        let mut scene = scene(&cfg);
        let windows = [window(1, 200.0, 400.0, 800.0, 300.0)];
        scene.set_windows(&windows, &[1], Decor::default(), 0.0, &cfg);
        scene
            .piles
            .iter_mut()
            .find(|pile| pile.key == PileKey::Window(1))
            .unwrap()
            .bins
            .fill(8.0);

        scene.set_windows(&[], &[1], Decor::default(), 0.0, &cfg);
        let pile = scene
            .piles
            .iter()
            .find(|pile| pile.key == PileKey::Window(1))
            .unwrap();
        assert!(!pile.present && !pile.is_empty());
        assert!(scene.debris.is_empty());

        scene.set_windows(&windows, &[1], Decor::default(), 0.0, &cfg);
        assert!(
            scene
                .piles
                .iter()
                .any(|pile| pile.key == PileKey::Window(1) && pile.present)
        );

        scene.set_windows(&[], &[], Decor::default(), 0.0, &cfg);
        assert!(scene.piles.iter().all(|pile| pile.key == PileKey::Ground));
        assert!(!scene.debris.is_empty());
    }

    #[test]
    fn flakes_steer_around_the_pointer() {
        let cfg = SnowConfig {
            intensity: 10,
            ..SnowConfig::default()
        };
        let mut scene = scene(&cfg);
        let cursor = Cursor {
            x: 960.0,
            y: 540.0,
            vx: 0.0,
            vy: 0.0,
            radius: 80.0,
        };
        for frame in 0..1200 {
            scene.step(1.0 / 60.0, frame as f64 / 60.0, &cfg, Some(cursor));
            if frame < 120 {
                continue;
            }
            for flake in &scene.flakes {
                let distance = ((flake.x - cursor.x).powi(2) + (flake.y - cursor.y).powi(2)).sqrt();
                assert!(
                    distance > 12.0,
                    "a flake came within {distance}px of the pointer"
                );
            }
        }
    }

    #[test]
    fn sweeping_the_pointer_through_a_pile_knocks_it_off() {
        let cfg = SnowConfig::default();
        let mut scene = scene(&cfg);
        scene.set_windows(
            &[window(1, 200.0, 400.0, 800.0, 300.0)],
            &[1],
            Decor::default(),
            0.0,
            &cfg,
        );
        scene
            .piles
            .iter_mut()
            .find(|pile| pile.key == PileKey::Window(1))
            .unwrap()
            .bins
            .fill(8.0);

        for frame in 0..60 {
            // The pointer travels along the top of the window, left to right.
            let x = 300.0 + frame as f32 * 5.0;
            let cursor = Cursor {
                x,
                y: 396.0,
                vx: 300.0,
                vy: 0.0,
                radius: 80.0,
            };
            scene.step(1.0 / 60.0, frame as f64 / 60.0, &cfg, Some(cursor));
        }

        let pile = scene
            .piles
            .iter()
            .find(|pile| pile.key == PileKey::Window(1))
            .unwrap();
        assert!(
            pile.height_at(450.0) < 3.0,
            "swept part still has {}",
            pile.height_at(450.0)
        );
        assert!(pile.height_at(900.0) > 6.0, "untouched part lost its snow");
        assert!(!scene.debris.is_empty());
    }

    #[test]
    fn covered_edges_are_not_ledges() {
        let tiled = window(1, 100.0, 300.0, 1000.0, 500.0);
        let mut floating = window(2, 400.0, 200.0, 300.0, 300.0);
        floating.rank = 2;
        floating.floating = true;
        let all = [tiled.clone(), floating.clone()];

        assert_eq!(
            exposed_top(&tiled, &all, Decor::default()),
            vec![(100.0, 400.0), (700.0, 1100.0)]
        );
        // The floating window is on top, so its whole edge is free.
        assert_eq!(
            exposed_top(&floating, &all, Decor::default()),
            vec![(400.0, 700.0)]
        );

        // A window that ends above the edge does not cover it.
        let above = WindowRect {
            rank: 2,
            ..window(3, 100.0, 0.0, 1000.0, 250.0)
        };
        assert_eq!(
            exposed_top(&tiled, &[tiled.clone(), above], Decor::default()).len(),
            1
        );
    }

    #[test]
    fn rounding_and_borders_move_the_ledge() {
        let decor = Decor {
            border: 2.0,
            rounding: 20.0,
            shadow: None,
        };
        let target = window(1, 100.0, 300.0, 1000.0, 500.0);
        assert_eq!(
            exposed_top(&target, std::slice::from_ref(&target), decor),
            vec![(110.0, 1090.0)]
        );
    }

    fn sharp_shadow(offset: (f32, f32), scale: f32) -> Decor {
        Decor {
            border: 3.0,
            rounding: 0.0,
            shadow: Some(Shadow {
                range: 6.0,
                offset,
                scale,
            }),
        }
    }

    #[test]
    fn a_sharp_shadow_moves_the_ledge() {
        let target = window(1, 100.0, 300.0, 1000.0, 1000.0);
        let ledge = |offset, scale| sharp_shadow(offset, scale).ledge(&target);
        let on_border = (97.0, 1103.0, 297.0);

        assert_eq!(ledge((0.0, 0.0), 1.0), (91.0, 1109.0, 291.0));
        // An offset moves the ring without making it wider.
        assert_eq!(ledge((8.0, 0.0), 1.0), (99.0, 1117.0, 291.0));
        assert_eq!(ledge((0.0, -10.0), 1.0), (91.0, 1109.0, 281.0));
        // Pushed down or shrunk until it no longer shows above the border.
        assert_eq!(ledge((8.0, 8.0), 1.0), on_border);
        assert_eq!(ledge((0.0, 0.0), 0.97), on_border);

        // The same scale takes less off a small window, so there the ring still shows.
        let small = window(2, 100.0, 300.0, 182.0, 82.0);
        let (start, end, y) = sharp_shadow((0.0, 0.0), 0.98).ledge(&small);
        assert!((start - 93.0).abs() < 0.01, "start {start}");
        assert!((end - 289.0).abs() < 0.01, "end {end}");
        assert!((y - 292.0).abs() < 0.01, "y {y}");
    }

    #[test]
    fn a_sharp_shadow_covers_the_windows_under_it() {
        let tiled = window(1, 100.0, 300.0, 1000.0, 500.0);
        let above = WindowRect {
            rank: 2,
            ..window(2, 400.0, 100.0, 300.0, 188.0)
        };
        let all = [tiled.clone(), above];
        // The window ends above the edge, but its shadow hangs down over it.
        assert_eq!(
            exposed_top(&tiled, &all, sharp_shadow((8.0, 8.0), 1.0)),
            vec![(97.0, 397.0), (717.0, 1103.0)]
        );
    }

    #[test]
    fn hidden_scene_fades_out_then_pauses() {
        let cfg = SnowConfig::default();
        let mut scene = scene(&cfg);
        for _ in 0..120 {
            scene.step(1.0 / 60.0, 0.0, &cfg, None);
        }
        assert_eq!(scene.visibility, 1.0);
        scene.set_shown(false);
        for _ in 0..120 {
            scene.step(1.0 / 60.0, 0.0, &cfg, None);
        }
        assert!(!scene.active());
    }

    #[test]
    fn the_clock_stays_smooth_after_weeks_of_uptime() {
        // An f32 clock stops advancing at 60 fps long before this.
        let start = 5_000_000.0;
        let mut previous = noise3(start * 0.11, 0.3, 3.7);
        let mut travelled = 0.0;
        for frame in 1..600 {
            let value = noise3((start + frame as f64 / 60.0) * 0.11, 0.3, 3.7);
            assert!((value - previous).abs() < 0.02);
            travelled += (value - previous).abs();
            previous = value;
        }
        assert!(travelled > 0.1, "the noise barely moved: {travelled}");

        let cfg = SnowConfig::default();
        let flake = Flake::new(&mut Rng::new(3), &cfg);
        let step = (flake.opacity(start) - flake.opacity(start + 1.0 / 60.0)).abs();
        assert!(step > 0.0 && step < 0.02, "twinkle moved by {step}");
    }

    #[test]
    fn noise_is_bounded_and_smooth() {
        let mut previous = noise3(0.0, 0.3, 0.7);
        for i in 1..2000 {
            let value = noise3(i as f64 * 0.01, 0.3, 0.7);
            assert!((-1.0..=1.0).contains(&value));
            assert!((value - previous).abs() < 0.08);
            previous = value;
        }
    }
}
